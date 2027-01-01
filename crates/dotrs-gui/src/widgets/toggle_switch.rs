//! ピル型トラック・左右ラベル配置・クリック／キー／ノブドラッグ対応の `ToggleSwitch`。

use dotrs_gui_pal::{CursorIcon, KeyCode, KeyMod};

use crate::color::RectPx;
use crate::reactive::{AsyncAction, Signal, Trigger};
use crate::resources::FontSlotId;
use crate::ui::context::{ControlCtx, Ui};
use crate::ui::layout::unscale_px_to_logical;
use crate::ui::types::{BorderSpec, ControlResponse, IntoControlKey, Sense, SizeSpec, UiCmd};
use crate::widgets::label::{LabelAlignH, LabelText, RawControlKey, render_text_in_rect};

const TRACK_W_LOGICAL: i32 = 36;
const TRACK_H_LOGICAL: i32 = 20;
const KNOB_INSET_LOGICAL: i32 = 2;
const LABEL_GAP_LOGICAL: i32 = 8;
const PAD_Y_LOGICAL: i32 = 2;
const DRAG_THRESHOLD_LOGICAL: i32 = 3;

/// `ToggleSwitch` のラベル配置位置。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ToggleLabelPlacement {
    #[default]
    Right,
    Left,
}

/// `ToggleSwitch::show` が返す 1 フレーム分の応答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToggleSwitchResponse {
    pub control: ControlResponse,
    pub changed: bool,
    pub checked: bool,
}

/// `on_change` 未指定時の内部無動作マーカー。
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ToggleNoChange;

/// 状態反転フレームで発火する内部アクション抽象。
#[doc(hidden)]
pub trait ToggleChangeAction<C: UiCmd> {
    fn is_disabled(&self) -> bool {
        false
    }

    fn fire(self, ui: &mut Ui<C>) -> bool;
}

impl<C: UiCmd> ToggleChangeAction<C> for ToggleNoChange {
    fn fire(self, _ui: &mut Ui<C>) -> bool {
        false
    }
}

impl<C: UiCmd> ToggleChangeAction<C> for C {
    fn fire(self, ui: &mut Ui<C>) -> bool {
        ui.trigger_action(self)
    }
}

impl<C: UiCmd> ToggleChangeAction<C> for &Trigger {
    fn fire(self, ui: &mut Ui<C>) -> bool {
        ui.trigger_action(self)
    }
}

impl<C: UiCmd> ToggleChangeAction<C> for &AsyncAction {
    fn is_disabled(&self) -> bool {
        self.is_running()
    }

    fn fire(self, ui: &mut Ui<C>) -> bool {
        ui.trigger_action(self)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct ToggleDragState {
    press_origin_x: Option<i32>,
    dragged_in_gesture: bool,
}

struct ToggleLayout {
    track_rect: RectPx,
    track_radius: u16,
    knob_d: i32,
    knob_radius: u16,
    inset_px: i32,
    label_rect: RectPx,
}

/// 真偽値シグナルをピル型スイッチで切り替える標準コントロール。
#[derive(Clone, Copy, Debug)]
pub struct ToggleSwitch<'a, T, A = ToggleNoChange> {
    label: T,
    checked: &'a Signal<bool>,
    label_placement: ToggleLabelPlacement,
    enabled: bool,
    font_slot: FontSlotId,
    ppem_px: u16,
    size: Option<SizeSpec>,
    explicit_key: Option<RawControlKey>,
    on_change: A,
}

impl<'a, T> ToggleSwitch<'a, T, ToggleNoChange> {
    /// ラベルと真偽値シグナルを指定して `ToggleSwitch` を生成する。
    pub const fn new(label: T, checked: &'a Signal<bool>) -> Self {
        Self {
            label,
            checked,
            label_placement: ToggleLabelPlacement::Right,
            enabled: true,
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
            size: None,
            explicit_key: None,
            on_change: ToggleNoChange,
        }
    }
}

impl<'a> ToggleSwitch<'a, &'static str, ToggleNoChange> {
    /// ラベルなしの `ToggleSwitch` を生成する。
    pub const fn without_label(checked: &'a Signal<bool>) -> Self {
        ToggleSwitch::new("", checked)
    }
}

