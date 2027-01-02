//! `dotrs-os` 共有メモリコマンドリングおよび外部 GPU メモリ連携コンポジタ層です。

pub use self::atomic_compose::{
    AtomicSpscCompositorRing, CompositorWindowPlacement, try_composite_shared_windows,
};
#[cfg(feature = "gpu")]
pub use self::gpu_surface::{
    AUTO_EXTERNAL_HANDLE_KINDS, CompositorGpuSurface, CompositorImportedSurface,
    CompositorSurfaceExport, try_release_export_handle,
};
pub use self::shm_ring::{
    COMP_RING_FLAG_ACTIVE, COMP_RING_FLAG_CLOSING, COMPOSITOR_MAX_SLOT_CAPACITY_BYTES,
    COMPOSITOR_MAX_SLOTS, COMPOSITOR_RING_HEADER_SIZE, COMPOSITOR_RING_MAGIC,
    COMPOSITOR_RING_VERSION, CompositorRingConfig, CompositorRingHeader, SHARED_FRAME_SLOT_SIZE,
    SHARED_SLOT_FLAG_KEYFRAME, SHARED_SLOT_FLAG_ZSTD_BODY, SharedFrameSlot, SharedFrameView,
    try_init_shm_ring, try_shm_peek_frame, try_shm_publish_frame, try_shm_release_frame,
};

pub mod atomic_compose;
#[cfg(feature = "gpu")]
pub mod gpu_surface;
pub mod shm_ring;
