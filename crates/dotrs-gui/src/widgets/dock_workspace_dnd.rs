//! `DockWorkspace` のレイアウト解決・スプリッタ・タブヘッダ・5 ゾーン DnD 判定ヘルパ群。

use alloc::string::String;
use alloc::vec::Vec;
use core::hash::Hash;

use dotrs_gui_pal::CursorIcon;

use crate::color::{PointPx, RectPx};
use crate::resources::FontSlotId;
use crate::ui::context::Ui;
use crate::ui::input_state::UiMemory;
use crate::ui::types::{ControlId, Sense, UiCmd, derive_scoped_id, mix_hash, rect_contains_point};
use crate::widgets::dock_state::{
    DEFAULT_DOCK_RATIO_BP, DockDropZone, DockLeafId, DockNode, DockState, MAX_DOCK_RATIO_BP,
    MIN_DOCK_RATIO_BP,
};
use crate::widgets::dock_workspace::DockDragPayload;
use crate::widgets::label::{LabelAlignH, render_text_in_rect};
use crate::widgets::split_container::SplitAxis;
use crate::widgets::window_chrome::{clamp_i32_safe, logical_to_px, paint_close_glyph};

const TAG_SPLITTER: u64 = 0x444B_5350_4C54_3031;
const TAG_LEAF_HDR: u64 = 0x444B_4C48_4452_3032;
const MAX_RATIO_BP_U16: u16 = 10_000;

#[derive(Clone, Copy, Default)]
struct SplitDrag {
    active: bool,
    origin_axis: i32,
    origin_first_px: i32,
}

#[derive(Clone, Copy, Default)]
struct LeafHdrDrag {
    press_tab: Option<usize>,
    close_tab: Option<usize>,
    origin_ptr: Option<PointPx>,
    payload_sent: bool,
}

fn sync_split_drag(memory: &mut UiMemory, id: ControlId, set: Option<SplitDrag>) -> SplitDrag {
    memory.bridge.with_state_mut(id, SplitDrag::default, |s| {
        if let Some(v) = set {
            *s = v;
        }
        *s
    })
}
fn sync_hdr_drag(memory: &mut UiMemory, id: ControlId, set: Option<LeafHdrDrag>) -> LeafHdrDrag {
    memory.bridge.with_state_mut(id, LeafHdrDrag::default, |s| {
        if let Some(v) = set {
            *s = v;
        }
        *s
    })
}

#[derive(Clone, Copy)]
pub(crate) struct ComputedSplitter {
    pub(crate) split_id: u64,
    axis: SplitAxis,
    rect: RectPx,
    avail_px: i32,
    first_px: i32,
}

#[derive(Clone, Copy)]
pub(crate) struct ComputedLeaf {
    pub(crate) leaf_id: DockLeafId,
    pub(crate) rect: RectPx,
}

