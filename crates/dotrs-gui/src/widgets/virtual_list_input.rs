//! 仮想リスト・`ListBox`・`DataGridView` が共有する非ジェネリック入力・選択ヘルパ。

use alloc::vec::Vec;
use dotrs_gui_pal::{KeyCode, KeyMod};

use crate::color::{PointPx, RectPx};
use crate::ui::types::rect_contains_point;
use crate::widgets::virtual_list_core::{
    ListSelectionMode, VirtualListCoreOutput, VirtualListInput, VirtualListPersistState,
    VirtualSelectionBackend,
};

/// 昇順ユニーク `Vec<usize>` に `idx` が含まれるかを二分探索で判定します。
pub(crate) fn vec_is_selected(sel: &[usize], idx: usize) -> bool {
    sel.binary_search(&idx).is_ok()
}

/// 昇順ユニーク `Vec<usize>` に `idx` を反転挿入／削除した新ベクタを返します。
pub(crate) fn vec_toggle_into(sel: &[usize], idx: usize) -> Vec<usize> {
    let mut next = Vec::with_capacity(sel.len().saturating_add(1));
    next.extend_from_slice(sel);
    match next.binary_search(&idx) {
        Ok(pos) => {
            next.remove(pos);
        }
        Err(pos) => next.insert(pos, idx),
    }
    next
}

/// 昇順ユニークな範囲選択ベクタを生成し、差分がある場合のみ `Some` を返します。
pub(crate) fn vec_select_range_diff(
    sel: &[usize],
    anchor: usize,
    target: usize,
    additive: bool,
) -> Option<Vec<usize>> {
    let (lo, hi) = (anchor.min(target), anchor.max(target));
    let mut next = Vec::with_capacity(hi.saturating_sub(lo).saturating_add(1));
    let (mut sp, mut rc) = (0usize, lo);
    loop {
        let sv = if additive { sel.get(sp).copied() } else { None };
        let rv = (rc <= hi).then_some(rc);
        match (sv, rv) {
            (Some(s), Some(r)) if s < r => {
                next.push(s);
                sp = sp.saturating_add(1);
            }
            (Some(s), Some(r)) if s == r => {
                next.push(r);
                sp = sp.saturating_add(1);
                rc = rc.saturating_add(1);
            }
            (_, Some(r)) => {
                next.push(r);
                rc = rc.saturating_add(1);
            }
            (Some(s), None) => {
                next.push(s);
                sp = sp.saturating_add(1);
            }
            (None, None) => break,
        }
    }
    (next != sel).then_some(next)
}

/// 全項目インデックス `0..total` を昇順で生成し、差分がある場合のみ `Some` を返します。
pub(crate) fn vec_select_all_diff(sel: &[usize], total: usize) -> Option<Vec<usize>> {
    let next: Vec<usize> = (0..total).collect();
    (next != sel).then_some(next)
}

pub(crate) fn hit_row(
    pos: PointPx,
    rows: RectPx,
    scroll: i32,
    rh: i32,
    total: usize,
) -> Option<usize> {
    let rel = (pos.y as i64)
        .saturating_sub(rows.y as i64)
        .saturating_add(scroll as i64);
    (total > 0 && rect_contains_point(rows, pos) && rel >= 0)
        .then_some((rel / (rh as i64)) as usize)
        .filter(|&i| i < total)
}

fn ensure_visible(target: usize, rh: i32, vh: i32, max_s: i32, scroll: &mut i32) {
    let top = (target as i64).saturating_mul(rh as i64);
    let bot = top.saturating_add(rh as i64);
    let (cur, vh64) = (*scroll as i64, vh.max(0) as i64);
    let next = if top < cur {
        top
    } else if bot > cur.saturating_add(vh64) {
        bot.saturating_sub(vh64)
    } else {
        cur
    };
    *scroll = next.clamp(0, max_s as i64) as i32;
}

fn find_en(s: &dyn VirtualSelectionBackend, a: usize, b: usize, fwd: bool) -> Option<usize> {
    if fwd {
        (a..b).find(|&i| s.is_item_enabled(i))
    } else {
        (a..b).rev().find(|&i| s.is_item_enabled(i))
    }
}

fn nav_target(
    sel: &dyn VirtualSelectionBackend,
    total: usize,
    cur: usize,
    page: usize,
    key: KeyCode,
) -> Option<usize> {
    let last = total.checked_sub(1)?;
    let (fwd, cand) = match key {
        KeyCode::Up => (false, cur.checked_sub(1)),
        KeyCode::Down => (true, (cur < last).then_some(cur.saturating_add(1))),
        KeyCode::PageUp => (false, Some(cur.saturating_sub(page))),
        KeyCode::PageDown => (true, Some(cur.saturating_add(page).min(last))),
        KeyCode::Home => (true, Some(0)),
        KeyCode::End => (false, Some(last)),
        _ => return None,
    };
    let c = cand?;
    if sel.all_items_enabled() || sel.is_item_enabled(c) {
        return Some(c);
    }
    if fwd {
        find_en(sel, c.saturating_add(1), total, true).or_else(|| find_en(sel, 0, c, false))
    } else {
        find_en(sel, 0, c, false).or_else(|| find_en(sel, c.saturating_add(1), total, true))
    }
}

