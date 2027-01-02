#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub use crate::app::{
    App, AppSession, AsyncExecutionPolicy, FrameCaptureInfo, FrameCaptureTap, LoopMode,
    MultiWindowSession, WindowOptions, YieldNowFuture, yield_now_async,
};
pub use crate::capture::{
    CapturePixelFormat, CaptureStats, CaptureTriggerKind, CapturedFrame, FrameCaptureConfig,
    FrameCaptureHub,
};
pub use crate::color::{ColorBgra8, PointPx, RectPx};
#[cfg(feature = "gpu")]
pub use crate::compositor::{
    AUTO_EXTERNAL_HANDLE_KINDS, CompositorGpuSurface, CompositorImportedSurface,
    CompositorSurfaceExport, try_release_export_handle,
};
pub use crate::compositor::{
    AtomicSpscCompositorRing, COMPOSITOR_RING_HEADER_SIZE, COMPOSITOR_RING_MAGIC,
    COMPOSITOR_RING_VERSION, CompositorRingConfig, CompositorRingHeader, CompositorWindowPlacement,
    SHARED_FRAME_SLOT_SIZE, SharedFrameSlot, SharedFrameView, try_composite_shared_windows,
    try_init_shm_ring, try_shm_peek_frame, try_shm_publish_frame, try_shm_release_frame,
};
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
    ExportedGpuFrame, GPU_FRAME_EXPORT_RING_SLOTS, GpuBackend, GpuBackendConfig,
    GpuFrameExportRing, GpuFrameStats, GpuFrameTap, SwapchainLifecycle, WindowPresentOutcome,
    WindowRenderJob,
};
#[cfg(feature = "gpu")]
pub use crate::gpu_bridge::{try_surface_descriptor_from_token, try_surface_handle_from_token};
pub use crate::occlusion::{MAX_OCCLUDERS, OcclusionCuller};
pub use crate::reactive::{
    AsyncAction, AsyncActionGuard, BindableAction, BindablePermit, ReactiveWakeListener,
    Select2Choice, Signal, SignalId, StreamSignal, StreamSyncView, TextColorSpan, TextDoc,
    TextSelection, Trigger, TriggerSelect2Future, TriggerWaitFuture, WakeRegistrationId,
    reactive_dirty_epoch, register_wake_listener, unregister_wake_listener,
};
pub use crate::record::{
    DecodedRecordedFrame, DisplayListPlayer, DisplayListRecorder, REC_FLAG_ZSTD_FRAMES,
    RECORDED_ASSET_ENTRY_SIZE, RECORDED_FRAME_PREFIX_SIZE, RECORDING_HEADER_SIZE, RECORDING_MAGIC,
    RECORDING_VERSION, RecordedAssetKind, RecordedAssetMeta, RecorderConfig, RecordingHeader,
    RecordingQuota,
};
pub use crate::remote::{
    REMOTE_DEFAULT_MTU_BYTES, REMOTE_FLAG_KEYFRAME, REMOTE_FLAG_PARTIAL_RECT,
    REMOTE_FLAG_RETRANSMIT, REMOTE_FLAG_ZSTD_PAYLOAD, REMOTE_INPUT_RECORD_SIZE,
    REMOTE_MAX_MTU_BYTES, REMOTE_MIN_MTU_BYTES, REMOTE_PACKET_HEADER_SIZE, REMOTE_PACKET_MAGIC,
    REMOTE_PROTOCOL_VERSION, RemoteChannelKind, RemoteInputEvent, RemoteMtuConfig,
    RemotePacketHeader, RemotePacketView, RemoteReassembleOutcome, RemoteReassembler,
    RemoteReassemblerQuota, RemoteUiSender, SelectiveNack, StreamChunkDesc, TokenBucketPacer,
    packetize_payload, packetize_stream_update, try_decode_input_payload,
    try_encode_input_datagrams,
};
pub use crate::renderer::{
    ActiveBackendKind, FallbackReason, GuiFaultInjection, GuiRenderer, GuiRendererConfig,
    RenderFrameReport,
};
pub use crate::resources::{FontSlotId, ImageId, ResourceStore, StreamSlotId};
pub use crate::ui::{
    AnchorFlags, Border, BorderSpec, ControlCtx, ControlId, ControlResponse, DockStyle,
    FontCellMetrics, ImePreeditState, Insets, IntoControlKey, IntoUiAction, LayerId,
    MAX_MENU_DEPTH, Margin, Padding, Painter, PopupCascadeState, Sense, SharedDragContext,
    SharedTabDrag, Size, SizeSpec, StreamBindingRef, Theme, ThemeKind, TooltipDelay, Ui, UiAction,
    UiCmd, UiFrameOutput, UiMemory, clamp_popup_rect, flip_or_clamp_popup_rect,
    place_dropdown_rect, place_submenu_rect, place_tooltip_rect, scale_logical_to_px,
    try_sync_stream_bindings, unscale_px_to_logical,
};
pub use crate::version::{
    DOTRS_GUI_ABI_VERSION, DOTRS_GUI_VERSION, DOTRS_GUI_VERSION_MAJOR, DOTRS_GUI_VERSION_MINOR,
    DOTRS_GUI_VERSION_PATCH, GuiVersionInfo, dotrs_gui_version_info,
};
pub use crate::widgets::{
    Button, CanvasPaintCtx, CanvasPanButtons, CanvasState, CanvasTransform, CanvasView,
    CanvasViewResponse, CanvasWheelMode, CaptionButtonMask, CaptionButtons, CaptionButtonsResponse,
    CheckBox, ColorDragPart, ColorPicker, ColorPickerResponse, ColorPickerState, ComboBox,
    ComboBoxResponse, ComboOption, ContextMenu, DEFAULT_COLOR_SWATCHES, DataGridCellWriter,
    DataGridColumn, DataGridSort, DataGridState, DataGridView, DataGridViewResponse, DialogButtons,
    DialogHost, DialogHostResponse, DialogResult, DialogState, DockDropZone, DockLeafId, DockNode,
    DockState, DockWorkspace, DockWorkspaceResponse, FlatTreeNode, FloatingWindow,
    FloatingWindowResponse, FloatingWindowState, GridSelectionMode, GridTextAlign, GroupBox,
    GroupBoxResponse, HexAlphaOrder, HsvaInt, Label, LabelAlignH, LabelText, ListBox,
    ListBoxResponse, ListOption, ListSelectionMode, MdiState, MdiWindowEntry, MdiWindowMode,
    MdiWorkspace, MdiWorkspaceResponse, MenuBar, MenuBarResponse, MenuBarScope, MenuScope,
    MessageBox, MessageBoxKind, MessageBoxResponse, NumericUpDown, NumericUpDownResponse, Panel,
    PanelResponse, PopupMenu, PopupMenuResponse, ProgressBar, ProgressValue, PropertyChange,
    PropertyEntry, PropertyGrid, PropertyGridResponse, PropertyGridState, PropertyValue,
    RadioButton, Rgba8Straight, ScrollBar, ScrollBarAxis, Slider, SortDirection, SplitAxis,
    SplitContainer, SplitContainerResponse, StatusBar, StatusBarScope, StatusSegmentWidth,
    StreamScaleMode, StreamView, TabControl, TabControlResponse, TabExternalDropEvent, TabItem,
    TabStripSide, TabTearOffEvent, TextArea, TextAreaDoc, TextAreaResponse, TextBox,
    TextBoxResponse, TextSelectionMode, TextUndoStack, TitleBar, TitleBarResponse,
    ToggleLabelPlacement, ToggleSwitch, ToggleSwitchResponse, ToolBar, ToolBarOrientation,
    ToolBarResponse, ToolBarScope, ToolWindow, ToolWindowHostMode, ToolWindowResponse,
    ToolWindowState, Tooltip, TreeNode, TreeState, TreeView, TreeViewResponse, VirtualList,
    VirtualListResponse, VirtualRowCtx, WindowFrame, WindowFrameResponse, WindowFrameStyle,
    ZOOM_STEPS_PERCENT, ZoomScale,
};

pub mod app;
pub mod capture;
pub mod color;
pub mod compositor;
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
pub mod reactive;
pub mod record;
pub mod remote;
pub mod renderer;
pub mod resources;
pub mod ui;
pub mod version;
pub mod widgets;
