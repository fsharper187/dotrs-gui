//! `App` / `AppSession` / `GuiRenderer` と非同期キャプチャ基盤を結ぶブリッジ実装です。

use alloc::boxed::Box;

use dotrs_gui_pal::{DirtyRectPx, PalBackendKind};

use crate::app::frame_tap::{FrameCaptureInfo, FrameCaptureTap, FrameRenderState};
use crate::app::runtime::{App, AppSession};
use crate::capture::{CapturedFrame, FrameCaptureHub};
use crate::color::ColorBgra8;
use crate::dl_codec::DisplayList;
use crate::error::GuiResult;
#[cfg(feature = "gpu")]
use crate::renderer::ActiveBackendKind;
use crate::renderer::GuiRenderer;
use crate::ui::UiCmd;

impl GuiRenderer {
    /// GPU バックエンドへの共有参照を返します（CPU 稼働時は `None`）。
    #[cfg(feature = "gpu")]
    pub fn gpu_backend(&self) -> Option<&crate::gpu::GpuBackend> {
        self.gpu.as_ref()
    }

    /// GPU バックエンドへの可変参照を返します（CPU 稼働時は `None`）。
    #[cfg(feature = "gpu")]
    pub fn gpu_backend_mut(&mut self) -> Option<&mut crate::gpu::GpuBackend> {
        self.gpu.as_mut()
    }

    /// GPU 非同期キャプチャでオフスクリーンフォールバック経路を強制するか設定します。
    #[cfg(feature = "gpu")]
    pub fn set_force_offscreen_capture_fallback(&mut self, force: bool) {
        self.force_offscreen_capture_fallback = force;
    }

    /// GPU 3 面リングに未回収の非同期 Readback チケットがあるかを返します。
    pub fn has_in_flight_captures(&self) -> bool {
        #[cfg(feature = "gpu")]
        {
            return self.readback_ring.has_in_flight();
        }
        #[cfg(not(feature = "gpu"))]
        {
            false
        }
    }

    /// `GpuFrameTap` を設定します（CPU 稼働時は保持のみ・非ブロッキング GPU 輸出用）。
    #[cfg(feature = "gpu")]
    pub fn set_gpu_frame_tap(&mut self, tap: Option<Box<dyn crate::gpu::GpuFrameTap>>) {
        self.gpu_frame_tap = tap;
        if self.gpu_frame_tap.is_none()
            && let Some(gpu) = self.gpu.as_ref()
        {
            self.export_ring.destroy_all(gpu.device());
        }
    }

    /// 完了済みの非同期 Readback フレームをノンブロッキング（`timeout = 0`）で回収します。
    pub fn try_poll_pending_captures(&mut self, tap: &mut dyn FrameCaptureTap) -> GuiResult<usize> {
        #[cfg(feature = "gpu")]
        {
            if let Some(gpu) = self.gpu.as_ref() {
                return self.readback_ring.try_poll_completed(gpu.device(), 0, tap);
            }
        }
        #[cfg(not(feature = "gpu"))]
        let _ = tap;
        Ok(0)
    }

    /// 未回収の非同期 Readback フレームを指定タイムアウトで待機回収します。
    pub fn try_flush_pending_captures(
        &mut self,
        tap: &mut dyn FrameCaptureTap,
        timeout_nanos: u64,
    ) -> GuiResult<usize> {
        #[cfg(feature = "gpu")]
        {
            if let Some(gpu) = self.gpu.as_ref() {
                return self
                    .readback_ring
                    .try_poll_completed(gpu.device(), timeout_nanos, tap);
            }
        }
        #[cfg(not(feature = "gpu"))]
        let _ = (tap, timeout_nanos);
        Ok(0)
    }
}

impl<M, C> App<M, C>
where
    M: Clone + Send + Sync + 'static,
    C: UiCmd,
{
    /// 共有 `FrameCaptureHub` をキャプチャ観測フックとして登録します。
    pub fn with_capture_hub(self, hub: &FrameCaptureHub) -> Self {
        self.with_capture_tap(Box::new(hub.clone()))
    }
}

