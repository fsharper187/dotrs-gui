//! 複数 `MainWindow` 共有のクロスウィンドウ D&D 状態および `Ui<C>` ウィンドウ操作 API。

use alloc::string::String;
use alloc::vec::Vec;

use dotrs_gui_pal::{PalBackendKind, PalWindowId, ScreenPointPx, WindowChromeMode, WindowState};

use crate::app::window_options::{WindowControlReq, WindowOptions, WindowRuntimeMeta};
use crate::color::PointPx;
use crate::ui::context::Ui;
use crate::ui::layout::scale_logical_to_px;
use crate::ui::types::UiCmd;

/// 複数 `MainWindow` 間で共有されるタブ D&D 状態。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedTabDrag {
    pub group_key: String,
    pub source_window: PalWindowId,
    pub tab_index: usize,
    pub tab_id: u64,
    pub grab_offset_px: PointPx,
    pub current_screen_pos_px: ScreenPointPx,
    pub target_window: Option<(PalWindowId, PointPx)>,
    pub released: bool,
    pub accepted_by_target: bool,
}

/// 同一プロセス内の全 `MainWindow` が共有するドラッグ＆ドロップ中継コンテキストです。
#[derive(Clone, Debug, Default)]
pub struct SharedDragContext {
    pub active_tab: Option<SharedTabDrag>,
    /// 画面外ドロップ等で元窓側へ確定通知されたかどうか。
    pub tear_off_pending_source: Option<(PalWindowId, ScreenPointPx, PointPx, usize, u64)>,
}

impl SharedDragContext {
    pub fn new() -> Self {
        Self::default()
    }

    /// クロスウィンドウのタブドラッグを開始します。
    pub fn begin_tab_drag(
        &mut self,
        group_key: &str,
        source_window: PalWindowId,
        tab_index: usize,
        tab_id: u64,
        grab_offset_px: PointPx,
        screen_pos_px: ScreenPointPx,
    ) {
        self.active_tab = Some(SharedTabDrag {
            group_key: String::from(group_key),
            source_window,
            tab_index,
            tab_id,
            grab_offset_px,
            current_screen_pos_px: screen_pos_px,
            target_window: None,
            released: false,
            accepted_by_target: false,
        });
        self.tear_off_pending_source = None;
    }

    /// ドラッグ終了時に不要になった共有状態を掃除します。
    pub fn clear_if_finished(&mut self) {
        if self.active_tab.as_ref().is_some_and(|d| d.released) {
            self.active_tab = None;
        }
    }

    /// アクティブなタブドラッグを即時破棄します。
    pub fn clear_all(&mut self) {
        self.active_tab = None;
        self.tear_off_pending_source = None;
    }

    /// ドラッグ中タブを現在ホバー中のターゲット窓（自身または別窓）で参照します。
    pub fn active_tab_for_group(&self, group_key: &str) -> Option<&SharedTabDrag> {
        self.active_tab
            .as_ref()
            .filter(|d| !group_key.is_empty() && d.group_key == group_key)
    }
}

/// 1 フレーム中のウィンドウメタ・制御要求・共有 D&D 参照を保持する内部ブリッジです。
#[derive(Default)]
pub(crate) struct WindowUiBridge {
    pub(crate) meta: WindowRuntimeMeta,
    pub(crate) requests: Vec<WindowControlReq>,
    pub(crate) shared_drag: SharedDragContext,
    pub(crate) next_placeholder_gen: u32,
}

impl WindowUiBridge {
    pub(crate) fn begin_frame(&mut self, meta: WindowRuntimeMeta, shared_drag: SharedDragContext) {
        self.meta = meta;
        self.requests.clear();
        self.shared_drag = shared_drag;
    }

    pub(crate) fn take_requests(&mut self) -> Vec<WindowControlReq> {
        core::mem::take(&mut self.requests)
    }

    pub(crate) fn alloc_placeholder_window_id(&mut self) -> PalWindowId {
        self.next_placeholder_gen = self.next_placeholder_gen.wrapping_add(1).max(1);
        PalWindowId::from_parts(u32::MAX, self.next_placeholder_gen)
    }
}

impl<'m, C: UiCmd> Ui<'m, C> {
    /// 現在の実行環境における PAL バックエンド種別を返します。
    pub const fn pal_backend_kind(&self) -> PalBackendKind {
        self.memory.win_bridge.meta.backend_kind
    }

    /// 現在描画中のウィンドウ識別子を返します。
    pub const fn window_id(&self) -> PalWindowId {
        self.memory.win_bridge.meta.window_id
    }

