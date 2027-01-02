//! `Signal<String>` 直結の 1 行テキスト入力コントロール `TextBox`。

use alloc::string::String;
use alloc::vec::Vec;

use dotrs_font::{CaretRectPx, GridLayoutConfig, TextGridLayout, WrapMode};
use dotrs_gui_pal::{CursorIcon, KeyCode, KeyMod};

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::dl_types::DlGlyphInstance;
use crate::reactive::Signal;
use crate::resources::FontSlotId;
use crate::ui::context::{ControlCtx, Ui};
use crate::ui::ime_preedit_view::{layout_tb_virtual_preedit, paint_tb_clipped_body};
use crate::ui::layout::unscale_px_to_logical;
use crate::ui::painter::Painter;
use crate::ui::types::{BorderSpec, ControlResponse, IntoControlKey, Sense, SizeSpec, UiCmd};
use crate::ui::widget_bridge::FontCellMetrics;
use crate::widgets::text_edit_core::{
    RawControlKey, TextUndoStack, clamp_char_boundary_floor, follow_scroll_axis, move_word_left,
    move_word_right, next_char_boundary, ordered_pair, prev_char_boundary, replace_byte_range_safe,
    sanitize_single_line, word_boundaries_at,
};
use crate::widgets::text_rect_edit::build_ta_glyphs;

/// `TextBox::show` のフレーム応答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextBoxResponse {
    pub response: ControlResponse,
    pub changed: bool,
    pub submitted: bool,
    pub caret_byte: usize,
    pub selection_bytes: Option<(usize, usize)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct TbLayoutKey {
    signal_gen: u64,
    resolved_slot: FontSlotId,
    ppem_px: u16,
    text_len: usize,
}

#[derive(Default)]
struct TextBoxState {
    caret_byte: usize,
    anchor_byte: usize,
    scroll_x_px: i32,
    undo_stack: TextUndoStack,
    last_signal_gen: u64,
    last_layout_key: Option<TbLayoutKey>,
    grid: TextGridLayout,
    glyph_buf: Vec<DlGlyphInstance>,
}

impl TextBoxState {
    fn sel_range(&self) -> (usize, usize) {
        ordered_pair(self.anchor_byte, self.caret_byte)
    }

    fn set_caret(&mut self, byte: usize, keep_anchor: bool) {
        self.caret_byte = byte;
        if !keep_anchor {
            self.anchor_byte = byte;
        }
    }

    fn apply_replace(
        &mut self,
        signal: &Signal<String>,
        cur: &mut String,
        lo: usize,
        hi: usize,
        insert: &str,
    ) -> bool {
        let (l_raw, h_raw) = ordered_pair(lo, hi);
        let lo_c = clamp_char_boundary_floor(cur, l_raw);
        let hi_c = clamp_char_boundary_floor(cur, h_raw);
        if lo_c == hi_c && insert.is_empty() {
            return false;
        }
        self.undo_stack
            .push_undo(cur, self.caret_byte, self.anchor_byte);
        let (next, next_caret) = replace_byte_range_safe(cur, lo_c, hi_c, insert);
        signal.set(next.clone());
        *cur = next;
        self.set_caret(next_caret, false);
        self.last_signal_gen = signal.generation();
        true
    }

    fn apply_history(&mut self, signal: &Signal<String>, cur: &mut String, is_redo: bool) -> bool {
        let restored = if is_redo {
            self.undo_stack.redo(cur, self.caret_byte, self.anchor_byte)
        } else {
            self.undo_stack.undo(cur, self.caret_byte, self.anchor_byte)
        };
        let Some((next, c_byte, a_byte)) = restored else {
            return false;
        };
        signal.set(next.clone());
        *cur = next;
        self.caret_byte = clamp_char_boundary_floor(cur, c_byte);
        self.anchor_byte = clamp_char_boundary_floor(cur, a_byte);
        self.last_signal_gen = signal.generation();
        true
    }
}

