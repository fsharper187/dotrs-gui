//! `MdiWorkspace` 用の配置計画・最小化タイル・下部連動タブバー描画ヘルパ（非ジェネリック）。

use alloc::vec::Vec;

use crate::color::{PointPx, RectPx};
use crate::resources::FontSlotId;
use crate::ui::context::Ui;
use crate::ui::input_state::UiMemory;
use crate::ui::types::{ControlId, ControlResponse, Sense, UiCmd, rect_contains_point};
use crate::widgets::label::{LabelAlignH, render_text_in_rect};
use crate::widgets::mdi_state::MdiWindowMode;
use crate::widgets::mdi_workspace::{MdiView, PendingAct};
use crate::widgets::window_chrome::{derive_chrome_id, logical_to_px, paint_close_glyph};

const TAG_MIN_TILE: u64 = 0x4D44_4D54_3035;
const TAG_TAB_ITEM: u64 = 0x4D44_5442_3036;

#[derive(Clone, Copy)]
pub(crate) struct WindowPlan {
    pub(crate) entry_idx: usize,
    pub(crate) win_cid: ControlId,
    pub(crate) outer: RectPx,
    pub(crate) clipped: RectPx,
    pub(crate) mode: MdiWindowMode,
    pub(crate) culled: bool,
}

pub(crate) struct PlanSet {
    pub(crate) plans: Vec<WindowPlan>,
    pub(crate) max_idx: Option<usize>,
    pub(crate) culled_count: usize,
}

