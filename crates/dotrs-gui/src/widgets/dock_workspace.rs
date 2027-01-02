//! VS Code 型 5 ゾーン動的ドッキングワークスペース（フラットスコープ実行・5 ゾーン DnD）。

use alloc::string::String;
use alloc::vec::Vec;
use core::hash::Hash;

use crate::color::{PointPx, RectPx};
use crate::reactive::Signal;
use crate::ui::context::Ui;
use crate::ui::types::{
    ControlId, IntoControlKey, LayerId, SizeSpec, UiCmd, rect_contains_point, resolve_control_id,
};
use crate::widgets::dock_state::{DockDropZone, DockLeafId, DockState};
use crate::widgets::dock_workspace_dnd::{
    HdrCfg, compute_preview_rect, hit_test_drop_zone, resolve_layout, resolve_title,
    run_leaf_header, run_splitter,
};
use crate::widgets::window_chrome::logical_to_px;

/// 1 フレーム分の `DockWorkspace` 応答。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DockWorkspaceResponse<Pane> {
    pub active_pane: Option<Pane>,
    pub closed_pane: Option<Pane>,
    pub docked_event: Option<(Pane, DockLeafId, DockDropZone)>,
    pub preview_zone: Option<(DockLeafId, DockDropZone, RectPx)>,
}

/// VS Code 型 5 ゾーン動的ドッキングワークスペースビルダー。
pub struct DockWorkspace<'a, Pane> {
    state: &'a Signal<DockState<Pane>>,
    closable_tabs: bool,
    min_leaf_w_logical: i32,
    min_leaf_h_logical: i32,
    tab_height_logical: i32,
    splitter_thickness_logical: i32,
    title_fn: Option<fn(&Pane) -> String>,
    size: SizeSpec,
}