    /// 現在描画中のウィンドウの枠モードを返します。
    pub const fn window_chrome_mode(&self) -> WindowChromeMode {
        self.memory.win_bridge.meta.chrome_mode
    }

    /// 現在描画中のウィンドウの枠モード変更を要求します。
    pub fn set_window_chrome_mode(&mut self, mode: WindowChromeMode) {
        self.memory.win_bridge.meta.chrome_mode = mode;
        self.memory
            .win_bridge
            .requests
            .push(WindowControlReq::SetChromeMode(mode));
        self.needs_repaint = true;
    }

    /// 現在描画中のウィンドウ状態を返します。
    pub const fn window_state(&self) -> WindowState {
        self.memory.win_bridge.meta.window_state
    }

    /// 現在描画中のウィンドウ状態（通常・最小化・最大化・全画面）の変更を要求します。
    pub fn set_window_state(&mut self, state: WindowState) {
        self.memory.win_bridge.meta.window_state = state;
        self.memory
            .win_bridge
            .requests
            .push(WindowControlReq::SetState(state));
        self.needs_repaint = true;
    }

    /// 現在ボーダレス全画面モード中かを返します。
    pub const fn is_fullscreen(&self) -> bool {
        matches!(
            self.memory.win_bridge.meta.window_state,
            WindowState::Fullscreen
        )
    }

    /// ボーダレス全画面モードへの突入／解除を要求します。
    pub fn set_fullscreen(&mut self, fullscreen: bool) {
        let target = if fullscreen {
            WindowState::Fullscreen
        } else if self.is_fullscreen() {
            WindowState::Normal
        } else {
            self.window_state()
        };
        if fullscreen || self.is_fullscreen() {
            self.set_window_state(target);
        }
    }

    /// ウィンドウのユーザー操作によるリサイズ可否を返します。
    pub const fn is_window_resizable(&self) -> bool {
        self.memory.win_bridge.meta.resizable
    }

    /// ウィンドウのリサイズ可否を動的に切り替えます（`false` 時は最大化抑止連動）。
    pub fn set_window_resizable(&mut self, resizable: bool) {
        self.memory.win_bridge.meta.resizable = resizable;
        if !resizable && self.memory.win_bridge.meta.window_state == WindowState::Maximized {
            self.memory.win_bridge.meta.window_state = WindowState::Normal;
        }
        self.memory
            .win_bridge
            .requests
            .push(WindowControlReq::SetResizable(resizable));
        self.needs_repaint = true;
    }

    /// ウィンドウのクライアント領域左上スクリーン物理座標を返します。
    pub const fn window_position_px(&self) -> ScreenPointPx {
        self.memory.win_bridge.meta.position_px
    }

    /// ウィンドウの表示位置（スクリーン物理 px）の変更を要求します。
    pub fn set_window_position_px(&mut self, x_px: i32, y_px: i32) {
        self.memory.win_bridge.meta.position_px = ScreenPointPx::new(x_px, y_px);
        self.memory
            .win_bridge
            .requests
            .push(WindowControlReq::SetPositionPx(x_px, y_px));
        self.needs_repaint = true;
    }

    /// ウィンドウのクライアント物理寸法 `(width_px, height_px)` を返します。
    pub const fn window_size_px(&self) -> (u32, u32) {
        (self.screen_rect.width, self.screen_rect.height)
    }

    /// ウィンドウのクライアント物理寸法変更を要求します（固定サイズ時も実行）。
    pub fn set_window_size_px(&mut self, width_px: u32, height_px: u32) {
        self.memory.win_bridge.meta.size_px = (width_px, height_px);
        self.memory
            .win_bridge
            .requests
            .push(WindowControlReq::SetSizePx(width_px, height_px));
        self.needs_repaint = true;
    }

    /// ウィンドウのクライアント論理寸法変更を要求します（DPI Q8.8 変換）。
    pub fn set_window_size_logical(&mut self, width_logical: i32, height_logical: i32) {
        let w = scale_logical_to_px(width_logical.max(1), self.dpi_scale_q8_8).max(1) as u32;
        let h = scale_logical_to_px(height_logical.max(1), self.dpi_scale_q8_8).max(1) as u32;
        self.set_window_size_px(w, h);
    }

    /// ウィンドウ位置と物理寸法を同時変更します。
    pub fn set_window_bounds_px(&mut self, x_px: i32, y_px: i32, width_px: u32, height_px: u32) {
        self.memory.win_bridge.meta.position_px = ScreenPointPx::new(x_px, y_px);
        self.memory.win_bridge.meta.size_px = (width_px, height_px);
        self.memory
            .win_bridge
            .requests
            .push(WindowControlReq::SetBoundsPx(
                x_px, y_px, width_px, height_px,
            ));
        self.needs_repaint = true;
    }

