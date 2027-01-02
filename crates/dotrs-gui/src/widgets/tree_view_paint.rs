//! `TreeView` 向けの非ジェネリック幾何・スクロールバー・結線・シェブロン描画ヘルパ。

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::ui::layout::scale_logical_to_px;
use crate::ui::painter::Painter;
use crate::ui::types::{BorderSpec, rect_contains_point};
use crate::widgets::tree_view_core::{
    MAX_TREE_DEPTH, TreeCoreConfig, TreeCoreInput, TreeCoreOutcome, TreePaintHooks,
    TreePersistState, TreeScanSummary, VisibleTreeRow,
};

#[derive(Clone, Copy)]
pub(crate) struct Geom {
    pub(crate) inner: RectPx,
    pub(crate) rows_vp: RectPx,
    pub(crate) sb: RectPx,
    pub(crate) row_h: i32,
    pub(crate) indent_w: i32,
    pub(crate) dpi: u16,
    pub(crate) has_sb: bool,
}

impl Geom {
    pub(crate) fn new(cfg: &TreeCoreConfig, total: usize) -> Self {
        let d = cfg.dpi_scale_q8_8;
        let inner = if cfg.rect.width > 2 && cfg.rect.height > 2 {
            RectPx::new(
                cfg.rect.x.saturating_add(1),
                cfg.rect.y.saturating_add(1),
                cfg.rect.width - 2,
                cfg.rect.height - 2,
            )
        } else {
            RectPx::new(cfg.rect.x, cfg.rect.y, 0, 0)
        };
        let row_h = scale_logical_to_px(cfg.row_height_logical.min(i32::MAX as u32) as i32, d)
            .max((cfg.line_height_px as i32).saturating_add(4))
            .max(14);
        let indent_w =
            scale_logical_to_px(cfg.indent_logical.min(i32::MAX as u32) as i32, d).max(10);
        let sb_w = scale_logical_to_px(cfg.theme.scrollbar_thickness_logical, d).max(8);
        let has_sb = max_sc(total, row_h, inner.height as i32) > 0
            && inner.width as i32 > sb_w.saturating_mul(2);
        let (rows_vp, sb) = if has_sb {
            let rw = inner.width.saturating_sub(sb_w as u32);
            (
                RectPx::new(inner.x, inner.y, rw, inner.height),
                RectPx::new(
                    inner.x.saturating_add(rw as i32),
                    inner.y,
                    sb_w as u32,
                    inner.height,
                ),
            )
        } else {
            (inner, RectPx::new(inner.x, inner.y, 0, 0))
        };
        Self {
            inner,
            rows_vp,
            sb,
            row_h,
            indent_w,
            dpi: d,
            has_sb,
        }
    }

    pub(crate) fn sx(&self, l: i32, m: i32) -> i32 {
        scale_logical_to_px(l, self.dpi).max(m)
    }

    pub(crate) fn node_x(&self, depth: u16) -> i32 {
        self.inner
            .x
            .saturating_add(self.sx(4, 2))
            .saturating_add((depth.min(62) as i32).saturating_mul(self.indent_w))
    }

    pub(crate) fn max_scroll(&self, total: usize) -> i32 {
        max_sc(total, self.row_h, self.inner.height as i32)
    }

    pub(crate) fn thumb(&self, total: usize, sc: i32) -> (i32, i32, i32) {
        calc_thumb(
            self.sb.height as i32,
            (total as i64).saturating_mul(self.row_h as i64),
            self.inner.height as i64,
            sc,
            self.sx(20, 8),
        )
    }
}