pub(crate) struct HdrCfg {
    pub(crate) ws_id: ControlId,
    pub(crate) bpx: u32,
    pub(crate) dpi: u16,
    pub(crate) closable: bool,
    pub(crate) drag_thr: u64,
    pub(crate) cur_ptr: Option<PointPx>,
    pub(crate) any_press: Option<PointPx>,
    pub(crate) left_press: Option<PointPx>,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct HdrAction {
    pub(crate) activate_idx: Option<usize>,
    pub(crate) close_idx: Option<usize>,
    pub(crate) reorder: Option<(DockLeafId, usize, usize)>,
}

pub(crate) fn run_splitter<C: UiCmd>(
    ui: &mut Ui<C>,
    ws_id: ControlId,
    sp: &ComputedSplitter,
) -> Option<u16> {
    let sid = derive_scoped_id(ws_id.0, mix_hash(TAG_SPLITTER, sp.split_id));
    let is_h = sp.axis == SplitAxis::Horizontal;
    let mut drag = sync_split_drag(ui.memory, sid, None);
    let resp = ui.control_at_rect(
        sid,
        sp.rect,
        Sense::HOVER | Sense::CLICK | Sense::DRAG,
        true,
        |ctx, p| {
            if ctx.is_hovered() || ctx.is_active() || drag.active {
                ctx.set_cursor(if is_h {
                    CursorIcon::ResizeEW
                } else {
                    CursorIcon::ResizeNS
                });
            }
            let bg = if ctx.is_active() || drag.active {
                ctx.theme().accent
            } else if ctx.is_hovered() {
                ctx.theme().accent_hover
            } else {
                ctx.theme().surface
            };
            p.fill_rect(sp.rect, bg);
            p.border_rect(sp.rect, 1, ctx.theme().border);
        },
    );
    let mut next_bp = None;
    if resp.drag_started
        && let Some(pos) = ui.pointer_press_pos_px().or_else(|| ui.pointer_pos_px())
    {
        drag = SplitDrag {
            active: true,
            origin_axis: if is_h { pos.0 } else { pos.1 },
            origin_first_px: sp.first_px,
        };
    }
    if drag.active
        && resp.dragged
        && let Some(pos) = ui.pointer_pos_px()
    {
        let cur = if is_h { pos.0 } else { pos.1 };
        let raw = drag
            .origin_first_px
            .saturating_add(cur.saturating_sub(drag.origin_axis));
        next_bp =
            Some(px_to_ratio_bp(raw, sp.avail_px).clamp(MIN_DOCK_RATIO_BP, MAX_DOCK_RATIO_BP));
    }
    if resp.double_clicked {
        next_bp = Some(DEFAULT_DOCK_RATIO_BP);
        drag.active = false;
    }
    if resp.drag_released || !resp.active {
        drag.active = false;
    }
    sync_split_drag(ui.memory, sid, Some(drag));
    next_bp
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_leaf_header<C: UiCmd>(
    ui: &mut Ui<C>,
    cfg: &HdrCfg,
    leaf_id: DockLeafId,
    hdr_rect: RectPx,
    titles: &[String],
    active_idx: usize,
    is_focused: bool,
) -> HdrAction {
    let tw = tab_cell_width(hdr_rect, titles.len(), cfg.dpi);
    let close_w = logical_to_px(18, cfg.dpi).max(14) as u32;
    let pad = logical_to_px(6, cfg.dpi).max(2) as u32;
    let hdr_id = derive_scoped_id(cfg.ws_id.0, mix_hash(TAG_LEAF_HDR, leaf_id.0));
    let mut hst = sync_hdr_drag(ui.memory, hdr_id, None);

    let hresp = ui.control_at_rect(
        hdr_id,
        hdr_rect,
        Sense::HOVER | Sense::CLICK | Sense::DRAG,
        true,
        |ctx, p| {
            let th = *ctx.theme();
            p.fill_rect(hdr_rect, th.panel_bg);
            let sy = hdr_rect
                .y
                .saturating_add(hdr_rect.height.saturating_sub(cfg.bpx) as i32);
            p.fill_rect(
                RectPx::new(hdr_rect.x, sy, hdr_rect.width, cfg.bpx),
                th.border,
            );
            let hov = ctx.is_hovered().then(|| ctx.pointer_pos_px()).flatten();
            for (i, title) in titles.iter().enumerate() {
                let tr = tab_rect_at(hdr_rect, tw, i);
                let ia = i == active_idx;
                let bg = if ia {
                    th.surface_active
                } else if hov.is_some_and(|hp| rect_contains_point(tr, hp)) {
                    th.surface_hover
                } else {
                    th.surface
                };
                let fg = if ia { th.fg } else { th.fg_muted };
                p.fill_rect(tr, bg);
                if ia {
                    p.fill_rect(
                        RectPx::new(tr.x, tr.y, tr.width, cfg.bpx.saturating_mul(2)),
                        if is_focused {
                            th.accent
                        } else {
                            th.border_strong
                        },
                    );
                }
                p.fill_rect(
                    RectPx::new(
                        tr.x.saturating_add(tr.width.saturating_sub(cfg.bpx) as i32),
                        tr.y,
                        cfg.bpx,
                        tr.height,
                    ),
                    th.border,
                );
                let cr = close_btn_rect(tr, cfg.closable, close_w);
                if let Some(c) = cr {
                    if hov.is_some_and(|hp| rect_contains_point(c, hp)) {
                        p.fill_rect(c, th.danger);
                    }
                    paint_close_glyph(p, c, fg, cfg.bpx);
                }
                let text_w = tr
                    .width
                    .saturating_sub(pad)
                    .saturating_sub(cr.map_or(pad, |r| r.width.saturating_add(4)));
                render_text_in_rect(
                    ctx,
                    p,
                    RectPx::new(tr.x.saturating_add(pad as i32), tr.y, text_w, tr.height),
                    FontSlotId::TIER0,
                    0,
                    title.as_str(),
                    fg,
                    LabelAlignH::Left,
                    false,
                );
            }
            if ctx.is_active()
                && ctx.dragged()
                && !ctx.drag_released()
                && !hst.payload_sent
                && let (Some(idx), Some(org), Some(cp)) =
                    (hst.press_tab, hst.origin_ptr, ctx.pointer_pos_px())
                && past_threshold(org, cp, cfg.drag_thr)
                && idx < titles.len()
            {
                ctx.set_drag_payload(DockDragPayload {
                    workspace_id: cfg.ws_id,
                    source_leaf: leaf_id,
                    tab_index: idx,
                });
                hst.payload_sent = true;
                ctx.request_repaint();
            }
        },
    );

    let mut act = HdrAction::default();
    let hit_idx = |pt: PointPx| hit_tab_index(hdr_rect, tw, titles.len(), pt);
    if hresp.drag_started
        && let Some(pp) = cfg.any_press.or(cfg.cur_ptr)
        && let Some(hi) = hit_idx(pp)
    {
        let on_c = close_btn_rect(tab_rect_at(hdr_rect, tw, hi), cfg.closable, close_w)
            .is_some_and(|c| rect_contains_point(c, pp));
        hst = LeafHdrDrag {
            press_tab: (!on_c).then_some(hi),
            close_tab: on_c.then_some(hi),
            origin_ptr: Some(pp),
            payload_sent: false,
        };
        if !on_c {
            act.activate_idx = Some(hi);
        }
    }
    if cfg.closable
        && cfg.left_press.is_none()
        && !hresp.secondary_clicked
        && hresp.hovered
        && let Some(mp) = cfg.any_press
        && rect_contains_point(hdr_rect, mp)
        && let Some(hi) = hit_idx(mp)
    {
        act.close_idx = Some(hi);
    }
    if hresp.drag_released {
        if let (Some(ci), Some(rp)) = (hst.close_tab, cfg.cur_ptr)
            && close_btn_rect(tab_rect_at(hdr_rect, tw, ci), cfg.closable, close_w)
                .is_some_and(|c| rect_contains_point(c, rp))
        {
            act.close_idx = Some(ci);
        } else if !hst.payload_sent
            && let (Some(from), Some(rp)) = (hst.press_tab, cfg.cur_ptr)
            && let Some(to) = hit_idx(rp)
            && to != from
        {
            act.reorder = Some((leaf_id, from, to));
        }
        hst = LeafHdrDrag::default();
    } else if !hresp.active {
        hst = LeafHdrDrag::default();
    }
    sync_hdr_drag(ui.memory, hdr_id, Some(hst));
    act
}

pub(crate) fn resolve_layout<Pane>(
    node: &DockNode<Pane>,
    rect: RectPx,
    sp_px: i32,
    min_w_px: i32,
    min_h_px: i32,
    splitters: &mut Vec<ComputedSplitter>,
    leaves: &mut Vec<ComputedLeaf>,
) {
    match node {
        DockNode::Leaf { id, .. } => leaves.push(ComputedLeaf { leaf_id: *id, rect }),
        DockNode::Split {
            id,
            axis,
            ratio_bp,
            first,
            second,
        } => {
            let is_h = *axis == SplitAxis::Horizontal;
            let total = (if is_h { rect.width } else { rect.height }).min(i32::MAX as u32) as i32;
            let eff_sp = clamp_i32_safe(sp_px, 0, total);
            let avail = total.saturating_sub(eff_sp);
            let mp = if is_h { min_w_px } else { min_h_px };
            let (lo, hi) = if mp.saturating_mul(2) <= avail {
                (mp, avail.saturating_sub(mp))
            } else {
                (avail / 2, avail / 2)
            };
            let raw = ((avail as i64)
                .saturating_mul((*ratio_bp).min(MAX_RATIO_BP_U16) as i64)
                .saturating_add(5_000)
                / 10_000) as i32;
            let fpx = clamp_i32_safe(raw, lo, hi).max(0);
            let spx = avail.saturating_sub(fpx).max(0);
            let (ox, oy) = (rect.x, rect.y);
            let (r1, sr, r2) = if is_h {
                (
                    RectPx::new(ox, oy, fpx as u32, rect.height),
                    RectPx::new(ox.saturating_add(fpx), oy, eff_sp as u32, rect.height),
                    RectPx::new(
                        ox.saturating_add(fpx).saturating_add(eff_sp),
                        oy,
                        spx as u32,
                        rect.height,
                    ),
                )
            } else {
                (
                    RectPx::new(ox, oy, rect.width, fpx as u32),
                    RectPx::new(ox, oy.saturating_add(fpx), rect.width, eff_sp as u32),
                    RectPx::new(
                        ox,
                        oy.saturating_add(fpx).saturating_add(eff_sp),
                        rect.width,
                        spx as u32,
                    ),
                )
            };
            splitters.push(ComputedSplitter {
                split_id: *id,
                axis: *axis,
                rect: sr,
                avail_px: avail,
                first_px: fpx,
            });
            resolve_layout(first, r1, sp_px, min_w_px, min_h_px, splitters, leaves);
            resolve_layout(second, r2, sp_px, min_w_px, min_h_px, splitters, leaves);
        }
    }
}

pub(crate) fn resolve_title<Pane: Clone + Eq + Hash + Send + Sync + 'static>(
    dock: &mut DockState<Pane>,
    pane: &Pane,
    title_fn: Option<fn(&Pane) -> String>,
) -> String {
    if let Some(f) = title_fn {
        return f(pane);
    }
    if let Some(s) = dock.pane_title(pane) {
        return String::from(s);
    }
    dock.fallback_pane_title(pane)
}

fn tab_cell_width(hdr: RectPx, count: usize, dpi: u16) -> u32 {
    if count == 0 || hdr.is_empty() {
        return 0;
    }
    (hdr.width / (count as u32))
        .min(logical_to_px(180, dpi).max(64) as u32)
        .max(1)
}

fn tab_rect_at(hdr: RectPx, tw: u32, idx: usize) -> RectPx {
    let dx = (tw as i64).saturating_mul(idx as i64).min(i32::MAX as i64) as i32;
    RectPx::new(hdr.x.saturating_add(dx), hdr.y, tw, hdr.height)
}

fn hit_tab_index(hdr: RectPx, tw: u32, count: usize, pt: PointPx) -> Option<usize> {
    if tw == 0 || count == 0 || !rect_contains_point(hdr, pt) {
        return None;
    }
    let rel = (pt.x as i64).saturating_sub(hdr.x as i64);
    if rel < 0 {
        return None;
    }
    let idx = (rel as u64 / tw as u64) as usize;
    (idx < count).then_some(idx)
}

fn close_btn_rect(tab_rect: RectPx, closable: bool, close_w: u32) -> Option<RectPx> {
    if !closable || tab_rect.width < close_w.saturating_mul(2) {
        return None;
    }
    let cw = close_w.min(tab_rect.width);
    Some(RectPx::new(
        tab_rect
            .x
            .saturating_add(tab_rect.width.saturating_sub(cw.saturating_add(2)) as i32),
        tab_rect.y.saturating_add(2),
        cw,
        tab_rect.height.saturating_sub(4),
    ))
}

pub(crate) fn hit_test_drop_zone(rect: RectPx, pos: PointPx) -> DockDropZone {
    let (lw, lh) = (
        rect.width.min(i32::MAX as u32) as i32,
        rect.height.min(i32::MAX as u32) as i32,
    );
    let (bw, bh) = (
        clamp_i32_safe(lw / 4, 18, (lw / 3).max(1)) as i64,
        clamp_i32_safe(lh / 4, 18, (lh / 3).max(1)) as i64,
    );
    let (dl, dr) = (
        (pos.x as i64).saturating_sub(rect.x as i64),
        rect.right().saturating_sub(1).saturating_sub(pos.x as i64),
    );
    let (dt, db) = (
        (pos.y as i64).saturating_sub(rect.y as i64),
        rect.bottom().saturating_sub(1).saturating_sub(pos.y as i64),
    );
    let mut best: Option<(i64, DockDropZone)> = None;
    for (d, b, z) in [
        (dl, bw, DockDropZone::Left),
        (dr, bw, DockDropZone::Right),
        (dt, bh, DockDropZone::Top),
        (db, bh, DockDropZone::Bottom),
    ] {
        if d < b && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, z));
        }
    }
    best.map_or(DockDropZone::Center, |(_, z)| z)
}