/// 水平自動スクロール・Undo/Redo・クリップボード往復・IME 追従を備えた 1 行入力ボックス。
pub struct TextBox<'a> {
    text: &'a Signal<String>,
    font_slot: FontSlotId,
    ppem_px: u16,
    placeholder: &'a str,
    read_only: bool,
    enabled: bool,
    text_color: Option<ColorBgra8>,
    size: Option<SizeSpec>,
    key_override: Option<(u64, bool)>,
}

impl<'a> TextBox<'a> {
    /// 指定された `Signal<String>` に直結する `TextBox` ビルダーを生成します。
    pub const fn new(text: &'a Signal<String>) -> Self {
        Self {
            text,
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
            placeholder: "",
            read_only: false,
            enabled: true,
            text_color: None,
            size: None,
            key_override: None,
        }
    }

    pub const fn font(mut self, font_slot: FontSlotId) -> Self {
        self.font_slot = font_slot;
        self
    }
    pub const fn ppem(mut self, ppem_px: u16) -> Self {
        self.ppem_px = ppem_px;
        self
    }
    pub const fn placeholder(mut self, placeholder: &'a str) -> Self {
        self.placeholder = placeholder;
        self
    }
    pub const fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    pub const fn text_color(mut self, color: ColorBgra8) -> Self {
        self.text_color = Some(color);
        self
    }
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = Some(size);
        self
    }
    pub fn key<K: IntoControlKey>(mut self, key: K) -> Self {
        self.key_override = Some(key.into_control_key());
        self
    }

    /// 現在の `Ui` に 1 行入力ボックスを配置・描画します。
    pub fn show<C: UiCmd>(self, ui: &mut Ui<C>) -> TextBoxResponse {
        let metrics = ui.font_cell_metrics(self.font_slot, self.ppem_px);
        let pad_y_px = ui.scale_px(4).max(2) as u32;
        let min_h_px = ui.scale_px(ui.theme().control_height_logical).max(16) as u32;
        let def_h_px = (metrics.line_height_px as u32)
            .saturating_add(pad_y_px.saturating_mul(2))
            .max(min_h_px);
        let def_h =
            unscale_px_to_logical(def_h_px.min(i32::MAX as u32) as i32, ui.dpi_scale_q8_8())
                .max(16);
        let size = self.size.unwrap_or(SizeSpec::fill_width(def_h));
        let (kr, ks) = self
            .key_override
            .unwrap_or_else(|| self.text.into_control_key());
        let sense = Sense::HOVER | Sense::CLICK | Sense::DRAG | Sense::KEY_FOCUS;
        let mut out = (false, false, 0usize, None);
        let resp = ui.control_enabled(
            RawControlKey(kr, ks),
            size,
            sense,
            self.enabled,
            |ctx, p| {
                let mut state = ctx.with_state_default::<TextBoxState, _, _>(core::mem::take);
                out = run_text_box(&self, metrics, &mut state, ctx, p);
                ctx.with_state_default::<TextBoxState, _, _>(|slot| *slot = state);
            },
        );
        TextBoxResponse {
            response: resp,
            changed: out.0,
            submitted: out.1,
            caret_byte: out.2,
            selection_bytes: out.3,
        }
    }
}

fn relayout_tb<C: UiCmd>(
    spec: &TextBox<'_>,
    metrics: FontCellMetrics,
    state: &mut TextBoxState,
    ctx: &ControlCtx<'_, C>,
    cfg: &GridLayoutConfig,
    text_override: Option<&str>,
) {
    let len = match text_override {
        Some(t) => {
            let _ = ctx.layout_text_grid(&mut state.grid, spec.font_slot, t, cfg);
            t.len()
        }
        None => spec.text.with(|t| {
            let _ = ctx.layout_text_grid(&mut state.grid, spec.font_slot, t, cfg);
            t.len()
        }),
    };
    state.last_layout_key = Some(TbLayoutKey {
        signal_gen: spec.text.generation(),
        resolved_slot: metrics.resolved_slot,
        ppem_px: metrics.ppem_px,
        text_len: len,
    });
}

