//! 単一 `GuiRenderer` / `SharedDragContext` 共有のマルチ `MainWindow` セッション実装。

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;

use dotrs_gui_pal::{
    CursorIcon, GuiPal, PalBackendKind, PalEvent, PalWindowId, ScreenPointPx, WindowState,
    WindowVisibility,
};

use crate::app::clip_ime_sync;
use crate::app::executor::{AppAsyncExecutor, RuntimeWakeFlag};
use crate::app::frame_tap::{
    FrameCaptureTap, FrameRenderState, LoopMode, SessionFrameState, StreamSlotEntry,
    render_and_present_frame, sync_streams,
};
use crate::app::multi_window_ext::process_bg_drag;
use crate::app::tool_window_host::pal_event_window;
use crate::app::window_options::{
    BackgroundDragTracker, CloseRequestHandler, WindowControlReq, WindowOptions, WindowRuntimeMeta,
    apply_initial_window_options, apply_window_control_req, has_unconsumed_alt_enter,
};
use crate::color::PointPx;
use crate::error::GuiResult;
use crate::reactive::{WakeRegistrationId, reactive_dirty_epoch, unregister_wake_listener};
use crate::renderer::GuiRenderer;
use crate::resources::ResourceStore;
use crate::ui::shared_dnd::SharedDragContext;
use crate::ui::{Theme, Ui, UiCmd, UiMemory};

type MultiViewFn<M, C> = Box<dyn FnMut(&M, PalWindowId, &mut Ui<C>) + 'static>;

pub(crate) struct ManagedMainWindow {
    pub(crate) id: PalWindowId,
    pub(crate) memory: UiMemory,
    pub(crate) meta: WindowRuntimeMeta,
    pub(crate) bg_drag: BackgroundDragTracker,
    pub(crate) dpi_scale_q8_8: u16,
    pub(crate) last_cursor: CursorIcon,
    pub(crate) last_ime_spot: Option<crate::color::RectPx>,
    pub(crate) last_notified_ime_spot: Option<crate::color::RectPx>,
    pub(crate) dirty: bool,
    pub(crate) readback_bgra8: Vec<u8>,
}

/// 単一プロセス内で複数のトップレベル `MainWindow` を協調駆動するセッションです。
pub struct MultiWindowSession<M, C = ()>
where
    M: Clone + Send + Sync + 'static,
    C: UiCmd,
{
    pub(crate) model: M,
    pub(crate) view: MultiViewFn<M, C>,
    pub(crate) on_close_requested: Option<CloseRequestHandler<M>>,
    pub(crate) pal: GuiPal,
    pub(crate) visibility: WindowVisibility,
    pub(crate) renderer: GuiRenderer,
    pub(crate) resources: ResourceStore,
    pub(crate) stream_entries: Vec<StreamSlotEntry>,
    pub(crate) shared_drag: SharedDragContext,
    pub(crate) windows: Vec<ManagedMainWindow>,
    pub(crate) pending_close_windows: Vec<PalWindowId>,
    pub(crate) executor: AppAsyncExecutor,
    pub(crate) wake_flag: Arc<RuntimeWakeFlag>,
    pub(crate) wake_reg_id: WakeRegistrationId,
    pub(crate) loop_mode: LoopMode,
    pub(crate) continuous_interval_micros: u64,
    pub(crate) theme: Theme,
    pub(crate) always_readback: bool,
    pub(crate) capture_tap: Option<Box<dyn FrameCaptureTap>>,
    pub(crate) last_rendered_epoch: u64,
    pub(crate) last_frame_clock_micros: u64,
    pub(crate) rendered_frame_count: u64,
    pub(crate) pts_tracker: crate::app::frame_tap::PtsTracker,
    pub(crate) pending_events: Vec<PalEvent>,
    pub(crate) has_rendered_initial: bool,
}