pub(crate) fn compute_preview_rect(r: RectPx, zone: DockDropZone) -> RectPx {
    let (hw, hh) = (r.width / 2, r.height / 2);
    match zone {
        DockDropZone::Center => r,
        DockDropZone::Left => RectPx::new(r.x, r.y, hw, r.height),
        DockDropZone::Right => RectPx::new(
            r.x.saturating_add(hw as i32),
            r.y,
            r.width.saturating_sub(hw),
            r.height,
        ),
        DockDropZone::Top => RectPx::new(r.x, r.y, r.width, hh),
        DockDropZone::Bottom => RectPx::new(
            r.x,
            r.y.saturating_add(hh as i32),
            r.width,
            r.height.saturating_sub(hh),
        ),
    }
}

fn px_to_ratio_bp(first_px: i32, avail_px: i32) -> u16 {
    let a = avail_px.max(1) as i64;
    (((first_px as i64)
        .saturating_mul(MAX_RATIO_BP_U16 as i64)
        .saturating_add(a / 2))
        / a)
        .clamp(0, MAX_RATIO_BP_U16 as i64) as u16
}

fn past_threshold(a: PointPx, b: PointPx, thr: u64) -> bool {
    (b.x as i64).saturating_sub(a.x as i64).unsigned_abs() >= thr
        || (b.y as i64).saturating_sub(a.y as i64).unsigned_abs() >= thr
}