fn run_text_box<C: UiCmd>(
    spec: &TextBox<'_>,
    metrics: FontCellMetrics,
    state: &mut TextBoxState,
    ctx: &mut ControlCtx<'_, C>,
    painter: &mut Painter<'_>,
) -> (bool, bool, usize, Option<(usize, usize)>) {
    let rect = ctx.rect();
    let pad_x = ctx.scale_px(6).max(2);
    let inner_rect = RectPx::new(
        rect.x.saturating_add(pad_x),
        rect.y,
        rect.width.saturating_sub((pad_x as u32).saturating_mul(2)),
        rect.height,
    );
    let cfg = GridLayoutConfig::new(
        metrics.half_width_px.max(1),
        metrics.line_height_px.max(1),
        metrics.ascender_px,
    )
    .with_origin(0, 0)
    .with_wrap(WrapMode::NoWrap, None);

    if ctx.is_hovered() || ctx.is_active() {
        ctx.set_cursor(CursorIcon::IBeam);
    }

    let sig_gen = spec.text.generation();
    let cur_len = spec.text.with(|s| {
        if sig_gen != state.last_signal_gen {
            state.caret_byte = clamp_char_boundary_floor(s, state.caret_byte);
            state.anchor_byte = clamp_char_boundary_floor(s, state.anchor_byte);
            state.last_signal_gen = sig_gen;
        }
        s.len()
    });
    let want_key = TbLayoutKey {
        signal_gen: sig_gen,
        resolved_slot: metrics.resolved_slot,
        ppem_px: metrics.ppem_px,
        text_len: cur_len,
    };
    if state.last_layout_key != Some(want_key) {
        relayout_tb(spec, metrics, state, ctx, &cfg, None);
    }

    if spec.enabled && !rect.is_empty() {
        handle_tb_pointer(spec, state, ctx, inner_rect);
    }

    let (mut changed, mut submitted, mut text_buf) = (false, false, None);
    let composing = ctx.has_focus() && ctx.is_ime_composing() && !spec.read_only;
    if spec.enabled && ctx.has_focus() && !composing {
        let mut keys = Vec::new();
        ctx.for_each_key_down(|k, m| keys.push((k, m)));
        let had_sc = ctx.has_shortcut_keydown_this_frame();
        if !keys.is_empty() || (!spec.read_only && !had_sc && !ctx.text_inputs().is_empty()) {
            let cur = text_buf.get_or_insert_with(|| spec.text.get());
            for (k, m) in keys {
                let (c, s) = process_tb_key(spec, state, cur, k, m, ctx);
                changed |= c;
                submitted |= s;
            }
            if !spec.read_only && !had_sc {
                let raw: String = ctx.text_inputs().iter().copied().collect();
                let clean = sanitize_single_line(&raw);
                if !clean.is_empty() {
                    let (lo, hi) = state.sel_range();
                    changed |= state.apply_replace(spec.text, cur, lo, hi, &clean);
                }
            }
        }
    }

    if changed {
        relayout_tb(spec, metrics, state, ctx, &cfg, text_buf.as_deref());
        ctx.request_repaint();
    }

    let caret_w = ctx.scale_px(2).max(1);
    let caret_local = state.grid.caret_rect_for_byte_offset(state.caret_byte);
    let inner_w = inner_rect.width as i32;
    let next_sx = follow_scroll_axis(state.scroll_x_px, caret_local.x_px, caret_w, inner_w);
    let max_scroll = (state.grid.summary().content_width_px as i32)
        .saturating_add(caret_w)
        .saturating_sub(inner_w)
        .max(0);
    state.scroll_x_px = next_sx.clamp(0, max_scroll);

    draw_text_box(
        spec,
        metrics,
        state,
        ctx,
        painter,
        inner_rect,
        caret_local,
        caret_w,
    );
    let sel = (state.anchor_byte != state.caret_byte).then(|| state.sel_range());
    (changed, submitted, state.caret_byte, sel)
}

