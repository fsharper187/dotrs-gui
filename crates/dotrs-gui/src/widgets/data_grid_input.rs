//! `DataGridView` 向けの非ジェネリック入力・ヒットテスト・スクロール・キーボード処理。

use dotrs_gui_pal::{CursorIcon, KeyCode, KeyMod};

use crate::color::{PointPx, RectPx};
use crate::ui::layout::scale_logical_to_px;
use crate::ui::types::rect_contains_point;
use crate::widgets::data_grid_core::{
    DataGridCoreConfig, DataGridCoreInput, DataGridCoreOutput, DataGridPersistState, GridLayout,
    col_bounds, rebuild_cols,
};
use crate::widgets::data_grid_types::{
    DataGridColumn, DataGridSort, DataGridState, GridSelectionMode, SortDirection,
};
use crate::widgets::virtual_list_input::{
    vec_select_all_diff, vec_select_range_diff, vec_toggle_into,
};

pub(crate) fn thumb_geom(
    start: i32,
    track: i32,
    total: i64,
    sc: i32,
    max_s: i32,
    dpi: u16,
) -> (i32, i32, i32) {
    if track <= 0 || max_s <= 0 || total <= 0 {
        return (start, track.max(0), 0);
    }
    let min_t = scale_logical_to_px(18, dpi).max(1).min(track);
    let t64 = track as i64;
    let len = ((t64.saturating_mul(t64)) / total.max(1)).clamp(min_t as i64, t64) as i32;
    let av = track.saturating_sub(len).max(0);
    let off = if av > 0 {
        (((av as i64).saturating_mul(sc as i64) + (max_s as i64) / 2) / (max_s as i64))
            .clamp(0, av as i64) as i32
    } else {
        0
    };
    (start.saturating_add(off), len, av)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sb_press(
    pos: i32,
    start: i32,
    track: i32,
    total: i64,
    sc: &mut i32,
    max_s: i32,
    page: i32,
    dpi: u16,
    drag: &mut bool,
    grab: &mut i32,
    rep: &mut bool,
) {
    let (tp, tl, _) = thumb_geom(start, track, total, *sc, max_s, dpi);
    if pos >= tp && pos < tp.saturating_add(tl) {
        (*drag, *grab) = (true, pos.saturating_sub(tp));
    } else {
        *sc = if pos < tp {
            sc.saturating_sub(page)
        } else {
            sc.saturating_add(page)
        }
        .clamp(0, max_s);
        *rep = true;
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sb_drag(
    pos: i32,
    grab: i32,
    start: i32,
    track: i32,
    total: i64,
    sc: &mut i32,
    max_s: i32,
    dpi: u16,
    rep: &mut bool,
) {
    let av = thumb_geom(start, track, total, *sc, max_s, dpi).2;
    if av <= 0 {
        return;
    }
    let rel = pos.saturating_sub(grab).saturating_sub(start).clamp(0, av);
    let ns = (((rel as i64).saturating_mul(max_s as i64) + (av as i64) / 2) / (av as i64))
        .clamp(0, max_s as i64) as i32;
    if ns != *sc {
        (*sc, *rep) = (ns, true);
    }
}

pub(crate) fn hit_col(x: i32, ix: i32, sx: i32, starts: &[i32], widths: &[i32]) -> Option<usize> {
    let rel = (x as i64)
        .saturating_sub(ix as i64)
        .saturating_add(sx as i64);
    (rel >= 0)
        .then(|| {
            starts.iter().zip(widths.iter()).position(|(&st, &w)| {
                rel >= st as i64 && rel < (st as i64).saturating_add(w as i64)
            })
        })
        .flatten()
}

pub(crate) fn hit_grip(
    pt: PointPx,
    hvp: RectPx,
    sx: i32,
    half: i32,
    cols: &[DataGridColumn<'_>],
    starts: &[i32],
    widths: &[i32],
) -> Option<usize> {
    rect_contains_point(hvp, pt)
        .then(|| {
            cols.iter()
                .zip(starts.iter().zip(widths.iter()))
                .position(|(c, (&st, &w))| {
                    c.resizable
                        && (pt.x as i64
                            - (hvp.x as i64)
                                .saturating_sub(sx as i64)
                                .saturating_add(st as i64)
                                .saturating_add(w as i64))
                        .abs()
                            <= half as i64
                })
        })
        .flatten()
}

pub(crate) fn hit_body_row(
    pt: PointPx,
    bvp: RectPx,
    sy: i32,
    row_h: i32,
    count: usize,
) -> Option<usize> {
    (count > 0 && rect_contains_point(bvp, pt))
        .then(|| {
            ((pt.y as i64)
                .saturating_sub(bvp.y as i64)
                .saturating_add(sy as i64)
                .max(0)
                / (row_h as i64)) as usize
        })
        .filter(|&i| i < count)
}

pub(crate) fn apply_sel(
    mode: GridSelectionMode,
    row: usize,
    count: usize,
    sh: bool,
    ct: bool,
    state: &mut DataGridState,
    p: &mut DataGridPersistState,
) -> bool {
    match (mode, sh, ct) {
        (GridSelectionMode::None, _, _) => {
            p.focus_row = row;
            false
        }
        (GridSelectionMode::MultiRow, true, _) => {
            let a = match p.anchor_row {
                Some(v) if v < count => v,
                _ => p.focus_row,
            };
            (p.anchor_row, p.focus_row) = (Some(a), row);
            match vec_select_range_diff(&state.selected_rows, a, row, ct) {
                Some(n) => {
                    state.selected_rows = n;
                    true
                }
                None => false,
            }
        }
        (GridSelectionMode::MultiRow, false, true) => {
            (p.focus_row, p.anchor_row) = (row, Some(row));
            state.selected_rows = vec_toggle_into(&state.selected_rows, row);
            true
        }
        _ => {
            (p.focus_row, p.anchor_row) = (row, Some(row));
            state.select_single_row(Some(row))
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_keys(
    inp: &DataGridCoreInput<'_>,
    cfg: &DataGridCoreConfig,
    lay: &GridLayout,
    (max_sx, max_sy): (i32, i32),
    sx: &mut i32,
    sy: &mut i32,
    state: &mut DataGridState,
    p: &mut DataGridPersistState,
    out: &mut DataGridCoreOutput,
) {
    let (pg, hstep) = (
        (lay.body_h / lay.row_h).max(1) as usize,
        scale_logical_to_px(24, inp.dpi).max(8),
    );
    for ev in inp.keys {
        if ev.mods.contains(KeyMod::ALT) {
            continue;
        }
        let (sh, ct, rc, multi) = (
            ev.mods.contains(KeyMod::SHIFT),
            ev.mods.contains(KeyMod::CTRL),
            cfg.row_count,
            cfg.selection_mode == GridSelectionMode::MultiRow,
        );
        if !ct && !sh && (ev.key == KeyCode::Left || ev.key == KeyCode::Right) {
            let ns = if ev.key == KeyCode::Left {
                sx.saturating_sub(hstep)
            } else {
                sx.saturating_add(hstep)
            }
            .clamp(0, max_sx);
            if ns != *sx {
                (*sx, out.request_repaint) = (ns, true);
            }
        } else if rc > 0 && multi && ct && !sh && ev.key == KeyCode::A {
            if let Some(n) = vec_select_all_diff(&state.selected_rows, rc) {
                state.selected_rows = n;
                (out.selection_changed, out.state_dirty, out.request_repaint) = (true, true, true);
            }
        } else if rc > 0 && multi && ct && !sh && ev.key == KeyCode::Space {
            state.selected_rows = vec_toggle_into(&state.selected_rows, p.focus_row);
            p.anchor_row = Some(p.focus_row);
            (out.selection_changed, out.state_dirty, out.request_repaint) = (true, true, true);
        } else if rc > 0
            && !ct
            && !sh
            && ev.key == KeyCode::Enter
            && cfg.selection_mode != GridSelectionMode::None
        {
            let cand = match state.selected_row() {
                Some(v) => v,
                None => p.focus_row,
            };
            if cand < rc {
                (out.activated_row, out.request_repaint) = (Some(cand), true);
            }
        } else if rc > 0 && !ct {
            let last = rc.saturating_sub(1);
            let target = match ev.key {
                KeyCode::Up => Some(p.focus_row.saturating_sub(1)),
                KeyCode::Down => Some(p.focus_row.saturating_add(1).min(last)),
                KeyCode::PageUp => Some(p.focus_row.saturating_sub(pg)),
                KeyCode::PageDown => Some(p.focus_row.saturating_add(pg).min(last)),
                KeyCode::Home => Some(0),
                KeyCode::End => Some(last),
                _ => None,
            };
            if let Some(tr) = target {
                let (top, cur, vh) = (
                    (tr as i64).saturating_mul(lay.row_h as i64),
                    *sy as i64,
                    lay.body_h.max(0) as i64,
                );
                let bot = top.saturating_add(lay.row_h as i64);
                *sy = (if top < cur {
                    top
                } else if bot > cur.saturating_add(vh) {
                    bot.saturating_sub(vh)
                } else {
                    cur
                })
                .clamp(0, max_sy as i64) as i32;
                if apply_sel(cfg.selection_mode, tr, rc, sh, false, state, p) {
                    (out.selection_changed, out.state_dirty) = (true, true);
                }
                out.request_repaint = true;
            }
        }
    }
}

/// 列境界リサイズ・スクロールバー操作・ホイール・ソート・行選択・キーボードを統合処理する。
#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_grid_interaction(
    inp: &DataGridCoreInput<'_>,
    cfg: &DataGridCoreConfig,
    cols: &[DataGridColumn<'_>],
    state: &mut DataGridState,
    p: &mut DataGridPersistState,
    lay: &mut GridLayout,
    col_log: &mut alloc::vec::Vec<u32>,
    col_st: &mut alloc::vec::Vec<i32>,
    col_w: &mut alloc::vec::Vec<i32>,
    total_cols_w: &mut i32,
    (max_sx, max_sy): (&mut i32, &mut i32),
    (sx, sy): (&mut i32, &mut i32),
    out: &mut DataGridCoreOutput,
) -> (bool, bool, Option<CursorIcon>) {
    let (dpi, en, inner) = (inp.dpi, cfg.effective_enabled, lay.inner);
    let grip_half = scale_logical_to_px(4, dpi).max(3);
    let mut sup_sort = p.resizing_col.is_some()
        || p.suppress_sort_click
        || p.dragging_vscroll
        || p.dragging_hscroll
        || p.pressed_in_scroll;
    let (mut sup_body, mut cur) = (sup_sort, None);
    if !en {
        p.clear_flags(true);
        return (sup_sort, sup_body, None);
    }
    let (press_pt, act_pt) = (
        inp.press_pos_px.or(inp.ptr_pos_px),
        inp.ptr_pos_px.or(inp.press_pos_px),
    );
    if inp.drag_started
        && let Some(pt) = press_pt
        && let Some(c) = hit_grip(pt, lay.header_vp, *sx, grip_half, cols, col_st, col_w)
    {
        (p.resizing_col, p.resize_origin_ptr_x, p.suppress_sort_click) = (Some(c), pt.x, true);
        p.resize_origin_width_logical = match col_log.get(c).copied() {
            Some(w) => w,
            None => 0,
        };
        (sup_sort, sup_body, out.request_focus, cur) =
            (true, true, true, Some(CursorIcon::ResizeEW));
    }
    if let Some(c) = p.resizing_col {
        (sup_sort, sup_body, cur) = (true, true, Some(CursorIcon::ResizeEW));
        if let Some(pt) = inp.ptr_pos_px
            && let Some(col) = cols.get(c)
        {
            let (emin, emax) = col_bounds(col);
            let dl = (pt.x.saturating_sub(p.resize_origin_ptr_x) as i64).saturating_mul(256)
                / (dpi.max(1) as i64);
            let nw = (p.resize_origin_width_logical as i64)
                .saturating_add(dl)
                .clamp(emin as i64, emax as i64) as u32;
            if Some(nw) != col_log.get(c).copied() {
                state.set_column_width(c, nw);
                *total_cols_w = rebuild_cols(
                    cols,
                    state,
                    dpi,
                    col_log,
                    col_st,
                    col_w,
                    &mut out.state_dirty,
                );
                lay.refresh_bars(*total_cols_w);
                (*max_sx, *max_sy) = lay.max_scrolls(*total_cols_w);
                (*sx, *sy) = ((*sx).clamp(0, *max_sx), (*sy).clamp(0, *max_sy));
                (out.resized_column, out.state_dirty, out.request_repaint) =
                    (Some((c, nw)), true, true);
            }
        }
        if inp.drag_released || !inp.is_active {
            (p.resizing_col, p.suppress_sort_click) = (None, false);
        }
    } else if p.suppress_sort_click && (inp.drag_released || !inp.is_active) {
        p.suppress_sort_click = false;
    }
    if !sup_body
        && inp.drag_started
        && let Some(pt) = press_pt
    {
        if lay.needs_v && rect_contains_point(lay.vscroll_r, pt) {
            (p.pressed_in_scroll, sup_sort, sup_body, out.request_focus) = (true, true, true, true);
            let pg = lay.body_h.saturating_sub(lay.row_h).max(lay.row_h);
            sb_press(
                pt.y,
                lay.vscroll_r.y,
                lay.body_h,
                lay.total_rows_h,
                sy,
                *max_sy,
                pg,
                dpi,
                &mut p.dragging_vscroll,
                &mut p.grab_offset_px,
                &mut out.request_repaint,
            );
        } else if lay.needs_h && rect_contains_point(lay.hscroll_r, pt) {
            (p.pressed_in_scroll, sup_sort, sup_body, out.request_focus) = (true, true, true, true);
            let pg = (lay.body_w / 2).max(24);
            sb_press(
                pt.x,
                lay.hscroll_r.x,
                lay.body_w,
                *total_cols_w as i64,
                sx,
                *max_sx,
                pg,
                dpi,
                &mut p.dragging_hscroll,
                &mut p.grab_offset_px,
                &mut out.request_repaint,
            );
        }
    }
    if p.dragging_vscroll
        && inp.is_active
        && let Some(pt) = inp.ptr_pos_px
    {
        sb_drag(
            pt.y,
            p.grab_offset_px,
            lay.vscroll_r.y,
            lay.body_h,
            lay.total_rows_h,
            sy,
            *max_sy,
            dpi,
            &mut out.request_repaint,
        );
    } else if p.dragging_hscroll
        && inp.is_active
        && let Some(pt) = inp.ptr_pos_px
    {
        sb_drag(
            pt.x,
            p.grab_offset_px,
            lay.hscroll_r.x,
            lay.body_w,
            *total_cols_w as i64,
            sx,
            *max_sx,
            dpi,
            &mut out.request_repaint,
        );
    }
    if inp.drag_released || !inp.is_active {
        p.clear_flags(false);
    }
    if inp.is_hovered && (inp.scroll_delta_px.x != 0 || inp.scroll_delta_px.y != 0) {
        let (dx, dy) = if inp.modifiers.contains(KeyMod::SHIFT) && inp.scroll_delta_px.x == 0 {
            (inp.scroll_delta_px.y, 0)
        } else {
            (inp.scroll_delta_px.x, inp.scroll_delta_px.y)
        };
        let (nsx, nsy) = (
            sx.saturating_add(dx).clamp(0, *max_sx),
            sy.saturating_add(dy).clamp(0, *max_sy),
        );
        if nsx != *sx || nsy != *sy {
            (*sx, *sy, out.request_repaint) = (nsx, nsy, true);
        }
    }
    if !sup_sort
        && inp.clicked
        && let Some(pt) = act_pt
        && rect_contains_point(lay.header_vp, pt)
        && let Some(c) = hit_col(pt.x, inner.x, *sx, col_st, col_w)
        && cols.get(c).is_some_and(|col| col.sortable)
    {
        let next = match state.sort() {
            Some(s) if s.column_index == c => match s.direction {
                SortDirection::Ascending => Some(DataGridSort::new(c, SortDirection::Descending)),
                SortDirection::Descending if cfg.allow_unsorted_cycle => None,
                SortDirection::Descending => Some(DataGridSort::new(c, SortDirection::Ascending)),
            },
            _ => Some(DataGridSort::new(c, SortDirection::Ascending)),
        };
        state.set_sort(next);
        (
            out.request_focus,
            out.sort_changed,
            out.state_dirty,
            out.request_repaint,
        ) = (true, true, true, true);
    }
    if !sup_body
        && let Some(pt) = act_pt
        && let Some(row) = hit_body_row(pt, lay.body_vp, *sy, lay.row_h, cfg.row_count)
    {
        if inp.clicked {
            (out.request_focus, out.request_repaint) = (true, true);
            let (sh, ct) = (
                inp.modifiers.contains(KeyMod::SHIFT),
                inp.modifiers.contains(KeyMod::CTRL),
            );
            if apply_sel(cfg.selection_mode, row, cfg.row_count, sh, ct, state, p) {
                (out.selection_changed, out.state_dirty) = (true, true);
            }
        }
        if inp.double_clicked && cfg.selection_mode != GridSelectionMode::None {
            (out.activated_row, out.request_repaint) = (Some(row), true);
        }
    }
    if inp.has_focus && !inp.keys.is_empty() {
        handle_keys(inp, cfg, lay, (*max_sx, *max_sy), sx, sy, state, p, out);
    }
    if cur.is_none()
        && inp.is_hovered
        && let Some(pt) = inp.ptr_pos_px
    {
        if hit_grip(pt, lay.header_vp, *sx, grip_half, cols, col_st, col_w).is_some() {
            cur = Some(CursorIcon::ResizeEW);
        } else if rect_contains_point(lay.header_vp, pt)
            && hit_col(pt.x, inner.x, *sx, col_st, col_w)
                .is_some_and(|c| cols.get(c).is_some_and(|col| col.sortable))
        {
            cur = Some(CursorIcon::Hand);
        }
    }
    (sup_sort, sup_body, cur)
}
