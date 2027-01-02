//! 3 スタイル統合 `App` ビルダおよび決定論ステップ実行 `AppSession` です。

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::future::Future;

use dotrs_gui_pal::{
    GuiPal, PalBackendKind, PalEvent, PalWindowId, ScreenPointPx, WindowVisibility,
};

use crate::app::clip_ime_sync;
use crate::app::executor::{AppAsyncExecutor, BoxedAppFuture, RuntimeWakeFlag};
use crate::app::frame_tap::{
    AppConfig, AsyncExecutionPolicy, FrameCaptureTap, FrameRenderState, LoopMode,
    SessionFrameState, StreamSlotEntry, render_and_present_frame, sync_streams,
};
use crate::app::multi_window_ext::apply_single_window_frame_controls;
use crate::app::tool_window_host::ToolWindowHost;
use crate::app::window_options::{
    BackgroundDragTracker, CloseRequestHandler, WindowRuntimeMeta, apply_initial_window_options,
};
use crate::error::GuiResult;
use crate::reactive::{
    BindableAction, ReactiveWakeListener, WakeRegistrationId, reactive_dirty_epoch,
    register_wake_listener, unregister_wake_listener,
};
use crate::renderer::{GuiRenderer, GuiRendererConfig};
use crate::resources::ResourceStore;
use crate::ui::{Theme, Ui, UiCmd, UiMemory};

pub(crate) struct ActionBinding<M> {
    last_seen: u64,
    try_spawn: Box<dyn FnMut(&M, &mut u64) -> Option<BoxedAppFuture> + Send + Sync + 'static>,
}

type CmdHandler<M, C> = Box<dyn Fn(M, C) -> BoxedAppFuture + Send + Sync + 'static>;
type StartupTask<M> = Box<dyn FnOnce(M) -> BoxedAppFuture + Send + 'static>;
type ViewFn<M, C> = Box<dyn FnMut(&M, &mut Ui<C>) + 'static>;

/// 3 スタイルの非同期処理モデルを統合したアプリケーションビルダです。
pub struct App<M, C = ()>
where
    M: Clone + Send + Sync + 'static,
    C: UiCmd,
{
    pub(crate) config: AppConfig,
    model: M,
    bindings: Vec<ActionBinding<M>>,
    cmd_handlers: Vec<CmdHandler<M, C>>,
    startup_tasks: Vec<StartupTask<M>>,
    pub(crate) on_close_requested: Option<CloseRequestHandler<M>>,
}

