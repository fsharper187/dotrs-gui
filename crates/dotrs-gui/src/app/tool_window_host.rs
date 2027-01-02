//! `AppSession` における Owned OS `ToolWindow` ライフサイクル・イベント振分・省電力 Dirty Present。

use alloc::vec::Vec;

use dotrs_gui_pal::{
    CursorIcon, DirtyRectPx, GuiPal, PalBackendKind, PalErrorKind, PalEvent, PalWindowId,
    WindowDescriptor, WindowKind, WindowVisibility,
};

use crate::app::frame_tap::{
    StreamSlotEntry, apply_cursor_and_ime, drain_pal_events, sync_streams,
};
use crate::app::runtime::AppSession;
use crate::color::{ColorBgra8, RectPx};
use crate::dl_codec::DisplayList;
use crate::error::GuiResult;
use crate::renderer::{ActiveBackendKind, GuiRenderer};
use crate::resources::ResourceStore;
use crate::ui::UiMemory;
use crate::ui::layout::scale_logical_to_px;
use crate::ui::tool_window_bridge::{
    ToolWindowBridge, put_tool_window_bridge, take_tool_window_bridge,
};
use crate::ui::types::{ControlId, StreamBindingRef, UiCmd, mix_hash};

struct ActiveToolWindow {
    control_id: ControlId,
    pal_window: PalWindowId,
    width_px: u32,
    height_px: u32,
    dpi_scale_q8_8: u16,
    last_cursor: CursorIcon,
    last_ime_spot: Option<RectPx>,
    last_notified_ime_spot: Option<RectPx>,
    present_count: u64,
    had_events_this_tick: bool,
    resized_this_tick: bool,
    newly_created_this_tick: bool,
    last_presented_dl: Option<DisplayList>,
    last_stream_sig: u64,
    readback_buf: Vec<u8>,
}

/// `AppSession` が保持するマルチウィンドウツール窓ホスト。
pub(crate) struct ToolWindowHost {
    main_visibility: WindowVisibility,
    floating_fallback: bool,
    windows: Vec<ActiveToolWindow>,
    stream_entries: Vec<StreamSlotEntry>,
}

impl ToolWindowHost {
    pub(crate) fn new(backend: PalBackendKind, main_visibility: WindowVisibility) -> Self {
        let floating_fallback =
            matches!(backend, PalBackendKind::UefiGop | PalBackendKind::BareMetal);
        Self {
            main_visibility,
            floating_fallback,
            windows: Vec::new(),
            stream_entries: Vec::new(),
        }
    }
    pub(crate) const fn is_floating_fallback(&self) -> bool {
        self.floating_fallback
    }
    pub(crate) fn active_ids(&self) -> Vec<PalWindowId> {
        self.windows.iter().map(|w| w.pal_window).collect()
    }
    pub(crate) fn present_count(&self, window: PalWindowId) -> u64 {
        self.windows
            .iter()
            .find(|w| w.pal_window == window)
            .map_or(0, |w| w.present_count)
    }

    pub(crate) fn drain_and_route_events(
        &mut self,
        pal: &mut GuiPal,
        renderer: &mut GuiRenderer,
        memory: &mut UiMemory,
        main_window: PalWindowId,
        main_events: &mut Vec<PalEvent>,
    ) -> GuiResult<(bool, Option<(u32, u32)>, Option<u16>, bool)> {
        for win in &mut self.windows {
            win.had_events_this_tick = false;
            win.resized_this_tick = false;
            win.newly_created_this_tick = false;
        }
        if self.windows.is_empty() {
            let (closed, resized, new_dpi) = drain_pal_events(pal, main_window, main_events)?;
            return Ok((closed, resized, new_dpi, false));
        }
        let mut bridge = take_tool_window_bridge(memory);
        let res = self.drain_loop(pal, renderer, &mut bridge, main_window, main_events);
        put_tool_window_bridge(memory, bridge);
        res
    }

