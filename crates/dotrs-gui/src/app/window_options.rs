//! 2 層ウィンドウ土台の設定 `WindowOptions`・実行時制御要求・余白ドラッグ移動判定。

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use dotrs_gui_pal::{
    FileDropQuota, KeyCode, KeyMod, PalBackendKind, PalWindowId, ScreenPointPx, WindowChromeMode,
    WindowDescriptor, WindowState, WindowVisibility,
};

use crate::ui::types::LayerId;

/// ウィンドウ生成時の既定外周リサイズ当たり幅（物理 px）。
pub const DEFAULT_RESIZE_BORDER_PX: u32 = 6;
/// 余白左ドラッグ移動開始の既定しきい値（論理 px）。
pub const DEFAULT_BG_DRAG_THRESHOLD_LOGICAL: i32 = 3;

/// クローズ要求フックの型（モデル参照を受け取り、自動クローズを保留した上で処理を実行）。
pub type CloseRequestHandler<M> = Box<dyn Fn(&M) + Send + Sync + 'static>;

/// 2 層ウィンドウの土台 `Window` 設定記述子です。
///
/// 既定では `WindowChromeMode::Frameless`・`resizable = true`・`background_drag_move = true`・
/// `alt_enter_fullscreen = false`・`tab_navigation = true` となります。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowOptions {
    pub title: String,
    pub width_px: u32,
    pub height_px: u32,
    pub chrome_mode: WindowChromeMode,
    pub resizable: bool,
    pub background_drag_move: bool,
    pub alt_enter_fullscreen: bool,
    pub initial_state: WindowState,
    pub position_px: Option<ScreenPointPx>,
    pub center_on_screen: bool,
    pub min_size_logical: Option<(i32, i32)>,
    pub max_size_logical: Option<(i32, i32)>,
    pub always_on_top: bool,
    pub tab_navigation: bool,
    pub file_drop_quota: Option<FileDropQuota>,
    pub icon_bgra8: Option<(u32, u32, Vec<u8>)>,
    pub resize_border_px: u32,
}

impl WindowOptions {
    /// 既定設定（`Frameless` 全面描画サーフェス）で `WindowOptions` を構築します。
    pub fn new(title: &str, width_px: u32, height_px: u32) -> Self {
        Self {
            title: String::from(title),
            width_px,
            height_px,
            chrome_mode: WindowChromeMode::Frameless,
            resizable: true,
            background_drag_move: true,
            alt_enter_fullscreen: false,
            initial_state: WindowState::Normal,
            position_px: None,
            center_on_screen: false,
            min_size_logical: None,
            max_size_logical: None,
            always_on_top: false,
            tab_navigation: true,
            file_drop_quota: None,
            icon_bgra8: None,
            resize_border_px: DEFAULT_RESIZE_BORDER_PX,
        }
    }

    pub fn with_chrome_mode(mut self, mode: WindowChromeMode) -> Self {
        self.chrome_mode = mode;
        self
    }

    pub fn with_resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    pub fn with_background_drag_move(mut self, enabled: bool) -> Self {
        self.background_drag_move = enabled;
        self
    }

    pub fn with_alt_enter_fullscreen(mut self, enabled: bool) -> Self {
        self.alt_enter_fullscreen = enabled;
        self
    }

    pub fn with_initial_state(mut self, state: WindowState) -> Self {
        self.initial_state = state;
        self
    }

    pub fn with_position_px(mut self, x_px: i32, y_px: i32) -> Self {
        self.position_px = Some(ScreenPointPx::new(x_px, y_px));
        self.center_on_screen = false;
        self
    }

    pub fn with_center_on_screen(mut self, center: bool) -> Self {
        self.center_on_screen = center;
        self
    }

    pub fn with_min_size_logical(mut self, min_w_logical: i32, min_h_logical: i32) -> Self {
        self.min_size_logical = Some((min_w_logical, min_h_logical));
        self
    }

    pub fn with_max_size_logical(mut self, max_w_logical: i32, max_h_logical: i32) -> Self {
        self.max_size_logical = Some((max_w_logical, max_h_logical));
        self
    }

    pub fn with_always_on_top(mut self, topmost: bool) -> Self {
        self.always_on_top = topmost;
        self
    }

    pub fn with_tab_navigation(mut self, enabled: bool) -> Self {
        self.tab_navigation = enabled;
        self
    }

    pub fn with_file_drop_quota(mut self, quota: FileDropQuota) -> Self {
        self.file_drop_quota = Some(quota);
        self
    }

