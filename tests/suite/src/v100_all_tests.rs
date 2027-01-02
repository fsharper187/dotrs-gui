//! `v1.0.0` 全 26 新規テスト（最小構成 17 テスト）を集約するランナー補助モジュールです。

use crate::TestCase;
use crate::v100_flagship_workspace_stress_tests as stress;
#[cfg(feature = "gpu")]
use crate::v100_gpu_gc_and_vram_audit_tests as gpu_gc;
use crate::v100_lifecycle_and_resource_leak_tests as leak;
use crate::v100_performance_benchmark_tests as bench;
use crate::v100_pipeline_and_backend_parity_tests as parity;

/// `v1.0.0` 新規追加テスト一覧です（既定 26 件 / 最小 17 件）。
pub const CASES: &[TestCase] = &[
    // Wave 2A: 5 大想定アプリ横断総合ストレス（常時 5 件）
    (
        "test_v100_vscode_dock_editor_workspace_stress",
        stress::test_v100_vscode_dock_editor_workspace_stress,
    ),
    (
        "test_v100_mt5_mdi_chart_and_100k_grid_stress",
        stress::test_v100_mt5_mdi_chart_and_100k_grid_stress,
    ),
    (
        "test_v100_paintnet_palettes_and_modal_shield_stress",
        stress::test_v100_paintnet_palettes_and_modal_shield_stress,
    ),
    (
        "test_v100_unified_flagship_async_theme_resize_stress",
        stress::test_v100_unified_flagship_async_theme_resize_stress,
    ),
    (
        "test_v100_extreme_inputs_and_cascade_conflict_stress",
        stress::test_v100_extreme_inputs_and_cascade_conflict_stress,
    ),
    // Wave 2A: パイプライン＆CPU/GPU 一致（常時 3 件 + compression 1 件 + gpu 1 件）
    (
        "test_v100_full_capture_record_udp_compositor_e2e",
        parity::test_v100_full_capture_record_udp_compositor_e2e,
    ),
    (
        "test_v100_dynamic_dpi_and_resize_stream_continuity",
        parity::test_v100_dynamic_dpi_and_resize_stream_continuity,
    ),
    (
        "test_v100_deterministic_two_session_hash_identity",
        parity::test_v100_deterministic_two_session_hash_identity,
    ),
    #[cfg(feature = "compression")]
    (
        "test_v100_zstd_record_and_remote_roundtrip",
        parity::test_v100_zstd_record_and_remote_roundtrip,
    ),
    #[cfg(feature = "gpu")]
    (
        "test_v100_flagship_cpu_gpu_multi_frame_parity",
        parity::test_v100_flagship_cpu_gpu_multi_frame_parity,
    ),
    // Wave 2B: ライフサイクル＆ゼロリーク監査（常時 5 件）
    (
        "test_v100_pal_window_and_tool_window_generation_leak_audit",
        leak::test_v100_pal_window_and_tool_window_generation_leak_audit,
    ),
    (
        "test_v100_resource_store_image_and_stream_churn_audit",
        leak::test_v100_resource_store_image_and_stream_churn_audit,
    ),
    (
        "test_v100_retained_ui_control_state_boundedness_audit",
        leak::test_v100_retained_ui_control_state_boundedness_audit,
    ),
    (
        "test_v100_capture_recorder_and_remote_reassembler_quota_audit",
        leak::test_v100_capture_recorder_and_remote_reassembler_quota_audit,
    ),
    (
        "test_v100_shm_and_atomic_spsc_compositor_wraparound_audit",
        leak::test_v100_shm_and_atomic_spsc_compositor_wraparound_audit,
    ),
    // Wave 2B: GPU 遅延 GC ＆ VRAM ゼロリーク監査（gpu 5 件）
    #[cfg(feature = "gpu")]
    (
        "test_v100_gpu_dynamic_texture_and_stream_gc_zero_leak",
        gpu_gc::test_v100_gpu_dynamic_texture_and_stream_gc_zero_leak,
    ),
    #[cfg(feature = "gpu")]
    (
        "test_v100_gpu_glyph_atlas_generation_reset_gc_audit",
        gpu_gc::test_v100_gpu_glyph_atlas_generation_reset_gc_audit,
    ),
    #[cfg(feature = "gpu")]
    (
        "test_v100_gpu_swapchain_or_target_resize_minimize_gc_audit",
        gpu_gc::test_v100_gpu_swapchain_or_target_resize_minimize_gc_audit,
    ),
    #[cfg(feature = "gpu")]
    (
        "test_v100_gpu_triple_readback_ring_recycle_and_gc_audit",
        gpu_gc::test_v100_gpu_triple_readback_ring_recycle_and_gc_audit,
    ),
    #[cfg(feature = "gpu")]
    (
        "test_v100_gpu_compositor_external_memory_lifecycle_gc_audit",
        gpu_gc::test_v100_gpu_compositor_external_memory_lifecycle_gc_audit,
    ),
    // Wave 3: 主要 6 ホットパス最終パフォーマンス計測（常時 4 件 + gpu 1 件 + compression 1 件）
    (
        "test_v100_bench_display_list_and_occlusion_culling",
        bench::test_v100_bench_display_list_and_occlusion_culling,
    ),
    (
        "test_v100_bench_100k_virtual_grid_and_list_scaling",
        bench::test_v100_bench_100k_virtual_grid_and_list_scaling,
    ),
    (
        "test_v100_bench_cpu_dirty_tile_differential_raster",
        bench::test_v100_bench_cpu_dirty_tile_differential_raster,
    ),
    (
        "test_v100_bench_udp_dguirp_and_spsc_compositor_throughput",
        bench::test_v100_bench_udp_dguirp_and_spsc_compositor_throughput,
    ),
    #[cfg(feature = "gpu")]
    (
        "test_v100_bench_gpu_early_z_and_triple_readback_throughput",
        bench::test_v100_bench_gpu_early_z_and_triple_readback_throughput,
    ),
    #[cfg(feature = "compression")]
    (
        "test_v100_bench_zstd_recorder_compression_and_replay",
        bench::test_v100_bench_zstd_recorder_compression_and_replay,
    ),
];
