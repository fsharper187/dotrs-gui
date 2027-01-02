//! 単一 HWND 内 `LayerId::Floating` フローティング小窓（Z 順昇格・背面遮断・8 方向リサイズ）。

use crate::color::{PointPx, RectPx};
use crate::reactive::Signal;
use crate::ui::context::Ui;
use crate::ui::types::{IntoControlKey, LayerId, UiCmd, resolve_control_id};
use crate::widgets::window_chrome::{
    ChromeButton, ChromeButtonsSpec, ChromeStepConfig, ChromeStyle, DEFAULT_BORDER_GRIP_LOGICAL,
    DEFAULT_CORNER_GRIP_LOGICAL, DEFAULT_MIN_GRAB_WIDTH_LOGICAL, FLOATING_Z_TABLE_ID,
    compute_chrome_layout, eval_floating_z, logical_to_px, px_to_logical, remove_floating_z,
    reorder_floating_hits, run_chrome_header, run_resize_strips, sync_chrome_drag,
};

/// フローティング小窓の開閉・折りたたみ・論理座標サイズ状態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloatingWindowState {
    pub open: bool,
    pub collapsed: bool,
    pub x_logical: i32,
    pub y_logical: i32,
    pub w_logical: i32,
    pub h_logical: i32,
    pub min_w_logical: i32,
    pub min_h_logical: i32,
}

impl FloatingWindowState {
    pub const fn new(x_logical: i32, y_logical: i32, w_logical: i32, h_logical: i32) -> Self {
        Self {
            open: true,
            collapsed: false,
            x_logical,
            y_logical,
            w_logical,
            h_logical,
            min_w_logical: 120,
            min_h_logical: 64,
        }
    }
    pub const fn with_open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }
    pub const fn with_collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }
    pub const fn with_min_size(mut self, min_w_logical: i32, min_h_logical: i32) -> Self {
        self.min_w_logical = min_w_logical;
        self.min_h_logical = min_h_logical;
        self
    }
}

/// 1 フレーム分の `FloatingWindow` 応答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloatingWindowResponse {
    pub open: bool,
    pub collapsed: bool,
    pub raised: bool,
    pub closed_this_frame: bool,
    pub outer_rect: RectPx,
    pub body_rect: Option<RectPx>,
}

/// 単一 HWND 内の `LayerId::Floating` 上に描画する独立フローティング小窓ビルダー。
#[derive(Clone, Copy, Debug)]
pub struct FloatingWindow<'a> {
    title: &'a str,
    state: &'a Signal<FloatingWindowState>,
    closable: bool,
    collapsible: bool,
    resizable: bool,
    snap_distance_logical: i32,
}