    pub fn with_icon_bgra8(mut self, width_px: u32, height_px: u32, pixels_bgra8: Vec<u8>) -> Self {
        self.icon_bgra8 = Some((width_px, height_px, pixels_bgra8));
        self
    }

    pub fn with_resize_border_px(mut self, border_px: u32) -> Self {
        self.resize_border_px = border_px;
        self
    }

    /// 論理 DPI スケールを反映して PAL の `WindowDescriptor` へ変換します。
    pub(crate) fn to_pal_descriptor<'a>(
        &'a self,
        visibility: WindowVisibility,
        dpi_q8_8: u16,
    ) -> WindowDescriptor<'a> {
        let mut desc = WindowDescriptor::new(self.title.as_str(), self.width_px, self.height_px)
            .with_visibility(visibility)
            .with_chrome_mode(self.chrome_mode)
            .with_resizable(self.resizable)
            .with_center_on_screen(self.center_on_screen)
            .with_always_on_top(self.always_on_top)
            .with_initial_state(self.initial_state)
            .with_resize_border_px(self.resize_border_px);
        if let Some(pos) = self.position_px {
            desc = desc.with_position(pos.x_px, pos.y_px);
        }
        if let Some((mw, mh)) = self.min_size_logical {
            let w = crate::ui::layout::scale_logical_to_px(mw.max(0), dpi_q8_8).max(0) as u32;
            let h = crate::ui::layout::scale_logical_to_px(mh.max(0), dpi_q8_8).max(0) as u32;
            desc = desc.with_min_size(w, h);
        }
        if let Some((mw, mh)) = self.max_size_logical {
            let w = crate::ui::layout::scale_logical_to_px(mw.max(0), dpi_q8_8).max(0) as u32;
            let h = crate::ui::layout::scale_logical_to_px(mh.max(0), dpi_q8_8).max(0) as u32;
            desc = desc.with_max_size(w, h);
        }
        desc
    }
}

/// 1 フレーム内で描画中のウィンドウに紐づくキャッシュ済みランタイム状態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WindowRuntimeMeta {
    pub(crate) window_id: PalWindowId,
    pub(crate) backend_kind: PalBackendKind,
    pub(crate) chrome_mode: WindowChromeMode,
    pub(crate) window_state: WindowState,
    pub(crate) resizable: bool,
    pub(crate) position_px: ScreenPointPx,
    pub(crate) size_px: (u32, u32),
    pub(crate) always_on_top: bool,
    pub(crate) supports_multi_main_windows: bool,
    pub(crate) background_drag_move: bool,
    pub(crate) alt_enter_fullscreen: bool,
}

impl Default for WindowRuntimeMeta {
    fn default() -> Self {
        Self {
            window_id: PalWindowId::from_parts(0, 0),
            backend_kind: PalBackendKind::Headless,
            chrome_mode: WindowChromeMode::Frameless,
            window_state: WindowState::Normal,
            resizable: true,
            position_px: ScreenPointPx::new(0, 0),
            size_px: (0, 0),
            always_on_top: false,
            supports_multi_main_windows: true,
            background_drag_move: true,
            alt_enter_fullscreen: false,
        }
    }
}

/// `Ui` 構築中に発行され、フレーム末尾で `GuiPal` へ一括適用されるウィンドウ制御要求。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WindowControlReq {
    SetChromeMode(WindowChromeMode),
    SetState(WindowState),
    SetResizable(bool),
    SetPositionPx(i32, i32),
    SetSizePx(u32, u32),
    SetBoundsPx(i32, i32, u32, u32),
    CenterOnScreen,
    SetMinMaxSizePx(Option<(u32, u32)>, Option<(u32, u32)>),
    SetTitle(String),
    SetIconBgra8 {
        width_px: u32,
        height_px: u32,
        pixels_bgra8: Vec<u8>,
    },
    SetAlwaysOnTop(bool),
    BeginDragMove,
    UserCloseRequested(PalWindowId),
    CloseWindow {
        window: PalWindowId,
        force: bool,
    },
    OpenMainWindow {
        options: WindowOptions,
    },
}

/// 余白ドラッグ移動の 1 ウィンドウあたり状態追跡器です。
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BackgroundDragTracker {
    press_origin_px: Option<(i32, i32)>,
    drag_fired: bool,
}

impl BackgroundDragTracker {
    pub(crate) fn reset(&mut self) {
        self.press_origin_px = None;
        self.drag_fired = false;
    }