fn anchor_or_focus(p: &mut VirtualListPersistState, total: usize) -> usize {
    let a = match p.anchor_index {
        Some(x) if x < total => x,
        _ => p.focus_index,
    };
    p.anchor_index = Some(a);
    a
}

pub(crate) fn handle_virtual_list_input(
    inp: &VirtualListInput<'_>,
    rows: RectPx,
    (rh, total, max_s, was_sb): (i32, usize, i32, bool),
    scroll: &mut i32,
    p: &mut VirtualListPersistState,
    sel: &mut dyn VirtualSelectionBackend,
    out: &mut VirtualListCoreOutput,
) {
    let (r, mode) = (inp.resp, sel.mode());
    if !was_sb && let Some(pt) = inp.ptr_pos_px.or(inp.press_pos_px) {
        if r.clicked
            && let Some(idx) = hit_row(pt, rows, *scroll, rh, total)
            && sel.is_item_enabled(idx)
        {
            (out.request_focus, out.request_repaint) = (true, true);
            let (sh, ct) = (
                inp.modifiers.contains(KeyMod::SHIFT),
                inp.modifiers.contains(KeyMod::CTRL),
            );
            match (mode, sh, ct) {
                (ListSelectionMode::None, _, _) => p.focus_index = idx,
                (ListSelectionMode::Multiple, true, _) => {
                    let a = anchor_or_focus(p, total);
                    out.selection_changed |= sel.select_range_multi(a, idx, ct);
                    p.focus_index = idx;
                }
                (ListSelectionMode::Multiple, false, true) => {
                    out.selection_changed |= sel.toggle_multi(idx);
                    (p.focus_index, p.anchor_index) = (idx, Some(idx));
                }
                _ => {
                    out.selection_changed |= sel.select_single(idx);
                    (p.focus_index, p.anchor_index) = (idx, Some(idx));
                }
            }
        }
        if r.double_clicked
            && let Some(idx) = hit_row(pt, rows, *scroll, rh, total)
            && sel.is_item_enabled(idx)
        {
            (out.activated_index, out.request_repaint) = (Some(idx), true);
        }
    }
    if !r.has_focus {
        return;
    }
    let vh = rows.height as i32;
    let pg = (vh / rh).max(1) as usize;
    let pg_px = (pg as i64).saturating_mul(rh as i64).min(i32::MAX as i64) as i32;
    for ev in inp.keys {
        if ev.mods.contains(KeyMod::ALT) {
            continue;
        }
        let (sh, ct) = (
            ev.mods.contains(KeyMod::SHIFT),
            ev.mods.contains(KeyMod::CTRL),
        );
        if mode == ListSelectionMode::None && !ct {
            let ns = match ev.key {
                KeyCode::Up => scroll.saturating_sub(rh),
                KeyCode::Down => scroll.saturating_add(rh),
                KeyCode::PageUp => scroll.saturating_sub(pg_px),
                KeyCode::PageDown => scroll.saturating_add(pg_px),
                KeyCode::Home => 0,
                KeyCode::End => max_s,
                _ => *scroll,
            }
            .clamp(0, max_s);
            if ns != *scroll {
                (*scroll, out.request_repaint) = (ns, true);
            }
        } else if mode != ListSelectionMode::None
            && !ct
            && let Some(t) = nav_target(sel, total, p.focus_index, pg, ev.key)
        {
            ensure_visible(t, rh, vh, max_s, scroll);
            if mode == ListSelectionMode::Multiple && sh {
                let a = anchor_or_focus(p, total);
                out.selection_changed |= sel.select_range_multi(a, t, false);
                p.focus_index = t;
            } else {
                out.selection_changed |= sel.select_single(t);
                (p.focus_index, p.anchor_index) = (t, Some(t));
            }
            out.request_repaint = true;
        } else if mode == ListSelectionMode::Multiple && ct && !sh && ev.key == KeyCode::A {
            out.selection_changed |= sel.select_all_multi(total);
            out.request_repaint = true;
        } else if mode == ListSelectionMode::Multiple
            && ct
            && !sh
            && ev.key == KeyCode::Space
            && sel.is_item_enabled(p.focus_index)
        {
            out.selection_changed |= sel.toggle_multi(p.focus_index);
            p.anchor_index = Some(p.focus_index);
            out.request_repaint = true;
        } else if mode != ListSelectionMode::None && !ct && !sh && ev.key == KeyCode::Enter {
            let cand = match sel.primary_selected() {
                Some(i) => Some(i),
                None => (p.focus_index < total).then_some(p.focus_index),
            };
            if let Some(idx) = cand
                && sel.is_item_enabled(idx)
            {
                (out.activated_index, out.request_repaint) = (Some(idx), true);
            }
        }
    }
}
