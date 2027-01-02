//! `dotrs-font::TextGridLayout` 直結の複数行テキストエディタ核 `TextArea`。

use alloc::vec::Vec;

use dotrs_font::{
    CaretRectPx, ClipRectPx, GridLayoutConfig, TextGridLayout, WidthProfile, WrapMode,
};
use dotrs_gui_pal::CursorIcon;

use crate::color::RectPx;
use crate::dl_types::DlGlyphInstance;
use crate::reactive::{TextColorSpan, TextSelection};
use crate::resources::FontSlotId;
use crate::ui::context::{ControlCtx, Ui};
use crate::ui::ime_preedit_view::{paint_ime_preedit_decorations, splice_virtual_preedit};
use crate::ui::painter::Painter;
use crate::ui::types::{ControlResponse, IntoControlKey, Sense, SizeSpec, UiCmd};
use crate::ui::widget_bridge::FontCellMetrics;
use crate::widgets::text_area_input::{handle_ta_keyboard, handle_ta_pointer};
use crate::widgets::text_area_ops::{TaEditState, TextAreaDoc, TextSelectionMode};
use crate::widgets::text_edit_core::{
    RawControlKey, clamp_char_boundary_floor, follow_scroll_axis,
};
use crate::widgets::text_rect_edit::{
    build_ta_glyphs, clamp_rect_rows, draw_ta_body, draw_ta_selection, rect_from_mode,
    visible_row_range,
};

/// `TextArea::show` のフレーム応答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextAreaResponse {
    pub response: ControlResponse,
    pub changed: bool,
    pub caret_byte: usize,
    pub caret_row: u32,
    pub caret_col: u32,
    pub selection_mode: TextSelectionMode,
    pub total_rows: u32,
    pub emitted_glyph_count: usize,
    pub scroll_x_px: i32,
    pub scroll_y_px: i32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct TaLayoutKey {
    doc_revision: u64,
    resolved_slot: FontSlotId,
    ppem_px: u16,
    wrap_mode: WrapMode,
    max_columns: Option<u32>,
    tab_stop_cols: u16,
    width_profile: WidthProfile,
    clip: ClipRectPx,
}

#[derive(Default)]
pub(super) struct TextAreaState {
    pub(super) edit: TaEditState,
    pub(super) drag_rect_mode: bool,
    pub(super) scroll_x_px: i32,
    pub(super) scroll_y_px: i32,
    last_layout_key: Option<TaLayoutKey>,
    last_spans_rev: u64,
    last_synced_sel: Option<TextSelection>,
    cached_spans: Vec<TextColorSpan>,
    pub(super) grid: TextGridLayout,
    glyph_buf: Vec<DlGlyphInstance>,
}

/// `dotrs-font::TextGridLayout` 直結・可視行カリング・禁則折り返し・矩形選択対応複数行エディタ。
pub struct TextArea<'a, D> {
    pub(super) doc: D,
    font_slot: FontSlotId,
    ppem_px: u16,
    wrap_mode: WrapMode,
    tab_stop_cols: u16,
    width_profile: WidthProfile,
    color_spans: Option<&'a [TextColorSpan]>,
    block_caret: bool,
    pub(super) accepts_tab: bool,
    pub(super) read_only: bool,
    enabled: bool,
    size: Option<SizeSpec>,
    key_override: Option<(u64, bool)>,
}