    pub(crate) fn on_mouse_down(&mut self, x_px: i32, y_px: i32) {
        self.press_origin_px = Some((x_px, y_px));
        self.drag_fired = false;
    }

    pub(crate) fn on_mouse_move(&mut self, x_px: i32, y_px: i32, dpi_q8_8: u16) -> bool {
        if self.drag_fired {
            return false;
        }
        let Some((ox, oy)) = self.press_origin_px else {
            return false;
        };
        let thr =
            crate::ui::layout::scale_logical_to_px(DEFAULT_BG_DRAG_THRESHOLD_LOGICAL, dpi_q8_8)
                .max(2) as i64;
        let dx = (x_px as i64).saturating_sub(ox as i64).abs();
        let dy = (y_px as i64).saturating_sub(oy as i64).abs();
        if dx >= thr || dy >= thr {
            self.drag_fired = true;
            return true;
        }
        false
    }
}

/// 指定座標がどのレイヤの対話領域または遮蔽ポップアップにも重なっていないかを判定します。
pub(crate) fn is_point_on_draggable_background(
    hits: &crate::ui::types::HitTable,
    pos: crate::color::PointPx,
) -> bool {
    use crate::ui::types::{Sense, rect_contains_point};
    let interactive = Sense::CLICK | Sense::DRAG | Sense::KEY_FOCUS;
    for layer in LayerId::ALL_DESC {
        for region in hits.get(layer).iter().rev() {
            let Some(eff) = region.rect.intersect(&region.clip) else {
                continue;
            };
            if !rect_contains_point(eff, pos) {
                continue;
            }
            if region.id.is_some() && region.sense.intersects(interactive) {
                return false;
            }
            // ポップアップ等の匿名遮蔽領域上では背景ドラッグを発火させない。
            if region.id.is_none() && region.blocks && layer != LayerId::Base {
                return false;
            }
        }
    }
    true
}

/// `Alt + Enter` の未消費押下があるかを判定します（IME 変換中や `Ctrl` 併用時は除外）。
pub(crate) fn has_unconsumed_alt_enter(
    keys: &[(KeyCode, KeyMod, bool)],
    ime_composing: bool,
) -> bool {
    if ime_composing {
        return false;
    }
    keys.iter().any(|&(k, m, consumed)| {
        !consumed && k == KeyCode::Enter && m.contains(KeyMod::ALT) && !m.contains(KeyMod::CTRL)
    })
}

