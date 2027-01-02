//! 2D 仮想カリング・列ドラッグリサイズ・ソート対応 `DataGridView` の非ジェネリックコア。

use alloc::string::String;
use alloc::vec::Vec;

use dotrs_gui_pal::{CursorIcon, KeyCode, KeyMod};

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::ui::layout::scale_logical_to_px;
use crate::ui::painter::Painter;
use crate::ui::theme::Theme;
use crate::ui::types::rect_contains_point;
use crate::ui::widget_bridge::FontCellMetrics;
use crate::widgets::data_grid_input::{handle_grid_interaction, hit_body_row, hit_col};
use crate::widgets::data_grid_paint::{paint_body, paint_header, paint_sb};
use crate::widgets::data_grid_types::{
    DataGridCellWriter, DataGridColumn, DataGridState, GridSelectionMode, GridTextAlign,
};

#[derive(Clone, Debug, Default)]
pub(crate) struct DataGridPersistState {
    pub(crate) resizing_col: Option<usize>,
    pub(crate) resize_origin_ptr_x: i32,
    pub(crate) resize_origin_width_logical: u32,
    pub(crate) suppress_sort_click: bool,
    pub(crate) dragging_vscroll: bool,
    pub(crate) dragging_hscroll: bool,
    pub(crate) pressed_in_scroll: bool,
    pub(crate) grab_offset_px: i32,
    pub(crate) focus_row: usize,
    pub(crate) anchor_row: Option<usize>,
    has_synced_focus: bool,
    scratch_text: String,
    col_logical: Vec<u32>,
    col_starts_px: Vec<i32>,
    col_widths_px: Vec<i32>,
}

impl DataGridPersistState {
    pub(crate) fn clear_flags(&mut self, include_resize: bool) {
        if include_resize {
            self.resizing_col = None;
            self.suppress_sort_click = false;
        }
        self.dragging_vscroll = false;
        self.dragging_hscroll = false;
        self.pressed_in_scroll = false;
    }

