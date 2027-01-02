//! Paint.NET 型 Owned OS `ToolWindow` および単一画面 `LayerId::Floating` 透過フォールバック。

use dotrs_gui_pal::PalWindowId;

use crate::color::{PointPx, RectPx};
use crate::reactive::Signal;
use crate::ui::context::Ui;
use crate::ui::tool_window_bridge::{
    ChildRenderOutput, ToolWindowGeom, put_tool_window_bridge, take_tool_window_bridge,
};
use crate::ui::types::{ControlId, IntoControlKey, LayerId, UiCmd, resolve_control_id};
use crate::widgets::window_chrome::{
    ChromeButton, ChromeButtonsSpec, ChromeStepConfig, ChromeStyle, DEFAULT_BORDER_GRIP_LOGICAL,
    DEFAULT_CORNER_GRIP_LOGICAL, DEFAULT_MIN_GRAB_WIDTH_LOGICAL, TOOL_Z_TABLE_ID,
    compute_chrome_layout, eval_floating_z, logical_to_px, px_to_logical, remove_floating_z,
    reorder_floating_hits, run_chrome_header, run_resize_strips, sync_chrome_drag,
};

/// ツール窓の開閉・論理座標・サイズ・リサイズ・スナップ設定状態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolWindowState {
    pub open: bool,
    pub x_logical: i32,
    pub y_logical: i32,
    pub w_logical: i32,
    pub h_logical: i32,
    pub min_w_logical: i32,
    pub min_h_logical: i32,
    pub resizable: bool,
    pub closable: bool,
    pub snap_distance_logical: i32,
}

impl ToolWindowState {
    pub const fn new(x_logical: i32, y_logical: i32, w_logical: i32, h_logical: i32) -> Self {
        Self {
            open: true,
            x_logical,
            y_logical,
            w_logical,
            h_logical,
            min_w_logical: 120,
            min_h_logical: 72,
            resizable: true,
            closable: true,
            snap_distance_logical: 10,
        }
    }
    pub const fn with_open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
    pub const fn with_min_size(mut self, min_w: i32, min_h: i32) -> Self {
        self.min_w_logical = min_w;
        self.min_h_logical = min_h;
        self
    }
    pub const fn with_resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }
    pub const fn with_closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }
    pub const fn with_snap_distance(mut self, snap_logical: i32) -> Self {
        self.snap_distance_logical = snap_logical;
        self
    }
    pub(crate) const fn to_geom(self) -> ToolWindowGeom {
        ToolWindowGeom {
            open: self.open,
            x_logical: self.x_logical,
            y_logical: self.y_logical,
            w_logical: self.w_logical,
            h_logical: self.h_logical,
            min_w_logical: self.min_w_logical,
            min_h_logical: self.min_h_logical,
            resizable: self.resizable,
        }
    }
}

/// ツール窓のホスト実行モード。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ToolWindowHostMode {
    #[default]
    Auto,
    ForceFloatingFallback,
}

/// 1 フレーム分の `ToolWindow` 応答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolWindowResponse {
    pub open: bool,
    pub closed_this_frame: bool,
    pub is_os_owned_window: bool,
    pub pal_window_id: Option<PalWindowId>,
    pub rect_px: RectPx,
}

/// Paint.NET 型 Owned 子窓／単一画面透過フローティングツール窓ビルダー。
#[derive(Clone, Copy, Debug)]
pub struct ToolWindow<'a> {
    title: &'a str,
    state: &'a Signal<ToolWindowState>,
    host_mode: ToolWindowHostMode,
}

impl<'a> ToolWindow<'a> {
    pub const fn new(title: &'a str, state: &'a Signal<ToolWindowState>) -> Self {
        Self {
            title,
            state,
            host_mode: ToolWindowHostMode::Auto,
        }
    }
    pub const fn host_mode(mut self, mode: ToolWindowHostMode) -> Self {
        self.host_mode = mode;
        self
    }

    /// 環境に応じて Owned OS 子窓または `LayerId::Floating` 透過フォールバックで描画します。
    pub fn show<C: UiCmd, K: IntoControlKey, F>(
        self,
        ui: &mut Ui<C>,
        key: K,
        build_body: F,
    ) -> ToolWindowResponse
    where
        F: FnOnce(&mut Ui<C>),
    {
        let win_id = resolve_control_id(ui.scope_salt, key);
        let mut body_opt = Some(build_body);
        let mut body_fn = |u: &mut Ui<C>| {
            if let Some(f) = body_opt.take() {
                f(u);
            }
        };
        show_tool_window(
            ui,
            win_id,
            self.title,
            self.state,
            self.host_mode,
            &mut body_fn,
        )
    }
}