impl<'a, T, A> ToggleSwitch<'a, T, A> {
    /// ラベルの配置側（右／左）を指定する。
    pub const fn label_placement(mut self, placement: ToggleLabelPlacement) -> Self {
        self.label_placement = placement;
        self
    }

    /// 操作可否を設定する（`&AsyncAction` 実行中は自動的に無効化される）。
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// ラベル描画フォントスロットを指定する。
    pub const fn font(mut self, font_slot: FontSlotId) -> Self {
        self.font_slot = font_slot;
        self
    }

    /// ラベルフォントサイズ（物理 ppem、`0` は既定ストライク）を指定する。
    pub const fn ppem(mut self, ppem_px: u16) -> Self {
        self.ppem_px = ppem_px;
        self
    }

    /// 要求サイズを明示指定する。
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = Some(size);
        self
    }

    /// コントロール識別キーを明示指定する。
    pub fn key<K: IntoControlKey>(mut self, key: K) -> Self {
        let (raw, is_stable) = key.into_control_key();
        self.explicit_key = Some(RawControlKey(raw, is_stable));
        self
    }

    /// 状態が反転したフレームでのみ発火するアクションを接続する。
    pub fn on_change<NextA>(self, action: NextA) -> ToggleSwitch<'a, T, NextA> {
        ToggleSwitch {
            label: self.label,
            checked: self.checked,
            label_placement: self.label_placement,
            enabled: self.enabled,
            font_slot: self.font_slot,
            ppem_px: self.ppem_px,
            size: self.size,
            explicit_key: self.explicit_key,
            on_change: action,
        }
    }

    /// レイアウト・入力処理・描画を実行する。
    pub fn show<C: UiCmd>(self, ui: &mut Ui<C>) -> ToggleSwitchResponse
    where
        T: LabelText,
        A: ToggleChangeAction<C>,
    {
        let action_enabled = !self.on_change.is_disabled();
        let eff_enabled = self.enabled && !ui.disabled && action_enabled;
        let has_label = self.label.with_str(|s| !s.is_empty());
        let size = self.size.unwrap_or_else(|| {
            compute_toggle_size(ui, &self.label, self.font_slot, self.ppem_px, has_label)
        });
        let key = self.explicit_key.unwrap_or_else(|| {
            let (raw, is_stable) = self.checked.into_control_key();
            RawControlKey(raw, is_stable)
        });
        let sense = if eff_enabled {
            Sense::CLICK | Sense::DRAG | Sense::HOVER | Sense::KEY_FOCUS
        } else {
            Sense::NONE
        };

        let checked_sig = self.checked;
        let placement = self.label_placement;
        let font_slot = self.font_slot;
        let ppem_px = self.ppem_px;
        let label = self.label;
        let mut changed = false;

        let control = ui.control_enabled(key, size, sense, eff_enabled, |ctx, painter| {
            let is_enabled = eff_enabled && !ctx.is_disabled();
            let layout = compute_toggle_layout(ctx, has_label, placement);
            let mut state = ctx.with_state_default::<ToggleDragState, _, _>(|s| *s);

            if !is_enabled {
                state = ToggleDragState::default();
            } else {
                changed |= handle_toggle_input(ctx, checked_sig, &layout, &mut state);
            }
            ctx.with_state_default::<ToggleDragState, _, _>(|slot| *slot = state);

            let is_checked = checked_sig.get();
            draw_toggle_track_and_knob(ctx, painter, &layout, is_enabled, is_checked);

            if has_label && !layout.label_rect.is_empty() {
                let fg = if is_enabled {
                    ctx.theme().fg
                } else {
                    ctx.theme().fg_disabled
                };
                label.with_str(|s| {
                    render_text_in_rect(
                        ctx,
                        painter,
                        layout.label_rect,
                        font_slot,
                        ppem_px,
                        s,
                        fg,
                        LabelAlignH::Left,
                        false,
                    );
                });
            }
        });

        if changed {
            let _ = self.on_change.fire(ui);
        }

        ToggleSwitchResponse {
            control,
            changed,
            checked: checked_sig.get(),
        }
    }
}

