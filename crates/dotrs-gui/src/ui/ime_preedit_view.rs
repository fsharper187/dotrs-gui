//! `TextDoc` 非汚染のインライン IME プリエディット仮想合成および下線描画補助。

use alloc::string::String;

use dotrs_font::{CaretRectPx, TextGridLayout};

use crate::color::RectPx;
use crate::ui::painter::Painter;
use crate::ui::theme::Theme;

/// 現在のウィンドウが保持する未確定 IME プリエディット状態です。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImePreeditState {
    pub text: String,
    pub target_byte_range: Option<(u32, u32)>,
    pub cursor_byte: u32,
}

impl ImePreeditState {
    /// 未確定文字列が存在し IME 変換中かを返します。
    pub fn is_composing(&self) -> bool {
        !self.text.is_empty()
    }

    /// プリエディット状態を空（非変換状態）へクリアします。
    pub fn clear(&mut self) {
        self.text.clear();
        self.target_byte_range = None;
        self.cursor_byte = 0;
    }
}

/// 仮想プリエディット合成後のバイト範囲メタデータです。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComposedSpan {
    pub preedit_start_byte: usize,
    pub preedit_end_byte: usize,
    pub target_start_byte: usize,
    pub target_end_byte: usize,
    pub virtual_caret_byte: usize,
    pub has_target: bool,
}

/// UTF-8 文字境界へ切り下げクランプします。
pub(crate) fn floor_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i = i.saturating_sub(1);
    }
    i
}

/// 確定本文を変更せず、キャレット位置へ未確定文字列を仮想挿入した一時文字列を構築します。
pub(crate) fn splice_virtual_preedit(
    committed: &str,
    caret_byte: usize,
    sel_lo: usize,
    sel_hi: usize,
    preedit: &ImePreeditState,
) -> (String, ComposedSpan) {
    let (lo, hi) = if sel_lo < sel_hi {
        (
            floor_char_boundary(committed, sel_lo),
            floor_char_boundary(committed, sel_hi),
        )
    } else {
        let c = floor_char_boundary(committed, caret_byte);
        (c, c)
    };
    let mut buf = String::with_capacity(committed.len().saturating_add(preedit.text.len()));
    if let Some(prefix) = committed.get(..lo) {
        buf.push_str(prefix);
    }
    let start = buf.len();
    buf.push_str(preedit.text.as_str());
    let end = buf.len();
    if let Some(suffix) = committed.get(hi..) {
        buf.push_str(suffix);
    }
    let p_len = preedit.text.len();
    let cur_rel = floor_char_boundary(
        preedit.text.as_str(),
        (preedit.cursor_byte as usize).min(p_len),
    );
    let (has_target, t_lo, t_hi) = match preedit.target_byte_range {
        Some((s, e)) if e > s => {
            let rs = floor_char_boundary(preedit.text.as_str(), (s as usize).min(p_len));
            let re = floor_char_boundary(preedit.text.as_str(), (e as usize).min(p_len));
            if re > rs {
                (true, start.saturating_add(rs), start.saturating_add(re))
            } else {
                (false, start, start)
            }
        }
        _ => (false, start, start),
    };
    let span = ComposedSpan {
        preedit_start_byte: start,
        preedit_end_byte: end,
        target_start_byte: t_lo,
        target_end_byte: t_hi,
        virtual_caret_byte: start.saturating_add(cur_rel),
        has_target,
    };
    (buf, span)
}

/// 仮想組版済み `TextGridLayout` 上に未確定細下線と注目文節ハイライト＋太下線を描画します。
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_ime_preedit_decorations(
    painter: &mut Painter<'_>,
    grid: &TextGridLayout,
    span: ComposedSpan,
    base_x: i32,
    base_y: i32,
    line_height_px: u32,
    dpi_scale_q8_8: u16,
    theme: &Theme,
) -> CaretRectPx {
    let thin_h = ((dpi_scale_q8_8 as u32).saturating_add(128) >> 8).max(1);
    let thick_h = thin_h.saturating_mul(2);
    if span.has_target {
        draw_byte_span_rects(
            painter,
            grid,
            span.target_start_byte,
            span.target_end_byte,
            base_x,
            base_y,
            line_height_px,
            Some(theme.selection_bg),
            thick_h,
            theme.accent,
        );
    }
    draw_byte_span_rects(
        painter,
        grid,
        span.preedit_start_byte,
        span.preedit_end_byte,
        base_x,
        base_y,
        line_height_px,
        None,
        thin_h,
        theme.fg,
    );
    let spot_byte = if span.has_target {
        span.target_start_byte
    } else {
        span.virtual_caret_byte
    };
    grid.caret_rect_for_byte_offset(spot_byte)
}

#[allow(clippy::too_many_arguments)]
fn draw_byte_span_rects(
    painter: &mut Painter<'_>,
    grid: &TextGridLayout,
    start_byte: usize,
    end_byte: usize,
    base_x: i32,
    base_y: i32,
    line_height_px: u32,
    highlight_bg: Option<crate::color::ColorBgra8>,
    underline_h: u32,
    underline_color: crate::color::ColorBgra8,
) {
    if end_byte <= start_byte {
        return;
    }
    let mut row_bounds: Option<(u32, i32, i32, i32)> = None;
    for g in grid.glyphs() {
        let g_start = g.byte_offset as usize;
        if g_start < start_byte || g_start >= end_byte {
            continue;
        }
        let gx0 = base_x.saturating_add(g.x_px);
        let gx1 = gx0.saturating_add(g.width_px.max(1) as i32);
        let gy = base_y.saturating_add(g.y_px);
        match row_bounds {
            Some((r, x0, x1, y)) if r == g.row => {
                row_bounds = Some((r, x0.min(gx0), x1.max(gx1), y));
            }
            Some((_, x0, x1, y)) => {
                emit_span_segment(
                    painter,
                    x0,
                    x1,
                    y,
                    line_height_px,
                    highlight_bg,
                    underline_h,
                    underline_color,
                );
                row_bounds = Some((g.row, gx0, gx1, gy));
            }
            None => {
                row_bounds = Some((g.row, gx0, gx1, gy));
            }
        }
    }
    if let Some((_, x0, x1, y)) = row_bounds {
        emit_span_segment(
            painter,
            x0,
            x1,
            y,
            line_height_px,
            highlight_bg,
            underline_h,
            underline_color,
        );
    }
}