impl<M, C> Drop for MultiWindowSession<M, C>
where
    M: Clone + Send + Sync + 'static,
    C: UiCmd,
{
    fn drop(&mut self) {
        while let Some(win) = self.windows.pop() {
            self.renderer.notify_window_destroyed(win.id);
            let _ = self.pal.try_destroy_window(win.id);
        }
        unregister_wake_listener(self.wake_reg_id);
    }
}

impl<M, C> MultiWindowSession<M, C>
where
    M: Clone + Send + Sync + 'static,
    C: UiCmd,
{
    pub fn try_open_main_window(&mut self, options: WindowOptions) -> GuiResult<PalWindowId> {
        let dpi = self
            .windows
            .first()
            .map_or(dotrs_gui_pal::DPI_SCALE_100_Q8_8, |w| w.dpi_scale_q8_8);
        let desc = options.to_pal_descriptor(self.visibility, dpi);
        let id = self.pal.try_create_window(&desc)?;
        let sz = self.pal.try_window_size(id)?;
        let meta = apply_initial_window_options(&mut self.pal, id, &options, sz.dpi_scale_q8_8);
        let mut mem = UiMemory::new();
        mem.tab_navigation_enabled = options.tab_navigation;
        self.windows.push(ManagedMainWindow {
            id,
            memory: mem,
            meta,
            bg_drag: BackgroundDragTracker::default(),
            dpi_scale_q8_8: sz.dpi_scale_q8_8,
            last_cursor: CursorIcon::Arrow,
            last_ime_spot: None,
            last_notified_ime_spot: None,
            dirty: true,
            readback_bgra8: Vec::new(),
        });
        Ok(id)
    }

    pub fn request_close_window(&mut self, window_id: PalWindowId) {
        if !self.pending_close_windows.contains(&window_id) {
            self.pending_close_windows.push(window_id);
        }
    }

    pub fn active_window_ids(&self) -> Vec<PalWindowId> {
        self.windows.iter().map(|w| w.id).collect()
    }

    pub fn window_count(&self) -> usize {
        self.windows.len()
    }

    pub fn should_close(&self) -> bool {
        self.windows.is_empty()
    }

    pub fn try_inject_event(&mut self, event: PalEvent) -> GuiResult<()> {
        Ok(self.pal.try_inject_event(event)?)
    }

    pub const fn model(&self) -> &M {
        &self.model
    }

    pub const fn pal(&self) -> &GuiPal {
        &self.pal
    }

    pub fn pal_mut(&mut self) -> &mut GuiPal {
        &mut self.pal
    }

    pub fn renderer(&self) -> &GuiRenderer {
        &self.renderer
    }

    pub fn renderer_mut(&mut self) -> &mut GuiRenderer {
        &mut self.renderer
    }

    pub const fn rendered_frame_count(&self) -> u64 {
        self.rendered_frame_count
    }

    pub fn try_read_window_headless_pixels(&self, window: PalWindowId) -> GuiResult<&[u8]> {
        if self.pal.backend_kind() == PalBackendKind::Headless
            && let Some(w) = self.windows.iter().find(|x| x.id == window)
            && !w.readback_bgra8.is_empty()
        {
            return Ok(w.readback_bgra8.as_slice());
        }
        Ok(self.pal.try_read_headless_pixels(window)?)
    }

    /// 1 ティック分の全窓イベント振分・共有 D&D 中継・描画・遅延破棄を実行します。
    pub fn try_tick(&mut self, now_micros: u64) -> GuiResult<bool> {
        if self.windows.is_empty() {
            return Ok(false);
        }
        let mut raw_events = core::mem::take(&mut self.pending_events);
        while let Some(ev) = self.pal.try_poll_event()? {
            raw_events.push(ev);
        }
        let mut per_win: Vec<(PalWindowId, Vec<PalEvent>)> =
            self.windows.iter().map(|w| (w.id, Vec::new())).collect();
        let mut drag_release_info: Option<(PalWindowId, ScreenPointPx)> = None;

        for ev in raw_events {
            let wid = pal_event_window(&ev);
            let mut mark_all_dirty = false;
            if let Some(win) = self.windows.iter_mut().find(|w| w.id == wid) {
                match &ev {
                    PalEvent::CloseRequested { .. } => {
                        if let Some(handler) = self.on_close_requested.as_ref() {
                            handler(&self.model);
                        } else if !self.pending_close_windows.contains(&wid) {
                            self.pending_close_windows.push(wid);
                        }
                        win.dirty = true;
                    }
                    PalEvent::Resized {
                        width_px,
                        height_px,
                        ..
                    } if *width_px > 0 && *height_px > 0 => {
                        win.meta.size_px = (*width_px, *height_px);
                        self.renderer
                            .try_resize_window(wid, *width_px, *height_px)?;
                        win.dirty = true;
                    }
                    PalEvent::Moved { x_px, y_px, .. } => {
                        win.meta.position_px = ScreenPointPx::new(*x_px, *y_px);
                    }
                    PalEvent::DpiChanged { dpi_scale_q8_8, .. } if *dpi_scale_q8_8 > 0 => {
                        win.dpi_scale_q8_8 = *dpi_scale_q8_8;
                        win.dirty = true;
                    }
                    PalEvent::WindowStateChanged { state, .. } => {
                        win.meta.window_state = *state;
                        win.dirty = true;
                    }
                    PalEvent::MouseMove { x_px, y_px, .. } => {
                        if let Some(drag) = self.shared_drag.active_tab.as_mut()
                            && drag.source_window == wid
                            && !drag.released
                        {
                            let rect = self
                                .pal
                                .try_window_client_screen_rect(wid)
                                .unwrap_or_default();
                            let sp = ScreenPointPx::new(
                                rect.x_px.saturating_add(*x_px),
                                rect.y_px.saturating_add(*y_px),
                            );
                            drag.current_screen_pos_px = sp;
                            drag.target_window = self
                                .pal
                                .try_topmost_window_at_screen_point(sp, None)
                                .ok()
                                .flatten()
                                .map(|(tw, lp)| (tw, PointPx::new(lp.x_px, lp.y_px)));
                            mark_all_dirty = true;
                        }
                    }
                    PalEvent::MouseUp {
                        x_px,
                        y_px,
                        button: dotrs_gui_pal::MouseButton::Left,
                        ..
                    } => {
                        if let Some(drag) = self.shared_drag.active_tab.as_mut()
                            && drag.source_window == wid
                            && !drag.released
                        {
                            let rect = self
                                .pal
                                .try_window_client_screen_rect(wid)
                                .unwrap_or_default();
                            let sp = ScreenPointPx::new(
                                rect.x_px.saturating_add(*x_px),
                                rect.y_px.saturating_add(*y_px),
                            );
                            drag.current_screen_pos_px = sp;
                            drag.target_window = self
                                .pal
                                .try_topmost_window_at_screen_point(sp, None)
                                .ok()
                                .flatten()
                                .map(|(tw, lp)| (tw, PointPx::new(lp.x_px, lp.y_px)));
                            drag.released = true;
                            drag_release_info = Some((wid, sp));
                            mark_all_dirty = true;
                        }
                    }
                    _ => {}
                }
                win.dirty = true;
            }
            if mark_all_dirty {
                for ow in &mut self.windows {
                    ow.dirty = true;
                }
            }
            if let Some((_, list)) = per_win.iter_mut().find(|(id, _)| *id == wid) {
                list.push(ev);
            }
        }

        if let Some(tap) = self.capture_tap.as_mut() {
            let _ = self.renderer.try_poll_pending_captures(tap.as_mut())?;
        }
        let _ = self.executor.try_pump()?;
        let woke = self.wake_flag.take_dirty();
        let cur_epoch = reactive_dirty_epoch();
        let global_dirty = woke
            || cur_epoch != self.last_rendered_epoch
            || !self.has_rendered_initial
            || self.renderer.has_in_flight_captures()
            || (self.loop_mode == LoopMode::Continuous
                && now_micros.saturating_sub(self.last_frame_clock_micros)
                    >= self.continuous_interval_micros);

        let mut eval_order: Vec<usize> = (0..self.windows.len()).collect();
        if let Some((src_id, _)) = drag_release_info {
            eval_order
                .sort_by_key(|&idx| self.windows.get(idx).is_some_and(|w| w.id == src_id) as u8);
        }

        let mut any_rendered = false;
        let mut to_open: Vec<WindowOptions> = Vec::new();
        for idx in eval_order {
            let Some(win) = self.windows.get_mut(idx) else {
                continue;
            };
            let evs = per_win
                .iter()
                .find(|(id, _)| *id == win.id)
                .map(|(_, v)| v.as_slice())
                .unwrap_or(&[]);
            if !global_dirty && !win.dirty && evs.is_empty() {
                continue;
            }
            if let Some(drag) = self.shared_drag.active_tab.as_ref()
                && drag.released
                && !drag.accepted_by_target
                && drag.source_window == win.id
                && self.pal.supports_multi_main_windows()
            {
                let client_rect = self
                    .pal
                    .try_window_client_screen_rect(win.id)
                    .unwrap_or_default();
                if !client_rect.contains(drag.current_screen_pos_px) {
                    self.shared_drag.tear_off_pending_source = Some((
                        drag.source_window,
                        drag.current_screen_pos_px,
                        drag.grab_offset_px,
                        drag.tab_index,
                        drag.tab_id,
                    ));
                }
            }
            clip_ime_sync::pull_clipboard_from_pal(&mut self.pal, &mut win.memory);
            win.memory
                .win_bridge
                .begin_frame(win.meta, self.shared_drag.clone());
            let (w_px, h_px) = win.meta.size_px;
            let out = Ui::try_run_frame_with_resources(
                &mut win.memory,
                w_px,
                h_px,
                win.dpi_scale_q8_8,
                self.theme,
                evs,
                now_micros,
                Some(&self.resources),
                |ui| (self.view)(&self.model, win.id, ui),
            )?;
            self.shared_drag = core::mem::take(&mut win.memory.win_bridge.shared_drag);
            let reqs = win.memory.win_bridge.take_requests();
            let mut st_tmp = SessionFrameState {
                loop_mode: self.loop_mode,
                continuous_interval_micros: self.continuous_interval_micros,
                theme: self.theme,
                always_readback: self.always_readback,
                should_close: false,
                has_rendered_initial_frame: self.has_rendered_initial,
                needs_repaint_next_frame: out.needs_repaint,
                last_rendered_epoch: cur_epoch,
                last_frame_clock_micros: now_micros,
                rendered_frame_count: self.rendered_frame_count,
                pts_tracker: self.pts_tracker,
                width_px: w_px,
                height_px: h_px,
                dpi_scale_q8_8: win.dpi_scale_q8_8,
                last_cursor: win.last_cursor,
                last_ime_spot: win.last_ime_spot,
                active_ime_spot: None,
                last_notified_ime_spot: win.last_notified_ime_spot,
            };
            clip_ime_sync::sync_after_view(
                &mut self.pal,
                win.id,
                &mut win.memory,
                &mut st_tmp,
                out.requested_cursor,
                out.ime_spot_px,
            );
            win.last_cursor = st_tmp.last_cursor;
            win.last_ime_spot = st_tmp.last_ime_spot;
            win.last_notified_ime_spot = st_tmp.last_notified_ime_spot;
            win.dirty = out.needs_repaint;

            for req in reqs {
                match req {
                    WindowControlReq::OpenMainWindow { options } => to_open.push(options),
                    WindowControlReq::UserCloseRequested(tid) => {
                        if let Some(h) = self.on_close_requested.as_ref() {
                            h(&self.model);
                        } else if !self.pending_close_windows.contains(&tid) {
                            self.pending_close_windows.push(tid);
                        }
                    }
                    WindowControlReq::CloseWindow { window: tid, force } => {
                        if force || self.on_close_requested.is_none() || tid != win.id {
                            if !self.pending_close_windows.contains(&tid) {
                                self.pending_close_windows.push(tid);
                            }
                        } else if let Some(h) = self.on_close_requested.as_ref() {
                            h(&self.model);
                        }
                    }
                    other => {
                        let (d, r) =
                            apply_window_control_req(&mut self.pal, win.id, &mut win.meta, &other);
                        if d {
                            win.dirty = true;
                        }
                        if r {
                            let (nw, nh) = win.meta.size_px;
                            let _ = self.renderer.try_resize_window(win.id, nw, nh);
                        }
                    }
                }
            }

            if win.meta.alt_enter_fullscreen
                && has_unconsumed_alt_enter(
                    &win.memory.frame.keys,
                    win.memory.ime_preedit.is_composing(),
                )
            {
                let target = if win.meta.window_state == WindowState::Fullscreen {
                    WindowState::Normal
                } else {
                    WindowState::Fullscreen
                };
                let _ = apply_window_control_req(
                    &mut self.pal,
                    win.id,
                    &mut win.meta,
                    &WindowControlReq::SetState(target),
                );
                win.dirty = true;
            }
            process_bg_drag(&mut self.pal, win, evs);

            sync_streams(
                &mut self.resources,
                &mut self.stream_entries,
                out.stream_bindings.as_slice(),
            )?;
            let mut render_state = FrameRenderState {
                pal: &mut self.pal,
                main_window: win.id,
                renderer: &mut self.renderer,
                resources: &self.resources,
                width_px: win.meta.size_px.0,
                height_px: win.meta.size_px.1,
                always_readback: self.always_readback,
                last_readback_bgra8: &mut win.readback_bgra8,
                capture_tap: &mut self.capture_tap,
                rendered_frame_count: &mut self.rendered_frame_count,
                pts_tracker: &mut self.pts_tracker,
            };
            render_and_present_frame(
                &mut render_state,
                &out.display_list,
                self.theme.window_bg,
                now_micros,
            )?;
            any_rendered = true;
        }

        self.shared_drag.clear_if_finished();
        for opts in to_open {
            let _ = self.try_open_main_window(opts)?;
        }
        self.flush_pending_closes();
        self.executor.promote_yielded_tasks();
        let _ = self.executor.try_pump()?;

        if any_rendered {
            self.last_rendered_epoch = cur_epoch;
            self.last_frame_clock_micros = now_micros;
            self.has_rendered_initial = true;
        }
        Ok(any_rendered)
    }

    fn flush_pending_closes(&mut self) {
        let closing = core::mem::take(&mut self.pending_close_windows);
        for cid in closing {
            if let Some(pos) = self.windows.iter().position(|w| w.id == cid) {
                let win = self.windows.remove(pos);
                self.renderer.notify_window_destroyed(win.id);
                let _ = self.pal.try_destroy_window(win.id);
            }
        }
    }

    pub(crate) fn next_wait_timeout_micros(&self) -> Option<u64> {
        let immediate = self.windows.iter().any(|w| w.dirty)
            || self.wake_flag.is_dirty()
            || reactive_dirty_epoch() != self.last_rendered_epoch
            || self.executor.has_pending_wake_tasks()
            || self.renderer.has_in_flight_captures();
        if immediate {
            return None;
        }
        Some(if self.loop_mode == LoopMode::Continuous {
            self.continuous_interval_micros
        } else {
            crate::app::frame_tap::EVENT_DRIVEN_WAIT_MICROS
        })
    }
}
