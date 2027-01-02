//! `TabControl` の純整数レイアウト計測・ヒット判定・描画ヘルパ。

use alloc::vec::Vec;
use dotrs_gui_pal::{KeyCode, KeyMod};

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::resources::FontSlotId;
use crate::ui::context::ControlCtx;
use crate::ui::layout::scale_logical_to_px;
use crate::ui::painter::Painter;
use crate::ui::types::{BorderSpec, LayerId, UiCmd, rect_contains_point};
use crate::widgets::label::{LabelAlignH, render_text_in_rect};
use crate::widgets::tab_control::{TabItem, TabStripSide};

#[derive(Clone, Copy)]
pub(crate) struct TabLay {
    pub(crate) x: i32,
    pub(crate) w: u32,
    close: Option<RectPx>,
    dot: Option<RectPx>,
    icon: Option<RectPx>,
    label: RectPx,
}

pub(crate) fn clamp_i32(v: i32, lo: i32, hi: i32) -> i32 {
    if lo >= hi {
        lo
    } else if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

fn off(r: RectPx, dx: i32, dy: i32) -> RectPx {
    RectPx::new(
        r.x.saturating_add(dx),
        r.y.saturating_add(dy),
        r.width,
        r.height,
    )
}

pub(crate) fn past_thr(a: PointPx, b: PointPx, t: u64) -> bool {
    (b.x as i64).saturating_sub(a.x as i64).unsigned_abs() >= t
        || (b.y as i64).saturating_sub(a.y as i64).unsigned_abs() >= t
}

pub(crate) fn on_close(
    lays: &[TabLay],
    tabs: &[TabItem<'_>],
    i: usize,
    vp: RectPx,
    sx: i32,
    pos: PointPx,
) -> bool {
    tabs.get(i).is_some_and(|t| t.enabled && t.closable)
        && lays.get(i).and_then(|l| l.close).is_some_and(|cr| {
            off(cr, vp.x.saturating_sub(sx), vp.y)
                .intersect(&vp)
                .is_some_and(|v| rect_contains_point(v, pos))
        })
}

pub(crate) fn compute_lays<C: UiCmd>(
    ctx: &ControlCtx<'_, C>,
    tabs: &[TabItem<'_>],
    sh: u32,
    font: FontSlotId,
    ppem: u16,
) -> (Vec<TabLay>, u32) {
    let (px, isz, igap) = (
        ctx.scale_px(10).max(4),
        ctx.scale_px(16).max(8),
        ctx.scale_px(4).max(2),
    );
    let (ms, md, cs, cb) = (
        ctx.scale_px(10).max(6),
        ctx.scale_px(6).max(4),
        ctx.scale_px(18).max(12),
        ctx.scale_px(14).max(8),
    );
    let (min_w, max_w, h_i) = (
        ctx.scale_px(56).max(24),
        ctx.scale_px(220).max(56),
        sh.min(i32::MAX as u32) as i32,
    );
    let (mut out, mut xa) = (Vec::with_capacity(tabs.len()), 0i32);
    for it in tabs {
        let tw = ctx
            .measure_text_px(font, ppem, it.label)
            .0
            .min(i32::MAX as u32) as i32;
        let ex = (if it.icon.is_some() {
            isz.saturating_add(igap)
        } else {
            0
        })
        .saturating_add(if it.modified { ms } else { 0 })
        .saturating_add(if it.closable { cs } else { 0 });
        let w = clamp_i32(
            px.saturating_mul(2).saturating_add(tw).saturating_add(ex),
            min_w,
            max_w.max(min_w),
        );
        let (mut lx, mut rx) = (
            xa.saturating_add(px),
            xa.saturating_add(w).saturating_sub(px / 2),
        );
        rx = rx.max(lx);
        let close = it.closable.then(|| {
            rx = rx.saturating_sub(cs).max(lx);
            RectPx::new(
                rx.saturating_add(cs.saturating_sub(cb) / 2),
                h_i.saturating_sub(cb) / 2,
                cb as u32,
                cb as u32,
            )
        });
        let dot = it.modified.then(|| {
            rx = rx.saturating_sub(ms).max(lx);
            RectPx::new(
                rx.saturating_add(ms.saturating_sub(md) / 2),
                h_i.saturating_sub(md) / 2,
                md as u32,
                md as u32,
            )
        });
        let icon = it.icon.map(|_| {
            let r = RectPx::new(lx, h_i.saturating_sub(isz) / 2, isz as u32, isz as u32);
            lx = lx.saturating_add(isz.saturating_add(igap));
            r
        });
        out.push(TabLay {
            x: xa,
            w: w as u32,
            close,
            dot,
            icon,
            label: RectPx::new(lx, 0, rx.saturating_sub(lx).max(0) as u32, sh),
        });
        xa = xa.saturating_add(w);
    }
    (out, xa.max(0) as u32)
}

pub(crate) fn strip_metrics(
    dpi: u16,
    st: RectPx,
    tot: u32,
) -> (RectPx, Option<RectPx>, Option<RectPx>, i32) {
    if tot <= st.width {
        return (st, None, None, 0);
    }
    let bw = (scale_logical_to_px(20, dpi).max(12) as u32).min(st.width / 2);
    let vw = st.width.saturating_sub(bw.saturating_mul(2));
    let lx = st.x.saturating_add(vw as i32);
    (
        RectPx::new(st.x, st.y, vw, st.height),
        Some(RectPx::new(lx, st.y, bw, st.height)),
        Some(RectPx::new(
            lx.saturating_add(bw as i32),
            st.y,
            bw,
            st.height,
        )),
        tot.saturating_sub(vw).min(i32::MAX as u32) as i32,
    )
}

pub(crate) fn hit_tab(lays: &[TabLay], vp: RectPx, sx: i32, pos: PointPx) -> Option<usize> {
    if !rect_contains_point(vp, pos) {
        return None;
    }
    let bx = vp.x.saturating_sub(sx);
    lays.iter().enumerate().find_map(|(i, l)| {
        RectPx::new(bx.saturating_add(l.x), vp.y, l.w, vp.height)
            .intersect(&vp)
            .filter(|v| rect_contains_point(*v, pos))
            .map(|_| i)
    })
}

pub(crate) fn drop_target(
    lays: &[TabLay],
    vp: RectPx,
    sx: i32,
    px: i32,
    from: usize,
) -> (usize, i32) {
    let bx = vp.x.saturating_sub(sx);
    let slot = lays
        .iter()
        .position(|l| px < bx.saturating_add(l.x).saturating_add((l.w / 2) as i32))
        .unwrap_or(lays.len());
    let tgt = (if slot > from {
        slot.saturating_sub(1)
    } else {
        slot
    })
    .min(lays.len().saturating_sub(1));
    let gx = lays
        .get(slot)
        .map(|l| bx.saturating_add(l.x))
        .or_else(|| {
            lays.last()
                .map(|l| bx.saturating_add(l.x).saturating_add(l.w as i32))
        })
        .unwrap_or(vp.x);
    (
        tgt,
        clamp_i32(
            gx,
            vp.x,
            vp.right().clamp(i32::MIN as i64, i32::MAX as i64) as i32,
        ),
    )
}

pub(crate) fn kb_target(
    keys: &[(KeyCode, KeyMod, bool)],
    tabs: &[TabItem<'_>],
    cur: usize,
) -> Option<usize> {
    let mut out = None;
    for &(k, m, consumed) in keys {
        if consumed || m.contains(KeyMod::CTRL) || m.contains(KeyMod::ALT) {
            continue;
        }
        match k {
            KeyCode::Left => {
                out = (0..cur)
                    .rev()
                    .find(|&i| tabs.get(i).is_some_and(|t| t.enabled))
            }
            KeyCode::Right => {
                out = (cur.saturating_add(1)..tabs.len())
                    .find(|&i| tabs.get(i).is_some_and(|t| t.enabled))
            }
            KeyCode::Home => out = tabs.iter().position(|t| t.enabled),
            KeyCode::End => out = tabs.iter().rposition(|t| t.enabled),
            _ => {}
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_strip<C: UiCmd>(
    ctx: &ControlCtx<'_, C>,
    p: &mut Painter<'_>,
    strip: RectPx,
    vp: RectPx,
    sb: (Option<RectPx>, Option<RectPx>, i32),
    tabs: &[TabItem<'_>],
    lays: &[TabLay],
    act: usize,
    sx: i32,
    cfg: (TabStripSide, FontSlotId, u16, bool, bool),
    guide: Option<(i32, i32)>,
) {
    let (side, font, ppem, en, bar_only) = cfg;
    let th = *ctx.theme();
    let (bw, ah, bx) = (
        ctx.scale_px(th.border_width_logical as i32).max(1) as u32,
        ctx.scale_px(2).max(2) as u32,
        vp.x.saturating_sub(sx),
    );
    let hov = ctx.is_hovered().then(|| ctx.pointer_pos_px()).flatten();
    p.fill_rect(strip, th.window_bg);
    let sy = if side == TabStripSide::Top {
        strip
            .y
            .saturating_add(strip.height.saturating_sub(bw) as i32)
    } else {
        strip.y
    };
    p.fill_rect(RectPx::new(strip.x, sy, strip.width, bw), th.border);
    p.with_clip(vp, |vp_p| {
        for (i, it) in tabs.iter().enumerate() {
            let Some(l) = lays.get(i) else { continue };
            let tr = RectPx::new(bx.saturating_add(l.x), vp.y, l.w, vp.height);
            let (ia, te) = (i == act, en && it.enabled);
            let bg = if ia {
                if bar_only {
                    th.surface_active
                } else {
                    th.panel_bg
                }
            } else if !te {
                th.surface_disabled
            } else if hov.is_some_and(|h| rect_contains_point(tr, h)) {
                th.surface_hover
            } else {
                th.surface
            };
            vp_p.fill_rect(tr, bg);
            vp_p.fill_rect(
                RectPx::new(
                    tr.x.saturating_add(tr.width.saturating_sub(bw) as i32),
                    tr.y,
                    bw,
                    tr.height,
                ),
                th.border,
            );
            if ia {
                let ay = if side == TabStripSide::Top {
                    tr.y
                } else {
                    tr.y.saturating_add(tr.height.saturating_sub(ah) as i32)
                };
                vp_p.fill_rect(
                    RectPx::new(tr.x, ay, tr.width, ah),
                    if te { th.accent } else { th.border_strong },
                );
                if ctx.has_focus() && en {
                    vp_p.border_rect(tr, 1, th.focus_ring);
                }
            }
            if let (Some(ir), Some(img)) = (l.icon, it.icon) {
                vp_p.image(
                    off(ir, bx, vp.y),
                    img,
                    None,
                    if te {
                        ColorBgra8::WHITE
                    } else {
                        th.fg_disabled
                    },
                    true,
                );
            }
            let fg = if !te {
                th.fg_disabled
            } else if ia {
                th.fg
            } else {
                th.fg_muted
            };
            render_text_in_rect(
                ctx,
                vp_p,
                off(l.label, bx, vp.y),
                font,
                ppem,
                it.label,
                fg,
                LabelAlignH::Left,
                false,
            );
            if let Some(dr) = l.dot {
                let mr = off(dr, bx, vp.y);
                vp_p.rounded_rect(
                    mr,
                    (mr.width.min(mr.height) / 2).min(u16::MAX as u32) as u16,
                    if te { th.accent } else { th.fg_disabled },
                    BorderSpec::NONE,
                );
            }
            if let Some(cr_r) = l.close {
                let cr = off(cr_r, bx, vp.y);
                let ch = te && hov.is_some_and(|h| rect_contains_point(cr, h));
                if ch {
                    vp_p.rounded_rect(
                        cr,
                        ctx.scale_px(th.corner_radius_logical as i32).clamp(1, 4) as u16,
                        th.surface_active,
                        BorderSpec::NONE,
                    );
                }
                let ins = (cr.width / 4).max(2) as i32;
                let (x0, y0, x1, y1) = (
                    cr.x.saturating_add(ins),
                    cr.y.saturating_add(ins),
                    cr.x.saturating_add(cr.width as i32)
                        .saturating_sub(ins.saturating_add(1)),
                    cr.y.saturating_add(cr.height as i32)
                        .saturating_sub(ins.saturating_add(1)),
                );
                let (xc, lw) = (if ch { th.fg } else { fg }, ctx.scale_px(1).max(2) as u32);
                vp_p.line(PointPx::new(x0, y0), PointPx::new(x1, y1), lw, xc);
                vp_p.line(PointPx::new(x1, y0), PointPx::new(x0, y1), lw, xc);
            }
        }
    });
    for (btn, left, btn_en) in [(sb.0, true, sx > 0 && en), (sb.1, false, sx < sb.2 && en)] {
        if let Some(r) = btn {
            p.fill_rect(
                r,
                if btn_en && hov.is_some_and(|h| rect_contains_point(r, h)) {
                    th.surface_hover
                } else {
                    th.surface
                },
            );
            p.border_rect(r, 1, th.border);
            let (cx, cy, h) = (
                r.x.saturating_add((r.width / 2) as i32),
                r.y.saturating_add((r.height / 2) as i32),
                ctx.scale_px(4).max(3),
            );
            let dx = if left { -(h / 2) } else { h / 2 };
            p.fill_triangle(
                PointPx::new(cx.saturating_add(dx), cy),
                PointPx::new(cx.saturating_sub(dx), cy.saturating_sub(h)),
                PointPx::new(cx.saturating_sub(dx), cy.saturating_add(h)),
                if btn_en { th.fg } else { th.fg_disabled },
            );
        }
    }
    if let Some((gx, px)) = guide {
        let (gw, ghost_w) = (
            ctx.scale_px(2).clamp(2, 4) as u32,
            ctx.scale_px(72).max(24) as u32,
        );
        let gxc = clamp_i32(
            gx,
            strip.x,
            strip
                .right()
                .saturating_sub(gw as i64)
                .clamp(i32::MIN as i64, i32::MAX as i64) as i32,
        );
        let ghost = RectPx::new(
            px.saturating_sub((ghost_w / 2) as i32),
            strip.y.saturating_add(1),
            ghost_w,
            strip.height.saturating_sub(2),
        );
        p.with_layer(LayerId::Overlay, |ov| {
            ov.rounded_rect(
                ghost,
                2,
                th.overlay_preview_fill,
                BorderSpec::px(1, th.overlay_preview_border),
            );
            ov.fill_rect(RectPx::new(gxc, strip.y, gw, strip.height), th.accent);
        });
    }
}
