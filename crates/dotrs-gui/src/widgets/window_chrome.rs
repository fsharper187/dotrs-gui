//! 内部フローティング窓・MDI 子窓・ツール窓で共用する純整数クローム幾何・Z 順管理層。

use alloc::vec::Vec;

use dotrs_gui_pal::CursorIcon;

use crate::color::{PointPx, RectPx};
use crate::ui::input_state::UiMemory;
use crate::ui::layout::{scale_logical_to_px, unscale_px_to_logical};
use crate::ui::types::{ControlId, HitRegion, derive_scoped_id, rect_contains_point};

pub(crate) use crate::widgets::window_chrome_paint::{
    ChromeButton, ChromeButtonsSpec, ChromeStepConfig, ChromeStyle, compute_chrome_layout,
    hit_test_chrome_buttons, paint_close_glyph, run_chrome_header, run_resize_strips,
};

pub(crate) fn derive_chrome_id(base: ControlId, tag: u64) -> ControlId {
    derive_scoped_id(base.0, tag)
}

pub(crate) const STANDARD_TITLE_HEIGHT_LOGICAL: i32 = 24;
pub(crate) const SLIM_TITLE_HEIGHT_LOGICAL: i32 = 20;
pub(crate) const DEFAULT_BORDER_GRIP_LOGICAL: i32 = 5;
pub(crate) const DEFAULT_CORNER_GRIP_LOGICAL: i32 = 10;
pub(crate) const DEFAULT_MIN_GRAB_WIDTH_LOGICAL: i32 = 48;

pub(crate) const FLOATING_Z_TABLE_ID: ControlId = ControlId(0x4447_4657_5A4F_5244);
pub(crate) const TOOL_Z_TABLE_ID: ControlId = ControlId(0x4447_5457_5A4F_5244);

