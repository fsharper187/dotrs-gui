//! 単一 `Device` 共有・Early-Z 2 パス描画・Dirty 窓選択更新を行う `GpuBackend`。

use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};
use dotrs::System::Environment;

use dotrs_gpu::{
    BackendPreference, BindGroupDescriptor, BindGroupEntry, BindGroupId, BufferDescriptor,
    BufferId, BufferUsage, Device, DeviceDescriptor, Instance, InstanceDescriptor, MemoryLocation,
};
use dotrs_gui_pal::{GuiPal, PalWindowId};

use crate::color::ColorBgra8;
use crate::dl_codec::DisplayList;
use crate::error::{GuiError, GuiErrorKind, GuiResult};
use crate::resources::ResourceStore;

use super::batcher::FrameBatchState;
use super::glyph_atlas::{GpuGlyphAtlas, GpuGlyphAtlasConfig};
use super::pipeline_set::GpuPipelineSet;
use super::shader_abi::window_id_eq;
use super::swapchain_target::{
    OffscreenTarget, ReadbackBuffer, SwapchainLifecycle, WindowPresentOutcome,
    WindowSwapchainTarget,
};
use super::texture_table::{GpuTextureTable, GpuTextureTableConfig};

pub(super) const INITIAL_RECORD_BUF_BYTES: u64 = 64 * 1024;
static VULKAN_LAYER_GUARD_INIT: AtomicBool = AtomicBool::new(false);

const INTRUSIVE_VULKAN_LAYER_GUARDS: &[(&str, &str)] = &[
    ("DISABLE_VK_LAYER_XSPLIT", "1"),
    ("DISABLE_VULKAN_OBS_CAPTURE", "1"),
    ("DISABLE_VK_LAYER_VALVE_steam_overlay_1", "1"),
    ("DISABLE_VK_LAYER_VALVE_steam_fossilize_1", "1"),
    (
        "VK_LOADER_LAYERS_DISABLE",
        "*XSPLIT*,*OBS*,*steam_overlay*,*steam_fossilize*",
    ),
];

/// Windows 環境で干渉を起こすサードパーティ製 Vulkan 暗黙レイヤを動的ロード前に自プロセス内のみで抑止します。
fn ensure_intrusive_vulkan_layers_disabled() {
    if !Environment::is_windows() || VULKAN_LAYER_GUARD_INIT.swap(true, Ordering::AcqRel) {
        return;
    }
    for &(key, val) in INTRUSIVE_VULKAN_LAYER_GUARDS {
        if Environment::get_var(key).is_none() {
            let _ = Environment::set_var(key, val);
        }
    }
}

/// `GpuBackend` 初期化構成。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuBackendConfig<'a> {
    pub initial_pipeline_cache: Option<&'a [u8]>,
    pub atlas_width: u32,
    pub atlas_height: u32,
    pub allow_subpixel_glyphs: bool,
    pub force_bind_group_fallback: bool,
    pub max_bindless_textures: u32,
    pub vulkan_loader_path: Option<&'a str>,
    pub adapter_index: Option<usize>,
    pub force_mock_backend: bool,
}

impl Default for GpuBackendConfig<'_> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a> GpuBackendConfig<'a> {
    /// 既定設定（1024×1024 アトラス・Bindless 自動・Dual-Source 自動）を返します。
    pub const fn new() -> Self {
        Self {
            initial_pipeline_cache: None,
            atlas_width: 1024,
            atlas_height: 1024,
            allow_subpixel_glyphs: true,
            force_bind_group_fallback: false,
            max_bindless_textures: 1024,
            vulkan_loader_path: None,
            adapter_index: None,
            force_mock_backend: false,
        }
    }
}

/// 1 フレーム分の GPU 描画統計（テスト白箱検証対応）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuFrameStats {
    pub outcome: WindowPresentOutcome,
    pub opaque_instances: u32,
    pub translucent_instances: u32,
    pub pass2_draw_calls: u32,
    pub atlas_mid_frame_flushes: u32,
    pub atlas_generation_resets: u32,
    pub stream_upload_regions: u32,
    pub stream_upload_bytes: usize,
    pub used_bindless: bool,
    pub used_dual_source_subpixel: bool,
    pub swapchain_has_copy_src: bool,
}

impl Default for GpuFrameStats {
    fn default() -> Self {
        Self {
            outcome: WindowPresentOutcome::SkippedMinimized,
            opaque_instances: 0,
            translucent_instances: 0,
            pass2_draw_calls: 0,
            atlas_mid_frame_flushes: 0,
            atlas_generation_resets: 0,
            stream_upload_regions: 0,
            stream_upload_bytes: 0,
            used_bindless: false,
            used_dual_source_subpixel: false,
            swapchain_has_copy_src: false,
        }
    }
}