fn show_tool_window<C: UiCmd>(
    ui: &mut Ui<C>,
    win_id: ControlId,
    title: &str,
    state: &Signal<ToolWindowState>,
    host_mode: ToolWindowHostMode,
    build_body: &mut dyn FnMut(&mut Ui<C>),
) -> ToolWindowResponse {
    let mut cur = state.get();
    let dpi = ui.dpi_scale_q8_8();
    let mut bridge = take_tool_window_bridge(ui.memory);
    let idx = bridge.ensure_entry(win_id, title, cur.to_geom(), dpi);
    let pal_wid = bridge
        .entries
        .get_mut(idx)
        .map(|e| {
            e.declared_this_frame = true;
            e.pal_window_id
        })
        .unwrap_or(None);
    let (host_en, fallback, now_us) = (
        bridge.host_enabled,
        bridge.floating_fallback,
        bridge.now_micros,
    );
    if !cur.open {
        if let Some(e) = bridge.entries.get_mut(idx) {
            (e.desired, e.close_requested, e.last_output) = (cur.to_geom(), false, None);
        }
        put_tool_window_bridge(ui.memory, bridge);
        remove_floating_z(ui.memory, TOOL_Z_TABLE_ID, win_id);
        return ToolWindowResponse {
            open: false,
            closed_this_frame: false,
            is_os_owned_window: false,
            pal_window_id: None,
            rect_px: RectPx::default(),
        };
    }
    put_tool_window_bridge(ui.memory, bridge);
    if host_mode == ToolWindowHostMode::Auto && host_en && !fallback {
        run_owned_child(
            ui, win_id, title, state, &mut cur, now_us, pal_wid, build_body,
        )
    } else {
        run_floating(ui, win_id, title, state, &mut cur, build_body)
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_tool_chrome<C: UiCmd>(
    ui: &mut Ui<C>,
    win_id: ControlId,
    title: &str,
    outer: RectPx,
    bounds: RectPx,
    dpi: u16,
    min_wl: i32,
    min_hl: i32,
    allow_move: bool,
    is_active: bool,
    occ_ptr: bool,
    occ_press: bool,
    cur: &mut ToolWindowState,
    build_body: &mut dyn FnMut(&mut Ui<C>),
) -> (bool, bool) {
    let style = ChromeStyle::SlimTool;
    let title_h = style.title_height_px(dpi);
    let bgrip = logical_to_px(DEFAULT_BORDER_GRIP_LOGICAL, dpi).max(3);
    let spec = ChromeButtonsSpec {
        show_close: cur.closable,
        ..ChromeButtonsSpec::default()
    };
    let lay = compute_chrome_layout(outer, style, spec, dpi, false);
    let cfg = ChromeStepConfig {
        outer,
        bounds,
        spec,
        title_h,
        bgrip,
        cgrip: logical_to_px(DEFAULT_CORNER_GRIP_LOGICAL, dpi).max(bgrip),
        min_wp: logical_to_px(min_wl, dpi).max(1),
        min_hp: logical_to_px(min_hl, dpi).max(title_h.saturating_add(1)),
        min_grab: if allow_move {
            logical_to_px(DEFAULT_MIN_GRAB_WIDTH_LOGICAL, dpi).max(24)
        } else {
            24
        },
        snap_px: if allow_move {
            logical_to_px(cur.snap_distance_logical.max(0), dpi)
        } else {
            0
        },
        is_active,
        occ_ptr,
        occ_press,
        can_move: allow_move,
        can_resize_title: allow_move && cur.resizable,
        cur_ptr: ui.pointer_pos_px().map(|(x, y)| PointPx::new(x, y)),
        any_press: ui.pointer_press_pos_px().map(|(x, y)| PointPx::new(x, y)),
    };
    let mut drag = sync_chrome_drag(ui.memory, win_id, None);
    let (mut changed, mut closed) = (false, false);
    let step = run_chrome_header(ui, win_id, title, &lay, &cfg, &mut drag);
    if let Some(mv) = step.moved_rect {
        let nx = px_to_logical(mv.x.saturating_sub(bounds.x), dpi);
        let ny = px_to_logical(mv.y.saturating_sub(bounds.y), dpi);
        if nx != cur.x_logical || ny != cur.y_logical {
            (cur.x_logical, cur.y_logical) = (nx, ny);
            changed = true;
        }
    }
    if let Some(rz) = step.resized_rect {
        changed |= apply_tool_rect(cur, rz, bounds, dpi, min_wl, min_hl, true);
    }
    if step.clicked_btn == ChromeButton::Close && cur.closable {
        cur.open = false;
        closed = true;
        changed = true;
    }
    if !closed && !lay.body_rect.is_empty() {
        ui.scope_rect(lay.body_rect, true, |u| u.with_id(win_id, build_body));
    }
    if !closed
        && cur.resizable
        && let Some(rz) = run_resize_strips(ui, win_id, &cfg, &mut drag)
    {
        changed |= apply_tool_rect(cur, rz, bounds, dpi, min_wl, min_hl, allow_move);
    }
    sync_chrome_drag(ui.memory, win_id, Some(drag));
    (changed, closed)
}

fn apply_tool_rect(
    cur: &mut ToolWindowState,
    r: RectPx,
    bounds: RectPx,
    dpi: u16,
    mwl: i32,
    mhl: i32,
    with_pos: bool,
) -> bool {
    let nw = px_to_logical(r.width as i32, dpi).max(mwl);
    let nh = px_to_logical(r.height as i32, dpi).max(mhl);
    let mut diff = nw != cur.w_logical || nh != cur.h_logical;
    (cur.w_logical, cur.h_logical) = (nw, nh);
    if with_pos {
        let nx = px_to_logical(r.x.saturating_sub(bounds.x), dpi);
        let ny = px_to_logical(r.y.saturating_sub(bounds.y), dpi);
        diff |= nx != cur.x_logical || ny != cur.y_logical;
        (cur.x_logical, cur.y_logical) = (nx, ny);
    }
    diff
}

#[allow(clippy::too_many_arguments)]
fn run_owned_child<C: UiCmd>(
    ui: &mut Ui<C>,
    win_id: ControlId,
    title: &str,
    state: &Signal<ToolWindowState>,
    cur: &mut ToolWindowState,
    now_us: u64,
    pal_wid: Option<PalWindowId>,
    build_body: &mut dyn FnMut(&mut Ui<C>),
) -> ToolWindowResponse {
    let mut bridge = take_tool_window_bridge(ui.memory);
    let (mut cmem, cevs, close_req, csz, cdpi) = bridge.take_child_context(win_id);
    if close_req {
        cur.open = false;
        state.set(*cur);
        bridge.store_child_result(win_id, cmem, None, RectPx::default(), cur.to_geom(), true);
        put_tool_window_bridge(ui.memory, bridge);
        return ToolWindowResponse {
            open: false,
            closed_this_frame: true,
            is_os_owned_window: true,
            pal_window_id: pal_wid,
            rect_px: RectPx::default(),
        };
    }
    put_tool_window_bridge(ui.memory, bridge);
    let dpi = if cdpi == 0 { ui.dpi_scale_q8_8() } else { cdpi };
    let (min_wl, min_hl) = (cur.min_w_logical.max(40), cur.min_h_logical.max(32));
    let w_px = if csz.0 > 0 {
        csz.0
    } else {
        logical_to_px(cur.w_logical.max(min_wl), dpi).max(1) as u32
    };
    let h_px = if csz.1 > 0 {
        csz.1
    } else {
        logical_to_px(cur.h_logical.max(min_hl), dpi).max(1) as u32
    };
    let outer = RectPx::new(0, 0, w_px, h_px);
    let (mut changed, mut closed) = (false, false);
    let res = Ui::<C>::try_run_frame_with_resources(
        &mut cmem,
        w_px,
        h_px,
        dpi,
        ui.theme,
        cevs.as_slice(),
        now_us,
        ui.resources,
        |cui| {
            let (ch, cl) = eval_tool_chrome(
                cui, win_id, title, outer, outer, dpi, min_wl, min_hl, false, true, false, false,
                cur, build_body,
            );
            (changed, closed) = (ch, cl);
        },
    );
    let out_opt = res.ok().map(|out| {
        if !out.emitted_cmds.is_empty() {
            ui.emitted_cmds.extend(out.emitted_cmds);
            ui.request_repaint();
        }
        ChildRenderOutput {
            display_list: out.display_list,
            requested_cursor: out.requested_cursor,
            ime_spot_px: out.ime_spot_px,
            needs_repaint: out.needs_repaint,
            stream_bindings: out.stream_bindings,
        }
    });
    if changed {
        state.set(*cur);
        ui.request_repaint();
    }
    let rpx = RectPx::new(
        logical_to_px(cur.x_logical, dpi),
        logical_to_px(cur.y_logical, dpi),
        w_px,
        h_px,
    );
    let mut bridge = take_tool_window_bridge(ui.memory);
    bridge.store_child_result(
        win_id,
        cmem,
        if closed { None } else { out_opt },
        rpx,
        cur.to_geom(),
        false,
    );
    put_tool_window_bridge(ui.memory, bridge);
    ToolWindowResponse {
        open: cur.open,
        closed_this_frame: closed,
        is_os_owned_window: true,
        pal_window_id: pal_wid,
        rect_px: rpx,
    }
}

fn run_floating<C: UiCmd>(
    ui: &mut Ui<C>,
    win_id: ControlId,
    title: &str,
    state: &Signal<ToolWindowState>,
    cur: &mut ToolWindowState,
    build_body: &mut dyn FnMut(&mut Ui<C>),
) -> ToolWindowResponse {
    let (dpi, vp, frame) = (ui.dpi_scale_q8_8(), ui.viewport_rect(), ui.frame_index());
    let style = ChromeStyle::SlimTool;
    let th = style.title_height_px(dpi);
    let min_wl = cur.min_w_logical.max(40);
    let min_hl = cur
        .min_h_logical
        .max(style.title_height_logical().saturating_add(16));
    let outer = RectPx::new(
        vp.x.saturating_add(logical_to_px(cur.x_logical, dpi)),
        vp.y.saturating_add(logical_to_px(cur.y_logical, dpi)),
        logical_to_px(cur.w_logical.max(min_wl), dpi).max(1) as u32,
        logical_to_px(cur.h_logical.max(min_hl), dpi).max(th.max(1)) as u32,
    );
    let cur_ptr = ui.pointer_pos_px().map(|(x, y)| PointPx::new(x, y));
    let any_prs = ui.pointer_press_pos_px().map(|(x, y)| PointPx::new(x, y));
    let pext = cur_ptr.is_some_and(|p| {
        ui.memory
            .is_blocked_by_curr_higher_layer(LayerId::Floating, p)
    });
    let prext = any_prs.is_some_and(|p| {
        ui.memory
            .is_blocked_by_curr_higher_layer(LayerId::Floating, p)
    });
    let (rank, occ_ptr, occ_prs, raised, active) = eval_floating_z(
        ui.memory,
        TOOL_Z_TABLE_ID,
        win_id,
        outer,
        frame,
        cur_ptr,
        any_prs,
        pext,
        prext,
    );
    let hit_start = ui.memory.curr_hits.floating.len();
    let (mut changed, mut closed) = (false, false);
    ui.with_layer_rect(LayerId::Floating, outer, true, |u| {
        let (ch, cl) = eval_tool_chrome(
            u, win_id, title, outer, vp, dpi, min_wl, min_hl, true, active, occ_ptr, occ_prs, cur,
            build_body,
        );
        (changed, closed) = (ch, cl);
    });
    let hit_end = ui.memory.curr_hits.floating.len();
    reorder_floating_hits(ui.memory, TOOL_Z_TABLE_ID, frame, hit_start, hit_end, rank);
    if closed {
        remove_floating_z(ui.memory, TOOL_Z_TABLE_ID, win_id);
    }
    if changed {
        state.set(*cur);
        ui.request_repaint();
    } else if raised {
        ui.request_repaint();
    }
    let mut bridge = take_tool_window_bridge(ui.memory);
    if let Some(idx) = bridge.entry_index(win_id)
        && let Some(e) = bridge.entries.get_mut(idx)
    {
        (e.desired, e.last_rect_px) = (cur.to_geom(), outer);
    }
    put_tool_window_bridge(ui.memory, bridge);
    ToolWindowResponse {
        open: cur.open,
        closed_this_frame: closed,
        is_os_owned_window: false,
        pal_window_id: None,
        rect_px: outer,
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// `ToolWindowState` シグナルの固定 ID でツール窓を構築します。
    pub fn tool_window<F>(
        &mut self,
        title: &str,
        state: &Signal<ToolWindowState>,
        build_body: F,
    ) -> ToolWindowResponse
    where
        F: FnOnce(&mut Ui<C>),
    {
        ToolWindow::new(title, state).show(self, state, build_body)
    }
}