fn handle_tb_pointer<C: UiCmd>(
    spec: &TextBox<'_>,
    state: &mut TextBoxState,
    ctx: &mut ControlCtx<'_, C>,
    inner: RectPx,
) {
    let hit_at = |pos: PointPx, grid: &TextGridLayout, sx: i32| {
        let lx = pos.x.saturating_sub(inner.x).saturating_add(sx);
        let raw = grid.hit_test_pixel(lx, 0).caret_byte_offset as usize;
        spec.text.with(|s| clamp_char_boundary_floor(s, raw))
    };
    if ctx.double_clicked()
        && let Some(pos) = ctx.pointer_pos_px()
    {
        let byte = hit_at(pos, &state.grid, state.scroll_x_px);
        let (ws, we) = spec.text.with(|s| word_boundaries_at(s, byte));
        state.anchor_byte = ws;
        state.caret_byte = we;
        ctx.request_repaint();
    } else if ctx.pointer_pressed()
        && let Some(pos) = ctx.pointer_press_pos_px()
    {
        let byte = hit_at(pos, &state.grid, state.scroll_x_px);
        state.set_caret(byte, ctx.modifiers().contains(KeyMod::SHIFT));
        if ctx.is_active()
            && ctx.dragged()
            && let Some(cur) = ctx.pointer_pos_px()
            && cur != pos
        {
            state.caret_byte = hit_at(cur, &state.grid, state.scroll_x_px);
        }
        ctx.request_repaint();
    } else if ctx.is_active()
        && ctx.dragged()
        && let Some(pos) = ctx.pointer_pos_px()
    {
        state.caret_byte = hit_at(pos, &state.grid, state.scroll_x_px);
        ctx.request_repaint();
    }
}

fn process_tb_key<C: UiCmd>(
    spec: &TextBox<'_>,
    state: &mut TextBoxState,
    cur: &mut String,
    key: KeyCode,
    mods: KeyMod,
    ctx: &mut ControlCtx<'_, C>,
) -> (bool, bool) {
    let (ctrl, shift, alt) = (
        mods.contains(KeyMod::CTRL),
        mods.contains(KeyMod::SHIFT),
        mods.contains(KeyMod::ALT),
    );
    let (mut changed, mut submitted) = (false, false);
    match key {
        KeyCode::Left | KeyCode::Right if !alt => {
            let is_left = key == KeyCode::Left;
            if !shift && state.anchor_byte != state.caret_byte {
                let (lo, hi) = state.sel_range();
                state.set_caret(if is_left { lo } else { hi }, false);
            } else {
                let next = match (is_left, ctrl) {
                    (true, true) => move_word_left(cur, state.caret_byte),
                    (true, false) => prev_char_boundary(cur, state.caret_byte),
                    (false, true) => move_word_right(cur, state.caret_byte),
                    (false, false) => next_char_boundary(cur, state.caret_byte),
                };
                state.set_caret(next, shift);
            }
            ctx.request_repaint();
        }
        KeyCode::Home | KeyCode::End if !alt => {
            state.set_caret(if key == KeyCode::Home { 0 } else { cur.len() }, shift);
            ctx.request_repaint();
        }
        KeyCode::A if ctrl && !alt => {
            state.anchor_byte = 0;
            state.caret_byte = cur.len();
            ctx.request_repaint();
        }
        KeyCode::C | KeyCode::X if ctrl && !alt => {
            let (lo, hi) = state.sel_range();
            if lo < hi {
                if let Some(sub) = cur.get(lo..hi) {
                    ctx.set_clipboard_text(sub);
                }
                if key == KeyCode::X && !spec.read_only {
                    changed = state.apply_replace(spec.text, cur, lo, hi, "");
                }
            }
        }
        KeyCode::V if ctrl && !alt && !spec.read_only => {
            if let Some(clip) = ctx.clipboard_text() {
                let (lo, hi) = state.sel_range();
                changed = state.apply_replace(spec.text, cur, lo, hi, &sanitize_single_line(&clip));
            }
        }
        KeyCode::Z | KeyCode::Y if ctrl && !alt && !spec.read_only => {
            changed = state.apply_history(spec.text, cur, key == KeyCode::Y || shift);
        }
        KeyCode::Backspace | KeyCode::Delete if !spec.read_only => {
            let (mut lo, mut hi) = state.sel_range();
            if lo == hi {
                if key == KeyCode::Backspace {
                    lo = prev_char_boundary(cur, state.caret_byte);
                } else {
                    hi = next_char_boundary(cur, state.caret_byte);
                }
            }
            if lo < hi {
                changed = state.apply_replace(spec.text, cur, lo, hi, "");
            }
        }
        KeyCode::Enter if !ctrl && !alt => submitted = true,
        _ => {}
    }
    (changed, submitted)
}