/// `lo > hi` でもパニックしない `i32` 安全クランプ。
pub(crate) const fn clamp_i32_safe(v: i32, lo: i32, hi: i32) -> i32 {
    if lo >= hi || v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

/// `lo > hi` でもパニックしない `i64` 安全クランプ。
pub(crate) const fn clamp_i64_safe(v: i64, lo: i64, hi: i64) -> i64 {
    if lo >= hi || v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

pub(crate) fn logical_to_px(logical: i32, dpi_scale_q8_8: u16) -> i32 {
    scale_logical_to_px(logical, dpi_scale_q8_8)
}

pub(crate) fn px_to_logical(px: i32, dpi_scale_q8_8: u16) -> i32 {
    unscale_px_to_logical(px, dpi_scale_q8_8)
}

/// 内部窓外周の 8 方向リサイズ方向。
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ResizeEdge {
    #[default]
    None,
    North,
    South,
    East,
    West,
    NorthEast,
    NorthWest,
    SouthEast,
    SouthWest,
}

/// 外周矩形とポインタ座標から 8 方向リサイズ方向を判定します。
pub(crate) fn hit_test_resize_edge(
    outer: RectPx,
    pos: PointPx,
    border_grip_px: i32,
    corner_grip_px: i32,
) -> ResizeEdge {
    if outer.is_empty() || border_grip_px <= 0 || !rect_contains_point(outer, pos) {
        return ResizeEdge::None;
    }
    let half = ((outer.width.min(outer.height) as i64) / 2).max(1);
    let b = (border_grip_px as i64).min(half);
    let c = (corner_grip_px.max(border_grip_px) as i64).min(half.max(b));
    let (px, py) = (pos.x as i64, pos.y as i64);
    let dl = px.saturating_sub(outer.x as i64);
    let dr = outer.right().saturating_sub(1).saturating_sub(px);
    let dt = py.saturating_sub(outer.y as i64);
    let db = outer.bottom().saturating_sub(1).saturating_sub(py);
    let (ol, or, ot, ob) = (dl < b, dr < b, dt < b, db < b);
    if !ol && !or && !ot && !ob {
        return ResizeEdge::None;
    }
    let (el, er) = (ol && dl <= dr, or && dr < dl);
    let (et, eb) = (ot && dt <= db, ob && db < dt);
    let (nl, nr) = (dl < c && dl <= dr, dr < c && dr < dl);
    let (nt, nb) = (dt < c && dt <= db, db < c && db < dt);
    match (
        et || (el && nt) || (er && nt),
        eb || (el && nb) || (er && nb),
    ) {
        (true, false) if nl => ResizeEdge::NorthWest,
        (true, false) if nr => ResizeEdge::NorthEast,
        (true, false) => ResizeEdge::North,
        (false, true) if nl => ResizeEdge::SouthWest,
        (false, true) if nr => ResizeEdge::SouthEast,
        (false, true) => ResizeEdge::South,
        _ if el => ResizeEdge::West,
        _ => ResizeEdge::East,
    }
}

pub(crate) const fn cursor_for_resize_edge(edge: ResizeEdge) -> Option<CursorIcon> {
    match edge {
        ResizeEdge::None => None,
        ResizeEdge::North | ResizeEdge::South => Some(CursorIcon::ResizeNS),
        ResizeEdge::East | ResizeEdge::West => Some(CursorIcon::ResizeEW),
        ResizeEdge::NorthWest | ResizeEdge::SouthEast => Some(CursorIcon::ResizeNWSE),
        ResizeEdge::NorthEast | ResizeEdge::SouthWest => Some(CursorIcon::ResizeNESW),
    }
}

const fn edge_flags(edge: ResizeEdge) -> (bool, bool, bool, bool) {
    match edge {
        ResizeEdge::None => (false, false, false, false),
        ResizeEdge::North => (false, false, true, false),
        ResizeEdge::South => (false, false, false, true),
        ResizeEdge::East => (false, true, false, false),
        ResizeEdge::West => (true, false, false, false),
        ResizeEdge::NorthEast => (false, true, true, false),
        ResizeEdge::NorthWest => (true, false, true, false),
        ResizeEdge::SouthEast => (false, true, false, true),
        ResizeEdge::SouthWest => (true, false, false, true),
    }
}

/// 開始矩形と総移動量から新矩形を算出します（反対辺固定で最小サイズ滑りを防止）。
pub(crate) fn apply_resize_drag_px(
    origin: RectPx,
    edge: ResizeEdge,
    dx_px: i32,
    dy_px: i32,
    min_w_px: i32,
    min_h_px: i32,
    clamp_bounds: Option<RectPx>,
) -> RectPx {
    let cb = clamp_bounds.filter(|x| !x.is_empty());
    let move_axis = |mut s: i64,
                     mut e: i64,
                     d: i64,
                     min_sz: i64,
                     m_s: bool,
                     m_e: bool,
                     lim: Option<(i64, i64)>| {
        if m_s {
            let hi = e.saturating_sub(min_sz);
            let v = s.saturating_add(d);
            s = lim.map_or(v.min(hi), |(b0, _)| clamp_i64_safe(v, b0, hi));
        }
        if m_e {
            let lo = s.saturating_add(min_sz);
            let v = e.saturating_add(d);
            e = lim.map_or(v.max(lo), |(_, b1)| clamp_i64_safe(v, lo, b1));
        }
        (s, e)
    };
    let (ml, mr, mt, mb) = edge_flags(edge);
    let (l, r) = move_axis(
        origin.x as i64,
        origin.right(),
        dx_px as i64,
        min_w_px.max(1) as i64,
        ml,
        mr,
        cb.map(|b| (b.x as i64, b.right())),
    );
    let (t, b) = move_axis(
        origin.y as i64,
        origin.bottom(),
        dy_px as i64,
        min_h_px.max(1) as i64,
        mt,
        mb,
        cb.map(|b| (b.y as i64, b.bottom())),
    );
    let cl = clamp_i64_safe(l, i32::MIN as i64, i32::MAX as i64);
    let ct = clamp_i64_safe(t, i32::MIN as i64, i32::MAX as i64);
    let cr = clamp_i64_safe(r, cl, (i32::MAX as i64).saturating_add(1));
    let cbv = clamp_i64_safe(b, ct, (i32::MAX as i64).saturating_add(1));
    RectPx::new(
        cl as i32,
        ct as i32,
        (cr - cl).max(0) as u32,
        (cbv - ct).max(0) as u32,
    )
}

/// 親矩形の四辺・四隅へ指定閾値以内でマグネット吸着スナップします。
pub(crate) fn snap_rect_to_bounds(rect: RectPx, bounds: RectPx, snap_dist_px: i32) -> RectPx {
    if snap_dist_px <= 0 || bounds.is_empty() || rect.is_empty() {
        return rect;
    }
    let d = snap_dist_px as i64;
    let snap = |p: i64, sz: i64, b0: i64, b1: i64| {
        if p.saturating_sub(b0).abs() <= d {
            b0
        } else if p.saturating_add(sz).saturating_sub(b1).abs() <= d {
            b1.saturating_sub(sz)
        } else {
            p
        }
    };
    let nx = snap(
        rect.x as i64,
        rect.width as i64,
        bounds.x as i64,
        bounds.right(),
    );
    let ny = snap(
        rect.y as i64,
        rect.height as i64,
        bounds.y as i64,
        bounds.bottom(),
    );
    RectPx::new(
        clamp_i64_safe(nx, i32::MIN as i64, i32::MAX as i64) as i32,
        clamp_i64_safe(ny, i32::MIN as i64, i32::MAX as i64) as i32,
        rect.width,
        rect.height,
    )
}

/// タイトルバーと最小掴み幅が親境界外へ逃げないよう安全クランプします。
pub(crate) fn clamp_window_in_bounds(
    rect: RectPx,
    bounds: RectPx,
    title_h_px: i32,
    min_grab_w_px: i32,
) -> RectPx {
    if bounds.is_empty() {
        return rect;
    }
    let grab = (min_grab_w_px.max(1) as i64)
        .min(rect.width.max(1) as i64)
        .min(bounds.width.max(1) as i64);
    let th = (title_h_px.max(1) as i64).min(bounds.height.max(1) as i64);
    let min_x = (bounds.x as i64)
        .saturating_sub(rect.width as i64)
        .saturating_add(grab);
    let nx = clamp_i64_safe(rect.x as i64, min_x, bounds.right().saturating_sub(grab));
    let ny = clamp_i64_safe(
        rect.y as i64,
        bounds.y as i64,
        bounds.bottom().saturating_sub(th),
    );
    RectPx::new(
        clamp_i64_safe(nx, i32::MIN as i64, i32::MAX as i64) as i32,
        clamp_i64_safe(ny, i32::MIN as i64, i32::MAX as i64) as i32,
        rect.width,
        rect.height,
    )
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ChromeDragKind {
    #[default]
    None,
    Button,
    Move,
    Resize,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct ChromeDragState {
    pub(crate) source: u8,
    pub(crate) kind: ChromeDragKind,
    pub(crate) btn: ChromeButton,
    pub(crate) edge: ResizeEdge,
    pub(crate) origin_rect: RectPx,
    pub(crate) origin_ptr: PointPx,
}

pub(crate) fn sync_chrome_drag(
    memory: &mut UiMemory,
    id: ControlId,
    set: Option<ChromeDragState>,
) -> ChromeDragState {
    memory
        .bridge
        .with_state_mut(id, ChromeDragState::default, |s| {
            if let Some(v) = set {
                *s = v;
            }
            *s
        })
}

/// 下・左・右の 3 辺リサイズグリップ矩形を算出します。
pub(crate) fn compute_edge_strips(outer: RectPx, title_h: i32, bgrip: i32) -> [RectPx; 3] {
    let by = outer.y.saturating_add(title_h);
    let bh = outer.height.saturating_sub(title_h.max(0) as u32);
    let gu = (bgrip.max(1) as u32).min(outer.width / 2);
    let gb = (bgrip.max(1) as u32).min(outer.height / 2);
    let rx = outer
        .x
        .saturating_add(outer.width.saturating_sub(gu) as i32);
    let bot_y = outer
        .y
        .saturating_add(outer.height.saturating_sub(gb) as i32);
    [
        RectPx::new(outer.x, by, gu, bh),
        RectPx::new(rx, by, gu, bh),
        RectPx::new(outer.x, bot_y, outer.width, gb),
    ]
}

#[derive(Clone, Copy)]
struct ZEntry {
    id: ControlId,
    rect: RectPx,
    z_rank: u64,
    frame: u64,
}

#[derive(Clone, Copy)]
struct HitRange {
    frame: u64,
    start: usize,
    end: usize,
    z_rank: u64,
}

#[derive(Default)]
struct FloatingZTable {
    next_rank: u64,
    entries: Vec<ZEntry>,
    ranges: Vec<HitRange>,
}

pub(crate) fn remove_floating_z(memory: &mut UiMemory, table_id: ControlId, win_id: ControlId) {
    memory
        .bridge
        .with_state_mut(table_id, FloatingZTable::default, |t| {
            t.entries.retain(|e| e.id != win_id);
        });
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn eval_floating_z(
    memory: &mut UiMemory,
    table_id: ControlId,
    win_id: ControlId,
    outer: RectPx,
    frame: u64,
    cur_ptr: Option<PointPx>,
    any_press: Option<PointPx>,
    ptr_ext: bool,
    prs_ext: bool,
) -> (u64, bool, bool, bool, bool) {
    memory
        .bridge
        .with_state_mut(table_id, FloatingZTable::default, |t| {
            t.entries.retain(|e| e.frame.saturating_add(1) >= frame);
            t.ranges.retain(|r| r.frame == frame);
            let mut rank = match t.entries.iter_mut().find(|e| e.id == win_id) {
                Some(e) => {
                    e.rect = outer;
                    e.z_rank
                }
                None => bump_z_entry(t, win_id, outer, frame),
            };
            let op = ptr_ext || cur_ptr.is_some_and(|p| is_z_occluded(t, win_id, rank, p, frame));
            let opr =
                prs_ext || any_press.is_some_and(|p| is_z_occluded(t, win_id, rank, p, frame));
            let raised = if let Some(pp) = any_press
                && !opr
                && rect_contains_point(outer, pp)
            {
                rank = bump_z_entry(t, win_id, outer, frame);
                true
            } else {
                if let Some(e) = t.entries.iter_mut().find(|e| e.id == win_id) {
                    (e.rect, e.frame) = (outer, frame);
                }
                false
            };
            let active = t
                .entries
                .iter()
                .filter(|e| e.frame.saturating_add(1) >= frame)
                .max_by_key(|e| e.z_rank)
                .is_some_and(|e| e.id == win_id);
            (rank, op, opr, raised, active)
        })
}

fn bump_z_entry(t: &mut FloatingZTable, id: ControlId, rect: RectPx, frame: u64) -> u64 {
    t.next_rank = t.next_rank.saturating_add(1).max(1);
    let rank = t.next_rank;
    if let Some(e) = t.entries.iter_mut().find(|e| e.id == id) {
        (e.rect, e.z_rank, e.frame) = (rect, rank, frame);
    } else {
        t.entries.push(ZEntry {
            id,
            rect,
            z_rank: rank,
            frame,
        });
    }
    rank
}

fn is_z_occluded(t: &FloatingZTable, id: ControlId, my_rank: u64, p: PointPx, frame: u64) -> bool {
    t.entries.iter().any(|e| {
        e.id != id
            && e.z_rank > my_rank
            && e.frame.saturating_add(1) >= frame
            && rect_contains_point(e.rect, p)
    })
}

fn sort_ranges_by_key(list: &mut [HitRange], by_rank: bool) {
    for i in 1..list.len() {
        let mut j = i;
        while j > 0 {
            let prev = j.saturating_sub(1);
            let (Some(a), Some(b)) = (list.get(prev), list.get(j)) else {
                break;
            };
            let ka = if by_rank { a.z_rank } else { a.start as u64 };
            let kb = if by_rank { b.z_rank } else { b.start as u64 };
            if ka <= kb {
                break;
            }
            list.swap(prev, j);
            j = prev;
        }
    }
}

pub(crate) fn reorder_floating_hits(
    memory: &mut UiMemory,
    table_id: ControlId,
    frame: u64,
    start: usize,
    end: usize,
    rank: u64,
) {
    if end <= start {
        return;
    }
    let hits = &mut memory.curr_hits.floating;
    memory
        .bridge
        .with_state_mut(table_id, FloatingZTable::default, |t| {
            t.ranges.retain(|r| r.frame == frame);
            t.ranges.push(HitRange {
                frame,
                start,
                end,
                z_rank: rank,
            });
            if t.ranges.len() < 2 {
                return;
            }
            sort_ranges_by_key(&mut t.ranges, false);
            if t.ranges.windows(2).all(|w| match (w.first(), w.get(1)) {
                (Some(a), Some(b)) => a.z_rank <= b.z_rank,
                _ => true,
            }) {
                return;
            }
            let by_start = t.ranges.clone();
            let mut by_rank = t.ranges.clone();
            sort_ranges_by_key(&mut by_rank, true);
            let (Some(fs), Some(le)) = (
                by_start.first().map(|r| r.start),
                by_start.last().map(|r| r.end),
            ) else {
                return;
            };
            if le > hits.len() || fs >= le {
                return;
            }
            let mut reb: Vec<HitRegion> = Vec::with_capacity(le.saturating_sub(fs));
            let mut nr: Vec<HitRange> = Vec::with_capacity(by_start.len());
            let mut cursor = fs;
            for (i, pr) in by_start.iter().enumerate() {
                if pr.start > cursor
                    && let Some(gap) = hits.get(cursor..pr.start)
                {
                    reb.extend_from_slice(gap);
                }
                let ns = fs.saturating_add(reb.len());
                let rk = if let Some(rr) = by_rank.get(i) {
                    if let Some(ch) = hits.get(rr.start..rr.end) {
                        reb.extend_from_slice(ch);
                    }
                    rr.z_rank
                } else {
                    pr.z_rank
                };
                nr.push(HitRange {
                    frame,
                    start: ns,
                    end: fs.saturating_add(reb.len()),
                    z_rank: rk,
                });
                cursor = pr.end;
            }
            if let Some(dst) = hits.get_mut(fs..le)
                && dst.len() == reb.len()
            {
                dst.clone_from_slice(&reb);
            }
            t.ranges = nr;
        });
}