impl<M, C> App<M, C>
where
    M: Clone + Send + Sync + 'static,
    C: UiCmd,
{
    /// 既定構成（`EventDriven`・`Auto` 実行ポリシー・ダークテーマ・`Frameless`）で `App` を生成します。
    pub fn new(title: &str, width_px: u32, height_px: u32, model: M) -> Self {
        Self {
            config: AppConfig::new(title, width_px, height_px),
            model,
            bindings: Vec::new(),
            cmd_handlers: Vec::new(),
            startup_tasks: Vec::new(),
            on_close_requested: None,
        }
    }

    pub(crate) fn into_parts(
        self,
    ) -> (
        AppConfig,
        M,
        Vec<ActionBinding<M>>,
        Vec<CmdHandler<M, C>>,
        Vec<StartupTask<M>>,
        Option<CloseRequestHandler<M>>,
    ) {
        (
            self.config,
            self.model,
            self.bindings,
            self.cmd_handlers,
            self.startup_tasks,
            self.on_close_requested,
        )
    }

    /// フレーム駆動モードを設定します。
    pub fn with_loop_mode(mut self, mode: LoopMode) -> Self {
        self.config.loop_mode = mode;
        self
    }

    /// `LoopMode::Continuous` 時の目標フレーム間隔（マイクロ秒）を設定します。
    pub fn with_continuous_interval_micros(mut self, interval_micros: u64) -> Self {
        self.config.continuous_interval_micros = interval_micros;
        self
    }

    /// 非同期タスク実行ポリシーを設定します。
    pub fn with_execution_policy(mut self, policy: AsyncExecutionPolicy) -> Self {
        self.config.execution_policy = policy;
        self
    }

    /// 初期 UI テーマを設定します。
    pub fn with_theme(mut self, theme: Theme) -> Self {
        self.config.theme = theme;
        self
    }

    /// フレーム提示直後のキャプチャ観測フックを設定します。
    pub fn with_capture_tap(mut self, tap: Box<dyn FrameCaptureTap>) -> Self {
        self.config.capture_tap = Some(tap);
        self
    }

    /// CPU レンダラの優先使用を設定します。
    pub fn with_prefer_cpu_renderer(mut self, prefer_cpu: bool) -> Self {
        self.config.prefer_cpu_renderer = prefer_cpu;
        self
    }

    /// 非ヘッドレス時にも毎フレームの BGRA8 リードバックを有効化するかを設定します。
    pub fn with_frame_readback(mut self, enable: bool) -> Self {
        self.config.always_readback = enable;
        self
    }

    /// スタイル 1：`Trigger` または `AsyncAction` を非同期ハンドラへ直結します。
    pub fn bind_async<A, S, F, Fut>(mut self, selector: S, handler: F) -> Self
    where
        A: BindableAction,
        S: Fn(&M) -> &A + Send + Sync + 'static,
        F: Fn(M) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = GuiResult<()>> + Send + 'static,
    {
        let try_spawn = Box::new(move |model: &M, last_seen: &mut u64| {
            let permit = selector(model).try_acquire_bind_permit(last_seen)?;
            let fut = handler(model.clone());
            let boxed: BoxedAppFuture = Box::pin(async move {
                let _permit = permit;
                fut.await
            });
            Some(boxed)
        });
        self.bindings.push(ActionBinding {
            last_seen: 0,
            try_spawn,
        });
        self
    }

    /// スタイル 2：UI から送出されたコマンド `C` を処理する非同期ハンドラを登録します。
    pub fn on_cmd_async<F, Fut>(mut self, handler: F) -> Self
    where
        F: Fn(M, C) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = GuiResult<()>> + Send + 'static,
    {
        self.cmd_handlers
            .push(Box::new(move |m: M, c: C| Box::pin(handler(m, c))));
        self
    }

    /// スタイル 3：セッション開始時から常駐する非同期タスクを登録します。
    pub fn spawn_async<F, Fut>(mut self, task_fn: F) -> Self
    where
        F: FnOnce(M) -> Fut + Send + 'static,
        Fut: Future<Output = GuiResult<()>> + Send + 'static,
    {
        self.startup_tasks
            .push(Box::new(move |m: M| Box::pin(task_fn(m))));
        self
    }

    /// 既定 PAL で表示ウィンドウを作成し、クローズ要求まで 2 モードループを実行します。
    pub fn run<V>(self, view: V) -> GuiResult<()>
    where
        V: FnMut(&M, &mut Ui<C>) + 'static,
    {
        let pal = GuiPal::try_create_default()?;
        let mut session = self.try_into_session_with_pal(pal, WindowVisibility::Visible, view)?;
        run_event_loop(&mut session)
    }

    /// 全ターゲット共通の `Headless` PAL 上で決定論検証用セッションを構築します。
    pub fn try_into_headless_session<V>(self, view: V) -> GuiResult<AppSession<M, C>>
    where
        V: FnMut(&M, &mut Ui<C>) + 'static,
    {
        let pal = GuiPal::create_headless(dotrs_gui_pal::DPI_SCALE_100_Q8_8);
        self.try_into_session_with_pal(pal, WindowVisibility::Hidden, view)
    }

    /// 任意の `GuiPal` と表示状態を受け取って `AppSession` を構築します。
    pub fn try_into_session_with_pal<V>(
        #[cfg_attr(not(feature = "gpu"), allow(unused_mut))] mut self,
        mut pal: GuiPal,
        visibility: WindowVisibility,
        view: V,
    ) -> GuiResult<AppSession<M, C>>
    where
        V: FnMut(&M, &mut Ui<C>) + 'static,
    {
        let desc = self
            .config
            .window_options
            .to_pal_descriptor(visibility, dotrs_gui_pal::DPI_SCALE_100_Q8_8);
        let main_window = pal.try_create_window(&desc)?;
        let win_size = pal.try_window_size(main_window)?;
        let win_meta = apply_initial_window_options(
            &mut pal,
            main_window,
            &self.config.window_options,
            win_size.dpi_scale_q8_8,
        );
        let renderer_cfg = GuiRendererConfig {
            force_cpu: self.config.prefer_cpu_renderer,
            ..GuiRendererConfig::new()
        };
        #[cfg_attr(not(feature = "gpu"), allow(unused_mut))]
        let mut renderer = match GuiRenderer::try_create(renderer_cfg) {
            Ok(r) => r,
            Err(err) => {
                let _ = pal.try_destroy_window(main_window);
                return Err(err);
            }
        };
        #[cfg(feature = "gpu")]
        if let Some(gpu_tap) = self.config.gpu_frame_tap.take() {
            renderer.set_gpu_frame_tap(Some(gpu_tap));
        }
        let wake_flag = Arc::new(RuntimeWakeFlag::new());
        let wake_listener: Arc<dyn ReactiveWakeListener> = Arc::clone(&wake_flag) as Arc<_>;
        let wake_reg_id = register_wake_listener(wake_listener);
        let mut executor =
            AppAsyncExecutor::new(self.config.execution_policy, Arc::clone(&wake_flag));
        for startup in self.startup_tasks {
            executor.spawn(startup(self.model.clone()));
        }
        let state = SessionFrameState::from_config(
            &self.config,
            win_size.width_px,
            win_size.height_px,
            win_size.dpi_scale_q8_8,
        );
        let mut memory = UiMemory::new();
        memory.tab_navigation_enabled = self.config.window_options.tab_navigation;
        let tool_windows = ToolWindowHost::new(pal.backend_kind(), visibility);
        let mut session = AppSession {
            model: self.model,
            view: Box::new(view),
            bindings: self.bindings,
            cmd_handlers: self.cmd_handlers,
            on_close_requested: self.on_close_requested,
            pal,
            main_window,
            win_meta,
            bg_drag: BackgroundDragTracker::default(),
            renderer,
            resources: ResourceStore::new(),
            stream_entries: Vec::new(),
            memory,
            executor,
            wake_flag,
            wake_reg_id,
            state,
            tool_windows,
            capture_tap: self.config.capture_tap,
            pending_events: Vec::new(),
            last_readback_bgra8: Vec::new(),
        };
        // 第 1 フレーム描画前に初期タスク冒頭を 1 ステップ進める。
        let _ = session.executor.try_pump()?;
        Ok(session)
    }
}

