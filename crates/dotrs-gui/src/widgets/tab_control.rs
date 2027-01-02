//! 選択・閉じる・未保存マーカー・ドラッグ並替・横スクロール対応タブコントロール。

use dotrs_gui_pal::{CursorIcon, PalWindowId, ScreenPointPx};

use crate::color::{PointPx, RectPx};
use crate::reactive::Signal;
use crate::resources::{FontSlotId, ImageId};
use crate::ui::context::Ui;
use crate::ui::input_state::UiMemory;
use crate::ui::types::{
    ControlId, ControlResponse, IntoControlKey, Sense, SizeSpec, UiCmd, derive_scoped_id, mix_hash,
    rect_contains_point, resolve_control_id,
};
use crate::widgets::tab_control_draw::{
    clamp_i32, compute_lays, drop_target, hit_tab, kb_target, on_close, paint_strip, past_thr,
    strip_metrics,
};

const BODY_SCOPE_TAG: u64 = 0x5441_425F_424F_4459;

/// タブバーの配置位置。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TabStripSide {
    #[default]
    Top,
    Bottom,
}

/// 個別タブ項目の定義。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabItem<'a> {
    pub id: u64,
    pub label: &'a str,
    pub icon: Option<ImageId>,
    pub closable: bool,
    pub modified: bool,
    pub enabled: bool,
}

impl<'a> TabItem<'a> {
    pub const fn new(id: u64, label: &'a str) -> Self {
        Self {
            id,
            label,
            icon: None,
            closable: false,
            modified: false,
            enabled: true,
        }
    }
    pub const fn icon(mut self, icon: ImageId) -> Self {
        self.icon = Some(icon);
        self
    }
    pub const fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }
    pub const fn modified(mut self, modified: bool) -> Self {
        self.modified = modified;
        self
    }
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// 別 `MainWindow` への合流または画面外新規窓分離のイベント情報。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabTearOffEvent {
    pub tab_index: usize,
    pub tab_id: u64,
    pub screen_pos_px: ScreenPointPx,
    pub grab_offset_px: PointPx,
}

/// 同一 `cross_window_group` を持つ別 `MainWindow` からのタブ受入情報。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabExternalDropEvent {
    pub source_window: PalWindowId,
    pub tab_index: usize,
    pub tab_id: u64,
    pub insert_index: usize,
}

/// `TabControl::show` / `show_bar` の応答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabControlResponse {
    pub response: ControlResponse,
    pub active_index: usize,
    pub active_id: Option<u64>,
    pub selection_changed: bool,
    pub closed_index: Option<usize>,
    pub closed_id: Option<u64>,
    pub reordered: Option<(usize, usize)>,
    pub torn_off_to_screen: Option<TabTearOffEvent>,
    pub accepted_external_tab: Option<TabExternalDropEvent>,
    pub body_rect: RectPx,
}

#[derive(Clone, Copy)]
struct TabDragPayload {
    strip_id: ControlId,
    from_index: usize,
    tab_id: u64,
}

#[derive(Clone, Copy, Default)]
struct TabState {
    scroll_x: i32,
    last_id: Option<u64>,
    close_idx: Option<usize>,
    drag_idx: Option<usize>,
    drag_org: Option<PointPx>,
    drag_sent: bool,
}

fn sync_tab_state(memory: &mut UiMemory, id: ControlId, set: Option<TabState>) -> TabState {
    memory.bridge.with_state_mut(id, TabState::default, |s| {
        if let Some(v) = set {
            *s = v;
        }
        *s
    })
}

/// クローズ・未保存マーカー・ドラッグ並替・スクロール対応のタブコンテナ。
#[derive(Clone, Copy, Debug)]
pub struct TabControl<'a> {
    active_index: &'a Signal<usize>,
    tabs: &'a [TabItem<'a>],
    strip_side: TabStripSide,
    size: Option<SizeSpec>,
    tab_height_logical: i32,
    reorderable: bool,
    cross_window_group: Option<&'a str>,
    enabled: bool,
    font_slot: FontSlotId,
    ppem_px: u16,
}

