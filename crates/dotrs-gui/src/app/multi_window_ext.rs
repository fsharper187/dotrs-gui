//! `App` の `v1.1.0` ウィンドウ拡張ビルダ・マルチウィンドウ起動・フレーム制御補助。

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;

use dotrs_gui_pal::{
    CursorIcon, FileDropQuota, GuiPal, PalEvent, PalWindowId, WindowChromeMode, WindowState,
    WindowVisibility,
};

use crate::app::executor::{AppAsyncExecutor, RuntimeWakeFlag};
use crate::app::frame_tap::PtsTracker;
use crate::app::multi_window::{ManagedMainWindow, MultiWindowSession};
use crate::app::runtime::App;
use crate::app::window_options::{
    BackgroundDragTracker, CloseRequestHandler, WindowControlReq, WindowOptions, WindowRuntimeMeta,
    apply_initial_window_options, apply_window_control_req, has_unconsumed_alt_enter,
    is_point_on_draggable_background,
};
use crate::color::PointPx;
use crate::error::GuiResult;
use crate::reactive::{ReactiveWakeListener, register_wake_listener};
use crate::renderer::{GuiRenderer, GuiRendererConfig};
use crate::resources::ResourceStore;
use crate::ui::shared_dnd::SharedDragContext;
use crate::ui::{Ui, UiCmd, UiMemory};