impl<M, C> AppSession<M, C>
where
    M: Clone + Send + Sync + 'static,
    C: UiCmd,
{
    /// GPU 3 面リングに未回収の非同期 Readback チケットがあるかを返します。
    pub fn has_in_flight_captures(&self) -> bool {
        self.renderer.has_in_flight_captures()
    }

    /// 完了済みの非同期 Readback フレームをノンブロッキングで回収し `FrameCaptureHub` へ渡します。
    pub fn try_poll_captures(&mut self) -> GuiResult<usize> {
        let Some(mut hub) = self.renderer.attached_hub.clone() else {
            return Ok(0);
        };
        self.renderer.try_poll_pending_captures(&mut hub)
    }

    /// 未回収の非同期 Readback フレームを指定タイムアウト（ナノ秒）で待機回収します。
    pub fn try_flush_captures(&mut self, timeout_nanos: u64) -> GuiResult<usize> {
        let Some(mut hub) = self.renderer.attached_hub.clone() else {
            return Ok(0);
        };
        self.renderer
            .try_flush_pending_captures(&mut hub, timeout_nanos)
    }
}

/// `FrameCaptureTap` / `GpuFrameTap` 装着時の描画・非同期 Readback 投入・完了回収フローです。
pub(crate) fn render_and_present_with_tap(
    st: &mut FrameRenderState<'_>,
    display_list: &DisplayList,
    #[cfg_attr(not(feature = "gpu"), allow(unused_variables))] clear_color: ColorBgra8,
    now_micros: u64,
) -> GuiResult<()> {
    #[cfg(feature = "gpu")]
    let has_gpu_tap = st.renderer.gpu_frame_tap.is_some();
    #[cfg(not(feature = "gpu"))]
    let has_gpu_tap = false;
    if st.capture_tap.is_none() && !has_gpu_tap {
        return Ok(());
    }
    let trigger = if let Some(tap_box) = st.capture_tap.as_mut() {
        if st.renderer.attached_hub.is_none() {
            st.renderer.attached_hub = tap_box.capture_hub_clone();
        }
        let _ = st.renderer.try_poll_pending_captures(tap_box.as_mut())?;
        tap_box.pending_capture_trigger()
    } else {
        None
    };
    let is_headless = st.pal.backend_kind() == PalBackendKind::Headless;

    *st.rendered_frame_count = st.rendered_frame_count.saturating_add(1);
    let pts = st.pts_tracker.next_pts_micros(now_micros);
    let mut info = FrameCaptureInfo {
        window_id: st.main_window,
        frame_seq: *st.rendered_frame_count,
        pts_micros: pts,
        width_px: st.width_px,
        height_px: st.height_px,
        dirty_tile_count: 0,
        dropped_frames_delta: 0,
    };

    #[cfg_attr(not(feature = "gpu"), allow(unused_mut))]
    let mut did_fallback = false;

    #[cfg(feature = "gpu")]
    if st.renderer.active_backend == ActiveBackendKind::Gpu {
        let cur_frame = st.renderer.frame_index;
        if let Some(reason) = st.renderer.injected_runtime_fault(cur_frame) {
            st.renderer.trip_fallback(reason);
            did_fallback = true;
        } else if trigger.is_none() && !has_gpu_tap && (is_headless || st.always_readback) {
            let report = st.renderer.try_render_window_and_readback_bgra8(
                st.pal,
                st.main_window,
                display_list,
                st.resources,
                clear_color,
                st.last_readback_bgra8,
            )?;
            if is_headless
                && report.rendered_by == ActiveBackendKind::Gpu
                && st.width_px > 0
                && st.height_px > 0
                && !st.last_readback_bgra8.is_empty()
            {
                let stride = st.width_px.saturating_mul(4);
                let full_rect = [DirtyRectPx::new(0, 0, st.width_px, st.height_px)];
                let _ = st.pal.try_present_dirty_rects(
                    st.main_window,
                    st.last_readback_bgra8.as_slice(),
                    st.width_px,
                    st.height_px,
                    stride,
                    &full_rect,
                );
            }
            let cpu_slice = if report.rendered_by == ActiveBackendKind::Cpu
                && !st.last_readback_bgra8.is_empty()
            {
                Some(st.last_readback_bgra8.as_slice())
            } else {
                None
            };
            if let Some(tap_box) = st.capture_tap.as_mut() {
                tap_box.on_frame_presented(&info, cpu_slice);
            }
            return Ok(());
        } else {
            let _ = st.pal.try_window_size(st.main_window)?;
            st.last_readback_bgra8.clear();
            if let Some(gpu) = st.renderer.gpu.as_mut() {
                let export_arg: Option<(
                    &mut crate::gpu::GpuFrameExportRing,
                    &mut dyn crate::gpu::GpuFrameTap,
                )> = match st.renderer.gpu_frame_tap.as_mut() {
                    Some(t) => Some((&mut st.renderer.export_ring, t.as_mut())),
                    None => None,
                };
                let attempt = gpu.try_render_window_async_capture(
                    &mut st.renderer.readback_ring,
                    export_arg,
                    st.renderer.force_offscreen_capture_fallback,
                    st.pal,
                    st.main_window,
                    display_list,
                    st.resources,
                    clear_color,
                    info,
                    trigger,
                );
                match attempt {
                    Ok((stats, eff_info, scheduled)) => {
                        st.renderer.frame_index = st.renderer.frame_index.saturating_add(1);
                        if let Some(tap_box) = st.capture_tap.as_mut() {
                            if let Some(kind) = trigger {
                                if scheduled {
                                    tap_box.on_readback_scheduled(kind);
                                } else if !matches!(
                                    stats.outcome,
                                    crate::gpu::WindowPresentOutcome::SkippedMinimized
                                        | crate::gpu::WindowPresentOutcome::SkippedOutOfDate
                                ) {
                                    tap_box.on_gpu_busy_drop();
                                }
                            }
                            tap_box.on_frame_presented(&eff_info, None);
                        }
                        return Ok(());
                    }
                    Err(err) => {
                        let reason = crate::renderer::classify_runtime_error(&err);
                        st.renderer.trip_fallback(reason);
                        did_fallback = true;
                    }
                }
            }
        }
    }

    // CPU バックエンド実行（通常 CPU モードおよび GPU 縮退直後の同一フレーム継続）。
    let _ = st.pal.try_window_size(st.main_window)?;
    let slot_idx = st.renderer.ensure_cpu_slot(st.main_window);
    let Some((_, cpu)) = st.renderer.cpu_slots.get_mut(slot_idx) else {
        return Ok(());
    };
    if did_fallback {
        cpu.force_full_invalidate();
    }
    let cpu_stats = cpu.try_render(display_list, st.resources)?;
    let (w, h, stride, fb) = (
        cpu.width_px(),
        cpu.height_px(),
        cpu.stride_bytes(),
        cpu.framebuffer_bgra8(),
    );
    if w > 0 && h > 0 {
        info.width_px = w;
        info.height_px = h;
        info.dirty_tile_count = cpu_stats.dirty_tiles;
        if did_fallback {
            let full_rect = [DirtyRectPx::new(0, 0, w, h)];
            st.pal
                .try_present_dirty_rects(st.main_window, fb, w, h, stride, &full_rect)?;
        } else if !cpu.dirty_rects().is_empty() {
            st.pal
                .try_present_dirty_rects(st.main_window, fb, w, h, stride, cpu.dirty_rects())?;
        }
    }
    st.last_readback_bgra8.clear();
    if is_headless || st.always_readback {
        st.last_readback_bgra8.extend_from_slice(fb);
    }
    st.renderer.frame_index = st.renderer.frame_index.saturating_add(1);
    if let Some(tap_box) = st.capture_tap.as_mut() {
        tap_box.on_frame_presented(&info, Some(fb));
        if let Some(kind) = trigger
            && w > 0
            && h > 0
        {
            let captured = CapturedFrame::try_from_strided_bgra8(info, stride, kind, fb)?;
            tap_box.on_readback_scheduled(kind);
            tap_box.on_captured_frame(captured);
        }
    }
    Ok(())
}
