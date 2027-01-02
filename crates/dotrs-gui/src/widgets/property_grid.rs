//! カテゴリ対応 `PropertyGrid` のジェネリックビルダー・入力ハンドラ・`Ui<Cmd>` ショートハンド。

use alloc::string::String;
use alloc::vec::Vec;

use dotrs_gui_pal::{CursorIcon, KeyCode};

use crate::color::PointPx;
use crate::reactive::{AsyncAction, Signal};
use crate::ui::context::Ui;
use crate::ui::types::{Sense, SizeSpec, UiCmd, rect_contains_point};
use crate::widgets::color_picker_core::{DEFAULT_COLOR_SWATCHES, Rgba8Straight};
use crate::widgets::property_grid_core::{
    InlineEditState, PropGridInput, PropertyChange, PropertyEntry, PropertyGridState,
    PropertyValue, mk_chg, norm_range, step_and_paint_property_grid,
};
use crate::widgets::property_grid_paint::{
    FlatRow, GridGeom, GridStepOut, btn_w_for, swatch_rect, val_rect_for,
};

/// `PropertyGrid::show` の 1 フレーム応答。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PropertyGridResponse {
    pub change: Option<PropertyChange>,
    pub toggled_category: Option<(String, bool)>,
    pub splitter_resized: Option<u32>,
    pub total_visible_rows: usize,
    pub visible_rendered_rows: usize,
}

enum EntriesSource<'a> {
    Signal(&'a Signal<Vec<PropertyEntry>>),
    Slice(&'a [PropertyEntry]),
}

/// カテゴリ折りたたみ・2 列スプリッタ・標準 6 種インライン編集を備えたプロパティグリッド。
pub struct PropertyGrid<'a, Cmd: UiCmd = ()> {
    state: &'a Signal<PropertyGridState>,
    entries: EntriesSource<'a>,
    width: Option<u32>,
    height: u32,
    size: Option<SizeSpec>,
    row_height: u32,
    min_column_width: u32,
    enabled: bool,
    async_action: Option<&'a AsyncAction>,
    on_change: Option<fn(PropertyChange) -> Cmd>,
}

