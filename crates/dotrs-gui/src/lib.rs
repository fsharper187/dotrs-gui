#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub use crate::color::{ColorBgra8, PointPx, RectPx};
pub use crate::cpu_backend::{CPU_TILE_SIZE_PX, CpuBackend, CpuRenderStats};
pub use crate::dl_codec::{DisplayList, DisplayListBuilder};
pub use crate::dl_types::{
    CMD_FLAG_LINEAR_FILTER, CMD_FLAG_OPAQUE, CMD_FLAG_SUBPIXEL_AA, DISPLAY_LIST_ABI_VERSION,
    DISPLAY_LIST_HEADER_SIZE, DISPLAY_LIST_MAGIC, DL_FLAG_BODY_ZSTD, DL_FLAG_KEYFRAME,
    DL_PIXEL_FORMAT_BGRA8_UNORM_PREMUL, DecodedCommand, DisplayListHeader, DisplayListQuota,
    DlClipRect, DlCommand, DlGlyphInstance, DlOpcode, DlSrcRect,
};
pub use crate::error::{GuiError, GuiErrorKind, GuiResult};
#[cfg(feature = "gpu")]
pub use crate::gpu::{
    GpuBackend, GpuBackendConfig, GpuFrameStats, SwapchainLifecycle, WindowPresentOutcome,
    WindowRenderJob,
};
#[cfg(feature = "gpu")]
pub use crate::gpu_bridge::{try_surface_descriptor_from_token, try_surface_handle_from_token};
pub use crate::occlusion::{MAX_OCCLUDERS, OcclusionCuller};
pub use crate::renderer::{
    ActiveBackendKind, FallbackReason, GuiFaultInjection, GuiRenderer, GuiRendererConfig,
    RenderFrameReport,
};
pub use crate::resources::{FontSlotId, ImageId, ResourceStore, StreamSlotId};

pub mod color;
pub mod cpu_backend;
pub mod cpu_prim;
pub mod dl_codec;
pub mod dl_types;
pub mod error;
#[cfg(feature = "gpu")]
pub mod gpu;
#[cfg(feature = "gpu")]
pub mod gpu_bridge;
pub mod occlusion;
pub mod renderer;
pub mod resources;
