//! `gpu` Feature 有無にかかわらず同一 API で透過的 `CpuBackend` 自動縮退を行う `GuiRenderer`。

use alloc::vec::Vec;

use dotrs_gui_pal::{DirtyRectPx, GuiPal, PalWindowId};

use crate::color::ColorBgra8;
use crate::cpu_backend::CpuBackend;
use crate::dl_codec::DisplayList;
use crate::error::GuiResult;
use crate::resources::ResourceStore;

/// 現在稼働中の描画バックエンド種別。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActiveBackendKind {
    Gpu,
    Cpu,
}

/// GPU から CPU バックエンドへ縮退した理由。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FallbackReason {
    None,
    GpuFeatureDisabled,
    ForcedCpuByConfig,
    LoaderNotFound,
    NoSuitableAdapter,
    UnsupportedPlatform,
    SurfaceUnsupported,
    DeviceLost,
    SurfaceLost,
    FaultInjected,
    GpuInitFailed,
    GpuRuntimeFailed,
}

/// 自動縮退パス検証用の異常注入設定。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum GuiFaultInjection {
    #[default]
    None,
    SimulateLoaderNotFoundOnInit,
    SimulateNoAdapterOnInit,
    SimulateDeviceLostOnFrame {
        trigger_on_frame: u64,
    },
    SimulateSurfaceLostOnFrame {
        trigger_on_frame: u64,
    },
}

/// 統合レンダラ `GuiRenderer` の初期化設定。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuiRendererConfig<'a> {
    pub force_cpu: bool,
    pub fault_injection: GuiFaultInjection,
    pub initial_pipeline_cache: Option<&'a [u8]>,
    pub atlas_width: u32,
    pub atlas_height: u32,
    pub allow_subpixel_glyphs: bool,
    pub force_bind_group_fallback: bool,
}

impl Default for GuiRendererConfig<'_> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a> GuiRendererConfig<'a> {
    /// 既定構成（GPU 自動・1024×1024 アトラス・サブピクセル許可）を返します。
    pub const fn new() -> Self {
        Self {
            force_cpu: false,
            fault_injection: GuiFaultInjection::None,
            initial_pipeline_cache: None,
            atlas_width: 1024,
            atlas_height: 1024,
            allow_subpixel_glyphs: true,
            force_bind_group_fallback: false,
        }
    }
}

/// 1 フレームの描画結果レポート。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderFrameReport {
    pub rendered_by: ActiveBackendKind,
    pub did_fallback_this_frame: bool,
    pub fallback_reason: FallbackReason,
    pub frame_index: u64,
    pub opaque_instances: u32,
    pub translucent_instances: u32,
    pub atlas_mid_frame_flushes: u32,
    pub stream_upload_bytes: usize,
}

/// `GpuBackend` 優先・異常時フレーム欠落ゼロ自動縮退 `GuiRenderer`。
pub struct GuiRenderer {
    pub(crate) active_backend: ActiveBackendKind,
    pub(crate) fallback_reason: FallbackReason,
    fallback_count: u32,
    pub(crate) frame_index: u64,
    #[cfg(feature = "gpu")]
    fault_injection: GuiFaultInjection,
    #[cfg(feature = "gpu")]
    pub(crate) gpu: Option<crate::gpu::GpuBackend>,
    #[cfg(feature = "gpu")]
    pub(crate) readback_ring: crate::gpu::GpuReadbackRing,
    #[cfg(feature = "gpu")]
    pub(crate) export_ring: crate::gpu::GpuFrameExportRing,
    #[cfg(feature = "gpu")]
    pub(crate) gpu_frame_tap: Option<alloc::boxed::Box<dyn crate::gpu::GpuFrameTap>>,
    #[cfg(feature = "gpu")]
    pub(crate) force_offscreen_capture_fallback: bool,
    pub(crate) attached_hub: Option<crate::capture::FrameCaptureHub>,
    pub(crate) cpu_slots: Vec<(PalWindowId, CpuBackend)>,
}

impl GuiRenderer {
    /// 既定設定で `GuiRenderer` を構築します（GPU 初期化不可時も `Ok(Self)` で CPU 縮退）。
    pub fn try_create_default() -> GuiResult<Self> {
        Self::try_create(GuiRendererConfig::default())
    }