/// 複数ウィンドウ選択描画用の 1 ウィンドウジョブ記述子。
#[derive(Clone, Copy, Debug)]
pub struct WindowRenderJob<'a> {
    pub window_id: PalWindowId,
    pub dl: &'a DisplayList,
    pub clear_bgra8: ColorBgra8,
    pub is_dirty: bool,
}

pub(super) struct RecordStorage {
    pub(super) buffer: BufferId,
    pub(super) bind_group: BindGroupId,
    pub(super) capacity_bytes: u64,
}

impl RecordStorage {
    pub(super) fn try_create(
        device: &Device,
        record_bgl: dotrs_gpu::BindGroupLayoutId,
        capacity_bytes: u64,
    ) -> GuiResult<Self> {
        let cap = capacity_bytes
            .max(INITIAL_RECORD_BUF_BYTES)
            .next_power_of_two();
        let desc = BufferDescriptor::new(
            cap,
            BufferUsage::STORAGE.union(BufferUsage::COPY_DST),
            MemoryLocation::GpuOnly,
        );
        let buffer = device.try_create_buffer(&desc)?;
        let entries = [BindGroupEntry::Buffer {
            binding: 0,
            descriptor_type: dotrs_gpu::DescriptorType::StorageBuffer,
            buffer,
            offset: 0,
            range: cap,
        }];
        let bind_group = match device.try_create_bind_group(&BindGroupDescriptor {
            layout: record_bgl,
            entries: &entries,
        }) {
            Ok(bg) => bg,
            Err(e) => {
                let _ = device.try_destroy_buffer(buffer);
                return Err(e.into());
            }
        };
        Ok(Self {
            buffer,
            bind_group,
            capacity_bytes: cap,
        })
    }

    pub(super) fn destroy(self, device: &Device) {
        let _ = device.try_destroy_bind_group(self.bind_group);
        let _ = device.try_destroy_buffer(self.buffer);
    }
}

/// 1 `Device` / N `Swapchain` 共有の `dotrs-gpu` 描画バックエンド。
pub struct GpuBackend {
    pub(super) instance: Instance,
    pub(super) device: Device,
    pub(super) pipelines: GpuPipelineSet,
    pub(super) glyph_atlas: GpuGlyphAtlas,
    pub(super) texture_table: GpuTextureTable,
    pub(super) record_storage: RecordStorage,
    pub(super) batch: FrameBatchState,
    pub(super) windows: Vec<(PalWindowId, WindowSwapchainTarget)>,
    pub(super) offscreen: Option<OffscreenTarget>,
    pub(super) offscreen_readback: Option<ReadbackBuffer>,
    destroyed: bool,
}

impl GpuBackend {
    /// 単一 `Device`・PSO セット・グリフアトラス・テクスチャテーブルを初期化します。
    pub fn try_create(config: GpuBackendConfig<'_>) -> GuiResult<Self> {
        Self::try_create_classified(config).map_err(|(_, err)| err)
    }