impl<'a, Cmd: UiCmd> PropertyGrid<'a, Cmd> {
    fn from_source(state: &'a Signal<PropertyGridState>, entries: EntriesSource<'a>) -> Self {
        Self {
            state,
            entries,
            width: None,
            height: 240,
            size: None,
            row_height: 24,
            min_column_width: 64,
            enabled: true,
            async_action: None,
            on_change: None,
        }
    }
    pub fn new(
        state: &'a Signal<PropertyGridState>,
        entries: &'a Signal<Vec<PropertyEntry>>,
    ) -> Self {
        Self::from_source(state, EntriesSource::Signal(entries))
    }
    pub fn from_slice(state: &'a Signal<PropertyGridState>, entries: &'a [PropertyEntry]) -> Self {
        Self::from_source(state, EntriesSource::Slice(entries))
    }
    pub const fn width(mut self, w: u32) -> Self {
        self.width = Some(w);
        self
    }
    pub const fn height(mut self, h: u32) -> Self {
        self.height = h;
        self
    }
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = Some(size);
        self
    }
    pub const fn row_height(mut self, h: u32) -> Self {
        self.row_height = h;
        self
    }
    pub const fn min_column_width(mut self, w: u32) -> Self {
        self.min_column_width = w;
        self
    }
    pub const fn enabled(mut self, en: bool) -> Self {
        self.enabled = en;
        self
    }
    pub fn bind_async(mut self, action: &'a AsyncAction) -> Self {
        self.async_action = Some(action);
        self
    }
    pub fn on_change(mut self, handler: fn(PropertyChange) -> Cmd) -> Self {
        self.on_change = Some(handler);
        self
    }

    /// レイアウト・入力処理・仮想カリング描画を実行します。
    pub fn show(self, ui: &mut Ui<Cmd>) -> PropertyGridResponse {
        let eff = self.enabled && !self.async_action.is_some_and(AsyncAction::is_running);
        let h_log = self.height.max(24).min(i32::MAX as u32) as i32;
        let size = self.size.unwrap_or_else(|| {
            if ui.layout.has_precomputed_cell() {
                SizeSpec::Fill
            } else {
                match self.width {
                    Some(w) if w > 0 => SizeSpec::fixed(w.min(i32::MAX as u32) as i32, h_log),
                    _ => SizeSpec::fill_width(h_log),
                }
            }
        });
        let sense = if eff {
            Sense::HOVER | Sense::CLICK | Sense::DRAG | Sense::SCROLL | Sense::KEY_FOCUS
        } else {
            Sense::NONE
        };
        let (rh_l, mc_l) = (
            self.row_height.max(20).min(i32::MAX as u32) as i32,
            self.min_column_width.max(36).min(i32::MAX as u32) as i32,
        );
        let mut next_state = self.state.get();
        let mut out = GridStepOut::default();
        let src = self.entries;
        ui.control_enabled(self.state, size, sense, eff, |ctx, p| {
            let k = |code| ctx.key_pressed(code);
            let flags = ((eff && !ctx.is_disabled()) as u16)
                | ((ctx.has_focus() as u16) << 1)
                | ((ctx.is_hovered() as u16) << 2)
                | ((ctx.is_active() as u16) << 3)
                | ((ctx.clicked() as u16) << 4)
                | ((ctx.drag_started() as u16) << 5)
                | ((ctx.drag_released() as u16) << 6)
                | ((k(KeyCode::Backspace) as u16) << 7)
                | ((k(KeyCode::Enter) as u16) << 8)
                | ((k(KeyCode::Escape) as u16) << 9)
                | ((k(KeyCode::Space) as u16) << 10)
                | ((k(KeyCode::Left) as u16) << 11)
                | ((k(KeyCode::Right) as u16) << 12);
            let inp = PropGridInput {
                rect: ctx.rect(),
                row_h: ctx.scale_px(rh_l).max(20),
                min_c: ctx.scale_px(mc_l).max(36) as u32,
                theme: *ctx.theme(),
                scroll_dy: ctx.scroll_delta_px().y,
                ptr: ctx.pointer_pos_px(),
                press: ctx.pointer_press_pos_px(),
                texts: ctx.text_inputs(),
                flags,
            };
            out = match src {
                EntriesSource::Signal(sig) => {
                    sig.with(|s| step_and_paint_property_grid(&inp, p, &mut next_state, s))
                }
                EntriesSource::Slice(s) => {
                    step_and_paint_property_grid(&inp, p, &mut next_state, s)
                }
            };
            if out.req_focus {
                ctx.request_focus();
            }
            if out.req_repaint {
                ctx.request_repaint();
            }
            if out.resize_cursor {
                ctx.set_cursor(CursorIcon::ResizeEW);
            }
        });
        if out.state_dirty {
            let _ = self.state.set_if_changed(next_state);
        }
        if let Some(ref chg) = out.change {
            if let EntriesSource::Signal(sig) = src {
                let _ = sig.try_update_if(|list| {
                    if let Some(t) = list.get_mut(chg.entry_index)
                        && t.id == chg.id
                        && t.value != chg.value
                    {
                        t.value = chg.value.clone();
                        return true;
                    }
                    false
                });
            }
            if let Some(handler) = self.on_change {
                ui.trigger_action(handler(chg.clone()));
            }
        }
        PropertyGridResponse {
            change: out.change,
            toggled_category: out.toggled_category,
            splitter_resized: out.splitter_resized,
            total_visible_rows: out.total_visible_rows,
            visible_rendered_rows: out.visible_rendered_rows,
        }
    }
}

impl<Cmd: UiCmd> crate::ui::Ui<'_, Cmd> {
    pub fn property_grid(
        &mut self,
        state: &Signal<PropertyGridState>,
        entries: &Signal<Vec<PropertyEntry>>,
        height: u32,
    ) -> PropertyGridResponse {
        PropertyGrid::new(state, entries).height(height).show(self)
    }
    pub fn property_grid_slice(
        &mut self,
        state: &Signal<PropertyGridState>,
        entries: &[PropertyEntry],
        height: u32,
    ) -> PropertyGridResponse {
        PropertyGrid::from_slice(state, entries)
            .height(height)
            .show(self)
    }
}

fn step_i64(val: i64, min: i64, max: i64, step: i64, dir: i64) -> Option<(i64, i64, i64, i64)> {
    let (v, lo, hi, st) = norm_range(val, min, max, step);
    let nv = (if dir < 0 {
        v.saturating_sub(st)
    } else {
        v.saturating_add(st)
    })
    .clamp(lo, hi);
    (nv != val).then_some((nv, lo, hi, st))
}