impl<'a, D: TextAreaDoc> TextArea<'a, D> {
    pub const fn new(doc: D) -> Self {
        Self {
            doc,
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
            wrap_mode: WrapMode::CellWithKinsoku,
            tab_stop_cols: 4,
            width_profile: WidthProfile::MsGothicStrict,
            color_spans: None,
            block_caret: false,
            accepts_tab: true,
            read_only: false,
            enabled: true,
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
    pub const fn word_wrap(mut self, wrap: bool) -> Self {
        self.wrap_mode = if wrap {
            WrapMode::CellWithKinsoku
        } else {
            WrapMode::NoWrap
        };
        self
    }
    pub const fn wrap_mode(mut self, mode: WrapMode) -> Self {
        self.wrap_mode = mode;
        self
    }
    pub const fn tab_stop_cols(mut self, cols: u16) -> Self {
        self.tab_stop_cols = if cols == 0 { 1 } else { cols };
        self
    }
    pub const fn width_profile(mut self, profile: WidthProfile) -> Self {
        self.width_profile = profile;
        self
    }
    pub const fn color_spans(mut self, spans: &'a [TextColorSpan]) -> Self {
        self.color_spans = Some(spans);
        self
    }
    pub const fn block_caret(mut self, block: bool) -> Self {
        self.block_caret = block;
        self
    }
    pub const fn accepts_tab(mut self, accepts: bool) -> Self {
        self.accepts_tab = accepts;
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
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = Some(size);
        self
    }
    pub fn key<K: IntoControlKey>(mut self, key: K) -> Self {
        self.key_override = Some(key.into_control_key());
        self
    }

    pub fn show<C: UiCmd>(self, ui: &mut Ui<C>) -> TextAreaResponse {
        let metrics = ui.font_cell_metrics(self.font_slot, self.ppem_px);
        let size = self.size.unwrap_or(SizeSpec::Fill);
        let (kr, ks) = self
            .key_override
            .unwrap_or((self.doc.doc_key_id() & !(1u64 << 63), true));
        let sense = Sense::HOVER | Sense::CLICK | Sense::DRAG | Sense::SCROLL | Sense::KEY_FOCUS;
        let mut out = (false, 0, 0, 0, TextSelectionMode::Stream, 0, 0, 0, 0);
        let resp = ui.control_enabled(
            RawControlKey(kr, ks),
            size,
            sense,
            self.enabled,
            |ctx, p| {
                let mut state = ctx.with_state_default::<TextAreaState, _, _>(core::mem::take);
                out = run_ta_frame(&self, metrics, &mut state, ctx, p);
                ctx.with_state_default::<TextAreaState, _, _>(|slot| {
                    *slot = state;
                });
            },
        );
        TextAreaResponse {
            response: resp,
            changed: out.0,
            caret_byte: out.1,
            caret_row: out.2,
            caret_col: out.3,
            selection_mode: out.4,
            total_rows: out.5,
            emitted_glyph_count: out.6,
            scroll_x_px: out.7,
            scroll_y_px: out.8,
        }
    }
}

pub(super) fn relayout_ta<D: TextAreaDoc, C: UiCmd>(
    spec: &TextArea<'_, D>,
    metrics: FontCellMetrics,
    state: &mut TextAreaState,
    ctx: &ControlCtx<'_, C>,
    max_cols: Option<u32>,
    clip: ClipRectPx,
) {
    let cfg = GridLayoutConfig::new(
        metrics.half_width_px.max(1),
        metrics.line_height_px.max(1),
        metrics.ascender_px,
    )
    .with_origin(0, 0)
    .with_tab_stop_cols(spec.tab_stop_cols.max(1))
    .with_wrap(spec.wrap_mode, max_cols)
    .with_width_profile(spec.width_profile)
    .with_clip_rect(Some(clip));
    spec.doc.with_text(|t| {
        let _ = ctx.layout_text_grid(&mut state.grid, spec.font_slot, t, &cfg);
        state.edit.caret_byte = clamp_char_boundary_floor(t, state.edit.caret_byte);
        state.edit.anchor_byte = clamp_char_boundary_floor(t, state.edit.anchor_byte);
    });
    state.edit.selection_mode =
        clamp_rect_rows(state.edit.selection_mode, state.grid.summary().total_rows);
}

fn run_ta_frame<D: TextAreaDoc, C: UiCmd>(
    spec: &TextArea<'_, D>,
    metrics: FontCellMetrics,
    state: &mut TextAreaState,
    ctx: &mut ControlCtx<'_, C>,
    painter: &mut Painter<'_>,
) -> (
    bool,
    usize,
    u32,
    u32,
    TextSelectionMode,
    u32,
    usize,
    i32,
    i32,
) {
    let rect = ctx.rect();
    let pad = ctx.scale_px(4).max(2);
    let inner = RectPx::new(
        rect.x.saturating_add(pad),
        rect.y.saturating_add(pad),
        rect.width.saturating_sub((pad as u32).saturating_mul(2)),
        rect.height.saturating_sub((pad as u32).saturating_mul(2)),
    );
    let (inner_w, inner_h) = (inner.width as i32, inner.height as i32);
    let half_w = metrics.half_width_px.max(1) as i32;
    let line_h = metrics.line_height_px.max(1) as i32;
    let max_cols = (spec.wrap_mode != WrapMode::NoWrap)
        .then(|| ((inner_w.max(1) as u32) / (half_w as u32)).max(1));
    let clip_of = |sx: i32, sy: i32| {
        ClipRectPx::new(
            sx,
            sy,
            sx.saturating_add(inner_w.max(0)),
            sy.saturating_add(inner_h.max(0)),
        )
    };

    if ctx.is_hovered() || ctx.is_active() {
        ctx.set_cursor(CursorIcon::IBeam);
    }

    let doc_rev = spec.doc.revision();
    let mut cur_clip = clip_of(state.scroll_x_px, state.scroll_y_px);
    let want_key = TaLayoutKey {
        doc_revision: doc_rev,
        resolved_slot: metrics.resolved_slot,
        ppem_px: metrics.ppem_px,
        wrap_mode: spec.wrap_mode,
        max_columns: max_cols,
        tab_stop_cols: spec.tab_stop_cols.max(1),
        width_profile: spec.width_profile,
        clip: cur_clip,
    };
    if state.last_layout_key != Some(want_key) {
        relayout_ta(spec, metrics, state, ctx, max_cols, cur_clip);
        state.last_layout_key = Some(want_key);
    }
    if spec.color_spans.is_none() && state.last_spans_rev != doc_rev {
        spec.doc.copy_color_spans(&mut state.cached_spans);
        state.last_spans_rev = doc_rev;
    }

    let wheel = ctx.scroll_delta_px();
    if wheel.x != 0 || wheel.y != 0 {
        state.scroll_x_px = state.scroll_x_px.saturating_add(wheel.x);
        state.scroll_y_px = state.scroll_y_px.saturating_add(wheel.y);
        ctx.request_repaint();
    }

    if spec.enabled && !spec.read_only && spec.accepts_tab && ctx.has_focus() {
        ctx.register_tab_capturer();
    }

    let (mut changed, mut moved) = (false, false);
    if spec.enabled && !inner.is_empty() {
        moved |= handle_ta_pointer(spec, state, ctx, inner, half_w, line_h);
    }
    if spec.enabled && ctx.has_focus() {
        let (ec, em) = handle_ta_keyboard(
            spec, metrics, state, ctx, inner_h, line_h, max_cols, cur_clip,
        );
        changed |= ec;
        moved |= em;
    }

    if changed {
        relayout_ta(spec, metrics, state, ctx, max_cols, cur_clip);
        if spec.color_spans.is_none() {
            spec.doc.copy_color_spans(&mut state.cached_spans);
        }
        ctx.request_repaint();
    }

    let mut caret = state.grid.caret_rect_for_byte_offset(state.edit.caret_byte);
    let caret_w = if spec.block_caret {
        caret.cell_width_px as i32
    } else {
        ctx.scale_px(2).max(1)
    };
    if moved || changed {
        state.scroll_x_px = follow_scroll_axis(state.scroll_x_px, caret.x_px, caret_w, inner_w);
        state.scroll_y_px = follow_scroll_axis(
            state.scroll_y_px,
            caret.y_px,
            caret.height_px as i32,
            inner_h,
        );
    }
    let sum0 = state.grid.summary();
    let max_sx = (sum0.content_width_px as i32)
        .saturating_add(caret_w)
        .saturating_sub(inner_w)
        .max(0);
    let max_sy = (sum0.content_height_px as i32)
        .saturating_sub(inner_h)
        .max(0);
    state.scroll_x_px = state.scroll_x_px.clamp(0, max_sx);
    state.scroll_y_px = state.scroll_y_px.clamp(0, max_sy);

    let final_clip = clip_of(state.scroll_x_px, state.scroll_y_px);
    if final_clip != cur_clip {
        cur_clip = final_clip;
        relayout_ta(spec, metrics, state, ctx, max_cols, cur_clip);
        caret = state.grid.caret_rect_for_byte_offset(state.edit.caret_byte);
    }

    let sel_sync = TextSelection {
        anchor_byte: state.edit.anchor_byte,
        active_byte: state.edit.caret_byte,
        is_rectangular: rect_from_mode(state.edit.selection_mode).is_some(),
    };
    if state.last_synced_sel != Some(sel_sync) {
        if moved || changed || state.last_synced_sel.is_some() {
            spec.doc.set_selection(sel_sync);
        }
        state.last_synced_sel = Some(sel_sync);
    }
    let synced_rev = spec.doc.revision();
    state.last_layout_key = Some(TaLayoutKey {
        doc_revision: synced_rev,
        clip: cur_clip,
        ..want_key
    });
    if spec.color_spans.is_none() {
        state.last_spans_rev = synced_rev;
    }

    let emitted = draw_ta(
        spec, metrics, state, ctx, painter, inner, caret, caret_w, half_w, line_h, max_cols,
        cur_clip,
    );
    let sum = state.grid.summary();
    (
        changed,
        state.edit.caret_byte,
        caret.row,
        caret.col,
        state.edit.selection_mode,
        sum.total_rows,
        emitted,
        state.scroll_x_px,
        state.scroll_y_px,
    )
}

#[allow(clippy::too_many_arguments)]
fn draw_ta<D: TextAreaDoc, C: UiCmd>(
    spec: &TextArea<'_, D>,
    metrics: FontCellMetrics,
    state: &mut TextAreaState,
    ctx: &mut ControlCtx<'_, C>,
    painter: &mut Painter<'_>,
    inner: RectPx,
    caret: CaretRectPx,
    caret_w: i32,
    half_w: i32,
    line_h: i32,
    max_cols: Option<u32>,
    cur_clip: ClipRectPx,
) -> usize {
    let theme = *ctx.theme();
    let bw = ctx.scale_px(theme.border_width_logical as i32).max(1) as u32;
    painter.fill_rect(
        ctx.rect(),
        if spec.enabled {
            theme.surface
        } else {
            theme.surface_disabled
        },
    );
    painter.border_rect(
        ctx.rect(),
        bw,
        if ctx.has_focus() {
            theme.focus_ring
        } else {
            theme.border
        },
    );

    let base_x = inner.x.saturating_sub(state.scroll_x_px);
    let base_y = inner.y.saturating_sub(state.scroll_y_px);
    let default_fg = if spec.enabled {
        theme.fg
    } else {
        theme.fg_disabled
    };
    let spans = spec.color_spans.unwrap_or(state.cached_spans.as_slice());
    let composing = ctx.has_focus() && spec.enabled && !spec.read_only && ctx.is_ime_composing();
    let (mut tmp_grid, mut pre_span) = (TextGridLayout::default(), None);
    let active_grid = if composing {
        let cfg = GridLayoutConfig::new(
            metrics.half_width_px.max(1),
            metrics.line_height_px.max(1),
            metrics.ascender_px,
        )
        .with_origin(0, 0)
        .with_tab_stop_cols(spec.tab_stop_cols.max(1))
        .with_wrap(spec.wrap_mode, max_cols)
        .with_width_profile(spec.width_profile)
        .with_clip_rect(Some(cur_clip));
        let (sel_lo, sel_hi) = state.edit.stream_sel();
        let (vtext, sp) = spec.doc.with_text(|t| {
            splice_virtual_preedit(t, state.edit.caret_byte, sel_lo, sel_hi, ctx.ime_preedit())
        });
        let _ = ctx.layout_text_grid(&mut tmp_grid, spec.font_slot, &vtext, &cfg);
        pre_span = Some(sp);
        &tmp_grid
    } else {
        &state.grid
    };
    let emitted = build_ta_glyphs(
        &mut state.glyph_buf,
        active_grid,
        metrics,
        if composing { &[] } else { spans },
        default_fg,
        base_x,
        base_y,
    );
    let (vis_start, vis_end) = visible_row_range(state.scroll_y_px, inner.height, line_h);
    let mut caret_rect = RectPx::new(
        base_x.saturating_add(caret.x_px),
        base_y.saturating_add(caret.y_px),
        caret_w.max(1) as u32,
        caret.height_px as u32,
    );

    painter.with_clip(inner, |p| {
        if pre_span.is_none() {
            draw_ta_selection(
                p,
                &state.grid,
                state.edit.selection_mode,
                state.edit.stream_sel(),
                vis_start,
                vis_end,
                base_x,
                base_y,
                half_w,
                line_h,
                theme.selection_bg,
            );
        }
        draw_ta_body(
            p,
            inner,
            caret_rect,
            &state.glyph_buf,
            metrics,
            ctx.has_focus(),
            spec.block_caret,
            theme.focus_ring,
        );
        if let Some(sp) = pre_span {
            let spot = paint_ime_preedit_decorations(
                p,
                active_grid,
                sp,
                base_x,
                base_y,
                metrics.line_height_px as u32,
                ctx.dpi_scale_q8_8(),
                &theme,
            );
            caret_rect = RectPx::new(
                base_x.saturating_add(spot.x_px),
                base_y.saturating_add(spot.y_px),
                caret_w.max(1) as u32,
                spot.height_px as u32,
            );
        }
    });
    if ctx.has_focus() {
        ctx.set_ime_cursor_rect(caret_rect);
    }
    emitted
}

impl<C: UiCmd> Ui<'_, C> {
    /// 既定設定の複数行テキストエディタを配置します。
    pub fn text_area<D: TextAreaDoc>(&mut self, doc: D) -> TextAreaResponse {
        TextArea::new(doc).show(self)
    }
}