    fn sync_focus(&mut self, row_count: usize, selected: Option<usize>) {
        if row_count == 0 {
            (self.focus_row, self.anchor_row, self.has_synced_focus) = (0, None, false);
            return;
        }
        if !self.has_synced_focus {
            if let Some(s) = selected
                && s < row_count
            {
                (self.focus_row, self.anchor_row) = (s, Some(s));
            }
            self.has_synced_focus = true;
        }
        self.focus_row = self.focus_row.min(row_count.saturating_sub(1));
        if self.anchor_row.is_some_and(|a| a >= row_count) {
            self.anchor_row = None;
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct GridKeyPress {
    pub(crate) key: KeyCode,
    pub(crate) mods: KeyMod,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct DataGridCoreConfig {
    pub(crate) row_count: usize,
    pub(crate) header_height_logical: u32,
    pub(crate) row_height_logical: u32,
    pub(crate) selection_mode: GridSelectionMode,
    pub(crate) striped: bool,
    pub(crate) grid_lines: bool,
    pub(crate) allow_unsorted_cycle: bool,
    pub(crate) effective_enabled: bool,
}

pub(crate) struct DataGridCoreInput<'a> {
    pub(crate) rect: RectPx,
    pub(crate) dpi: u16,
    pub(crate) theme: Theme,
    pub(crate) metrics: FontCellMetrics,
    pub(crate) has_focus: bool,
    pub(crate) is_hovered: bool,
    pub(crate) is_active: bool,
    pub(crate) clicked: bool,
    pub(crate) double_clicked: bool,
    pub(crate) drag_started: bool,
    pub(crate) drag_released: bool,
    pub(crate) ptr_pos_px: Option<PointPx>,
    pub(crate) press_pos_px: Option<PointPx>,
    pub(crate) scroll_delta_px: PointPx,
    pub(crate) modifiers: KeyMod,
    pub(crate) keys: &'a [GridKeyPress],
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct DataGridCoreOutput {
    pub(crate) first_visible_row: usize,
    pub(crate) visible_row_count: usize,
    pub(crate) evaluated_cell_count: usize,
    pub(crate) selection_changed: bool,
    pub(crate) activated_row: Option<usize>,
    pub(crate) sort_changed: bool,
    pub(crate) resized_column: Option<(usize, u32)>,
    pub(crate) scroll_x_px: i32,
    pub(crate) scroll_y_px: i32,
    pub(crate) state_dirty: bool,
    pub(crate) request_focus: bool,
    pub(crate) request_repaint: bool,
    pub(crate) cursor: Option<CursorIcon>,
}

pub(crate) struct DataGridPaintHooks<'f> {
    pub(crate) draw_text:
        &'f mut dyn FnMut(&mut Painter<'_>, RectPx, &str, ColorBgra8, GridTextAlign),
}

#[derive(Clone, Copy)]
pub(crate) struct GridLayout {
    pub(crate) inner: RectPx,
    pub(crate) header_vp: RectPx,
    pub(crate) body_vp: RectPx,
    pub(crate) vscroll_r: RectPx,
    pub(crate) hscroll_r: RectPx,
    pub(crate) header_h: i32,
    pub(crate) row_h: i32,
    pub(crate) avail_bh: i32,
    pub(crate) sb_px: i32,
    pub(crate) needs_v: bool,
    pub(crate) needs_h: bool,
    pub(crate) body_w: i32,
    pub(crate) body_h: i32,
    pub(crate) total_rows_h: i64,
}

impl GridLayout {
    fn compute(
        inner: RectPx,
        cfg: &DataGridCoreConfig,
        m: FontCellMetrics,
        t: &Theme,
        dpi: u16,
        tot_cw: i32,
    ) -> Self {
        let (iw, ih, lh) = (
            inner.width as i32,
            inner.height as i32,
            m.line_height_px as i32,
        );
        let header_h =
            scale_logical_to_px(cfg.header_height_logical.min(i32::MAX as u32) as i32, dpi)
                .max(lh.saturating_add(6))
                .min(ih)
                .max(0);
        let row_h = scale_logical_to_px(cfg.row_height_logical.min(i32::MAX as u32) as i32, dpi)
            .max(lh.saturating_add(4))
            .max(12);
        let avail_bh = ih.saturating_sub(header_h).max(0);
        let total_rows_h = (cfg.row_count as i64).saturating_mul(row_h as i64);
        let sb_px = scale_logical_to_px(t.scrollbar_thickness_logical.max(12), dpi).max(8);
        let mut s = Self {
            inner,
            header_vp: inner,
            body_vp: inner,
            vscroll_r: inner,
            hscroll_r: inner,
            header_h,
            row_h,
            avail_bh,
            sb_px,
            needs_v: false,
            needs_h: false,
            body_w: iw,
            body_h: avail_bh,
            total_rows_h,
        };
        s.refresh_bars(tot_cw);
        s
    }

    pub(crate) fn refresh_bars(&mut self, tot_cw: i32) {
        let (iw, abh, sb) = (self.inner.width as i32, self.avail_bh, self.sb_px);
        let (can_v, can_h) = (iw > sb.saturating_mul(2), abh > sb.saturating_mul(2));
        let bw1 = if can_v && self.total_rows_h > abh as i64 {
            iw.saturating_sub(sb)
        } else {
            iw
        };
        self.needs_h = can_h && tot_cw > bw1;
        self.body_h = if self.needs_h {
            abh.saturating_sub(sb)
        } else {
            abh
        };
        self.needs_v = can_v && self.total_rows_h > self.body_h as i64;
        self.body_w = if self.needs_v {
            iw.saturating_sub(sb)
        } else {
            iw
        };
        let (ix, iy, bw, bh) = (
            self.inner.x,
            self.inner.y,
            self.body_w.max(0) as u32,
            self.body_h.max(0) as u32,
        );
        self.header_vp = RectPx::new(ix, iy, bw, self.header_h as u32);
        self.body_vp = RectPx::new(ix, iy.saturating_add(self.header_h), bw, bh);
        self.vscroll_r = RectPx::new(
            ix.saturating_add(self.body_w),
            self.body_vp.y,
            sb as u32,
            bh,
        );
        self.hscroll_r = RectPx::new(
            ix,
            self.body_vp.y.saturating_add(self.body_h),
            bw,
            sb as u32,
        );
    }

    pub(crate) fn max_scrolls(&self, tot_cw: i32) -> (i32, i32) {
        (
            tot_cw.saturating_sub(self.body_w).max(0),
            self.total_rows_h
                .saturating_sub(self.body_h as i64)
                .clamp(0, i32::MAX as i64) as i32,
        )
    }
}

const fn clamp_u32_safe(v: u32, lo: u32, hi: u32) -> u32 {
    let eh = if hi < lo { lo } else { hi };
    if v < lo {
        lo
    } else if v > eh {
        eh
    } else {
        v
    }
}

pub(crate) const fn col_bounds(col: &DataGridColumn<'_>) -> (u32, u32) {
    let lo = if col.min_width_px < 16 {
        16
    } else {
        col.min_width_px
    };
    let hi = if col.max_width_px < lo {
        lo
    } else {
        col.max_width_px
    };
    (lo, hi)
}

pub(crate) fn rebuild_cols(
    cols: &[DataGridColumn<'_>],
    state: &mut DataGridState,
    dpi: u16,
    log_o: &mut Vec<u32>,
    st_o: &mut Vec<i32>,
    w_o: &mut Vec<i32>,
    dirty: &mut bool,
) -> i32 {
    log_o.clear();
    st_o.clear();
    w_o.clear();
    let mut cur_x = 0i32;
    for (idx, col) in cols.iter().enumerate() {
        let (emin, emax) = col_bounds(col);
        let raw_w = match state.column_width(idx) {
            Some(w) => w,
            None => {
                let iw = clamp_u32_safe(col.initial_width_px, emin, emax);
                state.set_column_width(idx, iw);
                *dirty = true;
                iw
            }
        };
        let eff_w = clamp_u32_safe(raw_w, emin, emax);
        let px_w = scale_logical_to_px(eff_w.min(i32::MAX as u32) as i32, dpi).max(16);
        log_o.push(eff_w);
        st_o.push(cur_x);
        w_o.push(px_w);
        cur_x = cur_x.saturating_add(px_w);
    }
    cur_x
}

/// 2D 仮想カリング・列リサイズ・ソート・双方向スクロールを実行する非ジェネリック本体。
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_data_grid_core(
    inp: &DataGridCoreInput<'_>,
    cfg: DataGridCoreConfig,
    cols: &[DataGridColumn<'_>],
    state: &mut DataGridState,
    p: &mut DataGridPersistState,
    painter: &mut Painter<'_>,
    hooks: &mut DataGridPaintHooks<'_>,
    cell_fn: &mut dyn FnMut(usize, usize, &mut DataGridCellWriter<'_>),
) -> DataGridCoreOutput {
    let (r, t, dpi, en) = (inp.rect, &inp.theme, inp.dpi, cfg.effective_enabled);
    let base_bg = if en { t.surface } else { t.surface_disabled };
    let bcol = if en && inp.has_focus {
        t.focus_ring
    } else if en && inp.is_hovered {
        t.border_strong
    } else {
        t.border
    };
    if !r.is_empty() {
        painter.fill_rect(r, base_bg);
        painter.border_rect(r, 1, bcol);
    }
    let mut out = DataGridCoreOutput {
        scroll_x_px: state.scroll_x_px(),
        scroll_y_px: state.scroll_y_px(),
        ..DataGridCoreOutput::default()
    };
    let (iw, ih) = (
        (r.width as i32).saturating_sub(2),
        (r.height as i32).saturating_sub(2),
    );
    if iw <= 0 || ih <= 0 {
        if !inp.is_active || inp.drag_released {
            p.clear_flags(true);
        }
        return out;
    }
    let inner = RectPx::new(
        r.x.saturating_add(1),
        r.y.saturating_add(1),
        iw as u32,
        ih as u32,
    );
    let (mut col_log, mut col_st, mut col_w) = (
        core::mem::take(&mut p.col_logical),
        core::mem::take(&mut p.col_starts_px),
        core::mem::take(&mut p.col_widths_px),
    );
    let mut total_cols_w = rebuild_cols(
        cols,
        state,
        dpi,
        &mut col_log,
        &mut col_st,
        &mut col_w,
        &mut out.state_dirty,
    );
    let mut lay = GridLayout::compute(inner, &cfg, inp.metrics, t, dpi, total_cols_w);
    let (init_sx, init_sy) = (state.scroll_x_px(), state.scroll_y_px());
    let (mut max_sx, mut max_sy) = lay.max_scrolls(total_cols_w);
    let (mut sx, mut sy) = (init_sx.clamp(0, max_sx), init_sy.clamp(0, max_sy));
    p.sync_focus(cfg.row_count, state.selected_row());
    let (sup_sort, sup_body, cur) = handle_grid_interaction(
        inp,
        &cfg,
        cols,
        state,
        p,
        &mut lay,
        &mut col_log,
        &mut col_st,
        &mut col_w,
        &mut total_cols_w,
        (&mut max_sx, &mut max_sy),
        (&mut sx, &mut sy),
        &mut out,
    );
    if sx != init_sx || sy != init_sy {
        state.set_scroll_px(sx, sy);
        out.state_dirty = true;
    }
    let hov_pt = (en && inp.is_hovered).then_some(inp.ptr_pos_px).flatten();
    let hov_col = (!sup_sort)
        .then_some(hov_pt)
        .flatten()
        .filter(|&pt| rect_contains_point(lay.header_vp, pt))
        .and_then(|pt| hit_col(pt.x, inner.x, sx, &col_st, &col_w));
    let hov_row = (!sup_body)
        .then_some(hov_pt)
        .flatten()
        .and_then(|pt| hit_body_row(pt, lay.body_vp, sy, lay.row_h, cfg.row_count));
    let pad_x = scale_logical_to_px(6, dpi).max(2) as u32;
    paint_header(
        painter,
        &lay,
        cols,
        (&col_st, &col_w),
        sx,
        state.sort(),
        hov_col,
        pad_x,
        dpi,
        t,
        en,
        hooks,
    );
    let (fv, ev) = if cfg.row_count == 0 || lay.body_h <= 0 {
        (0, 0)
    } else {
        let rh64 = lay.row_h as i64;
        let f = ((sy as i64) / rh64).clamp(0, cfg.row_count as i64) as usize;
        let e = (((sy as i64)
            .saturating_add(lay.body_h as i64)
            .saturating_add(rh64 - 1))
            / rh64)
            .clamp(f as i64, cfg.row_count as i64) as usize;
        (f, e)
    };
    let mut scratch = core::mem::take(&mut p.scratch_text);
    let eval_count = paint_body(
        painter,
        &lay,
        &cfg,
        cols,
        (&col_st, &col_w),
        state,
        (sx, sy),
        (fv, ev),
        (hov_row, p.focus_row, inp.has_focus),
        (base_bg, pad_x, dpi),
        t,
        &mut scratch,
        hooks,
        cell_fn,
    );
    if lay.needs_v {
        paint_sb(
            painter,
            lay.vscroll_r,
            true,
            lay.total_rows_h,
            sy,
            max_sy,
            dpi,
            t,
            en,
            p.dragging_vscroll,
            hov_pt,
        );
    }
    if lay.needs_h {
        paint_sb(
            painter,
            lay.hscroll_r,
            false,
            total_cols_w as i64,
            sx,
            max_sx,
            dpi,
            t,
            en,
            p.dragging_hscroll,
            hov_pt,
        );
    }
    if lay.needs_v && lay.needs_h {
        let cr = RectPx::new(
            inner.x.saturating_add(lay.body_w),
            lay.body_vp.y.saturating_add(lay.body_h),
            lay.sb_px as u32,
            lay.sb_px as u32,
        );
        painter.fill_rect(cr, t.panel_bg);
        painter.border_rect(cr, 1, t.border);
    }
    (
        p.scratch_text,
        p.col_logical,
        p.col_starts_px,
        p.col_widths_px,
    ) = (scratch, col_log, col_st, col_w);
    (
        out.first_visible_row,
        out.visible_row_count,
        out.evaluated_cell_count,
    ) = (fv, ev.saturating_sub(fv), eval_count);
    (out.scroll_x_px, out.scroll_y_px, out.cursor) = (sx, sy, cur);
    out
}
