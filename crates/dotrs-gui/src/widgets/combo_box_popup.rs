//! `ComboBox` のドロップダウンポップアップ・スクロールバー・キーボード操作ヘルパ。

use dotrs_gui_pal::{CursorIcon, KeyCode, KeyMod};

use crate::{
    color::RectPx,
    ui::{
        context::Ui,
        popup_overlay::place_dropdown_rect,
        types::{BorderSpec, ControlId, Sense, UiCmd},
    },
    widgets::{
        combo_box::{ComboCfg, ComboDataSource, ComboState},
        label::{
            LabelAlignH, fnv1a_64_extend, fnv1a_64_tagged, render_text_in_rect, scoped_hash_id,
        },
    },
};

const NAV_KEYS: [KeyCode; 6] = [
    KeyCode::Down,
    KeyCode::Up,
    KeyCode::PageDown,
    KeyCode::PageUp,
    KeyCode::Home,
    KeyCode::End,
];

fn sub_id(id: ControlId, tag: &[u8], i: usize) -> ControlId {
    let h = fnv1a_64_tagged(tag, &id.0.to_le_bytes());
    scoped_hash_id(fnv1a_64_extend(h, &(i as u64).to_le_bytes()))
}

fn is_en(s: &dyn ComboDataSource<'_>, i: usize) -> bool {
    s.item(i).is_some_and(|x| x.1)
}

fn step_en(s: &dyn ComboDataSource<'_>, cur: Option<usize>, fwd: bool) -> Option<usize> {
    let len = s.len();
    match (cur, fwd) {
        (Some(i), true) if i < len => (i.saturating_add(1)..len).find(|&x| is_en(s, x)),
        (Some(i), false) if i < len => (0..i).rev().find(|&x| is_en(s, x)),
        (_, true) => (0..len).find(|&x| is_en(s, x)),
        (_, false) => (0..len).rev().find(|&x| is_en(s, x)),
    }
}

pub(super) fn nav_index(
    s: &dyn ComboDataSource<'_>,
    cur: Option<usize>,
    vis: usize,
    k: KeyCode,
) -> Option<usize> {
    let last = s.len().checked_sub(1);
    let jump = |fwd: bool| {
        let l = last?;
        let t = match (cur, fwd) {
            (Some(i), true) => i.saturating_add(vis).min(l),
            (Some(i), false) => i.saturating_sub(vis),
            (None, true) => 0,
            (None, false) => l,
        };
        is_en(s, t)
            .then_some(t)
            .or_else(|| step_en(s, Some(t), fwd))
            .or_else(|| step_en(s, Some(t), !fwd))
    };
    match k {
        KeyCode::Down => step_en(s, cur, true),
        KeyCode::Up => step_en(s, cur, false),
        KeyCode::PageDown => jump(true),
        KeyCode::PageUp => jump(false),
        KeyCode::Home => step_en(s, None, true),
        KeyCode::End => step_en(s, None, false),
        _ => None,
    }
}

fn ensure_vis(st: &mut ComboState, idx: usize, vis: usize, max_top: usize) {
    st.top = st
        .top
        .min(idx)
        .max(idx.saturating_add(1).saturating_sub(vis))
        .min(max_top);
}

fn handle_popup_keys<C: UiCmd>(
    ui: &mut Ui<C>,
    src: &mut dyn ComboDataSource<'_>,
    st: &mut ComboState,
    vis: usize,
    mt: usize,
) -> (bool, Option<usize>) {
    if ui.consume_key_press(KeyCode::Escape) || ui.memory.consume_shortcut(KeyMod::ALT, KeyCode::Up)
    {
        return (true, None);
    }
    for k in NAV_KEYS {
        if ui.consume_key_press(k) {
            if let Some(n) = nav_index(src, st.hl, vis, k) {
                st.hl = Some(n);
                ensure_vis(st, n, vis, mt);
            }
            ui.request_repaint();
            return (false, None);
        }
    }
    if ui.consume_key_press(KeyCode::Enter) || ui.consume_key_press(KeyCode::Space) {
        return (
            true,
            st.hl.filter(|&h| is_en(src, h) && src.commit_index(h)),
        );
    }
    (false, None)
}

impl ComboState {
    pub(super) fn open_at(
        &mut self,
        frame: u64,
        src: &dyn ComboDataSource<'_>,
        sel: Option<usize>,
    ) {
        self.open = true;
        self.opened_frame = frame;
        self.hl = sel
            .filter(|&i| is_en(src, i))
            .or_else(|| step_en(src, None, true));
    }

    pub(super) fn close<C: UiCmd>(&mut self, ui: &mut Ui<C>, mark: usize) {
        (self.open, self.grab) = (false, None);
        ui.rollback_popup_hits(mark);
        ui.request_repaint();
    }

