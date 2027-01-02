//! MT5 型単一 HWND マルチ内部ウィンドウ空間（厳密クリップ・Z 順遮断・CPU 完全被覆スキップ）。

use alloc::vec::Vec;
use core::hash::Hash;

use crate::color::{PointPx, RectPx};
use crate::reactive::Signal;
use crate::ui::context::Ui;
use crate::ui::types::{
    ControlId, IntoControlKey, LayerId, SizeSpec, UiCmd, rect_contains_point, resolve_control_id,
};
use crate::widgets::mdi_state::{MdiState, MdiWindowMode};
use crate::widgets::mdi_workspace_chrome::{
    WindowPlan, build_plans, render_min_tiles, render_tabs,
};
use crate::widgets::window_chrome::{
    ChromeButton, ChromeButtonsSpec, ChromeStepConfig, ChromeStyle, DEFAULT_BORDER_GRIP_LOGICAL,
    DEFAULT_CORNER_GRIP_LOGICAL, DEFAULT_MIN_GRAB_WIDTH_LOGICAL, compute_chrome_layout,
    hit_test_chrome_buttons, logical_to_px, px_to_logical, run_chrome_header, run_resize_strips,
    sync_chrome_drag,
};

/// `MdiWorkspace` 1 フレーム分の応答。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MdiWorkspaceResponse<Id> {
    pub active_id: Option<Id>,
    pub closed_id: Option<Id>,
    pub rendered_count: usize,
    pub culled_count: usize,
    pub canvas_rect: RectPx,
}

/// MT5 型単一 HWND マルチ内部ウィンドウ空間ビルダー。
pub struct MdiWorkspace<'a, Id> {
    state: &'a Signal<MdiState<Id>>,
    show_bottom_tabs: bool,
    min_w_logical: i32,
    min_h_logical: i32,
    size: SizeSpec,
}