pub(super) fn step_value_dir(val: &PropertyValue, dir: i64) -> Option<PropertyValue> {
    match val {
        PropertyValue::Int {
            value,
            min,
            max,
            step,
        } => {
            let (nv, lo, hi, st) = step_i64(*value, *min, *max, *step, dir)?;
            Some(PropertyValue::Int {
                value: nv,
                min: lo,
                max: hi,
                step: st,
            })
        }
        PropertyValue::FixedPoint {
            raw_value,
            decimals,
            min_raw,
            max_raw,
            step_raw,
        } => {
            let (nv, lo, hi, st) = step_i64(*raw_value, *min_raw, *max_raw, *step_raw, dir)?;
            Some(PropertyValue::FixedPoint {
                raw_value: nv,
                decimals: (*decimals).min(9),
                min_raw: lo,
                max_raw: hi,
                step_raw: st,
            })
        }
        PropertyValue::Choice { selected, options } if options.len() >= 2 => {
            let len = options.len();
            let nv = if dir < 0 {
                (*selected % len + len - 1) % len
            } else {
                (*selected % len + 1) % len
            };
            Some(PropertyValue::Choice {
                selected: nv,
                options: options.clone(),
            })
        }
        _ => None,
    }
}

pub(super) fn commit_inline_edit(
    st: &mut PropertyGridState,
    entries: &[PropertyEntry],
) -> Option<PropertyChange> {
    let edit = st.active_inline_edit.take()?;
    let entry = entries.get(edit.entry_index)?;
    if entry.id != edit.entry_id || entry.read_only {
        return None;
    }
    let next = if edit.is_color_hex {
        PropertyValue::Color(Rgba8Straight::try_parse_hex(&edit.buffer)?)
    } else {
        PropertyValue::Text(edit.buffer)
    };
    (next != entry.value)
        .then(|| mk_chg(edit.entry_index, entry.id, next))
        .flatten()
}

fn next_swatch(cur: Rgba8Straight) -> Rgba8Straight {
    let idx = DEFAULT_COLOR_SWATCHES
        .iter()
        .position(|&c| c == cur)
        .map_or(0, |i| (i + 1) % DEFAULT_COLOR_SWATCHES.len());
    DEFAULT_COLOR_SWATCHES.get(idx).copied().unwrap_or(cur)
}

fn start_edit(st: &mut PropertyGridState, idx: usize, e: &PropertyEntry, hex: bool, buf: String) {
    st.active_inline_edit = Some(InlineEditState {
        entry_index: idx,
        entry_id: e.id,
        category: e.category.clone(),
        is_color_hex: hex,
        buffer: buf,
    });
}

pub(super) fn handle_row_click(
    st: &mut PropertyGridState,
    entries: &[PropertyEntry],
    rows: &[FlatRow<'_>],
    g: &GridGeom,
    ridx: usize,
    pp: PointPx,
    out: &mut GridStepOut,
) {
    match rows.get(ridx) {
        Some(FlatRow::Category { name_key, .. }) => {
            let col = st.toggle_category(name_key);
            (out.toggled_category, out.state_dirty) = (Some((String::from(*name_key), col)), true);
        }
        Some(FlatRow::Property { entry_index: eidx }) => {
            let eidx = *eidx;
            if st.selected_entry_idx != Some(eidx) {
                (st.selected_entry_idx, out.state_dirty) = (Some(eidx), true);
            }
            let Some(e) = entries.get(eidx) else { return };
            if e.read_only || pp.x <= g.split_x {
                return;
            }
            let vr = val_rect_for(g, ridx, st.scroll_y_px());
            let (bw, rel) = (
                btn_w_for(vr.width) as i64,
                i64::from(pp.x) - i64::from(vr.x),
            );
            match &e.value {
                PropertyValue::Bool(v) => out.change = mk_chg(eidx, e.id, PropertyValue::Bool(!*v)),
                PropertyValue::Int { .. } | PropertyValue::FixedPoint { .. } => {
                    let vw = i64::from(vr.width);
                    let dir = if rel >= vw - bw {
                        1
                    } else if rel >= vw - bw * 2 {
                        -1
                    } else {
                        0
                    };
                    if dir != 0
                        && let Some(nv) = step_value_dir(&e.value, dir)
                    {
                        out.change = mk_chg(eidx, e.id, nv);
                    }
                }
                PropertyValue::Choice { options, .. } if options.len() >= 2 => {
                    if let Some(nv) = step_value_dir(&e.value, if rel < bw { -1 } else { 1 }) {
                        out.change = mk_chg(eidx, e.id, nv);
                    }
                }
                PropertyValue::Text(t) => {
                    start_edit(st, eidx, e, false, t.clone());
                    out.state_dirty = true;
                }
                PropertyValue::Color(rgba) if rect_contains_point(swatch_rect(vr, g.row_h), pp) => {
                    out.change = mk_chg(eidx, e.id, PropertyValue::Color(next_swatch(*rgba)));
                }
                PropertyValue::Color(rgba) => {
                    start_edit(st, eidx, e, true, rgba.to_hex_string(rgba.a < 255));
                    out.state_dirty = true;
                }
                PropertyValue::Choice { .. } => {}
            }
        }
        None => {}
    }
}