pub(crate) fn build_plans(views: &[MdiView<'_>], canvas: RectPx, dpi: u16) -> PlanSet {
    let max_idx = views
        .iter()
        .rposition(|v| v.mode == MdiWindowMode::Maximized);
    let mut plans = Vec::with_capacity(views.len());
    for v in views {
        let (outer, clipped) = match v.mode {
            MdiWindowMode::Maximized if max_idx == Some(v.entry_idx) => (canvas, canvas),
            MdiWindowMode::Minimized => (RectPx::default(), RectPx::default()),
            _ => {
                let o = RectPx::new(
                    canvas.x.saturating_add(logical_to_px(v.x_logical, dpi)),
                    canvas.y.saturating_add(logical_to_px(v.y_logical, dpi)),
                    logical_to_px(v.w_logical.max(1), dpi).max(1) as u32,
                    logical_to_px(v.h_logical.max(1), dpi).max(1) as u32,
                );
                (o, o.intersect(&canvas).unwrap_or_default())
            }
        };
        plans.push(WindowPlan {
            entry_idx: v.entry_idx,
            win_cid: v.win_cid,
            outer,
            clipped,
            mode: v.mode,
            culled: false,
        });
    }
    let mut culled_count = 0usize;
    for i in 0..plans.len() {
        let Some(pi) = plans.get(i).copied() else {
            continue;
        };
        if pi.mode == MdiWindowMode::Minimized {
            continue;
        }
        let occ = if let Some(mi) = max_idx {
            i != mi || pi.clipped.is_empty()
        } else {
            pi.clipped.is_empty()
                || plans.iter().skip(i.saturating_add(1)).any(|pj| {
                    pj.mode != MdiWindowMode::Minimized
                        && !pj.clipped.is_empty()
                        && pj.clipped.contains_rect(&pi.clipped)
                })
        };
        if occ {
            if let Some(s) = plans.get_mut(i) {
                s.culled = true;
            }
            culled_count = culled_count.saturating_add(1);
        }
    }
    PlanSet {
        plans,
        max_idx,
        culled_count,
    }
}

fn sync_tab_order(
    memory: &mut UiMemory,
    ws_id: ControlId,
    views: &[MdiView<'_>],
) -> Vec<ControlId> {
    memory
        .bridge
        .with_state_mut(ws_id, Vec::<ControlId>::new, |o| {
            o.retain(|c| views.iter().any(|v| v.win_cid == *c));
            for v in views {
                if !o.contains(&v.win_cid) {
                    o.push(v.win_cid);
                }
            }
            o.clone()
        })
}

#[allow(clippy::too_many_arguments)]
fn paint_bar_cell<C: UiCmd>(
    ui: &mut Ui<C>,
    id: ControlId,
    tr: RectPx,
    cr: Option<RectPx>,
    text_r: RectPx,
    title: &str,
    bpx: u32,
    is_tab: bool,
    is_act: bool,
    cur_ptr: Option<PointPx>,
) -> ControlResponse {
    ui.control_at_rect(id, tr, Sense::HOVER | Sense::CLICK, true, |ctx, p| {
        let thm = *ctx.theme();
        let bg = if is_act {
            thm.surface_active
        } else if ctx.is_hovered() {
            thm.surface_hover
        } else {
            thm.surface
        };
        let fg = if !is_tab || is_act {
            thm.fg
        } else {
            thm.fg_muted
        };
        p.fill_rect(tr, bg);
        if is_tab {
            if is_act {
                p.fill_rect(
                    RectPx::new(tr.x, tr.y, tr.width, bpx.saturating_mul(2)),
                    thm.accent,
                );
            }
            p.fill_rect(
                RectPx::new(
                    tr.x.saturating_add(tr.width.saturating_sub(bpx) as i32),
                    tr.y,
                    bpx,
                    tr.height,
                ),
                thm.border,
            );
        } else {
            p.border_rect(tr, bpx, thm.border_strong);
        }
        if let Some(c) = cr {
            if ctx.is_hovered() && cur_ptr.is_some_and(|pt| rect_contains_point(c, pt)) {
                p.fill_rect(c, thm.danger);
            }
            paint_close_glyph(p, c, fg, bpx);
        }
        render_text_in_rect(
            ctx,
            p,
            text_r,
            FontSlotId::TIER0,
            0,
            title,
            fg,
            LabelAlignH::Left,
            false,
        );
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_min_tiles<C: UiCmd>(
    ui: &mut Ui<C>,
    views: &[MdiView<'_>],
    canvas: RectPx,
    bpx: u32,
    dpi: u16,
    cur_ptr: Option<PointPx>,
    actions: &mut Vec<PendingAct>,
) {
    let (tw, th, gap, pad) = (
        logical_to_px(160, dpi).max(80) as u32,
        logical_to_px(24, dpi).max(18) as u32,
        logical_to_px(4, dpi).max(2) as u32,
        logical_to_px(6, dpi).max(2) as u32,
    );
    let (mut tx, mut ty) = (
        canvas.x.saturating_add(gap as i32),
        canvas
            .y
            .saturating_add(canvas.height.saturating_sub(th.saturating_add(gap)) as i32),
    );
    for v in views.iter().filter(|v| v.mode == MdiWindowMode::Minimized) {
        let ew = tw.min(canvas.width.saturating_sub(gap.saturating_mul(2)));
        if (tx as i64).saturating_add(ew as i64) > canvas.right()
            && tx > canvas.x.saturating_add(gap as i32)
        {
            tx = canvas.x.saturating_add(gap as i32);
            ty = ty.saturating_sub(th.saturating_add(gap) as i32);
        }
        if ty < canvas.y {
            break;
        }
        let tr = RectPx::new(tx, ty, ew, th);
        tx = tx.saturating_add(ew.saturating_add(gap) as i32);
        let cr = v.closable.then(|| {
            let cw = th.min(tr.width / 2);
            RectPx::new(
                tr.x.saturating_add(tr.width.saturating_sub(cw) as i32),
                tr.y,
                cw,
                tr.height,
            )
        });
        let text_r = RectPx::new(
            tr.x.saturating_add(pad as i32),
            tr.y,
            tr.width
                .saturating_sub(cr.map_or(0, |r| r.width))
                .saturating_sub(pad),
            tr.height,
        );
        let resp = paint_bar_cell(
            ui,
            derive_chrome_id(v.win_cid, TAG_MIN_TILE),
            tr,
            cr,
            text_r,
            v.title,
            bpx,
            false,
            false,
            cur_ptr,
        );
        if resp.clicked {
            let on_c = cr.is_some_and(|c| cur_ptr.is_some_and(|pt| rect_contains_point(c, pt)));
            actions.push(if on_c && v.closable {
                PendingAct::Close(v.entry_idx)
            } else {
                PendingAct::Restore(v.entry_idx)
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_tabs<C: UiCmd>(
    ui: &mut Ui<C>,
    ws_id: ControlId,
    strip: RectPx,
    views: &[MdiView<'_>],
    active_idx: Option<usize>,
    bpx: u32,
    dpi: u16,
    cur_ptr: Option<PointPx>,
    any_press: Option<PointPx>,
    left_press: Option<PointPx>,
    actions: &mut Vec<PendingAct>,
) {
    let theme = *ui.theme();
    ui.paint(|p| {
        p.fill_rect(strip, theme.panel_bg);
        p.fill_rect(
            RectPx::new(strip.x, strip.y, strip.width, bpx),
            theme.border,
        );
    });
    if views.is_empty() {
        return;
    }
    let order = sync_tab_order(ui.memory, ws_id, views);
    let tw = (strip.width / (order.len().max(1) as u32))
        .min(logical_to_px(160, dpi).max(64) as u32)
        .max(1);
    let (pad, cw, min_close_w) = (
        logical_to_px(6, dpi).max(2) as u32,
        logical_to_px(18, dpi).max(14) as u32,
        logical_to_px(40, dpi).max(24) as u32,
    );
    let mut tx = strip.x;
    for cid in order {
        let Some(v) = views.iter().find(|v| v.win_cid == cid) else {
            continue;
        };
        let tr = RectPx::new(
            tx,
            strip.y.saturating_add(bpx as i32),
            tw,
            strip.height.saturating_sub(bpx),
        );
        tx = tx.saturating_add(tw as i32);
        let is_act = active_idx == Some(v.entry_idx);
        let cr = (v.closable && tr.width >= min_close_w).then(|| {
            RectPx::new(
                tr.x.saturating_add(tr.width.saturating_sub(cw.saturating_add(2)) as i32),
                tr.y.saturating_add(2),
                cw,
                tr.height.saturating_sub(4),
            )
        });
        let text_r = RectPx::new(
            tr.x.saturating_add(pad as i32),
            tr.y,
            tr.width
                .saturating_sub(pad)
                .saturating_sub(cr.map_or(pad, |r| r.width.saturating_add(4))),
            tr.height,
        );
        let resp = paint_bar_cell(
            ui,
            derive_chrome_id(cid, TAG_TAB_ITEM),
            tr,
            cr,
            text_r,
            v.title,
            bpx,
            true,
            is_act,
            cur_ptr,
        );
        let mid_click = any_press.is_some_and(|pp| rect_contains_point(tr, pp))
            && left_press.is_none()
            && !resp.secondary_clicked
            && resp.hovered;
        if v.closable && mid_click {
            actions.push(PendingAct::Close(v.entry_idx));
        } else if resp.clicked {
            let on_c = cr.is_some_and(|c| cur_ptr.is_some_and(|pt| rect_contains_point(c, pt)));
            actions.push(if on_c && v.closable {
                PendingAct::Close(v.entry_idx)
            } else {
                PendingAct::Restore(v.entry_idx)
            });
        }
    }
}