    /// 指定設定で `GuiRenderer` を構築します（GPU 非対応環境でもエラー終了しません）。
    pub fn try_create(config: GuiRendererConfig<'_>) -> GuiResult<Self> {
        if config.force_cpu {
            return Ok(Self::new_cpu(
                FallbackReason::ForcedCpuByConfig,
                config.fault_injection,
            ));
        }
        match config.fault_injection {
            GuiFaultInjection::SimulateLoaderNotFoundOnInit => {
                return Ok(Self::new_cpu(
                    FallbackReason::LoaderNotFound,
                    config.fault_injection,
                ));
            }
            GuiFaultInjection::SimulateNoAdapterOnInit => {
                return Ok(Self::new_cpu(
                    FallbackReason::NoSuitableAdapter,
                    config.fault_injection,
                ));
            }
            _ => {}
        }

        #[cfg(feature = "gpu")]
        {
            let gpu_cfg = crate::gpu::GpuBackendConfig {
                initial_pipeline_cache: config.initial_pipeline_cache,
                atlas_width: config.atlas_width,
                atlas_height: config.atlas_height,
                allow_subpixel_glyphs: config.allow_subpixel_glyphs,
                force_bind_group_fallback: config.force_bind_group_fallback,
                ..crate::gpu::GpuBackendConfig::new()
            };
            match crate::gpu::GpuBackend::try_create_classified(gpu_cfg) {
                Ok(gpu) => Ok(Self {
                    active_backend: ActiveBackendKind::Gpu,
                    fallback_reason: FallbackReason::None,
                    fallback_count: 0,
                    frame_index: 0,
                    fault_injection: config.fault_injection,
                    gpu: Some(gpu),
                    readback_ring: crate::gpu::GpuReadbackRing::new(),
                    export_ring: crate::gpu::GpuFrameExportRing::new(),
                    gpu_frame_tap: None,
                    force_offscreen_capture_fallback: false,
                    attached_hub: None,
                    cpu_slots: Vec::new(),
                }),
                Err((reason, _err)) => Ok(Self::new_cpu(reason, config.fault_injection)),
            }
        }
        #[cfg(not(feature = "gpu"))]
        {
            Ok(Self::new_cpu(
                FallbackReason::GpuFeatureDisabled,
                config.fault_injection,
            ))
        }
    }

    /// 現在稼働中のバックエンド種別を返します。
    pub const fn active_backend(&self) -> ActiveBackendKind {
        self.active_backend
    }

    /// 縮退が発生している場合、その理由を返します。
    pub const fn fallback_reason(&self) -> FallbackReason {
        self.fallback_reason
    }

    /// これまでに発生した実行時自動縮退の回数を返します。
    pub const fn fallback_count(&self) -> u32 {
        self.fallback_count
    }

    /// 次回描画対象の 0 始まりフレーム番号を返します。
    pub const fn frame_index(&self) -> u64 {
        self.frame_index
    }

    /// GPU 側の 48B `DGPUPC` `PipelineCache` がウォームロードされたかを返します。
    pub fn was_pipeline_cache_warm_loaded(&self) -> bool {
        #[cfg(feature = "gpu")]
        {
            if let Some(gpu) = self.gpu.as_ref() {
                return gpu.was_pipeline_cache_warm_loaded();
            }
        }
        false
    }

    /// GPU 側の `PipelineCache` バイト列をエクスポートします（CPU 稼働時は空配列）。
    pub fn try_export_pipeline_cache_bytes(&self) -> GuiResult<Vec<u8>> {
        #[cfg(feature = "gpu")]
        {
            if let Some(gpu) = self.gpu.as_ref() {
                return gpu.try_export_pipeline_cache_bytes();
            }
        }
        Ok(Vec::new())
    }

    /// ウィンドウリサイズをバックエンドへ通知します。
    pub fn try_resize_window(
        &mut self,
        window_id: PalWindowId,
        width: u32,
        height: u32,
    ) -> GuiResult<()> {
        #[cfg(feature = "gpu")]
        {
            if let Some(gpu) = self.gpu.as_mut() {
                let _ = gpu.try_resize_window(window_id, width, height)?;
            }
        }
        #[cfg(not(feature = "gpu"))]
        {
            let _ = (width, height);
        }
        if let Some(idx) = self.find_cpu_slot(window_id)
            && let Some((_, cpu)) = self.cpu_slots.get_mut(idx)
        {
            cpu.force_full_invalidate();
        }
        Ok(())
    }

    /// ウィンドウ破棄通知を全内部バックエンドスロットへ伝播させます。
    pub fn notify_window_destroyed(&mut self, window_id: PalWindowId) {
        #[cfg(feature = "gpu")]
        {
            if let Some(gpu) = self.gpu.as_mut() {
                gpu.notify_window_destroyed(window_id);
            }
        }
        if let Some(idx) = self.find_cpu_slot(window_id) {
            let _ = self.cpu_slots.swap_remove(idx);
        }
    }