impl<'a, Id> MdiWorkspace<'a, Id> {
    pub const fn new(state: &'a Signal<MdiState<Id>>) -> Self {
        Self {
            state,
            show_bottom_tabs: true,
            min_w_logical: 140,
            min_h_logical: 96,
            size: SizeSpec::FILL,
        }
    }
    pub const fn show_bottom_tabs(mut self, show: bool) -> Self {
        self.show_bottom_tabs = show;
        self
    }
    pub const fn min_window_size_logical(mut self, min_w: i32, min_h: i32) -> Self {
        self.min_w_logical = min_w;
        self.min_h_logical = min_h;
        self
    }
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = size;
        self
    }

    /// 全内部ウィンドウを描画・操作処理し、今フレームの応答を返します。
    pub fn show<C: UiCmd, K: IntoControlKey, F>(
        self,
        ui: &mut Ui<C>,
        key: K,
        mut build_window: F,
    ) -> MdiWorkspaceResponse<Id>
    where
        Id: Clone + Eq + Hash + Send + Sync + 'static,
        F: FnMut(Id, &mut Ui<C>),
    {
        let ws_id = resolve_control_id(ui.scope_salt, key);
        self.show_core(ui, ws_id, &mut build_window)
    }

    fn show_core<C: UiCmd>(
        self,
        ui: &mut Ui<C>,
        ws_id: ControlId,
        build_window: &mut dyn FnMut(Id, &mut Ui<C>),
    ) -> MdiWorkspaceResponse<Id>
    where
        Id: Clone + Eq + Hash + Send + Sync + 'static,
    {
        let dpi = ui.dpi_scale_q8_8();
        let outer = ui.allocate_space(self.size);
        let (canvas, tab_strip) = if self.show_bottom_tabs {
            let th = (logical_to_px(26, dpi).max(20) as u32).min(outer.height);
            let ch = outer.height.saturating_sub(th);
            (
                RectPx::new(outer.x, outer.y, outer.width, ch),
                RectPx::new(outer.x, outer.y.saturating_add(ch as i32), outer.width, th),
            )
        } else {
            (outer, RectPx::default())
        };
        let bpx = logical_to_px(1, dpi).max(1) as u32;
        let theme = *ui.theme();
        ui.paint(|p| {
            p.fill_rect(canvas, theme.window_bg);
            p.border_rect(canvas, bpx, theme.border);
        });

        let mut mdi = self.state.get();
        let (mut dirty, mut closed_id) = (false, None);
        let style = ChromeStyle::Standard;
        let title_h = style.title_height_px(dpi);
        let min_wl = self.min_w_logical.max(40);
        let min_hl = self
            .min_h_logical
            .max(style.title_height_logical().saturating_add(24));
        let cur_ptr = ui.pointer_pos_px().map(|(x, y)| PointPx::new(x, y));
        let any_press = ui.pointer_press_pos_px().map(|(x, y)| PointPx::new(x, y));
        let left_press = ui.memory.bridge.press_pos_px;
        let bgrip = logical_to_px(DEFAULT_BORDER_GRIP_LOGICAL, dpi).max(3);
        let vp = WinParams {
            canvas,
            style,
            dpi,
            title_h,
            bgrip,
            cgrip: logical_to_px(DEFAULT_CORNER_GRIP_LOGICAL, dpi).max(bgrip),
            min_grab: logical_to_px(DEFAULT_MIN_GRAB_WIDTH_LOGICAL, dpi).max(24),
            min_wl,
            min_hl,
            min_wp: logical_to_px(min_wl, dpi).max(1),
            min_hp: logical_to_px(min_hl, dpi).max(title_h.saturating_add(1)),
            cur_ptr,
            any_press,
        };
        let ptr_ext =
            cur_ptr.is_some_and(|p| ui.memory.is_blocked_by_curr_higher_layer(LayerId::Base, p));
        let prs_ext =
            any_press.is_some_and(|p| ui.memory.is_blocked_by_curr_higher_layer(LayerId::Base, p));

        // 恒久 ControlId のみを事前採番し、以降は Id クローン無しの参照ビュー配列で処理する。
        let mut ids: Vec<Id> = mdi
            .windows_in_z_order()
            .iter()
            .map(|e| e.id.clone())
            .collect();
        let mut cids = Vec::with_capacity(ids.len());
        for id in &ids {
            cids.push(mdi.stable_control_id(id));
        }

        // 先行クリック昇格判定（閉じるボタン押下時は昇格しない）。
        let mut active_idx = ids.len().checked_sub(1);
        let activate_target = any_press
            .filter(|&pp| !prs_ext && rect_contains_point(canvas, pp))
            .and_then(|pp| {
                let views = collect_views(mdi.windows_in_z_order(), &cids);
                let init_plans = build_plans(&views, canvas, dpi);
                let hit = init_plans.plans.iter().rev().find(|pl| {
                    !pl.culled
                        && pl.mode != MdiWindowMode::Minimized
                        && rect_contains_point(pl.clipped, pp)
                })?;
                let v = views.get(hit.entry_idx)?;
                let lay = compute_chrome_layout(hit.outer, style, buttons_spec(v), dpi, false);
                (hit_test_chrome_buttons(&lay, pp) != ChromeButton::Close
                    && active_idx != Some(hit.entry_idx))
                .then_some(hit.entry_idx)
            });
        if let Some(hit_idx) = activate_target
            && let Some(id_c) = ids.get(hit_idx).cloned()
            && mdi.activate(&id_c)
        {
            dirty = true;
            ids = mdi
                .windows_in_z_order()
                .iter()
                .map(|e| e.id.clone())
                .collect();
            cids.clear();
            for id in &ids {
                cids.push(mdi.stable_control_id(id));
            }
            active_idx = mdi.len().checked_sub(1);
        }
        let views = collect_views(mdi.windows_in_z_order(), &cids);

        let plan_set = build_plans(&views, canvas, dpi);
        let visible: Vec<WindowPlan> = plan_set
            .plans
            .iter()
            .copied()
            .filter(|pl| pl.mode != MdiWindowMode::Minimized && !pl.culled)
            .collect();
        let top_hit = cur_ptr.and_then(|p| {
            if ptr_ext || !rect_contains_point(canvas, p) {
                return None;
            }
            visible
                .iter()
                .rposition(|pl| rect_contains_point(pl.clipped, p))
        });
        if let Some(hp) = top_hit
            && let Some(hpl) = visible.get(hp)
        {
            ui.with_layer_rect(LayerId::Floating, hpl.clipped, true, |_| {});
        }

        let (mut rendered_count, mut actions) = (0usize, Vec::new());
        for (i, pl) in visible.iter().enumerate() {
            let (Some(v), Some(win_id)) = (views.get(pl.entry_idx), ids.get(pl.entry_idx).cloned())
            else {
                continue;
            };
            let is_occ = ptr_ext || top_hit.is_some_and(|hp| i < hp);
            let layer = if top_hit.is_some_and(|hp| i >= hp) {
                LayerId::Floating
            } else {
                LayerId::Base
            };
            let (mut did_render, mut act) = (false, PendingAct::None);
            ui.with_layer_rect(layer, pl.clipped, true, |ui| {
                let mut id_opt = Some(win_id);
                let mut body = |inner: &mut Ui<C>| {
                    if let Some(id) = id_opt.take() {
                        build_window(id, inner);
                    }
                };
                did_render = render_window(
                    ui,
                    *pl,
                    v,
                    Some(pl.entry_idx) == active_idx,
                    is_occ,
                    &vp,
                    &mut body,
                    &mut act,
                );
            });
            if did_render {
                rendered_count = rendered_count.saturating_add(1);
            }
            if !matches!(act, PendingAct::None) {
                actions.push(act);
            }
        }
        if plan_set.max_idx.is_none() {
            render_min_tiles(ui, &views, canvas, bpx, dpi, cur_ptr, &mut actions);
        }
        if self.show_bottom_tabs && !tab_strip.is_empty() {
            render_tabs(
                ui,
                ws_id,
                tab_strip,
                &views,
                active_idx,
                bpx,
                dpi,
                cur_ptr,
                any_press,
                left_press,
                &mut actions,
            );
        }
        drop(views);
        for act in actions {
            match act {
                PendingAct::None => {}
                PendingAct::Geom(idx, x, y, w, h) => {
                    if let Some(id) = ids.get(idx)
                        && let Some(e) = mdi.window_mut(id)
                        && (e.x_logical != x
                            || e.y_logical != y
                            || e.w_logical != w
                            || e.h_logical != h)
                    {
                        (e.x_logical, e.y_logical, e.w_logical, e.h_logical) = (x, y, w, h);
                        dirty = true;
                    }
                }
                PendingAct::Min(idx) => {
                    if let Some(id) = ids.get(idx) {
                        dirty |= mdi.minimize(id);
                    }
                }
                PendingAct::Max(idx) => {
                    if let Some(id) = ids.get(idx) {
                        dirty |= mdi.maximize(id);
                    }
                }
                PendingAct::Restore(idx) => {
                    if let Some(id) = ids.get(idx) {
                        dirty |= mdi.restore(id);
                    }
                }
                PendingAct::Close(idx) => {
                    if let Some(id) = ids.get(idx)
                        && mdi.close_window(id)
                    {
                        closed_id = Some(id.clone());
                        dirty = true;
                    }
                }
            }
        }
        let active_id = mdi.active_id().cloned();
        if dirty {
            self.state.set(mdi);
            ui.request_repaint();
        }
        MdiWorkspaceResponse {
            active_id,
            closed_id,
            rendered_count,
            culled_count: plan_set.culled_count,
            canvas_rect: canvas,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct MdiView<'a> {
    pub(crate) entry_idx: usize,
    pub(crate) win_cid: ControlId,
    pub(crate) title: &'a str,
    pub(crate) x_logical: i32,
    pub(crate) y_logical: i32,
    pub(crate) w_logical: i32,
    pub(crate) h_logical: i32,
    pub(crate) mode: MdiWindowMode,
    pub(crate) closable: bool,
    pub(crate) resizable: bool,
}

pub(crate) fn buttons_spec(v: &MdiView<'_>) -> ChromeButtonsSpec {
    ChromeButtonsSpec {
        show_collapse: false,
        is_collapsed: false,
        show_minimize: true,
        show_maximize: true,
        is_maximized: v.mode == MdiWindowMode::Maximized,
        show_close: v.closable,
    }
}

fn rect_geom(idx: usize, r: RectPx, p: &WinParams) -> PendingAct {
    PendingAct::Geom(
        idx,
        px_to_logical(r.x.saturating_sub(p.canvas.x), p.dpi),
        px_to_logical(r.y.saturating_sub(p.canvas.y), p.dpi),
        px_to_logical(r.width as i32, p.dpi).max(p.min_wl),
        px_to_logical(r.height as i32, p.dpi).max(p.min_hl),
    )
}

struct WinParams {
    canvas: RectPx,
    style: ChromeStyle,
    dpi: u16,
    title_h: i32,
    bgrip: i32,
    cgrip: i32,
    min_grab: i32,
    min_wl: i32,
    min_hl: i32,
    min_wp: i32,
    min_hp: i32,
    cur_ptr: Option<PointPx>,
    any_press: Option<PointPx>,
}

#[derive(Clone, Copy)]
pub(crate) enum PendingAct {
    None,
    Geom(usize, i32, i32, i32, i32),
    Min(usize),
    Max(usize),
    Restore(usize),
    Close(usize),
}

fn collect_views<'a, Id>(
    entries: &'a [crate::widgets::mdi_state::MdiWindowEntry<Id>],
    cids: &[ControlId],
) -> Vec<MdiView<'a>> {
    entries
        .iter()
        .zip(cids.iter())
        .enumerate()
        .map(|(i, (e, &win_cid))| MdiView {
            entry_idx: i,
            win_cid,
            title: e.title.as_str(),
            x_logical: e.x_logical,
            y_logical: e.y_logical,
            w_logical: e.w_logical,
            h_logical: e.h_logical,
            mode: e.mode,
            closable: e.closable,
            resizable: e.resizable,
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn render_window<C: UiCmd>(
    ui: &mut Ui<C>,
    pl: WindowPlan,
    v: &MdiView<'_>,
    is_active: bool,
    is_occ: bool,
    p: &WinParams,
    build_body: &mut dyn FnMut(&mut Ui<C>),
    act: &mut PendingAct,
) -> bool {
    let is_max = v.mode == MdiWindowMode::Maximized;
    let can_resize = v.mode == MdiWindowMode::Normal && v.resizable;
    let spec = buttons_spec(v);
    let lay = compute_chrome_layout(pl.outer, p.style, spec, p.dpi, false);
    let cfg = ChromeStepConfig {
        outer: pl.outer,
        bounds: p.canvas,
        spec,
        title_h: p.title_h,
        bgrip: p.bgrip,
        cgrip: p.cgrip,
        min_wp: p.min_wp,
        min_hp: p.min_hp,
        min_grab: p.min_grab,
        snap_px: 0,
        is_active,
        occ_ptr: is_occ,
        occ_press: is_occ,
        can_move: v.mode == MdiWindowMode::Normal,
        can_resize_title: can_resize,
        cur_ptr: p.cur_ptr,
        any_press: p.any_press,
    };
    let mut drag = sync_chrome_drag(ui.memory, pl.win_cid, None);
    let step = run_chrome_header(ui, pl.win_cid, v.title, &lay, &cfg, &mut drag);
    if let Some(mv) = step.moved_rect {
        *act = PendingAct::Geom(
            v.entry_idx,
            px_to_logical(mv.x.saturating_sub(p.canvas.x), p.dpi),
            px_to_logical(mv.y.saturating_sub(p.canvas.y), p.dpi),
            v.w_logical,
            v.h_logical,
        );
    }
    if let Some(rz) = step.resized_rect {
        *act = rect_geom(v.entry_idx, rz, p);
    }
    match step.clicked_btn {
        ChromeButton::Close if v.closable => *act = PendingAct::Close(v.entry_idx),
        ChromeButton::Minimize => *act = PendingAct::Min(v.entry_idx),
        ChromeButton::Maximize => {
            *act = if is_max {
                PendingAct::Restore(v.entry_idx)
            } else {
                PendingAct::Max(v.entry_idx)
            };
        }
        _ => {}
    }
    if step.dbl_clicked_title {
        *act = if is_max {
            PendingAct::Restore(v.entry_idx)
        } else {
            PendingAct::Max(v.entry_idx)
        };
    }
    let mut rendered = false;
    if let Some(body) = lay.body_rect.intersect(&p.canvas) {
        ui.scope_rect(body, true, |ui| ui.with_id(pl.win_cid, |ui| build_body(ui)));
        rendered = true;
    }
    if can_resize && let Some(rz) = run_resize_strips(ui, pl.win_cid, &cfg, &mut drag) {
        *act = rect_geom(v.entry_idx, rz, p);
    }
    sync_chrome_drag(ui.memory, pl.win_cid, Some(drag));
    rendered
}

impl<C: UiCmd> Ui<'_, C> {
    /// `MdiState` シグナルの固定 ID で MT5 型単一 HWND マルチ内部ウィンドウ空間を構築します。
    pub fn mdi_workspace<Id, F>(
        &mut self,
        state: &Signal<MdiState<Id>>,
        build_window: F,
    ) -> MdiWorkspaceResponse<Id>
    where
        Id: Clone + Eq + Hash + Send + Sync + 'static,
        F: FnMut(Id, &mut Ui<C>),
    {
        MdiWorkspace::new(state).show(self, state, build_window)
    }
}