impl<'a> FloatingWindow<'a> {
    pub const fn new(title: &'a str, state: &'a Signal<FloatingWindowState>) -> Self {
        Self {
            title,
            state,
            closable: true,
            collapsible: true,
            resizable: true,
            snap_distance_logical: 0,
        }
    }
    pub const fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }
    pub const fn collapsible(mut self, collapsible: bool) -> Self {
        self.collapsible = collapsible;
        self
    }
    pub const fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }
    pub const fn snap_distance_logical(mut self, dist_logical: i32) -> Self {
        self.snap_distance_logical = dist_logical;
        self
    }

    /// フローティング小窓を構築・描画します。
    pub fn show<C: UiCmd, K: IntoControlKey, F>(
        self,
        ui: &mut Ui<C>,
        key: K,
        build_body: F,
    ) -> FloatingWindowResponse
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
        self.show_id(ui, win_id, &mut body_fn)
    }

    fn show_id<C: UiCmd>(
        self,
        ui: &mut Ui<C>,
        win_id: crate::ui::types::ControlId,
        build_body: &mut dyn FnMut(&mut Ui<C>),
    ) -> FloatingWindowResponse {
        let mut cur = self.state.get();
        let frame = ui.frame_index();
        if !cur.open {
            remove_floating_z(ui.memory, FLOATING_Z_TABLE_ID, win_id);
            return FloatingWindowResponse {
                open: false,
                collapsed: cur.collapsed,
                raised: false,
                closed_this_frame: false,
                outer_rect: RectPx::default(),
                body_rect: None,
            };
        }

        let (dpi, vp) = (ui.dpi_scale_q8_8(), ui.viewport_rect());
        let style = ChromeStyle::Standard;
        let title_h = style.title_height_px(dpi);
        let bgrip = logical_to_px(DEFAULT_BORDER_GRIP_LOGICAL, dpi).max(3);
        let min_wl = cur.min_w_logical.max(40);
        let min_hl = cur
            .min_h_logical
            .max(style.title_height_logical().saturating_add(16));
        let outer = RectPx::new(
            vp.x.saturating_add(logical_to_px(cur.x_logical, dpi)),
            vp.y.saturating_add(logical_to_px(cur.y_logical, dpi)),
            logical_to_px(cur.w_logical.max(min_wl), dpi).max(1) as u32,
            if cur.collapsed {
                title_h.max(1) as u32
            } else {
                logical_to_px(cur.h_logical.max(min_hl), dpi).max(title_h.max(1)) as u32
            },
        );
        let cur_ptr = ui.pointer_pos_px().map(|(x, y)| PointPx::new(x, y));
        let any_press = ui.pointer_press_pos_px().map(|(x, y)| PointPx::new(x, y));
        let ptr_ext = cur_ptr.is_some_and(|p| {
            ui.memory
                .is_blocked_by_curr_higher_layer(LayerId::Floating, p)
        });
        let prs_ext = any_press.is_some_and(|p| {
            ui.memory
                .is_blocked_by_curr_higher_layer(LayerId::Floating, p)
        });
        let (rank, occ_ptr, occ_press, raised, is_active) = eval_floating_z(
            ui.memory,
            FLOATING_Z_TABLE_ID,
            win_id,
            outer,
            frame,
            cur_ptr,
            any_press,
            ptr_ext,
            prs_ext,
        );
        let spec = ChromeButtonsSpec {
            show_collapse: self.collapsible,
            is_collapsed: cur.collapsed,
            show_close: self.closable,
            ..ChromeButtonsSpec::default()
        };
        let layout = compute_chrome_layout(outer, style, spec, dpi, cur.collapsed);
        let body_opt = (!cur.collapsed && !layout.body_rect.is_empty()).then_some(layout.body_rect);
        let cfg = ChromeStepConfig {
            outer,
            bounds: vp,
            spec,
            title_h,
            bgrip,
            cgrip: logical_to_px(DEFAULT_CORNER_GRIP_LOGICAL, dpi).max(bgrip),
            min_wp: logical_to_px(min_wl, dpi).max(1),
            min_hp: logical_to_px(min_hl, dpi).max(title_h.saturating_add(1)),
            min_grab: logical_to_px(DEFAULT_MIN_GRAB_WIDTH_LOGICAL, dpi).max(24),
            snap_px: logical_to_px(self.snap_distance_logical.max(0), dpi),
            is_active,
            occ_ptr,
            occ_press,
            can_move: true,
            can_resize_title: !cur.collapsed && self.resizable,
            cur_ptr,
            any_press,
        };
        let mut drag = sync_chrome_drag(ui.memory, win_id, None);
        let (mut changed, mut closed_now) = (false, false);
        let hit_start = ui.memory.curr_hits.floating.len();

        ui.with_layer_rect(LayerId::Floating, outer, true, |ui| {
            let step = run_chrome_header(ui, win_id, self.title, &layout, &cfg, &mut drag);
            if let Some(mv) = step.moved_rect {
                changed |= set_pos(&mut cur, mv, vp, dpi);
            }
            if let Some(rz) = step.resized_rect {
                changed |= set_rect(&mut cur, rz, vp, min_wl, min_hl, dpi);
            }
            match step.clicked_btn {
                ChromeButton::Close if self.closable => {
                    cur.open = false;
                    closed_now = true;
                    changed = true;
                }
                ChromeButton::Collapse if self.collapsible => {
                    cur.collapsed = !cur.collapsed;
                    changed = true;
                }
                _ => {}
            }
            if step.dbl_clicked_title && self.collapsible {
                cur.collapsed = !cur.collapsed;
                changed = true;
            }
            if !closed_now && let Some(br) = body_opt {
                ui.scope_rect(br, true, |ui| ui.with_id(win_id, build_body));
            }
            if !closed_now
                && !cur.collapsed
                && self.resizable
                && let Some(rz) = run_resize_strips(ui, win_id, &cfg, &mut drag)
            {
                changed |= set_rect(&mut cur, rz, vp, min_wl, min_hl, dpi);
            }
        });

        let hit_end = ui.memory.curr_hits.floating.len();
        reorder_floating_hits(
            ui.memory,
            FLOATING_Z_TABLE_ID,
            frame,
            hit_start,
            hit_end,
            rank,
        );
        sync_chrome_drag(ui.memory, win_id, Some(drag));
        if closed_now {
            remove_floating_z(ui.memory, FLOATING_Z_TABLE_ID, win_id);
        }
        if changed || raised {
            if changed {
                self.state.set(cur);
            }
            ui.request_repaint();
        }
        FloatingWindowResponse {
            open: cur.open,
            collapsed: cur.collapsed,
            raised,
            closed_this_frame: closed_now,
            outer_rect: outer,
            body_rect: if closed_now { None } else { body_opt },
        }
    }
}

fn set_pos(cur: &mut FloatingWindowState, r: RectPx, vp: RectPx, dpi: u16) -> bool {
    let (nx, ny) = (
        px_to_logical(r.x.saturating_sub(vp.x), dpi),
        px_to_logical(r.y.saturating_sub(vp.y), dpi),
    );
    let diff = nx != cur.x_logical || ny != cur.y_logical;
    (cur.x_logical, cur.y_logical) = (nx, ny);
    diff
}

fn set_rect(
    cur: &mut FloatingWindowState,
    r: RectPx,
    vp: RectPx,
    mwl: i32,
    mhl: i32,
    dpi: u16,
) -> bool {
    let nx = px_to_logical(r.x.saturating_sub(vp.x), dpi);
    let ny = px_to_logical(r.y.saturating_sub(vp.y), dpi);
    let nw = px_to_logical(r.width as i32, dpi).max(mwl);
    let nh = px_to_logical(r.height as i32, dpi).max(mhl);
    let diff =
        nx != cur.x_logical || ny != cur.y_logical || nw != cur.w_logical || nh != cur.h_logical;
    (cur.x_logical, cur.y_logical, cur.w_logical, cur.h_logical) = (nx, ny, nw, nh);
    diff
}

impl<C: UiCmd> Ui<'_, C> {
    /// `FloatingWindowState` シグナルの固定 ID でフローティング小窓を構築します。
    pub fn floating_window<F>(
        &mut self,
        title: &str,
        state: &Signal<FloatingWindowState>,
        build_body: F,
    ) -> FloatingWindowResponse
    where
        F: FnOnce(&mut Ui<C>),
    {
        FloatingWindow::new(title, state).show(self, state, build_body)
    }
}
