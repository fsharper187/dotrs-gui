//! `dotrs-gpu`（Vulkan 1.3 / Dynamic Rendering / Synchronization2）による GUI 描画バックエンド。

pub use crate::gpu::backend::{GpuBackend, GpuBackendConfig, GpuFrameStats, WindowRenderJob};
pub use crate::gpu::frame_export::{
    ExportedGpuFrame, GPU_FRAME_EXPORT_RING_SLOTS, GpuFrameExportRing, GpuFrameTap,
};
pub use crate::gpu::glyph_atlas::{
    GlyphAcquireStatus, GlyphPlacement, GpuGlyphAtlas, GpuGlyphAtlasConfig,
};
pub use crate::gpu::pipeline_set::{FormatPipelines, GpuPipelineSet, PREMUL_OVER_BLEND};
pub use crate::gpu::readback_ring::{
    GPU_COPY_ROW_PITCH_ALIGN, GPU_READBACK_RING_SLOTS, GpuReadbackRing, aligned_stride_bytes,
};
pub use crate::gpu::shader_abi::{
    GPU_DRAW_RECORD_SIZE, GPU_DRAW_RECORD_WORDS, GPU_PRIM_FLAG_HAS_BORDER, GPU_PRIM_FLAG_LINEAR,
    GPU_PUSH_CONSTANTS_SIZE, GpuDrawRecord, GpuPrimKind, GpuPushConstants, GpuSrcRegion,
    MAX_EARLY_Z_ORDER, bgra8_to_clear_rgba_f32, f32_from_u32, f32_from_unorm8, u32_to_f32_bits,
    unorm8_to_f32_bits,
};
pub use crate::gpu::swapchain_target::{SwapchainLifecycle, WindowPresentOutcome};
pub use crate::gpu::texture_table::{
    GpuTextureBindingMode, GpuTextureTable, GpuTextureTableConfig, ResolvedGpuTexture,
};

pub mod backend;
pub mod batcher;
pub mod frame_export;
pub mod glyph_atlas;
pub mod pipeline_set;
pub mod readback_ring;
pub mod shader_abi;
pub mod shader_media;
pub mod shader_prim;
pub mod swapchain_target;
pub mod texture_table;

mod backend_exec;
mod batcher_media;
mod readback_exec;

use dotrs_gpu::{GpuError, GpuErrorKind};

use crate::renderer::FallbackReason;

/// `dotrs_gpu::GpuError` が自動縮退対象（回復不能・環境非対応）であれば理由を返します。
pub(crate) fn classify_gpu_fallback_reason(err: &GpuError) -> Option<FallbackReason> {
    match err.kind() {
        GpuErrorKind::LoaderNotFound => Some(FallbackReason::LoaderNotFound),
        GpuErrorKind::NoSuitableAdapter => Some(FallbackReason::NoSuitableAdapter),
        GpuErrorKind::UnsupportedPlatform | GpuErrorKind::UnsupportedApiVersion => {
            Some(FallbackReason::UnsupportedPlatform)
        }
        GpuErrorKind::SurfaceNotSupported | GpuErrorKind::InvalidSurfaceHandle => {
            Some(FallbackReason::SurfaceUnsupported)
        }
        GpuErrorKind::SurfaceLost => Some(FallbackReason::SurfaceLost),
        GpuErrorKind::DeviceLost => Some(FallbackReason::DeviceLost),
        _ => None,
    }
}