    /// 単一ウィンドウを描画します（GPU 障害時は同一呼び出し内で CPU へ即時縮退）。
    pub fn try_render_window(
        &mut self,
        pal: &mut GuiPal,
        window_id: PalWindowId,
        dl: &DisplayList,
        resources: &ResourceStore,
        clear_bgra8: ColorBgra8,
    ) -> GuiResult<RenderFrameReport> {
        self.render_window_inner(pal, window_id, dl, resources, clear_bgra8, None)
    }

    /// 単一ウィンドウを描画し、同時に Premultiplied BGRA8 バイト列へリードバックします。
    pub fn try_render_window_and_readback_bgra8(
        &mut self,
        pal: &mut GuiPal,
        window_id: PalWindowId,
        dl: &DisplayList,
        resources: &ResourceStore,
        clear_bgra8: ColorBgra8,
        out_bgra8: &mut Vec<u8>,
    ) -> GuiResult<RenderFrameReport> {
        self.render_window_inner(pal, window_id, dl, resources, clear_bgra8, Some(out_bgra8))
    }

    fn new_cpu(
        reason: FallbackReason,
        #[cfg_attr(not(feature = "gpu"), allow(unused_variables))]
        fault_injection: GuiFaultInjection,
    ) -> Self {
        Self {
            active_backend: ActiveBackendKind::Cpu,
            fallback_reason: reason,
            fallback_count: 0,
            frame_index: 0,
            #[cfg(feature = "gpu")]
            fault_injection,
            #[cfg(feature = "gpu")]
            gpu: None,
            #[cfg(feature = "gpu")]
            readback_ring: crate::gpu::GpuReadbackRing::new(),
            #[cfg(feature = "gpu")]
            export_ring: crate::gpu::GpuFrameExportRing::new(),
            #[cfg(feature = "gpu")]
            gpu_frame_tap: None,
            #[cfg(feature = "gpu")]
            force_offscreen_capture_fallback: false,
            attached_hub: None,
            cpu_slots: Vec::new(),
        }
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn injected_runtime_fault(&self, frame_idx: u64) -> Option<FallbackReason> {
        match self.fault_injection {
            GuiFaultInjection::SimulateDeviceLostOnFrame { trigger_on_frame }
                if frame_idx >= trigger_on_frame =>
            {
                Some(FallbackReason::DeviceLost)
            }
            GuiFaultInjection::SimulateSurfaceLostOnFrame { trigger_on_frame }
                if frame_idx >= trigger_on_frame =>
            {
                Some(FallbackReason::SurfaceLost)
            }
            _ => None,
        }
    }

    fn render_window_inner(
        &mut self,
        pal: &mut GuiPal,
        window_id: PalWindowId,
        dl: &DisplayList,
        resources: &ResourceStore,
        clear_bgra8: ColorBgra8,
        #[cfg_attr(not(feature = "gpu"), allow(unused_mut))] mut readback_out: Option<&mut Vec<u8>>,
    ) -> GuiResult<RenderFrameReport> {
        // 無効・破棄済みウィンドウ ID は正当にエラー返却し、縮退トリガとは区別する。
        let _ = pal.try_window_size(window_id)?;
        let cur_frame = self.frame_index;
        #[cfg_attr(not(feature = "gpu"), allow(unused_mut))]
        let mut did_fallback = false;
        #[cfg(not(feature = "gpu"))]
        let _ = clear_bgra8;

        #[cfg(feature = "gpu")]
        if self.active_backend == ActiveBackendKind::Gpu {
            if let Some(reason) = self.injected_runtime_fault(cur_frame) {
                self.trip_fallback(reason);
                did_fallback = true;
            } else if let Some(gpu) = self.gpu.as_mut() {
                let attempt = match readback_out.as_deref_mut() {
                    Some(out) => gpu.try_render_window_and_readback_bgra8(
                        pal,
                        window_id,
                        dl,
                        resources,
                        clear_bgra8,
                        out,
                    ),
                    None => gpu.try_render_window(pal, window_id, dl, resources, clear_bgra8),
                };
                match attempt {
                    Ok(stats) => {
                        self.frame_index = self.frame_index.saturating_add(1);
                        return Ok(RenderFrameReport {
                            rendered_by: ActiveBackendKind::Gpu,
                            did_fallback_this_frame: false,
                            fallback_reason: self.fallback_reason,
                            frame_index: cur_frame,
                            opaque_instances: stats.opaque_instances,
                            translucent_instances: stats.translucent_instances,
                            atlas_mid_frame_flushes: stats.atlas_mid_frame_flushes,
                            stream_upload_bytes: stats.stream_upload_bytes,
                        });
                    }
                    Err(err) => {
                        let reason = classify_runtime_error(&err);
                        self.trip_fallback(reason);
                        did_fallback = true;
                    }
                }
            }
        }

        // CPU バックエンド実行（通常 CPU モードおよび GPU 縮退直後の同一フレーム継続）。
        self.render_with_cpu_slot(pal, window_id, dl, resources, did_fallback, readback_out)?;
        self.frame_index = self.frame_index.saturating_add(1);
        Ok(RenderFrameReport {
            rendered_by: ActiveBackendKind::Cpu,
            did_fallback_this_frame: did_fallback,
            fallback_reason: self.fallback_reason,
            frame_index: cur_frame,
            opaque_instances: 0,
            translucent_instances: 0,
            atlas_mid_frame_flushes: 0,
            stream_upload_bytes: 0,
        })
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn trip_fallback(&mut self, reason: FallbackReason) {
        if let Some(gpu) = self.gpu.take() {
            self.export_ring.destroy_all(gpu.device());
            self.readback_ring.destroy_resources(gpu.device());
        }
        self.active_backend = ActiveBackendKind::Cpu;
        self.fallback_reason = reason;
        self.fallback_count = self.fallback_count.saturating_add(1);
        for (_, cpu) in &mut self.cpu_slots {
            cpu.force_full_invalidate();
        }
    }

    fn render_with_cpu_slot(
        &mut self,
        pal: &mut GuiPal,
        window_id: PalWindowId,
        dl: &DisplayList,
        resources: &ResourceStore,
        force_full_present: bool,
        readback_out: Option<&mut Vec<u8>>,
    ) -> GuiResult<()> {
        let slot_idx = self.ensure_cpu_slot(window_id);
        let Some((_, cpu)) = self.cpu_slots.get_mut(slot_idx) else {
            return Ok(());
        };
        if force_full_present {
            cpu.force_full_invalidate();
        }
        let _stats = cpu.try_render(dl, resources)?;
        let w = cpu.width_px();
        let h = cpu.height_px();
        let stride = cpu.stride_bytes();
        let fb = cpu.framebuffer_bgra8();
        if w > 0 && h > 0 {
            if force_full_present {
                let full_rect = [DirtyRectPx::new(0, 0, w, h)];
                pal.try_present_dirty_rects(window_id, fb, w, h, stride, &full_rect)?;
            } else if !cpu.dirty_rects().is_empty() {
                pal.try_present_dirty_rects(window_id, fb, w, h, stride, cpu.dirty_rects())?;
            }
        }
        if let Some(out) = readback_out {
            out.clear();
            out.extend_from_slice(fb);
        }
        Ok(())
    }

    pub(crate) fn find_cpu_slot(&self, window_id: PalWindowId) -> Option<usize> {
        self.cpu_slots.iter().position(|(id, _)| {
            id.index == window_id.index && id.generation == window_id.generation
        })
    }

    pub(crate) fn ensure_cpu_slot(&mut self, window_id: PalWindowId) -> usize {
        if let Some(idx) = self.find_cpu_slot(window_id) {
            return idx;
        }
        if let Some(stale_idx) = self
            .cpu_slots
            .iter()
            .position(|(id, _)| id.index == window_id.index)
        {
            let _ = self.cpu_slots.swap_remove(stale_idx);
        }
        let idx = self.cpu_slots.len();
        self.cpu_slots.push((window_id, CpuBackend::new()));
        idx
    }
}

#[cfg(feature = "gpu")]
impl Drop for GuiRenderer {
    fn drop(&mut self) {
        if let Some(gpu) = self.gpu.take() {
            self.export_ring.destroy_all(gpu.device());
            self.readback_ring.destroy_resources(gpu.device());
        }
    }
}

#[cfg(feature = "gpu")]
pub(crate) fn classify_runtime_error(err: &crate::error::GuiError) -> FallbackReason {
    let msg = err.message();
    if msg.contains("DeviceLost") || msg.contains("デバイスロスト") || msg.contains("device lost")
    {
        FallbackReason::DeviceLost
    } else if msg.contains("SurfaceLost")
        || msg.contains("サーフェス")
        || msg.contains("surface lost")
    {
        FallbackReason::SurfaceLost
    } else {
        FallbackReason::GpuRuntimeFailed
    }
}