impl<M, C> App<M, C>
where
    M: Clone + Send + Sync + 'static,
    C: UiCmd,
{
    /// `WindowOptions` を一括適用します。
    pub fn with_window_options(mut self, options: WindowOptions) -> Self {
        self.config.window_options = options;
        self
    }

    pub fn with_chrome_mode(mut self, mode: WindowChromeMode) -> Self {
        self.config.window_options = self.config.window_options.with_chrome_mode(mode);
        self
    }
    pub fn with_resizable(mut self, resizable: bool) -> Self {
        self.config.window_options = self.config.window_options.with_resizable(resizable);
        self
    }
    pub fn with_background_drag_move(mut self, enabled: bool) -> Self {
        self.config.window_options = self
            .config
            .window_options
            .with_background_drag_move(enabled);
        self
    }
    pub fn with_alt_enter_fullscreen(mut self, enabled: bool) -> Self {
        self.config.window_options = self
            .config
            .window_options
            .with_alt_enter_fullscreen(enabled);
        self
    }
    pub fn with_initial_state(mut self, state: WindowState) -> Self {
        self.config.window_options = self.config.window_options.with_initial_state(state);
        self
    }
    pub fn with_position_px(mut self, x_px: i32, y_px: i32) -> Self {
        self.config.window_options = self.config.window_options.with_position_px(x_px, y_px);
        self
    }
    pub fn with_center_on_screen(mut self, center: bool) -> Self {
        self.config.window_options = self.config.window_options.with_center_on_screen(center);
        self
    }
    pub fn with_min_size_logical(mut self, min_w: i32, min_h: i32) -> Self {
        self.config.window_options = self
            .config
            .window_options
            .with_min_size_logical(min_w, min_h);
        self
    }
    pub fn with_max_size_logical(mut self, max_w: i32, max_h: i32) -> Self {
        self.config.window_options = self
            .config
            .window_options
            .with_max_size_logical(max_w, max_h);
        self
    }
    pub fn with_always_on_top(mut self, topmost: bool) -> Self {
        self.config.window_options = self.config.window_options.with_always_on_top(topmost);
        self
    }
    pub fn with_tab_navigation(mut self, enabled: bool) -> Self {
        self.config.window_options = self.config.window_options.with_tab_navigation(enabled);
        self
    }
    pub fn with_file_drop_quota(mut self, quota: FileDropQuota) -> Self {
        self.config.window_options = self.config.window_options.with_file_drop_quota(quota);
        self
    }
    pub fn with_icon_bgra8(mut self, width_px: u32, height_px: u32, pixels_bgra8: Vec<u8>) -> Self {
        self.config.window_options =
            self.config
                .window_options
                .with_icon_bgra8(width_px, height_px, pixels_bgra8);
        self
    }
    /// クローズ要求時に自動終了を保留して実行するハンドラを登録します。
    pub fn on_close_requested<F>(mut self, handler: F) -> Self
    where
        F: Fn(&M) + Send + Sync + 'static,
    {
        self.on_close_requested = Some(Box::new(handler));
        self
    }
    /// 非ブロッキング GPU フレーム輸出タップを登録します。
    #[cfg(feature = "gpu")]
    pub fn with_gpu_frame_tap(mut self, tap: Box<dyn crate::gpu::GpuFrameTap>) -> Self {
        self.config.gpu_frame_tap = Some(tap);
        self
    }

    /// 既定 PAL 上でマルチ `MainWindow` イベントループを実行します（全窓閉鎖で終了）。
    pub fn run_multi<V>(self, view: V) -> GuiResult<()>
    where
        V: FnMut(&M, PalWindowId, &mut Ui<C>) + 'static,
    {
        let pal = GuiPal::try_create_default()?;
        let mut session =
            self.try_into_multi_session_with_pal(pal, WindowVisibility::Visible, view)?;
        while !session.should_close() {
            let _ = session.try_tick(dotrs::runtime::now_micros())?;
            if session.should_close() {
                break;
            }
            if let Some(wait_us) = session.next_wait_timeout_micros()
                && let Some(ev) = session.pal.try_wait_event_timeout(wait_us)?
            {
                session.pending_events.push(ev);
            }
        }
        Ok(())
    }

    /// `run_multi` の別名です。
    pub fn run_multi_window<V>(self, view: V) -> GuiResult<()>
    where
        V: FnMut(&M, PalWindowId, &mut Ui<C>) + 'static,
    {
        self.run_multi(view)
    }

    /// `Headless` PAL 上で決定論マルチ `MainWindow` セッションを構築します。
    pub fn try_into_multi_headless_session<V>(self, view: V) -> GuiResult<MultiWindowSession<M, C>>
    where
        V: FnMut(&M, PalWindowId, &mut Ui<C>) + 'static,
    {
        let pal = GuiPal::create_headless(dotrs_gui_pal::DPI_SCALE_100_Q8_8);
        self.try_into_multi_session_with_pal(pal, WindowVisibility::Hidden, view)
    }

    /// 任意の `GuiPal` と初期表示状態で `MultiWindowSession` を構築します。
    pub fn try_into_multi_session_with_pal<V>(
        self,
        mut pal: GuiPal,
        visibility: WindowVisibility,
        view: V,
    ) -> GuiResult<MultiWindowSession<M, C>>
    where
        V: FnMut(&M, PalWindowId, &mut Ui<C>) + 'static,
    {
        let (cfg, model, _bindings, _cmds, startups, close_handler) = self.into_parts();
        let dpi_default = dotrs_gui_pal::DPI_SCALE_100_Q8_8;
        let desc = cfg
            .window_options
            .to_pal_descriptor(visibility, dpi_default);
        let main_id = pal.try_create_window(&desc)?;
        let win_size = pal.try_window_size(main_id)?;
        let meta = apply_initial_window_options(
            &mut pal,
            main_id,
            &cfg.window_options,
            win_size.dpi_scale_q8_8,
        );
        let mut rcfg = GuiRendererConfig {
            force_cpu: cfg.prefer_cpu_renderer,
            ..GuiRendererConfig::new()
        };
        #[cfg_attr(not(feature = "gpu"), allow(unused_mut))]
        let mut renderer = match GuiRenderer::try_create(rcfg) {
            Ok(r) => r,
            Err(err) => {
                let _ = pal.try_destroy_window(main_id);
                return Err(err);
            }
        };
        #[cfg(feature = "gpu")]
        if let Some(gpu_tap) = cfg.gpu_frame_tap {
            renderer.set_gpu_frame_tap(Some(gpu_tap));
        }
        let _ = &mut rcfg;
        let mut mem = UiMemory::new();
        mem.tab_navigation_enabled = cfg.window_options.tab_navigation;
        let first_win = ManagedMainWindow {
            id: main_id,
            memory: mem,
            meta,
            bg_drag: BackgroundDragTracker::default(),
            dpi_scale_q8_8: win_size.dpi_scale_q8_8,
            last_cursor: CursorIcon::Arrow,
            last_ime_spot: None,
            last_notified_ime_spot: None,
            dirty: true,
            readback_bgra8: Vec::new(),
        };
        let wake_flag = Arc::new(RuntimeWakeFlag::new());
        let wake_listener: Arc<dyn ReactiveWakeListener> = Arc::clone(&wake_flag) as Arc<_>;
        let wake_reg_id = register_wake_listener(wake_listener);
        let mut executor = AppAsyncExecutor::new(cfg.execution_policy, Arc::clone(&wake_flag));
        for task in startups {
            executor.spawn(task(model.clone()));
        }
        let mut session = MultiWindowSession {
            model,
            view: Box::new(view),
            on_close_requested: close_handler,
            pal,
            visibility,
            renderer,
            resources: ResourceStore::new(),
            stream_entries: Vec::new(),
            shared_drag: SharedDragContext::new(),
            windows: alloc::vec![first_win],
            pending_close_windows: Vec::new(),
            executor,
            wake_flag,
            wake_reg_id,
            loop_mode: cfg.loop_mode,
            continuous_interval_micros: cfg.continuous_interval_micros,
            theme: cfg.theme,
            always_readback: cfg.always_readback,
            capture_tap: cfg.capture_tap,
            last_rendered_epoch: 0,
            last_frame_clock_micros: 0,
            rendered_frame_count: 0,
            pts_tracker: PtsTracker::new(),
            pending_events: Vec::new(),
            has_rendered_initial: false,
        };
        let _ = session.executor.try_pump()?;
        Ok(session)
    }
}