    fn drain_loop(
        &mut self,
        pal: &mut GuiPal,
        renderer: &mut GuiRenderer,
        bridge: &mut ToolWindowBridge,
        main_window: PalWindowId,
        main_events: &mut Vec<PalEvent>,
    ) -> GuiResult<(bool, Option<(u32, u32)>, Option<u16>, bool)> {
        let (mut main_closed, mut main_resized, mut main_new_dpi, mut child_dirty) =
            (false, None, None, false);
        while let Some(ev) = pal.try_poll_event()? {
            let target = pal_event_window(&ev);
            if target == main_window {
                match ev {
                    PalEvent::CloseRequested { .. } => main_closed = true,
                    PalEvent::Resized {
                        width_px,
                        height_px,
                        ..
                    } if width_px > 0 && height_px > 0 => {
                        main_resized = Some((width_px, height_px))
                    }
                    PalEvent::DpiChanged { dpi_scale_q8_8, .. } if dpi_scale_q8_8 > 0 => {
                        main_new_dpi = Some(dpi_scale_q8_8);
                    }
                    _ => {}
                }
                main_events.push(ev);
                continue;
            }
            if let Some(win) = self.windows.iter_mut().find(|w| w.pal_window == target) {
                win.had_events_this_tick = true;
                child_dirty = true;
                let mut resize_opt = None;
                let entry = bridge.entries.iter_mut().find(|e| e.id == win.control_id);
                match ev {
                    PalEvent::CloseRequested { .. } => {
                        if let Some(e) = entry {
                            e.close_requested = true;
                            e.pending_events.push(ev);
                        }
                    }
                    PalEvent::Resized {
                        width_px,
                        height_px,
                        ..
                    } if width_px > 0 && height_px > 0 => {
                        (win.width_px, win.height_px, win.resized_this_tick) =
                            (width_px, height_px, true);
                        resize_opt = Some((width_px, height_px));
                        if let Some(e) = entry {
                            e.child_size_px = (width_px, height_px);
                            e.pending_events.push(ev);
                        }
                    }
                    PalEvent::DpiChanged { dpi_scale_q8_8, .. } if dpi_scale_q8_8 > 0 => {
                        (win.dpi_scale_q8_8, win.resized_this_tick) = (dpi_scale_q8_8, true);
                        if let Some(e) = entry {
                            e.child_dpi_q8_8 = dpi_scale_q8_8;
                            e.pending_events.push(ev);
                        }
                    }
                    _ => {
                        if let Some(e) = entry {
                            e.pending_events.push(ev);
                        }
                    }
                }
                if let Some((w, h)) = resize_opt {
                    renderer.try_resize_window(target, w, h)?;
                }
            }
        }
        Ok((main_closed, main_resized, main_new_dpi, child_dirty))
    }

