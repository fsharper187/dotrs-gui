//! 任意座標ポップアップメニューおよび右クリック連携コンテキストメニュー。

use crate::color::RectPx;
use crate::resources::FontSlotId;
use crate::ui::context::Ui;
use crate::ui::popup_overlay::{MAX_MENU_DEPTH, PopupCascadeState, clamp_popup_rect};
use crate::ui::types::{ControlId, ControlResponse, IntoControlKey, UiCmd, resolve_control_id};
use crate::widgets::label::{RawControlKey, fnv1a_64_tagged, scoped_hash_id};
use crate::widgets::menu_common::{MenuScope, measure_menu_panel, run_menu_cascade};

/// ポップアップ／コンテキストメニュー 1 フレーム分の応答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PopupMenuResponse {
    pub is_open: bool,
    pub root_rect: Option<RectPx>,
    pub action_triggered: bool,
}

impl PopupMenuResponse {
    const fn closed() -> Self {
        Self {
            is_open: false,
            root_rect: None,
            action_triggered: false,
        }
    }
}

/// 任意物理座標へ開く独立ポップアップメニュー。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PopupMenu {
    key: RawControlKey,
    font_slot: FontSlotId,
    ppem_px: u16,
}

impl PopupMenu {
    /// 識別キーを指定してポップアップメニューを生成する。
    pub fn new<K: IntoControlKey>(key: K) -> Self {
        let (raw, is_stable) = key.into_control_key();
        Self {
            key: RawControlKey(raw, is_stable),
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
        }
    }

    /// 描画に使用するフォントスロットを指定する。
    pub const fn font(mut self, font_slot: FontSlotId) -> Self {
        self.font_slot = font_slot;
        self
    }

    /// フォントサイズ（物理 ppem、`0` は既定ストライク）を指定する。
    pub const fn ppem(mut self, ppem_px: u16) -> Self {
        self.ppem_px = ppem_px;
        self
    }

    /// 開閉状態に応じて `LayerId::Popup` 上へポップアップメニューを描画・処理する。
    pub fn show<'a, C: UiCmd>(
        self,
        ui: &mut Ui<C>,
        build: impl FnOnce(&mut MenuScope<'a, C>),
    ) -> PopupMenuResponse {
        let popup_id = resolve_control_id(ui.scope_salt, self.key);
        show_popup_by_id(ui, popup_id, self.font_slot, self.ppem_px, build)
    }
}

/// 対象コントロールの右クリック（`secondary_clicked`）に連動するコンテキストメニュー。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContextMenu<'t> {
    target: &'t ControlResponse,
    font_slot: FontSlotId,
    ppem_px: u16,
}

impl<'t> ContextMenu<'t> {
    /// 対象コントロール応答を参照してコンテキストメニューを生成する。
    pub const fn new(target: &'t ControlResponse) -> Self {
        Self {
            target,
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
        }
    }

    /// 描画に使用するフォントスロットを指定する。
    pub const fn font(mut self, font_slot: FontSlotId) -> Self {
        self.font_slot = font_slot;
        self
    }

    /// フォントサイズ（物理 ppem、`0` は既定ストライク）を指定する。
    pub const fn ppem(mut self, ppem_px: u16) -> Self {
        self.ppem_px = ppem_px;
        self
    }

    /// 右クリック検知でオープンし、展開中は `LayerId::Popup` 上に描画・処理する。
    pub fn show<'a, C: UiCmd>(
        self,
        ui: &mut Ui<C>,
        build: impl FnOnce(&mut MenuScope<'a, C>),
    ) -> PopupMenuResponse {
        let popup_id = derive_context_menu_id(self.target.id);
        if self.target.secondary_clicked {
            let fallback_y =
                self.target
                    .rect
                    .bottom()
                    .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
            let anchor = ui
                .pointer_pos_px()
                .unwrap_or((self.target.rect.x, fallback_y));
            let state = PopupCascadeState {
                open: true,
                anchor_px: anchor,
                opened_frame: ui.frame_index(),
                active_top_index: None,
                depth: 0,
                open_sub_indices: [None; MAX_MENU_DEPTH],
                focused_item_indices: [None; MAX_MENU_DEPTH],
            };
            ui.set_popup_state(popup_id, state);
        }
        show_popup_by_id(ui, popup_id, self.font_slot, self.ppem_px, build)
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 指定キーのポップアップメニューを任意物理座標で開く。
    pub fn open_popup_menu<K: IntoControlKey>(&mut self, key: K, anchor_pos_px: (i32, i32)) {
        let popup_id = resolve_control_id(self.scope_salt, key);
        let state = PopupCascadeState {
            open: true,
            anchor_px: anchor_pos_px,
            opened_frame: self.frame_index(),
            active_top_index: None,
            depth: 0,
            open_sub_indices: [None; MAX_MENU_DEPTH],
            focused_item_indices: [None; MAX_MENU_DEPTH],
        };
        self.set_popup_state(popup_id, state);
    }

    /// 指定キーのポップアップメニューを閉じる。
    pub fn close_popup_menu<K: IntoControlKey>(&mut self, key: K) {
        let popup_id = resolve_control_id(self.scope_salt, key);
        self.close_popup_state(popup_id);
    }

    /// 指定キーのポップアップメニューが現在開いているかを返す。
    pub fn is_popup_menu_open<K: IntoControlKey>(&self, key: K) -> bool {
        let popup_id = resolve_control_id(self.scope_salt, key);
        self.popup_state(popup_id).open
    }

    /// 指定キーのポップアップメニューを描画・処理するショートハンド。
    pub fn popup_menu<'a, K: IntoControlKey>(
        &mut self,
        key: K,
        build: impl FnOnce(&mut MenuScope<'a, C>),
    ) -> PopupMenuResponse {
        PopupMenu::new(key).show(self, build)
    }

    /// 対象コントロールの右クリック連動コンテキストメニューを描画・処理するショートハンド。
    pub fn context_menu<'a>(
        &mut self,
        target: &ControlResponse,
        build: impl FnOnce(&mut MenuScope<'a, C>),
    ) -> PopupMenuResponse {
        ContextMenu::new(target).show(self, build)
    }
}

fn derive_context_menu_id(target_id: ControlId) -> ControlId {
    let h = fnv1a_64_tagged(b"DG:CTXM", &target_id.0.to_le_bytes());
    scoped_hash_id(h)
}

fn show_popup_by_id<'a, C: UiCmd>(
    ui: &mut Ui<C>,
    popup_id: ControlId,
    font_slot: FontSlotId,
    ppem_px: u16,
    build: impl FnOnce(&mut MenuScope<'a, C>),
) -> PopupMenuResponse {
    let state = ui.popup_state(popup_id);
    if !state.open {
        return PopupMenuResponse::closed();
    }

    let mut scope = MenuScope::new();
    build(&mut scope);

    let metrics = measure_menu_panel(ui, scope.items.as_slice(), font_slot, ppem_px);
    let root_rect = clamp_popup_rect(
        state.anchor_px,
        (metrics.panel_w, metrics.panel_h),
        ui.viewport_rect(),
    );
    let outcome = run_menu_cascade(
        ui,
        popup_id,
        root_rect,
        metrics,
        scope.items.as_mut_slice(),
        font_slot,
        ppem_px,
        state,
        &[],
        false,
    );

    PopupMenuResponse {
        is_open: !outcome.closed,
        root_rect: Some(root_rect),
        action_triggered: outcome.triggered,
    }
}
