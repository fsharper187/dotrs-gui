//! `DataGridView` 向けの非ジェネリックヘッダ・2D 仮想セル・スクロールバー描画。

use alloc::string::String;

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::ui::layout::scale_logical_to_px;
use crate::ui::painter::Painter;
use crate::ui::theme::Theme;
use crate::ui::types::{BorderSpec, rect_contains_point};
use crate::widgets::data_grid_core::{DataGridCoreConfig, DataGridPaintHooks, GridLayout};
use crate::widgets::data_grid_input::thumb_geom;
use crate::widgets::data_grid_types::{
    DataGridCellWriter, DataGridColumn, DataGridSort, DataGridState, GridSelectionMode,
    SortDirection,
};

#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_sb(
    p: &mut Painter<'_>,
    rect: RectPx,
    vert: bool,
    total: i64,
    sc: i32,
    max_s: i32,
    dpi: u16,
    t: &Theme,
    en: bool,
    drag: bool,
    hov_pt: Option<PointPx>,
) {
    if rect.is_empty() {
        return;
    }
    p.fill_rect(rect, t.panel_bg);
    let p1 = if vert {
        PointPx::new(rect.x, rect.bottom().saturating_sub(1) as i32)
    } else {
        PointPx::new(rect.right().saturating_sub(1) as i32, rect.y)
    };
    p.line(PointPx::new(rect.x, rect.y), p1, 1, t.border);
    let (start, track) = if vert {
        (rect.y, rect.height as i32)
    } else {
        (rect.x, rect.width as i32)
    };
    let (pos, len, _) = thumb_geom(start, track, total, sc, max_s, dpi);
    let pad = scale_logical_to_px(2, dpi).max(1) as u32;
    let hov = hov_pt.is_some_and(|pt| rect_contains_point(rect, pt));
    let col = match (en, drag, hov) {
        (false, _, _) => t.border,
        (true, true, _) => t.accent,
        (true, false, true) => t.border_strong,
        _ => t.surface_active,
    };
    let tr = if vert {
        RectPx::new(
            rect.x.saturating_add(pad.min(rect.width / 2) as i32),
            pos,
            rect.width.saturating_sub(pad.saturating_mul(2)).max(2),
            len.max(0) as u32,
        )
    } else {
        RectPx::new(
            pos,
            rect.y.saturating_add(pad.min(rect.height / 2) as i32),
            len.max(0) as u32,
            rect.height.saturating_sub(pad.saturating_mul(2)).max(2),
        )
    };
    if !tr.is_empty() {
        p.rounded_rect(
            tr,
            (tr.width.min(tr.height) / 2).min(u16::MAX as u32) as u16,
            col,
            BorderSpec::NONE,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_header(
    p: &mut Painter<'_>,
    lay: &GridLayout,
    cols: &[DataGridColumn<'_>],
    (starts, widths): (&[i32], &[i32]),
    sx: i32,
    sort_info: Option<DataGridSort>,
    hov_col: Option<usize>,
    pad_x: u32,
    dpi: u16,
    t: &Theme,
    en: bool,
    hooks: &mut DataGridPaintHooks<'_>,
) {
    if lay.header_h <= 0 {
        return;
    }
    let (hdr_bg, hov_bg, fg) = (
        t.panel_bg,
        ColorBgra8::blend_over_premul(t.surface_hover, t.panel_bg),
        if en { t.fg } else { t.fg_disabled },
    );
    let hy = lay.inner.y.saturating_add(lay.header_h).saturating_sub(1);
    p.fill_rect(
        RectPx::new(
            lay.inner.x,
            lay.inner.y,
            lay.inner.width,
            lay.header_h as u32,
        ),
        hdr_bg,
    );
    p.line(
        PointPx::new(lay.inner.x, hy),
        PointPx::new(lay.inner.right().saturating_sub(1) as i32, hy),
        1,
        t.border,
    );
    p.with_clip(lay.header_vp, |pn| {
        for (ci, (col, (&st, &w))) in cols
            .iter()
            .zip(starts.iter().zip(widths.iter()))
            .enumerate()
        {
            let cx = (lay.inner.x as i64)
                .saturating_sub(sx as i64)
                .saturating_add(st as i64);
            let cr = cx.saturating_add(w as i64);
            if cr <= lay.header_vp.x as i64 || cx >= lay.header_vp.right() {
                continue;
            }
            let crect = RectPx::new(
                cx.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                lay.header_vp.y,
                w as u32,
                lay.header_vp.height,
            );
            if col.sortable && hov_col == Some(ci) {
                pn.fill_rect(crect, hov_bg);
            }
            let sdir = sort_info
                .filter(|s| s.column_index == ci)
                .map(|s| s.direction);
            let ares = if sdir.is_some() {
                scale_logical_to_px(14, dpi).max(10) as u32
            } else {
                0
            };
            if let Some(dir) = sdir {
                let (aw, ay) = (
                    scale_logical_to_px(4, dpi).clamp(3, 6),
                    crect.y.saturating_add((crect.height as i32) / 2),
                );
                let ah = (aw * 3 / 4).max(2);
                let ax = crect
                    .right()
                    .saturating_sub(pad_x as i64)
                    .saturating_sub(aw as i64)
                    .clamp(i32::MIN as i64, i32::MAX as i64) as i32;
                let (p0, p1, p2) = match dir {
                    SortDirection::Ascending => (
                        PointPx::new(ax, ay.saturating_sub(ah)),
                        PointPx::new(ax.saturating_sub(aw), ay.saturating_add(ah)),
                        PointPx::new(ax.saturating_add(aw), ay.saturating_add(ah)),
                    ),
                    SortDirection::Descending => (
                        PointPx::new(ax.saturating_sub(aw), ay.saturating_sub(ah)),
                        PointPx::new(ax.saturating_add(aw), ay.saturating_sub(ah)),
                        PointPx::new(ax, ay.saturating_add(ah)),
                    ),
                };
                pn.fill_triangle(p0, p1, p2, if en { t.accent } else { t.fg_disabled });
            }
            let tw = crect
                .width
                .saturating_sub(pad_x.saturating_mul(2))
                .saturating_sub(ares);
            if tw > 0 && !col.title.is_empty() {
                (hooks.draw_text)(
                    pn,
                    RectPx::new(
                        crect.x.saturating_add(pad_x as i32),
                        crect.y,
                        tw,
                        crect.height,
                    ),
                    col.title,
                    fg,
                    col.align,
                );
            }
            let dx = cr.saturating_sub(1).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
            pn.line(
                PointPx::new(dx, crect.y),
                PointPx::new(dx, crect.bottom().saturating_sub(1) as i32),
                1,
                t.border,
            );
        }
    });
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_body(
    painter: &mut Painter<'_>,
    lay: &GridLayout,
    cfg: &DataGridCoreConfig,
    cols: &[DataGridColumn<'_>],
    (col_st, col_w): (&[i32], &[i32]),
    state: &DataGridState,
    (sx, sy): (i32, i32),
    (fv, ev): (usize, usize),
    (hov_row, focus_row, has_focus): (Option<usize>, usize, bool),
    (base_bg, pad_x, dpi): (ColorBgra8, u32, u16),
    t: &Theme,
    scratch: &mut String,
    hooks: &mut DataGridPaintHooks<'_>,
    cell_fn: &mut dyn FnMut(usize, usize, &mut DataGridCellWriter<'_>),
) -> usize {
    let en = cfg.effective_enabled;
    let stripe_bg =
        ColorBgra8::blend_over_premul(ColorBgra8::from_rgba_straight(128, 136, 152, 18), base_bg);
    let (hover_bg, sel_bg) = (
        ColorBgra8::blend_over_premul(t.surface_hover, base_bg),
        ColorBgra8::blend_over_premul(t.selection_bg, base_bg),
    );
    let (bar_w, show_f) = (
        scale_logical_to_px(3, dpi).max(2) as u32,
        en && has_focus && cfg.selection_mode != GridSelectionMode::None,
    );
    let mut eval_count = 0usize;
    painter.with_clip(lay.body_vp, |pn| {
        for ri in fv..ev {
            let ry = lay
                .body_vp
                .y
                .saturating_add(((ri as i64).saturating_mul(lay.row_h as i64) - sy as i64) as i32);
            let (rrect, is_sel) = (
                RectPx::new(lay.body_vp.x, ry, lay.body_vp.width, lay.row_h as u32),
                state.is_row_selected(ri),
            );
            let row_bg = if is_sel {
                pn.fill_rect(rrect, sel_bg);
                sel_bg
            } else if hov_row == Some(ri) && en {
                pn.fill_rect(rrect, hover_bg);
                hover_bg
            } else if cfg.striped && (ri & 1 == 1) {
                pn.fill_rect(rrect, stripe_bg);
                stripe_bg
            } else {
                base_bg
            };
            for (ci, (col, (&st, &w))) in
                cols.iter().zip(col_st.iter().zip(col_w.iter())).enumerate()
            {
                let cx = (lay.inner.x as i64)
                    .saturating_sub(sx as i64)
                    .saturating_add(st as i64);
                let cr = cx.saturating_add(w as i64);
                if cr <= lay.body_vp.x as i64 || cx >= lay.body_vp.right() {
                    continue;
                }
                let crect = RectPx::new(
                    cx.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                    ry,
                    w as u32,
                    lay.row_h as u32,
                );
                let mut writer = DataGridCellWriter::new(scratch);
                cell_fn(ri, ci, &mut writer);
                eval_count = eval_count.saturating_add(1);
                if let Some(bg_ov) = writer.bg_override {
                    pn.fill_rect(crect, ColorBgra8::blend_over_premul(bg_ov, row_bg));
                }
                if !writer.buf.is_empty() {
                    let fg = if !en {
                        t.fg_disabled
                    } else if let Some(fo) = writer.fg_override {
                        fo
                    } else {
                        t.fg
                    };
                    let align = match writer.align_override {
                        Some(a) => a,
                        None => col.align,
                    };
                    let tw = crect.width.saturating_sub(pad_x.saturating_mul(2));
                    if tw > 0 {
                        (hooks.draw_text)(
                            pn,
                            RectPx::new(
                                crect.x.saturating_add(pad_x as i32),
                                ry,
                                tw,
                                lay.row_h as u32,
                            ),
                            writer.buf.as_str(),
                            fg,
                            align,
                        );
                    }
                }
                if cfg.grid_lines {
                    let dx = cr.saturating_sub(1).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
                    pn.line(
                        PointPx::new(dx, ry),
                        PointPx::new(dx, ry.saturating_add(lay.row_h).saturating_sub(1)),
                        1,
                        t.border,
                    );
                }
            }
            if is_sel {
                pn.fill_rect(
                    RectPx::new(rrect.x, ry, bar_w.min(rrect.width), rrect.height),
                    if en { t.accent } else { t.border_strong },
                );
            }
            if show_f && ri == focus_row {
                pn.border_rect(rrect, 1, t.focus_ring);
            }
            if cfg.grid_lines {
                let by = ry.saturating_add(lay.row_h).saturating_sub(1);
                pn.line(
                    PointPx::new(lay.body_vp.x, by),
                    PointPx::new(lay.body_vp.right().saturating_sub(1) as i32, by),
                    1,
                    t.border,
                );
            }
        }
    });
    eval_count
}