    pub(crate) fn begin_main_frame(&self, memory: &mut UiMemory, now_micros: u64) {
        let mut bridge = take_tool_window_bridge(memory);
        bridge.begin_main_frame(true, self.floating_fallback, now_micros);
        put_tool_window_bridge(memory, bridge);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sync_after_view(
        &mut self,
        pal: &mut GuiPal,
        main_window: PalWindowId,
        renderer: &mut GuiRenderer,
        resources: &mut ResourceStore,
        memory: &mut UiMemory,
        main_dpi_q8_8: u16,
        clear_color: ColorBgra8,
    ) -> GuiResult<bool> {
        if self.floating_fallback {
            if !self.windows.is_empty() {
                self.destroy_all(pal, renderer);
            }
            return Ok(false);
        }
        let mut bridge = take_tool_window_bridge(memory);
        let res = self.sync_after_view_with_bridge(
            pal,
            main_window,
            renderer,
            resources,
            &mut bridge,
            main_dpi_q8_8,
            clear_color,
        );
        put_tool_window_bridge(memory, bridge);
        res
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_after_view_with_bridge(
        &mut self,
        pal: &mut GuiPal,
        main_window: PalWindowId,
        renderer: &mut GuiRenderer,
        resources: &mut ResourceStore,
        bridge: &mut ToolWindowBridge,
        main_dpi_q8_8: u16,
        clear_color: ColorBgra8,
    ) -> GuiResult<bool> {
        for entry in &mut bridge.entries {
            if !(entry.declared_this_frame && entry.desired.open) {
                entry.last_output = None;
            }
        }
        self.windows.retain(|win| {
            let keep = bridge
                .entries
                .iter()
                .any(|e| e.id == win.control_id && e.declared_this_frame && e.desired.open);
            if !keep {
                renderer.notify_window_destroyed(win.pal_window);
                let _ = pal.try_destroy_window(win.pal_window);
                if let Some(e) = bridge.entries.iter_mut().find(|e| e.id == win.control_id) {
                    (e.os_window_active, e.pal_window_id, e.child_size_px) = (false, None, (0, 0));
                    e.pending_events.clear();
                }
            }
            keep
        });
        let is_headless = pal.backend_kind() == PalBackendKind::Headless;
        for i in 0..bridge.entries.len() {
            let Some((cid, geom)) = bridge
                .entries
                .get(i)
                .filter(|e| e.declared_this_frame && e.desired.open)
                .map(|e| (e.id, e.desired))
            else {
                continue;
            };
            if !self.windows.iter().any(|w| w.control_id == cid) {
                let title = bridge.entries.get(i).map_or("", |e| e.title.as_str());
                let w_px = scale_logical_to_px(
                    geom.w_logical.max(geom.min_w_logical).max(40),
                    main_dpi_q8_8,
                )
                .max(1) as u32;
                let h_px = scale_logical_to_px(
                    geom.h_logical.max(geom.min_h_logical).max(32),
                    main_dpi_q8_8,
                )
                .max(1) as u32;
                let desc = WindowDescriptor::new(title, w_px, h_px)
                    .with_position(
                        scale_logical_to_px(geom.x_logical, main_dpi_q8_8),
                        scale_logical_to_px(geom.y_logical, main_dpi_q8_8),
                    )
                    .with_resizable(geom.resizable)
                    .with_kind(WindowKind::ToolWindow { owner: main_window })
                    .with_visibility(self.main_visibility);
                match pal.try_create_window(&desc) {
                    Ok(wid) => {
                        let size =
                            pal.try_window_size(wid)
                                .unwrap_or(dotrs_gui_pal::WindowSizePx {
                                    width_px: w_px,
                                    height_px: h_px,
                                    dpi_scale_q8_8: main_dpi_q8_8,
                                });
                        self.windows.push(ActiveToolWindow {
                            control_id: cid,
                            pal_window: wid,
                            width_px: size.width_px,
                            height_px: size.height_px,
                            dpi_scale_q8_8: size.dpi_scale_q8_8,
                            last_cursor: CursorIcon::Arrow,
                            last_ime_spot: None,
                            last_notified_ime_spot: None,
                            present_count: 0,
                            had_events_this_tick: false,
                            resized_this_tick: false,
                            newly_created_this_tick: true,
                            last_presented_dl: None,
                            last_stream_sig: 0,
                            readback_buf: Vec::new(),
                        });
                        if let Some(e) = bridge.entries.get_mut(i) {
                            e.os_window_active = true;
                            e.pal_window_id = Some(wid);
                            e.child_size_px = (size.width_px, size.height_px);
                            e.child_dpi_q8_8 = size.dpi_scale_q8_8;
                        }
                    }
                    Err(err) if err.kind() == PalErrorKind::Unsupported => {
                        self.floating_fallback = true;
                        self.destroy_all(pal, renderer);
                        bridge.floating_fallback = true;
                        for e in &mut bridge.entries {
                            (e.os_window_active, e.pal_window_id, e.last_output) =
                                (false, None, None);
                            e.pending_events.clear();
                        }
                        return Ok(true);
                    }
                    Err(err) => return Err(err.into()),
                }
            }
            let Some(out) = bridge.entries.get_mut(i).and_then(|e| e.last_output.take()) else {
                continue;
            };
            let Some(win) = self.windows.iter_mut().find(|w| w.control_id == cid) else {
                continue;
            };
            let stream_changed = if out.stream_bindings.is_empty() {
                false
            } else {
                let sig = stream_bindings_sig(&out.stream_bindings);
                let ch = sig != win.last_stream_sig;
                win.last_stream_sig = sig;
                sync_streams(
                    resources,
                    &mut self.stream_entries,
                    out.stream_bindings.as_slice(),
                )?;
                ch
            };
            apply_cursor_and_ime(
                pal,
                win.pal_window,
                out.requested_cursor,
                out.ime_spot_px,
                &mut win.last_cursor,
                &mut win.last_ime_spot,
                &mut win.last_notified_ime_spot,
            );
            let is_dirty = win.newly_created_this_tick
                || win.resized_this_tick
                || win.had_events_this_tick
                || out.needs_repaint
                || stream_changed
                || win.last_presented_dl.as_ref() != Some(&out.display_list);
            if !is_dirty {
                continue;
            }
            if is_headless {
                let report = renderer.try_render_window_and_readback_bgra8(
                    pal,
                    win.pal_window,
                    &out.display_list,
                    resources,
                    clear_color,
                    &mut win.readback_buf,
                )?;
                if report.rendered_by == ActiveBackendKind::Gpu
                    && win.width_px > 0
                    && win.height_px > 0
                    && !win.readback_buf.is_empty()
                {
                    let stride = win.width_px.saturating_mul(4);
                    let full = [DirtyRectPx::new(0, 0, win.width_px, win.height_px)];
                    let _ = pal.try_present_dirty_rects(
                        win.pal_window,
                        win.readback_buf.as_slice(),
                        win.width_px,
                        win.height_px,
                        stride,
                        &full,
                    );
                }
            } else {
                let _ = renderer.try_render_window(
                    pal,
                    win.pal_window,
                    &out.display_list,
                    resources,
                    clear_color,
                )?;
            }
            win.present_count = win.present_count.saturating_add(1);
            win.last_presented_dl = Some(out.display_list);
        }
        Ok(false)
    }

    pub(crate) fn destroy_all(&mut self, pal: &mut GuiPal, renderer: &mut GuiRenderer) {
        while let Some(w) = self.windows.pop() {
            renderer.notify_window_destroyed(w.pal_window);
            let _ = pal.try_destroy_window(w.pal_window);
        }
    }
}

fn stream_bindings_sig(bindings: &[StreamBindingRef]) -> u64 {
    let mut sig = mix_hash(0x5354_524D_5349_4731, bindings.len() as u64);
    for b in bindings {
        sig = mix_hash(sig, b.signal.id().raw());
        sig = mix_hash(sig, b.signal.generation());
    }
    sig
}

pub(crate) fn pal_event_window(ev: &PalEvent) -> PalWindowId {
    match ev {
        PalEvent::CloseRequested { window }
        | PalEvent::Resized { window, .. }
        | PalEvent::Moved { window, .. }
        | PalEvent::DpiChanged { window, .. }
        | PalEvent::Focused { window, .. }
        | PalEvent::RedrawRequested { window }
        | PalEvent::KeyDown { window, .. }
        | PalEvent::KeyUp { window, .. }
        | PalEvent::TextInput { window, .. }
        | PalEvent::MouseMove { window, .. }
        | PalEvent::MouseDown { window, .. }
        | PalEvent::MouseUp { window, .. }
        | PalEvent::MouseWheel { window, .. }
        | PalEvent::WindowStateChanged { window, .. }
        | PalEvent::FilesDropped { window, .. }
        | PalEvent::ImePreedit { window, .. } => *window,
    }
}

impl<M: Clone + Send + Sync + 'static, C: UiCmd> AppSession<M, C> {
    pub(crate) fn run_frame_with_tool_windows(
        &mut self,
        events: &[PalEvent],
        now_micros: u64,
    ) -> GuiResult<crate::ui::UiFrameOutput<C>> {
        let (model_ref, view_fn) = (&self.model, &mut self.view);
        loop {
            self.tool_windows
                .begin_main_frame(&mut self.memory, now_micros);
            let out = crate::ui::Ui::try_run_frame_with_resources(
                &mut self.memory,
                self.state.width_px,
                self.state.height_px,
                self.state.dpi_scale_q8_8,
                self.state.theme,
                events,
                now_micros,
                Some(&self.resources),
                |ui| (view_fn)(model_ref, ui),
            )?;
            if !self.tool_windows.sync_after_view(
                &mut self.pal,
                self.main_window,
                &mut self.renderer,
                &mut self.resources,
                &mut self.memory,
                self.state.dpi_scale_q8_8,
                self.state.theme.window_bg,
            )? {
                return Ok(out);
            }
        }
    }

    pub(crate) fn drain_events_with_tool_windows(
        &mut self,
        events: &mut Vec<PalEvent>,
    ) -> GuiResult<(bool, Option<(u32, u32)>, Option<u16>, bool)> {
        self.tool_windows.drain_and_route_events(
            &mut self.pal,
            &mut self.renderer,
            &mut self.memory,
            self.main_window,
            events,
        )
    }

    /// 現在生存している Owned `ToolWindow` の `PalWindowId` 一覧を返します。
    pub fn active_tool_window_ids(&self) -> Vec<PalWindowId> {
        self.tool_windows.active_ids()
    }

    /// 指定ツール子窓に対して実際に Submit & Present が実行された累積回数を返します。
    pub fn tool_window_present_count(&self, window: PalWindowId) -> u64 {
        self.tool_windows.present_count(window)
    }

    /// 単一画面フォールバックモードで動作中かどうかを返します。
    pub const fn is_tool_window_floating_fallback(&self) -> bool {
        self.tool_windows.is_floating_fallback()
    }
}