/// 単一行テキストボックスの IME プリエディット仮想組版を構築します。
#[allow(clippy::too_many_arguments)]
pub(crate) fn layout_tb_virtual_preedit<C: crate::ui::types::UiCmd>(
    ctx: &mut crate::ui::context::ControlCtx<'_, C>,
    tmp_grid: &mut TextGridLayout,
    font_slot: crate::resources::FontSlotId,
    committed: &str,
    caret_byte: usize,
    sel_lo: usize,
    sel_hi: usize,
    metrics: crate::ui::widget_bridge::FontCellMetrics,
) -> ComposedSpan {
    let cfg = dotrs_font::GridLayoutConfig::new(
        metrics.half_width_px.max(1),
        metrics.line_height_px.max(1),
        metrics.ascender_px,
    )
    .with_origin(0, 0)
    .with_wrap(dotrs_font::WrapMode::NoWrap, None);
    let (vtext, sp) =
        splice_virtual_preedit(committed, caret_byte, sel_lo, sel_hi, ctx.ime_preedit());
    let _ = ctx.layout_text_grid(tmp_grid, font_slot, &vtext, &cfg);
    sp
}

/// 単一行テキストボックスの選択背景・プレースホルダ・本文・IME 下線を描画します。
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_tb_clipped_body(
    p: &mut Painter<'_>,
    inner: RectPx,
    base_grid: &TextGridLayout,
    active_grid: &TextGridLayout,
    glyphs: &[crate::dl_types::DlGlyphInstance],
    metrics: crate::ui::widget_bridge::FontCellMetrics,
    sel_lo: usize,
    sel_hi: usize,
    is_empty: bool,
    placeholder: &str,
    has_focus: bool,
    base_x: i32,
    top_y: i32,
    caret_rect: RectPx,
    caret_w: i32,
    pre_span: Option<ComposedSpan>,
    dpi_scale_q8_8: u16,
    theme: &Theme,
) -> RectPx {
    if sel_lo < sel_hi && pre_span.is_none() {
        let (x0, x1) = (
            base_grid.caret_rect_for_byte_offset(sel_lo).x_px,
            base_grid.caret_rect_for_byte_offset(sel_hi).x_px,
        );
        p.fill_rect(
            RectPx::new(
                base_x.saturating_add(x0),
                top_y,
                x1.saturating_sub(x0).max(2) as u32,
                metrics.line_height_px as u32,
            ),
            theme.selection_bg,
        );
    }
    if is_empty && pre_span.is_none() && !placeholder.is_empty() {
        p.text(
            crate::color::PointPx::new(inner.x, top_y),
            placeholder,
            theme.fg_muted,
        );
    }
    crate::widgets::text_rect_edit::draw_ta_body(
        p,
        inner,
        caret_rect,
        glyphs,
        metrics,
        has_focus,
        false,
        theme.focus_ring,
    );
    if let Some(sp) = pre_span {
        compute_tb_preedit_spot(
            p,
            active_grid,
            sp,
            base_x,
            top_y,
            metrics.line_height_px as u32,
            caret_w,
            dpi_scale_q8_8,
            theme,
        )
    } else {
        caret_rect
    }
}

/// 単一行 IME プリエディットの仮想組版を `tmp_grid` へ構築し、装飾範囲メタデータを返します。
pub(crate) fn compute_tb_preedit_spot(
    painter: &mut Painter<'_>,
    grid: &TextGridLayout,
    span: ComposedSpan,
    base_x: i32,
    top_y: i32,
    line_height_px: u32,
    caret_w: i32,
    dpi_scale_q8_8: u16,
    theme: &Theme,
) -> RectPx {
    let spot = paint_ime_preedit_decorations(
        painter,
        grid,
        span,
        base_x,
        top_y,
        line_height_px,
        dpi_scale_q8_8,
        theme,
    );
    RectPx::new(
        base_x.saturating_add(spot.x_px),
        top_y.saturating_add(spot.y_px),
        caret_w.max(1) as u32,
        spot.height_px as u32,
    )
}

#[allow(clippy::too_many_arguments)]
fn emit_span_segment(
    painter: &mut Painter<'_>,
    x0: i32,
    x1: i32,
    y: i32,
    line_height_px: u32,
    highlight_bg: Option<crate::color::ColorBgra8>,
    underline_h: u32,
    underline_color: crate::color::ColorBgra8,
) {
    let w = x1.saturating_sub(x0).max(1) as u32;
    if let Some(bg) = highlight_bg {
        painter.fill_rect(RectPx::new(x0, y, w, line_height_px.max(1)), bg);
    }
    let uy = y.saturating_add(line_height_px.saturating_sub(underline_h) as i32);
    painter.fill_rect(RectPx::new(x0, uy, w, underline_h.max(1)), underline_color);
}