    pub(super) fn draw_scrollbar<C: UiCmd>(
        &mut self,
        pui: &mut Ui<C>,
        id: ControlId,
        track: RectPx,
        total: usize,
        vis: usize,
    ) -> i32 {
        let th = *pui.theme();
        let (max_top, th_i64) = (total.saturating_sub(vis), i64::from(track.height.max(1)));
        let min_th = (pui.scale_px(16).max(12) as i64).min(th_i64);
        let thumb_h = ((th_i64 * vis as i64) / total.max(1) as i64)
            .max(min_th)
            .min(th_i64);
        let range_h = th_i64.saturating_sub(thumb_h);
        let off = match max_top > 0 && range_h > 0 {
            true => (range_h * self.top as i64) / max_top as i64,
            false => 0,
        };
        let (ty, tw) = (
            track.y.saturating_add(off as i32),
            track.width.saturating_sub(4).max(2),
        );
        let thumb = RectPx::new(track.x.saturating_add(2), ty, tw, thumb_h as u32);
        let sense = Sense::HOVER | Sense::CLICK | Sense::DRAG | Sense::SCROLL;
        pui.control_at_rect(sub_id(id, b"DG:CBXSB", 0), track, sense, true, |c, p| {
            p.fill_rect(track, th.panel_bg);
            let tc = match (c.is_active(), c.is_hovered()) {
                (true, _) => th.accent,
                (false, true) => th.border_strong,
                _ => th.border,
            };
            p.rounded_rect(thumb, 2, tc, BorderSpec::NONE);
            if c.drag_started()
                && let Some(pos) = c.pointer_press_pos_px()
            {
                if pos.y >= ty && pos.y < ty.saturating_add(thumb_h as i32) {
                    self.grab = Some(pos.y.saturating_sub(ty));
                } else {
                    self.top = match pos.y < ty {
                        true => self.top.saturating_sub(vis),
                        false => self.top.saturating_add(vis).min(max_top),
                    };
                    self.grab = None;
                    c.request_repaint();
                }
            }
            if (c.dragged() || c.is_active() || c.drag_released())
                && let Some(g) = self.grab
                && let Some(pos) = c.pointer_pos_px()
                && range_h > 0
                && max_top > 0
            {
                let d = i64::from(pos.y.saturating_sub(g).saturating_sub(track.y));
                let cl = d.clamp(0, range_h);
                self.top = ((cl * max_top as i64 + range_h / 2) / range_h).clamp(0, max_top as i64)
                    as usize;
                c.request_repaint();
            }
            if c.drag_released() || !c.is_active() {
                self.grab = None;
            }
        })
        .scroll_delta_px
        .y
    }