impl<'a> TabControl<'a> {
    pub const fn new(active_index: &'a Signal<usize>, tabs: &'a [TabItem<'a>]) -> Self {
        Self {
            active_index,
            tabs,
            strip_side: TabStripSide::Top,
            size: None,
            tab_height_logical: 28,
            reorderable: true,
            cross_window_group: None,
            enabled: true,
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
        }
    }
    pub const fn cross_window_group(mut self, group_key: &'a str) -> Self {
        self.cross_window_group = Some(group_key);
        self
    }
    pub const fn strip_side(mut self, side: TabStripSide) -> Self {
        self.strip_side = side;
        self
    }
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = Some(size);
        self
    }
    pub const fn tab_height_logical(mut self, h: i32) -> Self {
        self.tab_height_logical = if h < 18 { 18 } else { h };
        self
    }
    pub const fn reorderable(mut self, reorderable: bool) -> Self {
        self.reorderable = reorderable;
        self
    }
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    pub const fn font(mut self, font_slot: FontSlotId) -> Self {
        self.font_slot = font_slot;
        self
    }
    pub const fn ppem(mut self, ppem_px: u16) -> Self {
        self.ppem_px = ppem_px;
        self
    }

    pub fn show<C: UiCmd, K: IntoControlKey, F>(
        self,
        ui: &mut Ui<C>,
        key: K,
        build_body: F,
    ) -> TabControlResponse
    where
        F: FnOnce(usize, &mut Ui<C>),
    {
        let outer = ui.allocate_space(self.size.unwrap_or(SizeSpec::FILL));
        let sh = (ui.scale_px(self.tab_height_logical).max(1) as u32).min(outer.height);
        let bh = outer.height.saturating_sub(sh);
        let (strip, body) = match self.strip_side {
            TabStripSide::Top => (
                RectPx::new(outer.x, outer.y, outer.width, sh),
                RectPx::new(outer.x, outer.y.saturating_add(sh as i32), outer.width, bh),
            ),
            TabStripSide::Bottom => (
                RectPx::new(outer.x, outer.y.saturating_add(bh as i32), outer.width, sh),
                RectPx::new(outer.x, outer.y, outer.width, bh),
            ),
        };
        let sid = resolve_control_id(ui.scope_salt, key);
        let resp = self.run_strip(ui, sid, strip, body, false);
        if !body.is_empty() {
            let th = *ui.theme();
            let bw = ui.scale_px(th.border_width_logical as i32).max(1) as u32;
            ui.paint(|p| {
                p.fill_rect(body, th.panel_bg);
                p.border_rect(body, bw, th.border);
            });
            if let Some(aid) = resp.active_id {
                let ins = bw.min(body.width / 2).min(body.height / 2);
                let inner = RectPx::new(
                    body.x.saturating_add(ins as i32),
                    body.y.saturating_add(ins as i32),
                    body.width.saturating_sub(ins.saturating_mul(2)),
                    body.height.saturating_sub(ins.saturating_mul(2)),
                );
                let scope = derive_scoped_id(sid.0, mix_hash(BODY_SCOPE_TAG, aid));
                let idx = resp.active_index;
                ui.with_id(scope, |c| c.scope_rect(inner, true, |i| build_body(idx, i)));
            }
        }
        resp
    }

    pub fn show_bar<C: UiCmd, K: IntoControlKey>(
        self,
        ui: &mut Ui<C>,
        key: K,
    ) -> TabControlResponse {
        let strip = ui.allocate_space(
            self.size
                .unwrap_or(SizeSpec::fill_width(self.tab_height_logical)),
        );
        let sid = resolve_control_id(ui.scope_salt, key);
        self.run_strip(ui, sid, strip, RectPx::default(), true)
    }