#[allow(clippy::too_many_arguments)]
fn draw_text_box<C: UiCmd>(
    spec: &TextBox<'_>,
    metrics: FontCellMetrics,
    state: &mut TextBoxState,
    ctx: &mut ControlCtx<'_, C>,
    painter: &mut Painter<'_>,
    inner: RectPx,
    caret: CaretRectPx,
    caret_w: i32,
) {
    let theme = *ctx.theme();
    let (bg, fg) = if spec.enabled {
        (theme.surface, spec.text_color.unwrap_or(theme.fg))
    } else {
        (theme.surface_disabled, theme.fg_disabled)
    };
    let bd = if ctx.has_focus() {
        theme.focus_ring
    } else if ctx.is_hovered() {
        theme.border_strong
    } else {
        theme.border
    };
    let radius = ctx.scale_px(theme.corner_radius_logical as i32).max(0) as u16;
    let bw = ctx.scale_px(theme.border_width_logical as i32).max(1) as u16;
    painter.rounded_rect(ctx.rect(), radius, bg, BorderSpec::px(bw, bd));

    let top_y = inner
        .y
        .saturating_add((inner.height as i32).saturating_sub(metrics.line_height_px as i32) / 2);
    let base_x = inner.x.saturating_sub(state.scroll_x_px);
    let is_empty = spec.text.with(String::is_empty);
    let (sel_lo, sel_hi) = state.sel_range();
    let composing = ctx.has_focus() && spec.enabled && !spec.read_only && ctx.is_ime_composing();
    let (mut tmp_grid, mut pre_span) = (TextGridLayout::default(), None);
    let active_grid = if composing {
        let sp = spec.text.with(|s| {
            layout_tb_virtual_preedit(
                ctx,
                &mut tmp_grid,
                spec.font_slot,
                s,
                state.caret_byte,
                sel_lo,
                sel_hi,
                metrics,
            )
        });
        pre_span = Some(sp);
        &tmp_grid
    } else {
        &state.grid
    };
    let _ = build_ta_glyphs(
        &mut state.glyph_buf,
        active_grid,
        metrics,
        &[],
        fg,
        base_x,
        top_y,
    );
    let mut caret_rect = RectPx::new(
        base_x.saturating_add(caret.x_px),
        top_y.saturating_add(caret.y_px),
        caret_w.max(1) as u32,
        caret.height_px as u32,
    );
    painter.with_clip(inner, |p| {
        caret_rect = paint_tb_clipped_body(
            p,
            inner,
            &state.grid,
            active_grid,
            &state.glyph_buf,
            metrics,
            sel_lo,
            sel_hi,
            is_empty,
            spec.placeholder,
            ctx.has_focus(),
            base_x,
            top_y,
            caret_rect,
            caret_w,
            pre_span,
            ctx.dpi_scale_q8_8(),
            &theme,
        );
    });
    if ctx.has_focus() {
        ctx.set_ime_cursor_rect(caret_rect);
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 既定設定の 1 行テキスト入力ボックスを配置します。
    pub fn text_box(&mut self, text: &Signal<String>) -> TextBoxResponse {
        TextBox::new(text).show(self)
    }
}