    /// ウィンドウをスクリーン作業領域の中央へ配置します。
    pub fn center_window_on_screen(&mut self) {
        self.memory
            .win_bridge
            .requests
            .push(WindowControlReq::CenterOnScreen);
        self.needs_repaint = true;
    }

    /// ウィンドウの最小・最大クライアント論理寸法を設定します。
    pub fn set_window_min_max_size_logical(
        &mut self,
        min_logical: Option<(i32, i32)>,
        max_logical: Option<(i32, i32)>,
    ) {
        let dpi = self.dpi_scale_q8_8;
        let map_pair = |opt: Option<(i32, i32)>| {
            opt.map(|(w, h)| {
                (
                    scale_logical_to_px(w.max(0), dpi).max(0) as u32,
                    scale_logical_to_px(h.max(0), dpi).max(0) as u32,
                )
            })
        };
        self.memory
            .win_bridge
            .requests
            .push(WindowControlReq::SetMinMaxSizePx(
                map_pair(min_logical),
                map_pair(max_logical),
            ));
    }

    /// ウィンドウタイトル文字列の変更を要求します。
    pub fn set_window_title(&mut self, title: &str) {
        self.memory
            .win_bridge
            .requests
            .push(WindowControlReq::SetTitle(String::from(title)));
    }

    /// ウィンドウアイコン（BGRA8）の設定を要求します。
    pub fn set_window_icon_bgra8(&mut self, width_px: u32, height_px: u32, pixels_bgra8: &[u8]) {
        self.memory
            .win_bridge
            .requests
            .push(WindowControlReq::SetIconBgra8 {
                width_px,
                height_px,
                pixels_bgra8: pixels_bgra8.to_vec(),
            });
    }

    /// 最前面表示（Always On Top）の切替を要求します。
    pub fn set_window_always_on_top(&mut self, topmost: bool) {
        self.memory.win_bridge.meta.always_on_top = topmost;
        self.memory
            .win_bridge
            .requests
            .push(WindowControlReq::SetAlwaysOnTop(topmost));
    }

    /// OS ネイティブのウィンドウ移動ドラッグ開始を要求します。
    pub fn begin_window_drag_move(&mut self) {
        if !self.is_fullscreen() {
            self.memory
                .win_bridge
                .requests
                .push(WindowControlReq::BeginDragMove);
        }
    }

    /// 実行環境が複数トップレベル `MainWindow` を同時サポートするかを返します。
    pub const fn supports_multi_main_windows(&self) -> bool {
        self.memory.win_bridge.meta.supports_multi_main_windows
    }

    /// 新規トップレベル `MainWindow` の生成を要求します（ティック末尾で生成・反映）。
    pub fn request_open_main_window(&mut self, options: WindowOptions) -> PalWindowId {
        let placeholder = self.memory.win_bridge.alloc_placeholder_window_id();
        self.memory
            .win_bridge
            .requests
            .push(WindowControlReq::OpenMainWindow { options });
        self.needs_repaint = true;
        placeholder
    }

    /// ユーザー操作（`[×]` ボタン等）によるクローズ要求フローを発火します（`on_close_requested` 対象）。
    pub fn request_user_close_window(&mut self, window_id: PalWindowId) {
        self.memory
            .win_bridge
            .requests
            .push(WindowControlReq::UserCloseRequested(window_id));
        self.needs_repaint = true;
    }

    /// 指定 `MainWindow` をティック末尾の遅延安全クローズキューへ積みます。
    pub fn request_close_window(&mut self, window_id: PalWindowId) {
        self.memory
            .win_bridge
            .requests
            .push(WindowControlReq::CloseWindow {
                window: window_id,
                force: false,
            });
        self.needs_repaint = true;
    }

    /// `on_close_requested` を経由せず指定 `MainWindow` をティック末尾で確実に閉じます。
    pub fn request_close_window_now(&mut self, window_id: PalWindowId) {
        self.memory
            .win_bridge
            .requests
            .push(WindowControlReq::CloseWindow {
                window: window_id,
                force: true,
            });
        self.needs_repaint = true;
    }

    /// 共有 D&D コンテキストへの共有参照を返します。
    pub const fn shared_drag_context(&self) -> &SharedDragContext {
        &self.memory.win_bridge.shared_drag
    }

    /// 共有 D&D コンテキストへの可変参照を返します。
    pub fn shared_drag_context_mut(&mut self) -> &mut SharedDragContext {
        &mut self.memory.win_bridge.shared_drag
    }
}