    fn run_strip<C: UiCmd>(
        self,
        ui: &mut Ui<C>,
        sid: ControlId,
        strip: RectPx,
        body_rect: RectPx,
        bar_only: bool,
    ) -> TabControlResponse {
        let any_press = ui.pointer_press_pos_px().map(|(x, y)| PointPx::new(x, y));
        let left_press = ui.memory.bridge.press_pos_px;
        let sense = Sense::HOVER | Sense::CLICK | Sense::DRAG | Sense::SCROLL | Sense::KEY_FOCUS;
        let (mut act, mut sel_chg, mut closed, mut reord) = (0usize, false, None, None);
        let (mut torn_off, mut ext_drop) = (None, None);
        let (win_id, win_pos, supports_multi) = (
            ui.window_id(),
            ui.window_position_px(),
            ui.supports_multi_main_windows(),
        );
        let cw_group = self.cross_window_group.filter(|g| !g.is_empty());

        let mut st = sync_tab_state(ui.memory, sid, None);
        let response = ui.control_at_rect(sid, strip, sense, self.enabled, |ctx, p| {
            let en = self.enabled && !ctx.is_disabled();
            let (lays, tot) =
                compute_lays(ctx, self.tabs, strip.height, self.font_slot, self.ppem_px);
            let (vp, lbtn, rbtn, max_s) = strip_metrics(ctx.dpi_scale_q8_8(), strip, tot);
            let max_i = self.tabs.len().saturating_sub(1);
            let mut cur = if self.tabs.is_empty() {
                0
            } else {
                self.active_index.get().min(max_i)
            };
            let mut sx = clamp_i32(st.scroll_x, 0, max_s);
            let (mut guide, cur_pos) = (None, ctx.pointer_pos_px());
            let rst = |last_id: Option<u64>, scroll_x: i32| TabState {
                scroll_x,
                last_id,
                ..TabState::default()
            };

            if let Some(gk) = cw_group {
                let sd = &mut ctx.memory.win_bridge.shared_drag;
                if let Some((sw, sp, go, ti, tid)) = sd.tear_off_pending_source
                    && sw == win_id
                    && self.tabs.get(ti).is_some_and(|t| t.id == tid)
                {
                    if supports_multi {
                        torn_off = Some(TabTearOffEvent {
                            tab_index: ti,
                            tab_id: tid,
                            screen_pos_px: sp,
                            grab_offset_px: go,
                        });
                    }
                    sd.tear_off_pending_source = None;
                }
                if let Some(ad) = sd.active_tab.as_mut()
                    && ad.group_key == gk
                    && ad.source_window != win_id
                    && let Some((tw, lp)) = ad.target_window
                    && tw == win_id
                    && rect_contains_point(strip, lp)
                {
                    let (ins, gx) = drop_target(&lays, vp, sx, lp.x, self.tabs.len());
                    let ins_clamped = if self.tabs.is_empty() {
                        0
                    } else if lp.x >= vp.x.saturating_sub(sx).saturating_add(tot as i32) {
                        self.tabs.len()
                    } else {
                        ins
                    };
                    if ad.released && !ad.accepted_by_target {
                        ad.accepted_by_target = true;
                        ext_drop = Some(TabExternalDropEvent {
                            source_window: ad.source_window,
                            tab_index: ad.tab_index,
                            tab_id: ad.tab_id,
                            insert_index: ins_clamped,
                        });
                        ctx.request_repaint();
                    } else if !ad.released {
                        guide = Some((gx, lp.x));
                    }
                }
            }

            if en && max_s > 0 {
                let w = ctx.scroll_delta_px();
                let d = if w.x != 0 { w.x } else { w.y };
                if d != 0 {
                    sx = clamp_i32(sx.saturating_add(d), 0, max_s);
                }
            }
            if en && !self.tabs.is_empty() {
                if let Some(mp) = any_press
                    && left_press.is_none()
                    && !ctx.secondary_clicked()
                    && ctx.is_hovered()
                    && let Some(h) = hit_tab(&lays, vp, sx, mp)
                    && let Some(it) = self.tabs.get(h).filter(|t| t.enabled && t.closable)
                {
                    closed = Some((h, it.id));
                }
                if ctx.pointer_pressed() {
                    st = rst(st.last_id, sx);
                    if let Some(pos) = ctx.pointer_press_pos_px().or(cur_pos) {
                        let step = ctx.scale_px(72).max(16);
                        if lbtn.is_some_and(|r| rect_contains_point(r, pos)) {
                            sx = clamp_i32(sx.saturating_sub(step), 0, max_s);
                        } else if rbtn.is_some_and(|r| rect_contains_point(r, pos)) {
                            sx = clamp_i32(sx.saturating_add(step), 0, max_s);
                        } else if let Some(h) = hit_tab(&lays, vp, sx, pos)
                            && self.tabs.get(h).is_some_and(|t| t.enabled)
                        {
                            if on_close(&lays, self.tabs, h, vp, sx, pos) {
                                st.close_idx = Some(h);
                            } else {
                                (st.drag_idx, st.drag_org) = (Some(h), Some(pos));
                                if h != cur {
                                    (cur, sel_chg) = (h, true);
                                    self.active_index.set(h);
                                }
                                ctx.request_focus();
                            }
                        }
                    }
                }
                let (thr, can_drag) = (
                    ctx.scale_px(4).max(2) as u64,
                    (self.reorderable && self.tabs.len() >= 2) || cw_group.is_some(),
                );
                if ctx.is_active()
                    && ctx.dragged()
                    && !ctx.drag_released()
                    && can_drag
                    && !st.drag_sent
                    && let (Some(f), Some(o), Some(cp)) = (st.drag_idx, st.drag_org, cur_pos)
                    && past_thr(o, cp, thr)
                    && let Some(it) = self.tabs.get(f)
                {
                    ctx.set_drag_payload(TabDragPayload {
                        strip_id: sid,
                        from_index: f,
                        tab_id: it.id,
                    });
                    if let Some(gk) = cw_group {
                        let grab = lays.get(f).map_or(PointPx::new(0, 0), |l| {
                            PointPx::new(
                                o.x.saturating_sub(vp.x.saturating_sub(sx).saturating_add(l.x)),
                                o.y.saturating_sub(vp.y),
                            )
                        });
                        let sp = ScreenPointPx::new(
                            win_pos.x_px.saturating_add(cp.x),
                            win_pos.y_px.saturating_add(cp.y),
                        );
                        ctx.memory
                            .win_bridge
                            .shared_drag
                            .begin_tab_drag(gk, win_id, f, it.id, grab, sp);
                    }
                    st.drag_sent = true;
                    ctx.request_repaint();
                }
                let pl = ctx
                    .drag_payload::<TabDragPayload>()
                    .copied()
                    .filter(|x| x.strip_id == sid);
                if !ctx.drag_released()
                    && let (Some(d), Some(cp)) = (pl, cur_pos)
                {
                    let pad = strip.height.min(i32::MAX as u32) as i32;
                    let near = RectPx::new(
                        strip.x,
                        strip.y.saturating_sub(pad),
                        strip.width,
                        strip.height.saturating_add((pad as u32).saturating_mul(2)),
                    );
                    if rect_contains_point(near, cp) {
                        let (tgt, gx) = drop_target(&lays, vp, sx, cp.x, d.from_index);
                        if tgt != d.from_index {
                            guide = Some((gx, cp.x));
                        }
                    }
                }
                if ctx.drag_released() {
                    let cc = st.close_idx.take();
                    if let (Some(i), Some(rp)) = (cc, cur_pos)
                        && on_close(&lays, self.tabs, i, vp, sx, rp)
                        && let Some(it) = self.tabs.get(i)
                    {
                        closed = Some((i, it.id));
                    }
                    let dp = pl
                        .and_then(|_| ctx.take_dropped_payload::<TabDragPayload>())
                        .filter(|x| x.strip_id == sid)
                        .or_else(|| {
                            let (f, o, rp) = (st.drag_idx?, st.drag_org?, cur_pos?);
                            (cc.is_none()
                                && can_drag
                                && ctx.is_pointer_over_unoccluded()
                                && past_thr(o, rp, thr))
                            .then(|| self.tabs.get(f))?
                            .map(|it| TabDragPayload {
                                strip_id: sid,
                                from_index: f,
                                tab_id: it.id,
                            })
                        });
                    if let (Some(d), Some(pos)) = (dp, cur_pos)
                        && self
                            .tabs
                            .get(d.from_index)
                            .is_some_and(|t| t.id == d.tab_id)
                    {
                        let (to, _) = drop_target(&lays, vp, sx, pos.x, d.from_index);
                        if to != d.from_index {
                            let na = if cur == d.from_index {
                                to
                            } else if d.from_index < cur && cur <= to {
                                cur.saturating_sub(1)
                            } else if to <= cur && cur < d.from_index {
                                cur.saturating_add(1)
                            } else {
                                cur
                            };
                            if na != cur {
                                cur = na;
                                self.active_index.set(na);
                            }
                            reord = Some((d.from_index, to));
                            ctx.request_repaint();
                        }
                    }
                    st = rst(st.last_id, sx);
                } else if !ctx.is_active() {
                    st = rst(st.last_id, sx);
                }
                if ctx.has_focus()
                    && let Some(ni) = kb_target(&ctx.memory.frame.keys, self.tabs, cur)
                    && ni != cur
                {
                    (cur, sel_chg) = (ni, true);
                    self.active_index.set(ni);
                    ctx.request_repaint();
                }
                if ctx.is_hovered() || ctx.is_active() {
                    ctx.set_cursor(CursorIcon::Hand);
                }
            } else {
                st = rst(st.last_id, sx);
            }
            let aid_now = self.tabs.get(cur).map(|t| t.id);
            if aid_now != st.last_id
                && let Some(l) = lays.get(cur)
            {
                let vw = vp.width.min(i32::MAX as u32) as i32;
                let tr = l.x.saturating_add(l.w.min(i32::MAX as u32) as i32);
                let n = if l.x < sx {
                    l.x
                } else if tr > sx.saturating_add(vw) {
                    tr.saturating_sub(vw)
                } else {
                    sx
                };
                sx = clamp_i32(n, 0, max_s);
            }
            (st.last_id, st.scroll_x) = (aid_now, sx);
            act = cur;
            let cfg = (self.strip_side, self.font_slot, self.ppem_px, en, bar_only);
            paint_strip(
                ctx,
                p,
                strip,
                vp,
                (lbtn, rbtn, max_s),
                self.tabs,
                &lays,
                cur,
                sx,
                cfg,
                guide,
            );
        });
        sync_tab_state(ui.memory, sid, Some(st));

        let active_id = if self.tabs.is_empty() {
            None
        } else {
            self.tabs.get(act).map(|t| t.id)
        };
        TabControlResponse {
            response,
            active_index: act,
            active_id,
            selection_changed: sel_chg,
            closed_index: closed.map(|c| c.0),
            closed_id: closed.map(|c| c.1),
            reordered: reord,
            torn_off_to_screen: torn_off,
            accepted_external_tab: ext_drop,
            body_rect,
        }
    }
}

impl<C: UiCmd> Ui<'_, C> {
    pub fn tab_control<'a, K: IntoControlKey, F>(
        &mut self,
        key: K,
        active_index: &'a Signal<usize>,
        tabs: &'a [TabItem<'a>],
        build_body: F,
    ) -> TabControlResponse
    where
        F: FnOnce(usize, &mut Ui<C>),
    {
        TabControl::new(active_index, tabs).show(self, key, build_body)
    }

    pub fn tab_bar<'a, K: IntoControlKey>(
        &mut self,
        key: K,
        active_index: &'a Signal<usize>,
        tabs: &'a [TabItem<'a>],
    ) -> TabControlResponse {
        TabControl::new(active_index, tabs).show_bar(self, key)
    }
}