/// 1 ティック単位で決定論的に駆動・検証できる実行中アプリケーションセッションです。
pub struct AppSession<M, C = ()>
where
    M: Clone + Send + Sync + 'static,
    C: UiCmd,
{
    pub(crate) model: M,
    pub(crate) view: ViewFn<M, C>,
    bindings: Vec<ActionBinding<M>>,
    cmd_handlers: Vec<CmdHandler<M, C>>,
    on_close_requested: Option<CloseRequestHandler<M>>,
    pub(crate) pal: GuiPal,
    pub(crate) main_window: PalWindowId,
    pub(crate) win_meta: WindowRuntimeMeta,
    bg_drag: BackgroundDragTracker,
    pub(crate) renderer: GuiRenderer,
    pub(crate) resources: ResourceStore,
    stream_entries: Vec<StreamSlotEntry>,
    pub(crate) memory: UiMemory,
    executor: AppAsyncExecutor,
    wake_flag: Arc<RuntimeWakeFlag>,
    wake_reg_id: WakeRegistrationId,
    pub(crate) state: SessionFrameState,
    pub(crate) tool_windows: ToolWindowHost,
    capture_tap: Option<Box<dyn FrameCaptureTap>>,
    pending_events: Vec<PalEvent>,
    last_readback_bgra8: Vec<u8>,
}

impl<M, C> Drop for AppSession<M, C>
where
    M: Clone + Send + Sync + 'static,
    C: UiCmd,
{
    fn drop(&mut self) {
        self.tool_windows
            .destroy_all(&mut self.pal, &mut self.renderer);
        self.renderer.notify_window_destroyed(self.main_window);
        let _ = self.pal.try_destroy_window(self.main_window);
        unregister_wake_listener(self.wake_reg_id);
    }
}