    pub(super) fn run_popup<'a, C: UiCmd>(
        &mut self,
        ui: &mut Ui<C>,
        id: ControlId,
        hrect: RectPx,
        src: &mut dyn ComboDataSource<'a>,
        cfg: ComboCfg<'a>,
        sel: &mut Option<usize>,
    ) -> bool {
        let (total, vp, th) = (src.len(), ui.viewport_rect(), *ui.theme());
        let (px, lh) = (
            ui.scale_px(8).max(4) as u32,
            ui.font_cell_metrics(cfg.font, cfg.ppem).line_height_px as u32,
        );
        let rh =
            (ui.scale_px(24).max(16) as u32).max(lh.saturating_add(ui.scale_px(6).max(2) as u32));
        let vp_rows = (vp.height.saturating_sub(2) / rh.max(1)).max(1) as usize;
        let vis = total.min(cfg.max_vis.max(1)).min(vp_rows).max(1);
        let (needs_sb, max_top) = (total > vis, total.saturating_sub(vis));
        let sb_w = match needs_sb {
            true => ui.scale_px(th.scrollbar_thickness_logical).max(8) as u32,
            false => 0,
        };
        let ph = match cfg.placeholder.is_empty() {
            true => "-",
            false => cfg.placeholder,
        };
        let max_tw = match total == 0 {
            true => ui.measure_text_px(cfg.font, cfg.ppem, ph).0,
            false => (0..total).fold(0u32, |m, i| {
                let l = src.item(i).map_or("", |x| x.0);
                m.max(ui.measure_text_px(cfg.font, cfg.ppem, l).0)
            }),
        };
        let px2 = px.saturating_mul(2);
        let pw = max_tw
            .saturating_add(px2)
            .saturating_add(2)
            .saturating_add(sb_w)
            .max(hrect.width);
        let ph_u = vis.saturating_mul(rh as usize).saturating_add(2);
        let sz = (
            pw.min(vp.width).min(i32::MAX as u32) as i32,
            ph_u.min(vp.height as usize).min(i32::MAX as usize) as i32,
        );
        let (prect, mark) = (place_dropdown_rect(hrect, sz, vp), ui.popup_hit_mark());
        let opened_now = self.opened_frame == ui.frame_index();
        if opened_now && let Some(hl) = self.hl {
            ensure_vis(self, hl, vis, max_top);
        }
        self.top = self.top.min(max_top);
        if !opened_now
            && ui.frame_index() > self.opened_frame
            && ui.was_pointer_pressed_outside(&[hrect, prect])
        {
            self.close(ui, mark);
            return false;
        }
        let (mut closed, mut changed) = (false, false);
        if !opened_now {
            let (kc, ns) = handle_popup_keys(ui, src, self, vis, max_top);
            if kc {
                if let Some(n) = ns {
                    (*sel, changed) = (Some(n), true);
                }
                self.close(ui, mark);
                return changed;
            }
        }
        let (mut wy, ptr_moved) = (0i32, ui.pointer_moved());
        let (ix, iy) = (prect.x.saturating_add(1), prect.y.saturating_add(1));
        let (iw, ih) = (
            prect.width.saturating_sub(2),
            prect.height.saturating_sub(2),
        );
        let (lw, bw) = (iw.saturating_sub(sb_w), ui.scale_px(3).max(2) as u32);
        let (f, pp) = (cfg.font, cfg.ppem);
        ui.with_popup_rect(prect, |pui| {
            let bg_id = sub_id(id, b"DG:CBXBG", 0);
            let bg_r = pui.control_at_rect(bg_id, prect, Sense::SCROLL, true, |c, p| {
                p.fill_rect(prect, th.popup_bg);
                p.border_rect(prect, 1, th.border_strong);
                if total == 0 {
                    let tx = ix.saturating_add(px as i32);
                    let tr = RectPx::new(tx, iy, iw.saturating_sub(px2), rh);
                    render_text_in_rect(c, p, tr, f, pp, ph, th.fg_muted, LabelAlignH::Left, false);
                }
            });
            wy = wy.saturating_add(bg_r.scroll_delta_px.y);
            for off in 0..vis {
                let idx = self.top.saturating_add(off);
                let Some((lbl, ien)) = src.item(idx) else {
                    break;
                };
                let ry = iy.saturating_add((off as i32).saturating_mul(rh as i32));
                let (row, is_sel, is_hl) = (
                    RectPx::new(ix, ry, lw, rh),
                    *sel == Some(idx),
                    ien && self.hl == Some(idx),
                );
                let rs = match ien {
                    true => Sense::HOVER | Sense::CLICK | Sense::SCROLL,
                    false => Sense::SCROLL,
                };
                let tr = RectPx::new(ix.saturating_add(px as i32), ry, lw.saturating_sub(px2), rh);
                let resp =
                    pui.control_at_rect(sub_id(id, b"DG:CBXIT", idx), row, rs, true, |c, p| {
                        if ien && c.is_hovered() {
                            c.set_cursor(CursorIcon::Hand);
                        }
                        let (bg, bc, fg) = match (ien, is_hl, is_sel) {
                            (false, ..) => (None, th.accent, th.fg_disabled),
                            (true, true, _) => (Some(th.accent), th.fg_on_accent, th.fg_on_accent),
                            (true, false, true) => (Some(th.surface_hover), th.accent, th.fg),
                            _ => (None, th.accent, th.fg),
                        };
                        if let Some(col) = bg {
                            p.fill_rect(row, col);
                        }
                        if is_sel && !row.is_empty() {
                            p.fill_rect(RectPx::new(row.x, row.y, bw, rh), bc);
                        }
                        render_text_in_rect(c, p, tr, f, pp, lbl, fg, LabelAlignH::Left, false);
                    });
                wy = wy.saturating_add(resp.scroll_delta_px.y);
                if ien && resp.hovered && (ptr_moved || self.hl.is_none()) {
                    self.hl = Some(idx);
                }
                if ien && resp.clicked {
                    if src.commit_index(idx) {
                        (*sel, changed) = (Some(idx), true);
                    }
                    closed = true;
                }
            }
            if needs_sb && sb_w > 0 && ih > 0 {
                let track = RectPx::new(ix.saturating_add(lw as i32), iy, sb_w, ih);
                wy = wy.saturating_add(self.draw_scrollbar(pui, id, track, total, vis));
            }
        });
        if wy != 0 && max_top > 0 {
            let steps = (wy.unsigned_abs() / rh.max(1)).max(1) as usize;
            self.top = match wy > 0 {
                true => self.top.saturating_add(steps).min(max_top),
                false => self.top.saturating_sub(steps),
            };
            ui.request_repaint();
        }
        if closed {
            self.close(ui, mark);
        }
        changed
    }
}