    /// 縮退分類付きの内部初期化（`GuiRenderer` の精密な `FallbackReason` 記録用）。
    pub(crate) fn try_create_classified(
        config: GpuBackendConfig<'_>,
    ) -> Result<Self, (crate::renderer::FallbackReason, GuiError)> {
        ensure_intrusive_vulkan_layers_disabled();
        let mut inst_desc = InstanceDescriptor::new("dotrs-gui");
        if config.force_mock_backend {
            inst_desc = inst_desc.with_backend(BackendPreference::Mock);
        }
        if let Some(loader_path) = config.vulkan_loader_path {
            inst_desc = inst_desc.with_vulkan_loader_path(loader_path);
        }
        let instance = Instance::try_create(&inst_desc).map_err(|e| {
            let reason = super::classify_gpu_fallback_reason(&e)
                .unwrap_or(crate::renderer::FallbackReason::GpuInitFailed);
            (reason, e.into())
        })?;
        let mut dev_desc = DeviceDescriptor::new();
        if let Some(idx) = config.adapter_index {
            dev_desc = dev_desc.with_adapter_index(idx);
        }
        let device = instance.try_create_device(&dev_desc).map_err(|e| {
            let reason = super::classify_gpu_fallback_reason(&e)
                .unwrap_or(crate::renderer::FallbackReason::GpuInitFailed);
            (reason, e.into())
        })?;
        let atlas_cfg = GpuGlyphAtlasConfig::new(config.atlas_width, config.atlas_height)
            .with_allow_subpixel(config.allow_subpixel_glyphs);
        let mut glyph_atlas = GpuGlyphAtlas::try_create(&device, atlas_cfg)
            .map_err(|e| (crate::renderer::FallbackReason::GpuInitFailed, e))?;
        let tex_cfg = GpuTextureTableConfig::new()
            .with_force_bind_group_fallback(config.force_bind_group_fallback)
            .with_max_bindless_textures(config.max_bindless_textures);
        let mut texture_table =
            match GpuTextureTable::try_create(&device, tex_cfg, glyph_atlas.texture_view()) {
                Ok(t) => t,
                Err(e) => {
                    glyph_atlas.destroy(&device);
                    return Err((crate::renderer::FallbackReason::GpuInitFailed, e));
                }
            };
        let mut pipelines = match GpuPipelineSet::try_create(
            &device,
            texture_table.media_bind_group_layout(),
            texture_table.use_bindless(),
            texture_table.max_bindless_textures(),
            config.initial_pipeline_cache,
        ) {
            Ok(p) => p,
            Err(e) => {
                texture_table.destroy(&device);
                glyph_atlas.destroy(&device);
                return Err((crate::renderer::FallbackReason::GpuInitFailed, e));
            }
        };
        let record_storage = match RecordStorage::try_create(
            &device,
            pipelines.record_bind_group_layout(),
            INITIAL_RECORD_BUF_BYTES,
        ) {
            Ok(r) => r,
            Err(e) => {
                pipelines.destroy(&device);
                texture_table.destroy(&device);
                glyph_atlas.destroy(&device);
                return Err((crate::renderer::FallbackReason::GpuInitFailed, e));
            }
        };

        Ok(Self {
            instance,
            device,
            pipelines,
            glyph_atlas,
            texture_table,
            record_storage,
            batch: FrameBatchState::new(),
            windows: Vec::new(),
            offscreen: None,
            offscreen_readback: None,
            destroyed: false,
        })
    }

    /// 初期化時に 48B `DGPUPC` `PipelineCache` がウォームロードされたかを返します。
    pub const fn was_pipeline_cache_warm_loaded(&self) -> bool {
        self.pipelines.was_pipeline_cache_warm_loaded()
    }

    /// 現在の `PipelineCache` を 48B `DGPUPC` 封筒バイト列へ直列化します。
    pub fn try_export_pipeline_cache_bytes(&self) -> GuiResult<Vec<u8>> {
        self.pipelines.try_export_pipeline_cache_bytes(&self.device)
    }

    /// `Bindless` モード稼働中かを返します。
    pub const fn use_bindless(&self) -> bool {
        self.texture_table.use_bindless()
    }

    /// サブピクセルグリフアトラスが有効かを返します。
    pub const fn is_subpixel_atlas_enabled(&self) -> bool {
        self.glyph_atlas.is_subpixel_enabled()
    }

    /// 管理中のウィンドウ Swapchain 件数を返します。
    pub fn swapchain_window_count(&self) -> usize {
        self.windows.len()
    }

    /// 指定ウィンドウの Swapchain 寸法を更新します（`0x0` は `Minimized` へ遷移）。
    pub fn try_resize_window(
        &mut self,
        window_id: PalWindowId,
        width: u32,
        height: u32,
    ) -> GuiResult<SwapchainLifecycle> {
        if let Some(idx) = self.find_window_index(window_id)
            && let Some((_, target)) = self.windows.get_mut(idx)
        {
            return target.try_resize(&self.device, width, height);
        }
        Ok(SwapchainLifecycle::Minimized)
    }

    /// ウィンドウ破棄通知を受け取り、対応する Swapchain / Surface を安全に破棄します。
    pub fn notify_window_destroyed(&mut self, window_id: PalWindowId) {
        if let Some(idx) = self.find_window_index(window_id) {
            let _ = self.device.try_wait_idle();
            let (_, target) = self.windows.swap_remove(idx);
            target.destroy(&self.instance, &self.device);
            let _ = self.device.try_collect_garbage();
        }
    }

    /// 単一ウィンドウへ `DisplayList` を描画・Present します。
    pub fn try_render_window(
        &mut self,
        pal: &GuiPal,
        window_id: PalWindowId,
        dl: &DisplayList,
        resources: &ResourceStore,
        clear_bgra8: ColorBgra8,
    ) -> GuiResult<GpuFrameStats> {
        self.render_window_inner(pal, window_id, dl, resources, clear_bgra8, None)
    }

    /// 単一ウィンドウへ描画し、同時に Premultiplied BGRA8 ピクセルをリードバックします。
    pub fn try_render_window_and_readback_bgra8(
        &mut self,
        pal: &GuiPal,
        window_id: PalWindowId,
        dl: &DisplayList,
        resources: &ResourceStore,
        clear_bgra8: ColorBgra8,
        out_bgra8: &mut Vec<u8>,
    ) -> GuiResult<GpuFrameStats> {
        self.render_window_inner(pal, window_id, dl, resources, clear_bgra8, Some(out_bgra8))
    }