/// 単一窓 `AppSession` のフレーム後ウィンドウ制御要求・`Alt+Enter`・背景ドラッグを処理します。
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_single_window_frame_controls<M>(
    pal: &mut GuiPal,
    main_window: PalWindowId,
    win_meta: &mut WindowRuntimeMeta,
    bg_drag: &mut BackgroundDragTracker,
    memory: &mut UiMemory,
    renderer: &mut GuiRenderer,
    on_close_requested: Option<&CloseRequestHandler<M>>,
    model: &M,
    events: &[PalEvent],
    dpi_scale_q8_8: u16,
) -> (bool, bool, Option<(u32, u32)>) {
    let mut should_close = false;
    let mut dirty = false;
    let mut resized = None;
    let reqs = memory.win_bridge.take_requests();
    for req in reqs {
        match req {
            WindowControlReq::UserCloseRequested(_) => {
                if let Some(h) = on_close_requested {
                    h(model);
                } else {
                    should_close = true;
                }
            }
            WindowControlReq::CloseWindow { force, .. } => {
                if force || on_close_requested.is_none() {
                    should_close = true;
                } else if let Some(h) = on_close_requested {
                    h(model);
                }
            }
            WindowControlReq::OpenMainWindow { .. } => {}
            other => {
                let (d, r) = apply_window_control_req(pal, main_window, win_meta, &other);
                dirty |= d;
                if r {
                    let (nw, nh) = win_meta.size_px;
                    resized = Some((nw, nh));
                    let _ = renderer.try_resize_window(main_window, nw, nh);
                }
            }
        }
    }
    if win_meta.alt_enter_fullscreen
        && has_unconsumed_alt_enter(&memory.frame.keys, memory.ime_preedit.is_composing())
    {
        let target = if win_meta.window_state == WindowState::Fullscreen {
            WindowState::Normal
        } else {
            WindowState::Fullscreen
        };
        let _ = apply_window_control_req(
            pal,
            main_window,
            win_meta,
            &WindowControlReq::SetState(target),
        );
        let (nw, nh) = win_meta.size_px;
        resized = Some((nw, nh));
        let _ = renderer.try_resize_window(main_window, nw, nh);
    }
    if win_meta.background_drag_move && win_meta.window_state != WindowState::Fullscreen {
        for ev in events {
            match ev {
                PalEvent::MouseDown {
                    button: dotrs_gui_pal::MouseButton::Left,
                    x_px,
                    y_px,
                    ..
                } => {
                    if is_point_on_draggable_background(
                        memory.curr_hits(),
                        PointPx::new(*x_px, *y_px),
                    ) {
                        bg_drag.on_mouse_down(*x_px, *y_px);
                    } else {
                        bg_drag.reset();
                    }
                }
                PalEvent::MouseMove { x_px, y_px, .. } => {
                    if bg_drag.on_mouse_move(*x_px, *y_px, dpi_scale_q8_8) {
                        let _ = pal.try_begin_window_drag_move(main_window);
                        bg_drag.reset();
                    }
                }
                PalEvent::MouseUp {
                    button: dotrs_gui_pal::MouseButton::Left,
                    ..
                }
                | PalEvent::Focused { focused: false, .. } => bg_drag.reset(),
                _ => {}
            }
        }
    } else {
        bg_drag.reset();
    }
    (should_close, dirty, resized)
}

pub(crate) fn process_bg_drag(pal: &mut GuiPal, win: &mut ManagedMainWindow, evs: &[PalEvent]) {
    if !win.meta.background_drag_move || win.meta.window_state == WindowState::Fullscreen {
        win.bg_drag.reset();
        return;
    }
    for ev in evs {
        match ev {
            PalEvent::MouseDown {
                button: dotrs_gui_pal::MouseButton::Left,
                x_px,
                y_px,
                ..
            } => {
                if is_point_on_draggable_background(
                    win.memory.curr_hits(),
                    PointPx::new(*x_px, *y_px),
                ) {
                    win.bg_drag.on_mouse_down(*x_px, *y_px);
                } else {
                    win.bg_drag.reset();
                }
            }
            PalEvent::MouseMove { x_px, y_px, .. } => {
                if win.bg_drag.on_mouse_move(*x_px, *y_px, win.dpi_scale_q8_8) {
                    let _ = pal.try_begin_window_drag_move(win.id);
                    win.bg_drag.reset();
                }
            }
            PalEvent::MouseUp {
                button: dotrs_gui_pal::MouseButton::Left,
                ..
            }
            | PalEvent::Focused { focused: false, .. } => win.bg_drag.reset(),
            _ => {}
        }
    }
}