/// 要求を `GuiPal` へ適用し、結果に応じて `WindowRuntimeMeta` を同期します。
pub(crate) fn apply_window_control_req(
    pal: &mut dotrs_gui_pal::GuiPal,
    window: PalWindowId,
    meta: &mut WindowRuntimeMeta,
    req: &WindowControlReq,
) -> (bool, bool) {
    let mut dirty = false;
    let mut resized = false;
    match req {
        WindowControlReq::SetChromeMode(mode) => {
            if pal.try_set_window_chrome_mode(window, *mode).is_ok() {
                meta.chrome_mode = *mode;
                dirty = true;
            }
        }
        WindowControlReq::SetState(state) => {
            if pal.try_set_window_state(window, *state).is_ok() {
                meta.window_state = pal.try_window_state(window).unwrap_or(*state);
                if let Ok(sz) = pal.try_window_size(window) {
                    meta.size_px = (sz.width_px, sz.height_px);
                }
                if let Ok(pos) = pal.try_window_position_px(window) {
                    meta.position_px = pos;
                }
                dirty = true;
                resized = true;
            }
        }
        WindowControlReq::SetResizable(resizable) => {
            if pal.try_set_window_resizable(window, *resizable).is_ok() {
                meta.resizable = pal.try_is_window_resizable(window).unwrap_or(*resizable);
                meta.window_state = pal.try_window_state(window).unwrap_or(meta.window_state);
                dirty = true;
            }
        }
        WindowControlReq::SetPositionPx(x, y) => {
            if pal.try_set_window_position_px(window, *x, *y).is_ok() {
                meta.position_px = pal
                    .try_window_position_px(window)
                    .unwrap_or(ScreenPointPx::new(*x, *y));
                dirty = true;
            }
        }
        WindowControlReq::SetSizePx(w, h) => {
            if pal.try_set_window_size_px(window, *w, *h).is_ok() {
                if let Ok(sz) = pal.try_window_size(window) {
                    meta.size_px = (sz.width_px, sz.height_px);
                }
                dirty = true;
                resized = true;
            }
        }
        WindowControlReq::SetBoundsPx(x, y, w, h) => {
            if pal.try_set_window_bounds_px(window, *x, *y, *w, *h).is_ok() {
                if let Ok(pos) = pal.try_window_position_px(window) {
                    meta.position_px = pos;
                }
                if let Ok(sz) = pal.try_window_size(window) {
                    meta.size_px = (sz.width_px, sz.height_px);
                }
                dirty = true;
                resized = true;
            }
        }
        WindowControlReq::CenterOnScreen => {
            if pal.try_center_window_on_screen(window).is_ok() {
                if let Ok(pos) = pal.try_window_position_px(window) {
                    meta.position_px = pos;
                }
                dirty = true;
            }
        }
        WindowControlReq::SetMinMaxSizePx(min_px, max_px) => {
            let _ = pal.try_set_window_min_max_size(window, *min_px, *max_px);
        }
        WindowControlReq::SetTitle(title) => {
            let _ = pal.try_set_window_title(window, title.as_str());
        }
        WindowControlReq::SetIconBgra8 {
            width_px,
            height_px,
            pixels_bgra8,
        } => {
            let _ = pal.try_set_window_icon_bgra8(window, *width_px, *height_px, pixels_bgra8);
        }
        WindowControlReq::SetAlwaysOnTop(topmost) => {
            if pal.try_set_window_always_on_top(window, *topmost).is_ok() {
                meta.always_on_top = *topmost;
                dirty = true;
            }
        }
        WindowControlReq::BeginDragMove => {
            if meta.window_state != WindowState::Fullscreen {
                let _ = pal.try_begin_window_drag_move(window);
            }
        }
        WindowControlReq::UserCloseRequested(_)
        | WindowControlReq::CloseWindow { .. }
        | WindowControlReq::OpenMainWindow { .. } => {}
    }
    (dirty, resized)
}

/// 生成直後のウィンドウに `WindowOptions` の初期制約・アイコン・クォータを反映します。
pub(crate) fn apply_initial_window_options(
    pal: &mut dotrs_gui_pal::GuiPal,
    window: PalWindowId,
    opts: &WindowOptions,
    dpi_q8_8: u16,
) -> WindowRuntimeMeta {
    if let Some(quota) = opts.file_drop_quota {
        pal.set_file_drop_quota(quota);
    }
    if let Some((iw, ih, ref px)) = opts.icon_bgra8 {
        let _ = pal.try_set_window_icon_bgra8(window, iw, ih, px.as_slice());
    }
    let min_px = opts.min_size_logical.map(|(w, h)| {
        (
            crate::ui::layout::scale_logical_to_px(w.max(0), dpi_q8_8).max(0) as u32,
            crate::ui::layout::scale_logical_to_px(h.max(0), dpi_q8_8).max(0) as u32,
        )
    });
    let max_px = opts.max_size_logical.map(|(w, h)| {
        (
            crate::ui::layout::scale_logical_to_px(w.max(0), dpi_q8_8).max(0) as u32,
            crate::ui::layout::scale_logical_to_px(h.max(0), dpi_q8_8).max(0) as u32,
        )
    });
    if min_px.is_some() || max_px.is_some() {
        let _ = pal.try_set_window_min_max_size(window, min_px, max_px);
    }
    let size_px = pal
        .try_window_size(window)
        .map(|s| (s.width_px, s.height_px))
        .unwrap_or((opts.width_px, opts.height_px));
    let position_px = pal
        .try_window_position_px(window)
        .unwrap_or_else(|_| opts.position_px.unwrap_or(ScreenPointPx::new(0, 0)));
    let chrome_mode = pal
        .try_window_chrome_mode(window)
        .unwrap_or(opts.chrome_mode);
    let window_state = pal.try_window_state(window).unwrap_or(opts.initial_state);
    let resizable = pal
        .try_is_window_resizable(window)
        .unwrap_or(opts.resizable);
    WindowRuntimeMeta {
        window_id: window,
        backend_kind: pal.backend_kind(),
        chrome_mode,
        window_state,
        resizable,
        position_px,
        size_px,
        always_on_top: opts.always_on_top,
        supports_multi_main_windows: pal.supports_multi_main_windows(),
        background_drag_move: opts.background_drag_move,
        alt_enter_fullscreen: opts.alt_enter_fullscreen,
    }
}