pub(crate) fn handle_sb(
    inp: &TreeCoreInput<'_>,
    st: &mut TreePersistState,
    g: &Geom,
    (t_len, travel, t_pos): (i32, i32, i32),
    msc: i32,
    sc: &mut i32,
    out: &mut TreeCoreOutcome,
) -> bool {
    if !g.has_sb || msc <= 0 {
        st.dragging_scrollbar = false;
        return false;
    }
    let press_pos = match inp.press_pos_px {
        Some(p) => Some(p),
        None => inp.pointer_pos_px,
    };
    let mut was_sb = false;
    if inp.pointer_pressed
        && let Some(p) = press_pos
        && rect_contains_point(g.sb, p)
    {
        was_sb = true;
        out.request_focus = true;
        out.request_repaint = true;
        let rel = p.y.saturating_sub(g.sb.y);
        if rel >= t_pos && rel < t_pos.saturating_add(t_len) {
            st.dragging_scrollbar = true;
            st.drag_grab_offset_px = rel.saturating_sub(t_pos);
        } else {
            st.dragging_scrollbar = false;
            let page = (g.inner.height as i32).max(g.row_h);
            *sc = if rel < t_pos {
                sc.saturating_sub(page).max(0)
            } else {
                sc.saturating_add(page).min(msc)
            };
        }
    }
    if st.dragging_scrollbar && inp.is_active {
        was_sb = true;
        if let Some(p) = inp.pointer_pos_px
            && travel > 0
        {
            let nt =
                p.y.saturating_sub(g.sb.y)
                    .saturating_sub(st.drag_grab_offset_px)
                    .clamp(0, travel);
            let num = (nt as i64)
                .saturating_mul(msc as i64)
                .saturating_add((travel as i64) / 2);
            let next = (num / (travel as i64)).clamp(0, msc as i64) as i32;
            if next != *sc {
                *sc = next;
                out.request_repaint = true;
            }
        }
    } else if inp.clicked
        && inp
            .pointer_pos_px
            .is_some_and(|p| rect_contains_point(g.sb, p))
    {
        was_sb = true;
    }
    if inp.drag_released || !inp.is_active {
        was_sb |= st.dragging_scrollbar;
        st.dragging_scrollbar = false;
    }
    was_sb
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_frame(
    cfg: &TreeCoreConfig,
    inp: &TreeCoreInput<'_>,
    g: &Geom,
    sum: &TreeScanSummary,
    hov: Option<usize>,
    sc: i32,
    st: &TreePersistState,
    vis: &[VisibleTreeRow<'_>],
    painter: &mut Painter<'_>,
    hooks: &mut TreePaintHooks<'_>,
) {
    let (th, en, pt) = (&cfg.theme, cfg.effective_enabled, PointPx::new);
    let base_bg = if en {
        th.window_bg
    } else {
        th.surface_disabled
    };
    painter.fill_rect(cfg.rect, base_bg);
    painter.border_rect(
        cfg.rect,
        1,
        if en && inp.has_focus {
            th.focus_ring
        } else {
            th.border
        },
    );
    if g.rows_vp.is_empty() {
        return;
    }
    let sel_bg = if en {
        ColorBgra8::blend_over_premul(th.selection_bg, base_bg)
    } else {
        th.surface_active
    };
    let (pad_r, text_gap, b_px, b_gap) = (g.sx(6, 2), g.sx(4, 2), g.sx(5, 2), g.sx(6, 2));
    painter.with_clip(g.rows_vp, |p| {
        for row in vis {
            let yi = (row.row_index as i64)
                .saturating_mul(g.row_h as i64)
                .saturating_sub(sc as i64);
            let ry = g
                .inner
                .y
                .saturating_add(yi.clamp(i32::MIN as i64, i32::MAX as i64) as i32);
            let rr = RectPx::new(g.rows_vp.x, ry, g.rows_vp.width, g.row_h as u32);
            let (is_sel, is_hov) = (
                sum.selected_row == Some(row.row_index),
                hov == Some(row.row_index) && row.node_enabled,
            );
            let row_bg = if is_sel {
                p.fill_rect(rr, sel_bg);
                p.fill_rect(
                    RectPx::new(rr.x, ry, 3u32.min(rr.width), rr.height),
                    if en { th.accent } else { th.fg_disabled },
                );
                if inp.has_focus && en {
                    p.border_rect(rr, 1, th.focus_ring);
                }
                sel_bg
            } else if is_hov {
                p.fill_rect(rr, th.surface_hover);
                th.surface_hover
            } else {
                base_bg
            };
            let ed = (row.depth as usize).min(MAX_TREE_DEPTH - 1);
            let nx = g.node_x(ed as u16);
            let (my, rb) = (ry.saturating_add(g.row_h / 2), ry.saturating_add(g.row_h));
            if cfg.show_guide_lines && ed > 0 {
                let cc = ed.saturating_sub(1);
                for col in 0..cc {
                    if (row.ancestor_mask & (1u64 << col)) != 0 {
                        let cx = g.node_x(col as u16).saturating_add(g.indent_w / 2);
                        p.line(pt(cx, ry), pt(cx, rb), 1, th.border);
                    }
                }
                let cx = g.node_x(cc as u16).saturating_add(g.indent_w / 2);
                p.line(
                    pt(cx, ry),
                    pt(cx, if row.has_next_sibling { rb } else { my }),
                    1,
                    th.border,
                );
                p.line(
                    pt(cx, my),
                    pt(nx.saturating_sub(2).max(cx), my),
                    1,
                    th.border,
                );
            }
            if row.is_branch {
                let (cx, h) = (
                    nx.saturating_add(g.indent_w / 2),
                    (g.indent_w / 4).clamp(3, 6),
                );
                let hf = h / 2;
                let cc = if !en || !row.node_enabled {
                    th.fg_disabled
                } else if is_sel || is_hov {
                    th.fg
                } else {
                    th.fg_muted
                };
                let (p0, p1, p2) = if row.is_expanded {
                    (
                        pt(cx.saturating_sub(h), my.saturating_sub(hf)),
                        pt(cx.saturating_add(h), my.saturating_sub(hf)),
                        pt(cx, my.saturating_add(h - hf)),
                    )
                } else {
                    (
                        pt(cx.saturating_sub(hf), my.saturating_sub(h)),
                        pt(cx.saturating_add(h - hf), my),
                        pt(cx.saturating_sub(hf), my.saturating_add(h)),
                    )
                };
                p.fill_triangle(p0, p1, p2, cc);
            }
            let tx = nx.saturating_add(g.indent_w).saturating_add(text_gap);
            let mut lr = (g.rows_vp.right().clamp(i32::MIN as i64, i32::MAX as i64) as i32)
                .saturating_sub(pad_r);
            if let Some(badge) = row.badge
                && !badge.is_empty()
            {
                let bw = (hooks.measure_width_px)(badge);
                let pw = bw.saturating_add((b_px as u32).saturating_mul(2));
                let ph = (cfg.line_height_px as u32)
                    .saturating_add(2)
                    .min(g.row_h.saturating_sub(4).max(1) as u32);
                let px = lr.saturating_sub(pw.min(i32::MAX as u32) as i32);
                if px > tx.saturating_add(12) {
                    let py = ry.saturating_add(g.row_h.saturating_sub(ph as i32).max(0) / 2);
                    let re = en && row.node_enabled;
                    let pb = if re {
                        ColorBgra8::blend_over_premul(th.surface_active, row_bg)
                    } else {
                        th.surface_disabled
                    };
                    p.rounded_rect(RectPx::new(px, py, pw, ph), 3, pb, BorderSpec::NONE);
                    (hooks.draw_text)(
                        p,
                        RectPx::new(px.saturating_add(b_px), py, bw, ph),
                        badge,
                        if re { th.fg_muted } else { th.fg_disabled },
                    );
                    lr = px.saturating_sub(b_gap);
                }
            }
            let lw = lr.saturating_sub(tx).max(0) as u32;
            if lw > 0 && !row.label.is_empty() {
                let fg = if !en || !row.node_enabled {
                    th.fg_disabled
                } else if let Some(c) = row.fg_override {
                    c
                } else {
                    th.fg
                };
                (hooks.draw_text)(p, RectPx::new(tx, ry, lw, g.row_h as u32), row.label, fg);
            }
        }
    });
    if g.has_sb && !g.sb.is_empty() {
        let (t_len, _, t_pos) = g.thumb(sum.total_visible_nodes, sc);
        painter.fill_rect(g.sb, th.panel_bg);
        painter.line(
            pt(g.sb.x, g.sb.y),
            pt(g.sb.x, g.sb.bottom().saturating_sub(1) as i32),
            1,
            th.border,
        );
        let pad = 2u32.min(g.sb.width / 2);
        let tr = RectPx::new(
            g.sb.x.saturating_add(pad as i32),
            g.sb.y.saturating_add(t_pos),
            g.sb.width.saturating_sub(pad.saturating_mul(2)),
            t_len.max(0) as u32,
        );
        if !tr.is_empty() {
            let hov_sb = inp
                .pointer_pos_px
                .is_some_and(|p| rect_contains_point(g.sb, p));
            let fill = if !en {
                th.surface_disabled
            } else if st.dragging_scrollbar {
                th.accent
            } else if hov_sb {
                th.border_strong
            } else {
                th.surface_active
            };
            painter.rounded_rect(
                tr,
                (tr.width.min(tr.height) / 2).min(u16::MAX as u32) as u16,
                fill,
                BorderSpec::NONE,
            );
        }
    }
}

pub(crate) fn hit_row(py: i32, iy: i32, sc: i32, rh: i32) -> usize {
    if rh <= 0 {
        return 0;
    }
    ((py as i64)
        .saturating_sub(iy as i64)
        .saturating_add(sc.max(0) as i64)
        .max(0)
        / rh as i64) as usize
}

pub(crate) fn max_sc(total: usize, rh: i32, vp_h: i32) -> i32 {
    (total as i64)
        .saturating_mul(rh.max(0) as i64)
        .saturating_sub(vp_h.max(0) as i64)
        .clamp(0, i32::MAX as i64) as i32
}

pub(crate) fn ensure_visible(row: usize, rh: i32, vp_h: i32, msc: i32, sc: &mut i32) {
    if rh <= 0 || vp_h <= 0 {
        return;
    }
    let (top, cur) = ((row as i64).saturating_mul(rh as i64), *sc as i64);
    let bot = top.saturating_add(rh as i64);
    let next = if top < cur {
        top
    } else if bot > cur.saturating_add(vp_h as i64) {
        bot.saturating_sub(vp_h as i64)
    } else {
        cur
    };
    *sc = next.clamp(0, msc as i64) as i32;
}

pub(crate) fn calc_thumb(
    track: i32,
    total_h: i64,
    vp_h: i64,
    sc: i32,
    min_t: i32,
) -> (i32, i32, i32) {
    let msc = total_h.saturating_sub(vp_h).max(0);
    if msc == 0 || track <= 0 || total_h <= 0 || vp_h <= 0 {
        return (track.max(0), 0, 0);
    }
    let p = ((track as i64).saturating_mul(vp_h.min(i32::MAX as i64)) / total_h.max(1))
        .clamp(0, track as i64) as i32;
    let t_len = p.clamp(min_t.min(track), track);
    let travel = track.saturating_sub(t_len).max(0);
    let t_pos = if travel > 0 {
        let clamped_sc = (sc.max(0) as i64).min(msc);
        let num = clamped_sc
            .saturating_mul(travel as i64)
            .saturating_add(msc / 2);
        (num / msc).clamp(0, travel as i64) as i32
    } else {
        0
    };
    (t_len, travel, t_pos)
}
