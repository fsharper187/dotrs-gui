//! 矩形ブロック選択の座標変換・一括編集パッチ構築・選択領域描画ヘルパ。

use alloc::string::String;
use alloc::vec::Vec;

use dotrs_font::{LineSpan, TextGridLayout, WidthProfile};

use crate::color::{ColorBgra8, RectPx};
use crate::dl_types::DlGlyphInstance;
use crate::reactive::TextColorSpan;
use crate::ui::painter::Painter;
use crate::ui::widget_bridge::FontCellMetrics;
use crate::widgets::text_area_ops::TextSelectionMode;
use crate::widgets::text_edit_core::{
    clamp_char_boundary_floor, is_color_spans_sorted_disjoint, next_char_boundary,
    prev_char_boundary, resolve_span_color_prechecked,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RectCellRange {
    pub(crate) row_min: u32,
    pub(crate) row_max: u32,
    pub(crate) col_min: u32,
    pub(crate) col_max: u32,
}

pub(crate) struct RectEditPatch {
    pub(crate) start_byte: usize,
    pub(crate) end_byte: usize,
    pub(crate) replacement: String,
    pub(crate) next_rect: (u32, u32, u32, u32),
    pub(crate) next_caret_byte_hint: usize,
}

pub(crate) const fn rect_from_mode(mode: TextSelectionMode) -> Option<RectCellRange> {
    match mode {
        TextSelectionMode::Stream => None,
        TextSelectionMode::RectangularBlock {
            anchor_row,
            anchor_col,
            active_row,
            active_col,
        } => {
            let (row_min, row_max) = if anchor_row <= active_row {
                (anchor_row, active_row)
            } else {
                (active_row, anchor_row)
            };
            let (col_min, col_max) = if anchor_col <= active_col {
                (anchor_col, active_col)
            } else {
                (active_col, anchor_col)
            };
            Some(RectCellRange {
                row_min,
                row_max,
                col_min,
                col_max,
            })
        }
    }
}

pub(crate) fn extend_rect_selection(
    mode: TextSelectionMode,
    caret_row: u32,
    caret_col: u32,
    d_row: i32,
    d_col: i32,
    total_rows: u32,
) -> (TextSelectionMode, u32, u32) {
    let (ar, ac, cr, cc) = match mode {
        TextSelectionMode::Stream => (caret_row, caret_col, caret_row, caret_col),
        TextSelectionMode::RectangularBlock {
            anchor_row,
            anchor_col,
            active_row,
            active_col,
        } => (anchor_row, anchor_col, active_row, active_col),
    };
    let nr = (cr as i64)
        .saturating_add(d_row as i64)
        .clamp(0, total_rows.saturating_sub(1) as i64) as u32;
    let nc = (cc as i64)
        .saturating_add(d_col as i64)
        .clamp(0, u32::MAX as i64) as u32;
    (
        TextSelectionMode::RectangularBlock {
            anchor_row: ar,
            anchor_col: ac,
            active_row: nr,
            active_col: nc,
        },
        nr,
        nc,
    )
}

pub(crate) fn clamp_rect_rows(mode: TextSelectionMode, total_rows: u32) -> TextSelectionMode {
    let max_row = total_rows.saturating_sub(1);
    match mode {
        TextSelectionMode::RectangularBlock {
            anchor_row,
            anchor_col,
            active_row,
            active_col,
        } => TextSelectionMode::RectangularBlock {
            anchor_row: anchor_row.min(max_row),
            anchor_col,
            active_row: active_row.min(max_row),
            active_col,
        },
        TextSelectionMode::Stream => TextSelectionMode::Stream,
    }
}

pub(crate) fn pixel_to_cell(
    local_x: i32,
    local_y: i32,
    half_w: i32,
    line_h: i32,
    total_rows: u32,
) -> (u32, u32) {
    let row = ((local_y.max(0) as u32) / (line_h.max(1) as u32)).min(total_rows.saturating_sub(1));
    let col = (local_x.max(0) as u32) / (half_w.max(1) as u32);
    (row, col)
}

fn line_bounds(text: &str, line: &LineSpan) -> (usize, usize) {
    let start = clamp_char_boundary_floor(text, line.start_byte as usize);
    let end = clamp_char_boundary_floor(text, line.content_end_byte as usize).max(start);
    (start, end)
}

fn append_row_sep(out: &mut String, text: &str, line: &LineSpan, l_end: usize) {
    let next = clamp_char_boundary_floor(text, line.next_start_byte as usize).max(l_end);
    if let Some(sep) = text.get(l_end..next) {
        out.push_str(sep);
    }
}

pub(crate) fn row_cell_range_to_bytes(
    text: &str,
    grid: &TextGridLayout,
    row: u32,
    col_min: u32,
    col_max: u32,
) -> Option<(usize, usize)> {
    let line = grid.lines().get(row as usize)?;
    let (l_start, l_end) = line_bounds(text, line);
    let h0 = grid.hit_test_cell(row, col_min).caret_byte_offset as usize;
    let h1 = grid.hit_test_cell(row, col_max).caret_byte_offset as usize;
    let b0 = clamp_char_boundary_floor(text, h0).clamp(l_start, l_end);
    let b1 = clamp_char_boundary_floor(text, h1).clamp(b0, l_end);
    Some((b0, b1))
}

pub(crate) fn extract_rect_text(text: &str, grid: &TextGridLayout, rect: RectCellRange) -> String {
    let mut out = String::new();
    for r in rect.row_min..=rect.row_max {
        if r > rect.row_min {
            out.push('\n');
        }
        if let Some((b0, b1)) = row_cell_range_to_bytes(text, grid, r, rect.col_min, rect.col_max)
            && let Some(sub) = text.get(b0..b1)
        {
            out.push_str(sub);
        }
    }
    out
}

pub(crate) fn build_rect_delete_patch(
    text: &str,
    grid: &TextGridLayout,
    rect: RectCellRange,
    is_backspace: bool,
    single_char_if_empty: bool,
) -> Option<RectEditPatch> {
    let lines = grid.lines();
    let max_row = lines.len().checked_sub(1)? as u32;
    let (r_min, r_max) = (rect.row_min.min(max_row), rect.row_max.min(max_row));
    let block_start = line_bounds(text, lines.get(r_min as usize)?).0;
    let block_end = line_bounds(text, lines.get(r_max as usize)?)
        .1
        .max(block_start);
    let mut replacement = String::with_capacity(block_end.saturating_sub(block_start));
    let (mut changed, mut next_col, mut col_set, mut caret_hint) =
        (false, rect.col_min, false, block_start);

    for r in r_min..=r_max {
        let Some(line) = lines.get(r as usize) else {
            continue;
        };
        let (l_start, l_end) = line_bounds(text, line);
        let (mut b0, mut b1) = row_cell_range_to_bytes(text, grid, r, rect.col_min, rect.col_max)
            .unwrap_or((l_end, l_end));
        if rect.col_min == rect.col_max && single_char_if_empty {
            if is_backspace {
                if rect.col_min > 0 && b0 > l_start && line.used_columns >= rect.col_min {
                    b0 = prev_char_boundary(text, b0).max(l_start);
                    if !col_set {
                        next_col = grid.caret_rect_for_byte_offset(b0).col;
                        col_set = true;
                    }
                }
            } else if b0 < l_end && line.used_columns >= rect.col_min {
                b1 = next_char_boundary(text, b0).min(l_end);
            }
        }
        changed |= b1 > b0;
        if let Some(head) = text.get(l_start..b0) {
            replacement.push_str(head);
        }
        if r == r_min {
            caret_hint = block_start.saturating_add(replacement.len());
        }
        if let Some(tail) = text.get(b1..l_end) {
            replacement.push_str(tail);
        }
        if r < r_max {
            append_row_sep(&mut replacement, text, line, l_end);
        }
    }
    changed.then_some(RectEditPatch {
        start_byte: block_start,
        end_byte: block_end,
        replacement,
        next_rect: (r_min, next_col, r_max, next_col),
        next_caret_byte_hint: caret_hint,
    })
}

pub(crate) fn build_rect_insert_patch(
    text: &str,
    grid: &TextGridLayout,
    rect: RectCellRange,
    insert_text: &str,
    advance: bool,
) -> Option<RectEditPatch> {
    let lines = grid.lines();
    let max_row = lines.len().checked_sub(1)? as u32;
    let clip_lines: Vec<&str> = insert_text.split('\n').collect();
    let is_multi = clip_lines.len() > 1;
    let (r_min, r_max) = (rect.row_min.min(max_row), rect.row_max.min(max_row));
    let span_rows = r_max.saturating_sub(r_min).saturating_add(1);
    let target_rows = if is_multi {
        span_rows.max(clip_lines.len() as u32)
    } else {
        span_rows
    };
    let end_row = r_min
        .saturating_add(target_rows.saturating_sub(1))
        .min(max_row);
    let block_start = line_bounds(text, lines.get(r_min as usize)?).0;
    let block_end = line_bounds(text, lines.get(end_row as usize)?)
        .1
        .max(block_start);
    let cap = block_end
        .saturating_sub(block_start)
        .saturating_add(insert_text.len().saturating_mul(span_rows as usize));
    let mut replacement = String::with_capacity(cap);
    let (mut advance_cols, mut caret_hint) = (0u32, block_start);

    for r in r_min..=end_row {
        let Some(line) = lines.get(r as usize) else {
            continue;
        };
        let row_idx = r.saturating_sub(r_min) as usize;
        let ins = if is_multi {
            clip_lines.get(row_idx)
        } else {
            clip_lines.first()
        }
        .copied()
        .unwrap_or("");
        let (l_start, l_end) = line_bounds(text, line);
        let (b0, b1) = row_cell_range_to_bytes(text, grid, r, rect.col_min, rect.col_max)
            .unwrap_or((l_end, l_end));
        if let Some(head) = text.get(l_start..b0) {
            replacement.push_str(head);
        }
        if !ins.is_empty() && line.used_columns < rect.col_min {
            for _ in 0..rect.col_min.saturating_sub(line.used_columns) {
                replacement.push(' ');
            }
        }
        replacement.push_str(ins);
        if r == r_min {
            caret_hint = block_start.saturating_add(replacement.len());
            if advance {
                advance_cols = WidthProfile::MsGothicStrict
                    .measure_text(ins, 1, 1, 4)
                    .max_columns;
            }
        }
        if let Some(tail) = text.get(b1..l_end) {
            replacement.push_str(tail);
        }
        if r < end_row {
            append_row_sep(&mut replacement, text, line, l_end);
        }
    }
    if is_multi {
        let covered = end_row.saturating_sub(r_min).saturating_add(1) as usize;
        for extra in clip_lines.iter().skip(covered) {
            replacement.push('\n');
            if !extra.is_empty() {
                for _ in 0..rect.col_min {
                    replacement.push(' ');
                }
                replacement.push_str(extra);
            }
        }
    }
    let next_col = rect.col_min.saturating_add(advance_cols);
    let next_active_row = if is_multi {
        r_min.saturating_add(clip_lines.len().saturating_sub(1) as u32)
    } else {
        r_max
    };
    Some(RectEditPatch {
        start_byte: block_start,
        end_byte: block_end,
        replacement,
        next_rect: (r_min, next_col, next_active_row, next_col),
        next_caret_byte_hint: caret_hint,
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_ta_selection(
    painter: &mut Painter<'_>,
    grid: &TextGridLayout,
    mode: TextSelectionMode,
    stream_sel: (usize, usize),
    vis_start: u32,
    vis_end: u32,
    base_x: i32,
    base_y: i32,
    half_w: i32,
    line_h: i32,
    sel_bg: ColorBgra8,
) {
    if let Some(norm) = rect_from_mode(mode) {
        let x0 = base_x.saturating_add((norm.col_min as i32).saturating_mul(half_w));
        let w = ((norm.col_max.saturating_sub(norm.col_min) as i32).saturating_mul(half_w)).max(2)
            as u32;
        for r in norm.row_min.max(vis_start)..=norm.row_max.min(vis_end) {
            let ry = base_y.saturating_add((r as i32).saturating_mul(line_h));
            painter.fill_rect(RectPx::new(x0, ry, w, line_h as u32), sel_bg);
        }
        return;
    }
    let (sel_lo, sel_hi) = stream_sel;
    if sel_lo >= sel_hi {
        return;
    }
    let lo_u = u32::try_from(sel_lo).unwrap_or(u32::MAX);
    let hi_u = u32::try_from(sel_hi).unwrap_or(u32::MAX);
    for r in vis_start..=vis_end {
        let Some(line) = grid.lines().get(r as usize) else {
            break;
        };
        if line.next_start_byte <= lo_u || line.start_byte >= hi_u {
            continue;
        }
        let x0 = if lo_u <= line.start_byte {
            0
        } else {
            grid.caret_rect_for_byte_offset(sel_lo).x_px
        };
        let x1 = if hi_u >= line.content_end_byte {
            (line.used_columns as i32).saturating_mul(half_w)
        } else {
            grid.caret_rect_for_byte_offset(sel_hi).x_px
        };
        let ry = base_y.saturating_add((r as i32).saturating_mul(line_h));
        let sw = x1.saturating_sub(x0).max(2) as u32;
        painter.fill_rect(
            RectPx::new(base_x.saturating_add(x0), ry, sw, line_h as u32),
            sel_bg,
        );
    }
}

pub(crate) fn update_ta_auto_scroll(
    scroll_x: &mut i32,
    scroll_y: &mut i32,
    inner: RectPx,
    pos_x: i32,
    pos_y: i32,
    half_w: i32,
    line_h: i32,
) {
    if pos_y < inner.y {
        *scroll_y = scroll_y.saturating_sub(line_h);
    } else if (pos_y as i64) >= inner.bottom() {
        *scroll_y = scroll_y.saturating_add(line_h);
    }
    if pos_x < inner.x {
        *scroll_x = scroll_x.saturating_sub(half_w.saturating_mul(2));
    } else if (pos_x as i64) >= inner.right() {
        *scroll_x = scroll_x.saturating_add(half_w.saturating_mul(2));
    }
}

pub(crate) fn build_ta_glyphs(
    out: &mut Vec<DlGlyphInstance>,
    grid: &TextGridLayout,
    metrics: FontCellMetrics,
    spans: &[TextColorSpan],
    default_fg: ColorBgra8,
    base_x: i32,
    base_y: i32,
) -> usize {
    let sorted = is_color_spans_sorted_disjoint(spans);
    out.clear();
    for pg in grid.glyphs() {
        let fg = resolve_span_color_prechecked(pg.byte_offset, spans, sorted, default_fg);
        out.push(DlGlyphInstance {
            glyph_id: metrics.dl_glyph_id(pg),
            x_px: base_x.saturating_add(pg.x_px),
            baseline_y_px: base_y.saturating_add(pg.baseline_y_px),
            fg_bgra8: fg.to_bytes(),
        });
    }
    out.len()
}

pub(crate) fn visible_row_range(scroll_y: i32, inner_h: u32, line_h: i32) -> (u32, u32) {
    let lh = line_h.max(1);
    let vis_start = (scroll_y.max(0) / lh) as u32;
    let vis_end = (scroll_y
        .saturating_add(inner_h as i32)
        .saturating_add(lh.saturating_sub(1))
        .max(0)
        / lh) as u32;
    (vis_start, vis_end)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_ta_body(
    painter: &mut Painter<'_>,
    inner: RectPx,
    caret_rect: RectPx,
    glyph_buf: &[DlGlyphInstance],
    metrics: FontCellMetrics,
    has_focus: bool,
    block_caret: bool,
    focus_ring: ColorBgra8,
) {
    if has_focus && block_caret {
        let bc = ColorBgra8::from_rgba_straight(focus_ring.r, focus_ring.g, focus_ring.b, 160);
        painter.fill_rect(caret_rect, bc);
    }
    if !glyph_buf.is_empty() {
        painter.glyph_run(
            metrics.resolved_slot,
            metrics.ppem_px,
            inner,
            glyph_buf,
            false,
        );
    }
    if has_focus && !block_caret {
        painter.fill_rect(caret_rect, focus_ring);
    }
}