fn handle_toggle_input<C: UiCmd>(
    ctx: &mut ControlCtx<'_, C>,
    checked_sig: &Signal<bool>,
    layout: &ToggleLayout,
    state: &mut ToggleDragState,
) -> bool {
    let mut changed = false;
    if ctx.is_hovered() || ctx.is_active() {
        ctx.set_cursor(CursorIcon::Hand);
    }

    let threshold = i64::from(ctx.scale_px(DRAG_THRESHOLD_LOGICAL).max(2));
    let track_center_x = layout
        .track_rect
        .x
        .saturating_add((layout.track_rect.width / 2) as i32);

    if ctx.pointer_pressed() {
        state.press_origin_x = ctx
            .pointer_press_pos_px()
            .or_else(|| ctx.pointer_pos_px())
            .map(|p| p.x);
        state.dragged_in_gesture = false;
    }

    if (ctx.dragged() || ctx.is_active() || ctx.drag_released())
        && let Some(origin_x) = state.press_origin_x
        && let Some(pos) = ctx.pointer_pos_px()
    {
        let dist = i64::from(pos.x).saturating_sub(i64::from(origin_x)).abs();
        if dist > threshold {
            state.dragged_in_gesture = true;
        }
        if state.dragged_in_gesture {
            let target = pos.x >= track_center_x;
            if checked_sig.get() != target {
                checked_sig.set(target);
                changed = true;
                ctx.request_repaint();
            }
        }
    }

    if ctx.clicked() {
        if !state.dragged_in_gesture {
            let next = !checked_sig.get();
            checked_sig.set(next);
            changed = true;
            ctx.request_repaint();
        }
        *state = ToggleDragState::default();
    } else if ctx.drag_released() || !ctx.is_active() {
        *state = ToggleDragState::default();
    }

    if ctx.has_focus()
        && (ctx.key_pressed_with_mods(KeyMod::NONE, KeyCode::Space)
            || ctx.key_pressed_with_mods(KeyMod::NONE, KeyCode::Enter))
    {
        let next = !checked_sig.get();
        checked_sig.set(next);
        changed = true;
        ctx.request_repaint();
    }

    changed
}

fn draw_toggle_track_and_knob<C: UiCmd>(
    ctx: &ControlCtx<'_, C>,
    painter: &mut crate::ui::painter::Painter<'_>,
    layout: &ToggleLayout,
    is_enabled: bool,
    is_checked: bool,
) {
    let tr = layout.track_rect;
    if tr.is_empty() {
        return;
    }
    let theme = *ctx.theme();
    let bw = ctx
        .scale_px(theme.border_width_logical as i32)
        .clamp(1, u16::MAX as i32) as u16;

    let (track_bg, track_border, knob_color) = if !is_enabled {
        (
            theme.surface_disabled,
            BorderSpec::px(bw, theme.border),
            theme.fg_disabled,
        )
    } else if is_checked {
        let bg = if ctx.is_active() {
            theme.accent_pressed
        } else if ctx.is_hovered() {
            theme.accent_hover
        } else {
            theme.accent
        };
        let bd = if ctx.has_focus() {
            BorderSpec::px(bw.max(2), theme.focus_ring)
        } else {
            BorderSpec::px(bw, bg)
        };
        (bg, bd, theme.fg_on_accent)
    } else {
        let bg = if ctx.is_active() {
            theme.surface_active
        } else if ctx.is_hovered() {
            theme.surface_hover
        } else {
            theme.surface
        };
        let bd = if ctx.has_focus() {
            BorderSpec::px(bw.max(2), theme.focus_ring)
        } else if ctx.is_hovered() {
            BorderSpec::px(bw, theme.border_strong)
        } else {
            BorderSpec::px(bw, theme.border)
        };
        (bg, bd, theme.fg)
    };

    painter.rounded_rect(tr, layout.track_radius, track_bg, track_border);

    let tw_i = tr.width.min(i32::MAX as u32) as i32;
    let th_i = tr.height.min(i32::MAX as u32) as i32;
    let knob_x = if is_checked {
        tr.x.saturating_add(
            tw_i.saturating_sub(layout.inset_px)
                .saturating_sub(layout.knob_d)
                .max(0),
        )
    } else {
        tr.x.saturating_add(layout.inset_px)
    };
    let knob_y =
        tr.y.saturating_add(th_i.saturating_sub(layout.knob_d).max(0) / 2);
    let knob_d_u = layout.knob_d.max(0) as u32;
    let knob_rect = RectPx::new(knob_x, knob_y, knob_d_u, knob_d_u);
    painter.rounded_rect(knob_rect, layout.knob_radius, knob_color, BorderSpec::NONE);
}