    /// Dirty フラグが立ったウィンドウのみを選択的に描画・Present し、実描画窓数を返します。
    pub fn try_render_dirty_windows(
        &mut self,
        pal: &GuiPal,
        jobs: &[WindowRenderJob<'_>],
        resources: &ResourceStore,
    ) -> GuiResult<u32> {
        let mut rendered = 0u32;
        for job in jobs {
            if !job.is_dirty {
                continue;
            }
            let stats =
                self.try_render_window(pal, job.window_id, job.dl, resources, job.clear_bgra8)?;
            if matches!(
                stats.outcome,
                WindowPresentOutcome::Presented | WindowPresentOutcome::PresentedSuboptimal
            ) {
                rendered = rendered.saturating_add(1);
            }
        }
        Ok(rendered)
    }

    /// オフスクリーン `Bgra8Unorm` ターゲットへ描画し、BGRA8 Premultiplied バイト列で返します。
    pub fn try_render_offscreen_bgra8(
        &mut self,
        width: u32,
        height: u32,
        dl: &DisplayList,
        resources: &ResourceStore,
        clear_bgra8: ColorBgra8,
        out_bgra8: &mut Vec<u8>,
    ) -> GuiResult<GpuFrameStats> {
        self.render_offscreen_inner(width, height, dl, resources, clear_bgra8, out_bgra8)
    }

    fn render_window_inner(
        &mut self,
        pal: &GuiPal,
        window_id: PalWindowId,
        dl: &DisplayList,
        resources: &ResourceStore,
        clear_bgra8: ColorBgra8,
        readback_out: Option<&mut Vec<u8>>,
    ) -> GuiResult<GpuFrameStats> {
        let win_size = pal.try_window_size(window_id)?;
        let (win_w, win_h) = (win_size.width_px, win_size.height_px);
        let target_idx = self.ensure_window_target(pal, window_id, win_w, win_h)?;
        if target_idx >= self.windows.len() {
            return Err(GuiError::from_static(
                GuiErrorKind::InvalidResourceId,
                "ウィンドウ Swapchain ターゲットの取得に失敗しました。",
            ));
        }
        let (_, mut target) = self.windows.swap_remove(target_idx);
        let res = self.render_with_target(
            &mut target,
            win_w,
            win_h,
            dl,
            resources,
            clear_bgra8,
            readback_out,
        );
        self.windows.push((window_id, target));
        res
    }

    fn find_window_index(&self, window_id: PalWindowId) -> Option<usize> {
        self.windows
            .iter()
            .position(|(id, _)| window_id_eq(*id, window_id))
    }

    fn ensure_window_target(
        &mut self,
        pal: &GuiPal,
        window_id: PalWindowId,
        width: u32,
        height: u32,
    ) -> GuiResult<usize> {
        if let Some(idx) = self.find_window_index(window_id) {
            return Ok(idx);
        }
        // 同一 index で generation が進んでいた場合は旧窓の Swapchain / Surface を確実に破棄する。
        if let Some(stale_idx) = self
            .windows
            .iter()
            .position(|(id, _)| id.index == window_id.index)
        {
            let _ = self.device.try_wait_idle();
            let (_, stale) = self.windows.swap_remove(stale_idx);
            stale.destroy(&self.instance, &self.device);
            let _ = self.device.try_collect_garbage();
        }
        let token = pal.try_raw_surface_token(window_id)?;
        let target =
            WindowSwapchainTarget::try_create(&self.instance, &self.device, token, width, height)?;
        let idx = self.windows.len();
        self.windows.push((window_id, target));
        Ok(idx)
    }

    fn shutdown(&mut self) {
        if self.destroyed {
            return;
        }
        self.destroyed = true;
        let _ = self.device.try_wait_idle();
        for (_, target) in self.windows.drain(..) {
            target.destroy(&self.instance, &self.device);
        }
        if let Some(rb) = self.offscreen_readback.take() {
            rb.destroy(&self.device);
        }
        if let Some(os) = self.offscreen.take() {
            os.destroy(&self.device);
        }
        let _ = self
            .device
            .try_destroy_bind_group(self.record_storage.bind_group);
        let _ = self.device.try_destroy_buffer(self.record_storage.buffer);
        self.pipelines.destroy(&self.device);
        self.texture_table.destroy(&self.device);
        self.glyph_atlas.destroy(&self.device);
        let _ = self.device.try_collect_garbage();
    }
}

impl Drop for GpuBackend {
    fn drop(&mut self) {
        self.shutdown();
    }
}