impl<'a, Pane> DockWorkspace<'a, Pane> {
    /// 既定構成で `DockWorkspace` を生成します。
    pub const fn new(state: &'a Signal<DockState<Pane>>) -> Self {
        Self {
            state,
            closable_tabs: true,
            min_leaf_w_logical: 80,
            min_leaf_h_logical: 60,
            tab_height_logical: 26,
            splitter_thickness_logical: 5,
            title_fn: None,
            size: SizeSpec::FILL,
        }
    }
    pub const fn closable_tabs(mut self, closable: bool) -> Self {
        self.closable_tabs = closable;
        self
    }
    pub const fn min_leaf_size_logical(mut self, min_w: i32, min_h: i32) -> Self {
        self.min_leaf_w_logical = if min_w < 24 { 24 } else { min_w };
        self.min_leaf_h_logical = if min_h < 24 { 24 } else { min_h };
        self
    }
    pub const fn tab_height_logical(mut self, h: i32) -> Self {
        self.tab_height_logical = if h < 18 { 18 } else { h };
        self
    }
    pub const fn splitter_thickness_logical(mut self, t: i32) -> Self {
        self.splitter_thickness_logical = if t < 2 { 2 } else { t };
        self
    }
    pub const fn title_fn(mut self, f: fn(&Pane) -> String) -> Self {
        self.title_fn = Some(f);
        self
    }
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = size;
        self
    }

    /// 2 パス・フラットスコープ方式でドッキング空間を構築・描画します。
    pub fn show<C: UiCmd, K: IntoControlKey, F>(
        self,
        ui: &mut Ui<C>,
        key: K,
        mut build_pane: F,
    ) -> DockWorkspaceResponse<Pane>
    where
        Pane: Clone + Eq + Hash + Send + Sync + 'static,
        F: FnMut(Pane, &mut Ui<C>),
    {
        let ws_id = resolve_control_id(ui.scope_salt, key);
        self.show_core(ui, ws_id, &mut build_pane)
    }

    fn show_core<C: UiCmd>(
        self,
        ui: &mut Ui<C>,
        ws_id: ControlId,
        build_pane: &mut dyn FnMut(Pane, &mut Ui<C>),
    ) -> DockWorkspaceResponse<Pane>
    where
        Pane: Clone + Eq + Hash + Send + Sync + 'static,
    {
        let ws_rect = ui.allocate_space(self.size);
        let dpi = ui.dpi_scale_q8_8();
        let theme = *ui.theme();
        let bpx = logical_to_px(1, dpi).max(1) as u32;
        let sp_px = logical_to_px(self.splitter_thickness_logical, dpi).max(2);
        let tab_h = logical_to_px(self.tab_height_logical, dpi).max(18) as u32;
        let min_w_px = logical_to_px(self.min_leaf_w_logical, dpi).max(24);
        let min_h_px = logical_to_px(self.min_leaf_h_logical, dpi).max(24);
        ui.paint(|p| {
            p.fill_rect(ws_rect, theme.window_bg);
            p.border_rect(ws_rect, bpx, theme.border);
        });

        let mut dock = self.state.get();
        let (mut dirty, mut closed_pane, mut docked_event, mut preview_zone) =
            (false, None, None, None);

        // パス 1: 純整数ツリー走査でフラットなスプリッタ／リーフ配列を算出。
        let (mut splitters, mut leaves) = (Vec::new(), Vec::new());
        if let Some(root) = dock.root() {
            resolve_layout(
                root,
                ws_rect,
                sp_px,
                min_w_px,
                min_h_px,
                &mut splitters,
                &mut leaves,
            );
        }

        // パス 2: スプリッタ操作・描画（非ジェネリックヘルパ）。
        for sp in &splitters {
            if let Some(ratio_bp) = run_splitter(ui, ws_id, sp) {
                dirty |= dock.set_split_ratio(sp.split_id, ratio_bp);
            }
        }

        // パス 3: フラットスコープで各リーフのタブヘッダとアクティブペインを描画。
        let cur_ptr = ui.pointer_pos_px().map(|(x, y)| PointPx::new(x, y));
        let any_press = ui.pointer_press_pos_px().map(|(x, y)| PointPx::new(x, y));
        let left_press = ui.memory.bridge.press_pos_px;
        let focused_leaf = dock.focused_leaf_id();
        let drag_thr = logical_to_px(5, dpi).max(3) as u64;
        let (mut pend_act, mut pend_close, mut pend_reord) = (None, None, None);
        let cfg = HdrCfg {
            ws_id,
            bpx,
            dpi,
            closable: self.closable_tabs,
            drag_thr,
            cur_ptr,
            any_press,
            left_press,
        };

        for leaf in &leaves {
            let Some((tabs_ref, active_idx)) = dock.leaf_tabs(leaf.leaf_id) else {
                continue;
            };
            let tabs: Vec<Pane> = tabs_ref.to_vec();
            let hh = tab_h.min(leaf.rect.height);
            let hdr_rect = RectPx::new(leaf.rect.x, leaf.rect.y, leaf.rect.width, hh);
            let body_rect = RectPx::new(
                leaf.rect.x,
                leaf.rect.y.saturating_add(hh as i32),
                leaf.rect.width,
                leaf.rect.height.saturating_sub(hh),
            );
            let titles: Vec<String> = tabs
                .iter()
                .map(|p| resolve_title(&mut dock, p, self.title_fn))
                .collect();
            let act = run_leaf_header(
                ui,
                &cfg,
                leaf.leaf_id,
                hdr_rect,
                &titles,
                active_idx,
                focused_leaf == Some(leaf.leaf_id),
            );
            if let Some(idx) = act.activate_idx
                && let Some(p) = tabs.get(idx)
            {
                pend_act = Some(p.clone());
            }
            if let Some(idx) = act.close_idx
                && let Some(p) = tabs.get(idx)
            {
                pend_close = Some(p.clone());
            }
            if let Some(r) = act.reorder {
                pend_reord = Some(r);
            }

            // 常にワークスペース直下の同一フラット親スコープから stable_pane_id を適用！
            if !body_rect.is_empty()
                && let Some(ap) = tabs.get(active_idx).or_else(|| tabs.first()).cloned()
            {
                let stable_id = dock.stable_control_id_for_pane(&ap);
                ui.paint(|p| {
                    p.fill_rect(body_rect, theme.panel_bg);
                    p.border_rect(leaf.rect, bpx, theme.border);
                });
                ui.with_id(stable_id, |pane_ui| {
                    pane_ui.scope_rect(body_rect, true, |inner| build_pane(ap, inner))
                });
            }
        }

        if let Some(p) = pend_act {
            dirty |= dock.activate_pane(&p);
        }
        if let Some((lid, from, to)) = pend_reord {
            dirty |= dock.reorder_tabs_in_leaf(lid, from, to);
        }
        if let Some(p) = pend_close
            && dock.close_pane(&p)
        {
            closed_pane = Some(p);
            dirty = true;
        }

        // パス 4: 5 ゾーン DnD プレビュー枠（LayerId::Overlay）およびドロップ確定。
        let payload_opt = ui
            .memory
            .drag_payload::<DockDragPayload>()
            .filter(|pl| pl.workspace_id == ws_id)
            .copied();
        if let (Some(pl), Some(pos)) = (payload_opt, cur_ptr)
            && !ui
                .memory
                .is_blocked_by_curr_higher_layer(LayerId::Base, pos)
            && let Some(tgt) = leaves.iter().find(|l| rect_contains_point(l.rect, pos))
        {
            let zone = hit_test_drop_zone(tgt.rect, pos);
            let src_len = dock.leaf_tabs(pl.source_leaf).map_or(0, |(t, _)| t.len());
            if !(pl.source_leaf == tgt.leaf_id && src_len == 1) {
                let prect = compute_preview_rect(tgt.rect, zone);
                if ui.memory.frame.left_released {
                    let dropped = ui
                        .memory
                        .take_dropped_payload::<DockDragPayload>()
                        .unwrap_or(pl);
                    let src_pane = dock
                        .leaf_tabs(dropped.source_leaf)
                        .and_then(|(t, _)| t.get(dropped.tab_index))
                        .cloned();
                    if let Some(pane) = src_pane
                        && dock.dock_pane_to_zone(pane.clone(), tgt.leaf_id, zone)
                    {
                        docked_event = Some((pane, tgt.leaf_id, zone));
                        dirty = true;
                    }
                } else {
                    preview_zone = Some((tgt.leaf_id, zone, prect));
                    ui.paint(|p| {
                        p.with_layer(LayerId::Overlay, |ov| {
                            ov.fill_rect(prect, theme.overlay_preview_fill);
                            ov.border_rect(prect, 2, theme.overlay_preview_border);
                        })
                    });
                }
            }
        }

        let active_pane = dock.active_pane().cloned();
        if dirty {
            self.state.set(dock);
            ui.request_repaint();
        }
        DockWorkspaceResponse {
            active_pane,
            closed_pane,
            docked_event,
            preview_zone,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct DockDragPayload {
    pub(crate) workspace_id: ControlId,
    pub(crate) source_leaf: DockLeafId,
    pub(crate) tab_index: usize,
}

impl<C: UiCmd> Ui<'_, C> {
    /// `DockState` シグナルの固定 ID で VS Code 型 5 ゾーン動的ドッキング空間を構築します。
    pub fn dock_workspace<Pane, F>(
        &mut self,
        state: &Signal<DockState<Pane>>,
        build_pane: F,
    ) -> DockWorkspaceResponse<Pane>
    where
        Pane: Clone + Eq + Hash + Send + Sync + 'static,
        F: FnMut(Pane, &mut Ui<C>),
    {
        DockWorkspace::new(state).show(self, state, build_pane)
    }
}