fn compute_toggle_layout<C: UiCmd>(
    ctx: &ControlCtx<'_, C>,
    has_label: bool,
    placement: ToggleLabelPlacement,
) -> ToggleLayout {
    let outer = ctx.rect();
    let max_h = outer.height.min(i32::MAX as u32) as i32;
    let max_w = outer.width.min(i32::MAX as u32) as i32;
    let raw_h = ctx.scale_px(TRACK_H_LOGICAL).max(12);
    let track_h = raw_h.min(max_h).max(0);
    let raw_w = ctx.scale_px(TRACK_W_LOGICAL).max(raw_h.saturating_add(8));
    let track_w = raw_w.min(max_w).max(0);

    let track_radius = (track_h / 2).clamp(0, u16::MAX as i32) as u16;
    let raw_inset = ctx.scale_px(KNOB_INSET_LOGICAL).max(1);
    let max_inset = (track_h.saturating_sub(4) / 2).max(0);
    let inset_px = raw_inset.min(max_inset);
    let knob_d = track_h
        .saturating_sub(inset_px.saturating_mul(2))
        .max(0)
        .min(track_h);
    let knob_radius = (knob_d / 2).clamp(0, u16::MAX as i32) as u16;

    let track_w_u = track_w as u32;
    let track_h_u = track_h as u32;
    let track_y = outer
        .y
        .saturating_add((outer.height.saturating_sub(track_h_u) / 2) as i32);
    let gap_u = if has_label {
        ctx.scale_px(LABEL_GAP_LOGICAL).max(0) as u32
    } else {
        0
    };
    let consumed_w = track_w_u.saturating_add(gap_u);
    let label_w = outer.width.saturating_sub(consumed_w);

    let (track_x, label_rect) = if !has_label || placement == ToggleLabelPlacement::Right {
        let tx = outer.x;
        let lx = outer.x.saturating_add(consumed_w.min(outer.width) as i32);
        (tx, RectPx::new(lx, outer.y, label_w, outer.height))
    } else {
        let tx = outer
            .x
            .saturating_add(outer.width.saturating_sub(track_w_u) as i32);
        (tx, RectPx::new(outer.x, outer.y, label_w, outer.height))
    };

    ToggleLayout {
        track_rect: RectPx::new(track_x, track_y, track_w_u, track_h_u),
        track_radius,
        knob_d,
        knob_radius,
        inset_px,
        label_rect,
    }
}

fn compute_toggle_size<C: UiCmd, T: LabelText>(
    ui: &Ui<C>,
    label: &T,
    font_slot: FontSlotId,
    ppem_px: u16,
    has_label: bool,
) -> SizeSpec {
    let dpi = ui.dpi_scale_q8_8();
    let track_h = ui.scale_px(TRACK_H_LOGICAL).max(12) as u32;
    let track_w = (ui.scale_px(TRACK_W_LOGICAL) as u32).max(track_h.saturating_add(8));
    let metrics = ui.font_cell_metrics(font_slot, ppem_px);
    let line_h = metrics.line_height_px as u32;

    let (w_px, h_px) = if !has_label {
        (track_w, track_h.max(line_h))
    } else {
        let gap_px = ui.scale_px(LABEL_GAP_LOGICAL).max(0) as u32;
        let pad_y = ui.scale_px(PAD_Y_LOGICAL).max(0) as u32;
        let (tw, th) = label.with_str(|s| ui.measure_text_px(font_slot, ppem_px, s));
        let w = track_w.saturating_add(gap_px).saturating_add(tw);
        let h = track_h.max(th).max(line_h).saturating_add(pad_y);
        (w, h)
    };

    SizeSpec::fixed(
        unscale_px_to_logical(w_px.min(i32::MAX as u32) as i32, dpi).max(1),
        unscale_px_to_logical(h_px.min(i32::MAX as u32) as i32, dpi).max(1),
    )
}

impl<C: UiCmd> Ui<'_, C> {
    /// 既定設定の `ToggleSwitch` を配置するショートハンド。
    pub fn toggle_switch<T: LabelText>(
        &mut self,
        label: T,
        checked: &Signal<bool>,
    ) -> ToggleSwitchResponse {
        ToggleSwitch::new(label, checked).show(self)
    }
}