impl<M, C> AppSession<M, C>
where
    M: Clone + Send + Sync + 'static,
    C: UiCmd,
{
    /// イベント回収・非同期ポンプ・Dirty 判定・描画・提示を 1 ティック実行します。
    /// アイドル状態で再描画不要な場合は何も描画せず `Ok(false)` を返します。
    pub fn try_tick(&mut self, now_micros: u64) -> GuiResult<bool> {
        let mut events = core::mem::take(&mut self.pending_events);
        let (closed, resized, new_dpi, child_dirty) =
            self.drain_events_with_tool_windows(&mut events)?;
        if closed {
            if let Some(h) = self.on_close_requested.as_ref() {
                h(&self.model);
            } else {
                self.state.should_close = true;
            }
        }
        let mut window_dirty = false;
        for ev in &events {
            match ev {
                PalEvent::Moved { x_px, y_px, .. } => {
                    self.win_meta.position_px = ScreenPointPx::new(*x_px, *y_px);
                }
                PalEvent::WindowStateChanged { state, .. } => {
                    self.win_meta.window_state = *state;
                    window_dirty = true;
                }
                _ => {}
            }
        }
        if let Some((w, h)) = resized {
            self.state.width_px = w;
            self.state.height_px = h;
            self.win_meta.size_px = (w, h);
            self.renderer.try_resize_window(self.main_window, w, h)?;
            window_dirty = true;
        }
        if let Some(dpi) = new_dpi {
            self.state.dpi_scale_q8_8 = dpi;
            window_dirty = true;
        }

        self.dispatch_bindings();
        let _ = self.executor.try_pump()?;
        self.dispatch_bindings();

        let woke = self.wake_flag.take_dirty();
        let current_epoch = reactive_dirty_epoch();
        if !self.state.should_render(
            !events.is_empty() || child_dirty || self.renderer.has_in_flight_captures(),
            window_dirty,
            woke,
            current_epoch,
            now_micros,
        ) {
            return Ok(false);
        }

        let epoch_before_view = reactive_dirty_epoch();
        clip_ime_sync::pull_clipboard_from_pal(&mut self.pal, &mut self.memory);
        self.memory
            .win_bridge
            .begin_frame(self.win_meta, Default::default());
        let output = self.run_frame_with_tool_windows(events.as_slice(), now_micros)?;
        let (close_now, ctrl_dirty, ctrl_resized) = apply_single_window_frame_controls(
            &mut self.pal,
            self.main_window,
            &mut self.win_meta,
            &mut self.bg_drag,
            &mut self.memory,
            &mut self.renderer,
            self.on_close_requested.as_ref(),
            &self.model,
            &events,
            self.state.dpi_scale_q8_8,
        );
        self.state.should_close |= close_now;
        if let Some((nw, nh)) = ctrl_resized {
            self.state.width_px = nw;
            self.state.height_px = nh;
        }
        clip_ime_sync::sync_after_view(
            &mut self.pal,
            self.main_window,
            &mut self.memory,
            &mut self.state,
            output.requested_cursor,
            output.ime_spot_px,
        );
        self.state.needs_repaint_next_frame = ctrl_dirty || output.needs_repaint;
        self.state.last_rendered_epoch = epoch_before_view;

        for cmd in output.emitted_cmds {
            for handler in &self.cmd_handlers {
                self.executor
                    .spawn(handler(self.model.clone(), cmd.clone()));
            }
        }
        self.dispatch_bindings();
        // フレーム描画境界まで一時停止していた自己イールドタスクをここで起床させる。
        self.executor.promote_yielded_tasks();
        let _ = self.executor.try_pump()?;

        sync_streams(
            &mut self.resources,
            &mut self.stream_entries,
            output.stream_bindings.as_slice(),
        )?;
        let clear_color = self.state.theme.window_bg;
        let mut render_state = FrameRenderState {
            pal: &mut self.pal,
            main_window: self.main_window,
            renderer: &mut self.renderer,
            resources: &self.resources,
            width_px: self.state.width_px,
            height_px: self.state.height_px,
            always_readback: self.state.always_readback,
            last_readback_bgra8: &mut self.last_readback_bgra8,
            capture_tap: &mut self.capture_tap,
            rendered_frame_count: &mut self.state.rendered_frame_count,
            pts_tracker: &mut self.state.pts_tracker,
        };
        render_and_present_frame(
            &mut render_state,
            &output.display_list,
            clear_color,
            now_micros,
        )?;
        self.state.last_frame_clock_micros = now_micros;
        self.state.has_rendered_initial_frame = true;
        Ok(true)
    }

    /// 検証用イベントを PAL キューへ注入します。
    pub fn try_inject_event(&mut self, event: PalEvent) -> GuiResult<()> {
        Ok(self.pal.try_inject_event(event)?)
    }

    /// メインウィンドウ識別子を返します。
    pub const fn main_window(&self) -> PalWindowId {
        self.main_window
    }

    /// 描画ティックとは独立に非同期タスクを進め、進行回数を返します。
    pub fn try_pump_async(&mut self) -> GuiResult<usize> {
        self.dispatch_bindings();
        self.executor.promote_yielded_tasks();
        let progressed = self.executor.try_pump()?;
        self.dispatch_bindings();
        Ok(progressed)
    }

    /// アプリケーション状態モデルへの共有参照を返します。
    pub const fn model(&self) -> &M {
        &self.model
    }

    /// 現在のフレーム駆動モードを返します。
    pub const fn loop_mode(&self) -> LoopMode {
        self.state.loop_mode
    }

    /// フレーム駆動モードを動的に切り替えます。
    pub fn set_loop_mode(&mut self, mode: LoopMode) {
        self.state.loop_mode = mode;
    }

    /// 現在の UI テーマへの参照を返します。
    pub const fn theme(&self) -> &Theme {
        &self.state.theme
    }

    /// UI テーマを動的に切り替え、次フレームの再描画を予約します。
    pub fn set_theme(&mut self, theme: Theme) {
        self.state.theme = theme;
        self.state.needs_repaint_next_frame = true;
    }

    /// ウィンドウクローズが要求されているかを返します。
    pub const fn should_close(&self) -> bool {
        self.state.should_close
    }

    /// これまでに描画・提示した累計フレーム数を返します。
    pub const fn rendered_frame_count(&self) -> u64 {
        self.state.rendered_frame_count
    }

    /// 直近提示フレームの PTS（マイクロ秒）を返します。
    pub const fn last_pts_micros(&self) -> u64 {
        self.state.pts_tracker.last_pts_micros()
    }

    /// 現在のウィンドウクライアント寸法 `(幅, 高さ)` を物理ピクセル単位で返します。
    pub const fn window_size_px(&self) -> (u32, u32) {
        (self.state.width_px, self.state.height_px)
    }

    /// 現在の DPI スケール（Q8.8 固定小数点）を返します。
    pub const fn dpi_scale_q8_8(&self) -> u16 {
        self.state.dpi_scale_q8_8
    }

    /// 内部 `GuiRenderer` への共有参照を返します。
    pub fn renderer(&self) -> &GuiRenderer {
        &self.renderer
    }

    /// 内部 `GuiRenderer` への可変参照を返します。
    pub fn renderer_mut(&mut self) -> &mut GuiRenderer {
        &mut self.renderer
    }

    /// 内部 `ResourceStore` への共有参照を返します。
    pub const fn resources(&self) -> &ResourceStore {
        &self.resources
    }

    /// 内部 `ResourceStore` への可変参照を返します。
    pub fn resources_mut(&mut self) -> &mut ResourceStore {
        &mut self.resources
    }

    /// ヘッドレス描画結果または `HeadlessPal` 保持ピクセル（BGRA8）を読み取ります。
    pub fn try_read_headless_pixels(&self) -> GuiResult<&[u8]> {
        if self.pal.backend_kind() == PalBackendKind::Headless
            && !self.last_readback_bgra8.is_empty()
        {
            Ok(self.last_readback_bgra8.as_slice())
        } else {
            Ok(self.pal.try_read_headless_pixels(self.main_window)?)
        }
    }

    /// 直近にリードバックされた BGRA8 フレームバッファを返します。
    pub fn last_rendered_pixels_bgra8(&self) -> Option<&[u8]> {
        if self.last_readback_bgra8.is_empty() {
            None
        } else {
            Some(self.last_readback_bgra8.as_slice())
        }
    }

    fn dispatch_bindings(&mut self) {
        let model_ref = &self.model;
        for binding in &mut self.bindings {
            if let Some(fut) = (binding.try_spawn)(model_ref, &mut binding.last_seen) {
                self.executor.spawn(fut);
            }
        }
    }
}

fn run_event_loop<M, C>(session: &mut AppSession<M, C>) -> GuiResult<()>
where
    M: Clone + Send + Sync + 'static,
    C: UiCmd,
{
    while !session.should_close() {
        let _did_render = session.try_tick(dotrs::runtime::now_micros())?;
        if session.should_close() {
            break;
        }
        let has_immediate = session.state.needs_repaint_next_frame
            || session.wake_flag.is_dirty()
            || reactive_dirty_epoch() != session.state.last_rendered_epoch
            || session.executor.has_pending_wake_tasks()
            || session.renderer.has_in_flight_captures();
        if let Some(wait_us) = session
            .state
            .wait_timeout_micros(has_immediate, session.executor.active_worker_count())
            && let Some(ev) = session.pal.try_wait_event_timeout(wait_us)?
        {
            session.pending_events.push(ev);
        }
    }
    Ok(())
}
