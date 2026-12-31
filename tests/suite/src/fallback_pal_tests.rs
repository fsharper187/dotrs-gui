use alloc::vec;
use alloc::vec::Vec;

use dotrs_gui::{
    ActiveBackendKind, ColorBgra8, DisplayList, DisplayListBuilder, DisplayListQuota,
    FallbackReason, GuiFaultInjection, GuiRenderer, GuiRendererConfig, RectPx, ResourceStore,
};
use dotrs_gui_pal::{
    DPI_SCALE_100_Q8_8, DirtyRectPx, GuiPal, PalBackendKind, PalBackendPreference,
    PalCreateOptions, WindowDescriptor, WindowKind, WindowVisibility,
};

use crate::{TestCase, TestResult, ensure, ensure_eq, read_pixel_bgra8};

pub const CASES: &[TestCase] = &[
    (
        "fb_01_init_fault_injection_fallback_to_cpu",
        fb_01_init_fault_injection_fallback_to_cpu,
    ),
    (
        "fb_02_runtime_device_lost_zero_frame_drop",
        fb_02_runtime_device_lost_zero_frame_drop,
    ),
    (
        "fb_03_runtime_surface_lost_zero_frame_drop",
        fb_03_runtime_surface_lost_zero_frame_drop,
    ),
    (
        "fb_04_pal_preference_headless_and_cascade",
        fb_04_pal_preference_headless_and_cascade,
    ),
    (
        "fb_05_pal_options_missing_soname_explicit_error_and_auto_cascade",
        fb_05_pal_options_missing_soname_explicit_error_and_auto_cascade,
    ),
];

fn make_solid_dl(
    width: u32,
    height: u32,
    bg: ColorBgra8,
    rect_color: ColorBgra8,
) -> Result<DisplayList, &'static str> {
    let mut b = DisplayListBuilder::new(width, height, DPI_SCALE_100_Q8_8, bg);
    b.try_fill_rect(0, RectPx::new(8, 8, 48, 36), rect_color)
        .map_err(|_| "fill 失敗")?;
    let raw = b.try_finish_raw().map_err(|_| "DL raw 直列化失敗")?;
    DisplayList::try_decode(&raw, &DisplayListQuota::new()).map_err(|_| "DL デコード失敗")
}

fn fb_01_init_fault_injection_fallback_to_cpu() -> TestResult {
    let mut pal = GuiPal::try_create_default().map_err(|_| "default PAL 初期化失敗")?;
    let win = pal
        .try_create_window(
            &WindowDescriptor::new("fb-init", 96, 64).with_visibility(WindowVisibility::Hidden),
        )
        .map_err(|_| "窓生成失敗")?;
    let resources = ResourceStore::new();
    let bg = ColorBgra8::from_rgb(12, 16, 20);
    let fg = ColorBgra8::from_rgb(200, 120, 40);
    let dl = make_solid_dl(96, 64, bg, fg)?;

    let cases = [
        (
            GuiRendererConfig {
                fault_injection: GuiFaultInjection::SimulateLoaderNotFoundOnInit,
                ..GuiRendererConfig::new()
            },
            FallbackReason::LoaderNotFound,
        ),
        (
            GuiRendererConfig {
                fault_injection: GuiFaultInjection::SimulateNoAdapterOnInit,
                ..GuiRendererConfig::new()
            },
            FallbackReason::NoSuitableAdapter,
        ),
        (
            GuiRendererConfig {
                force_cpu: true,
                ..GuiRendererConfig::new()
            },
            FallbackReason::ForcedCpuByConfig,
        ),
    ];

    for (cfg, expected_reason) in cases {
        let mut renderer = GuiRenderer::try_create(cfg).map_err(|_| "GuiRenderer 生成失敗")?;
        ensure_eq(
            renderer.active_backend(),
            ActiveBackendKind::Cpu,
            "初期化縮退時は CpuBackend 期待",
        )?;
        ensure_eq(
            renderer.fallback_reason(),
            expected_reason,
            "FallbackReason 不一致",
        )?;
        let mut readback = Vec::new();
        let rep = renderer
            .try_render_window_and_readback_bgra8(&mut pal, win, &dl, &resources, bg, &mut readback)
            .map_err(|_| "縮退後描画失敗")?;
        ensure_eq(
            rep.rendered_by,
            ActiveBackendKind::Cpu,
            "縮退後フレームは Cpu 描画期待",
        )?;
        ensure_eq(
            read_pixel_bgra8(&readback, 96 * 4, 20, 20)?,
            fg,
            "縮退後ピクセル色不一致",
        )?;
        renderer.notify_window_destroyed(win);
    }

    pal.try_destroy_window(win).map_err(|_| "窓破棄失敗")
}

fn fb_02_runtime_device_lost_zero_frame_drop() -> TestResult {
    let mut pal = GuiPal::try_create_default().map_err(|_| "default PAL 初期化失敗")?;
    let win = pal
        .try_create_window(
            &WindowDescriptor::new("fb-devlost", 96, 64).with_visibility(WindowVisibility::Hidden),
        )
        .map_err(|_| "窓生成失敗")?;
    let resources = ResourceStore::new();
    let bg = ColorBgra8::from_rgb(10, 12, 16);
    let c0 = ColorBgra8::from_rgb(200, 60, 60);
    let c1 = ColorBgra8::from_rgb(60, 200, 60);
    let c2 = ColorBgra8::from_rgb(60, 120, 240);
    let c3 = ColorBgra8::from_rgb(240, 210, 40);
    let dl0 = make_solid_dl(96, 64, bg, c0)?;
    let dl1 = make_solid_dl(96, 64, bg, c1)?;
    let dl2 = make_solid_dl(96, 64, bg, c2)?;
    let dl3 = make_solid_dl(96, 64, bg, c3)?;

    let cfg = GuiRendererConfig {
        fault_injection: GuiFaultInjection::SimulateDeviceLostOnFrame {
            trigger_on_frame: 2,
        },
        ..GuiRendererConfig::new()
    };
    let mut renderer = GuiRenderer::try_create(cfg).map_err(|_| "GuiRenderer 生成失敗")?;
    let mut fb = Vec::new();

    if renderer.active_backend() == ActiveBackendKind::Gpu {
        let r0 = renderer
            .try_render_window_and_readback_bgra8(&mut pal, win, &dl0, &resources, bg, &mut fb)
            .map_err(|_| "Frame 0 失敗")?;
        ensure_eq(r0.rendered_by, ActiveBackendKind::Gpu, "Frame 0 GPU 期待")?;
        ensure(!r0.did_fallback_this_frame, "Frame 0 非縮退期待")?;

        let r1 = renderer
            .try_render_window_and_readback_bgra8(&mut pal, win, &dl1, &resources, bg, &mut fb)
            .map_err(|_| "Frame 1 失敗")?;
        ensure_eq(r1.rendered_by, ActiveBackendKind::Gpu, "Frame 1 GPU 期待")?;
        ensure(!r1.did_fallback_this_frame, "Frame 1 非縮退期待")?;

        // Frame 2: DeviceLost 異常注入 → エラーにならず同一 win_id で即時 CPU 描画完走
        let r2 = renderer
            .try_render_window_and_readback_bgra8(&mut pal, win, &dl2, &resources, bg, &mut fb)
            .map_err(|_| "Frame 2 縮退継続失敗")?;
        ensure_eq(r2.rendered_by, ActiveBackendKind::Cpu, "Frame 2 CPU 期待")?;
        ensure(
            r2.did_fallback_this_frame,
            "Frame 2 did_fallback_this_frame=true 期待",
        )?;
        ensure_eq(
            r2.fallback_reason,
            FallbackReason::DeviceLost,
            "Frame 2 FallbackReason::DeviceLost 期待",
        )?;
        ensure_eq(
            read_pixel_bgra8(&fb, 96 * 4, 20, 20)?,
            c2,
            "Frame 2 フレーム欠落または旧色残存検出",
        )?;

        let r3 = renderer
            .try_render_window_and_readback_bgra8(&mut pal, win, &dl3, &resources, bg, &mut fb)
            .map_err(|_| "Frame 3 継続失敗")?;
        ensure_eq(r3.rendered_by, ActiveBackendKind::Cpu, "Frame 3 CPU 期待")?;
        ensure(!r3.did_fallback_this_frame, "Frame 3 非縮退期待")?;
        ensure_eq(
            read_pixel_bgra8(&fb, 96 * 4, 20, 20)?,
            c3,
            "Frame 3 継続描画色不一致",
        )?;
        ensure_eq(renderer.fallback_count(), 1, "fallback_count == 1 期待")?;
    } else {
        // gpu Feature 無効ビルド時は最初から GpuFeatureDisabled 縮退を確認
        let r0 = renderer
            .try_render_window_and_readback_bgra8(&mut pal, win, &dl0, &resources, bg, &mut fb)
            .map_err(|_| "CPU 描画失敗")?;
        ensure_eq(r0.rendered_by, ActiveBackendKind::Cpu, "CPU モード期待")?;
        ensure_eq(
            read_pixel_bgra8(&fb, 96 * 4, 20, 20)?,
            c0,
            "CPU 描画色不一致",
        )?;
    }

    renderer.notify_window_destroyed(win);
    pal.try_destroy_window(win).map_err(|_| "窓破棄失敗")
}

fn fb_03_runtime_surface_lost_zero_frame_drop() -> TestResult {
    let mut pal = GuiPal::try_create_default().map_err(|_| "default PAL 初期化失敗")?;
    let win = pal
        .try_create_window(
            &WindowDescriptor::new("fb-surflost", 96, 64).with_visibility(WindowVisibility::Hidden),
        )
        .map_err(|_| "窓生成失敗")?;
    let resources = ResourceStore::new();
    let bg = ColorBgra8::from_rgb(10, 12, 16);
    let c0 = ColorBgra8::from_rgb(40, 180, 120);
    let c1 = ColorBgra8::from_rgb(220, 80, 160);
    let dl0 = make_solid_dl(96, 64, bg, c0)?;
    let dl1 = make_solid_dl(96, 64, bg, c1)?;

    let cfg = GuiRendererConfig {
        fault_injection: GuiFaultInjection::SimulateSurfaceLostOnFrame {
            trigger_on_frame: 1,
        },
        ..GuiRendererConfig::new()
    };
    let mut renderer = GuiRenderer::try_create(cfg).map_err(|_| "GuiRenderer 生成失敗")?;
    let mut fb = Vec::new();

    if renderer.active_backend() == ActiveBackendKind::Gpu {
        let r0 = renderer
            .try_render_window_and_readback_bgra8(&mut pal, win, &dl0, &resources, bg, &mut fb)
            .map_err(|_| "Frame 0 失敗")?;
        ensure_eq(r0.rendered_by, ActiveBackendKind::Gpu, "Frame 0 GPU 期待")?;

        let r1 = renderer
            .try_render_window_and_readback_bgra8(&mut pal, win, &dl1, &resources, bg, &mut fb)
            .map_err(|_| "Frame 1 SurfaceLost 縮退失敗")?;
        ensure_eq(r1.rendered_by, ActiveBackendKind::Cpu, "Frame 1 CPU 期待")?;
        ensure(
            r1.did_fallback_this_frame,
            "Frame 1 did_fallback_this_frame=true 期待",
        )?;
        ensure_eq(
            r1.fallback_reason,
            FallbackReason::SurfaceLost,
            "Frame 1 FallbackReason::SurfaceLost 期待",
        )?;
        ensure_eq(
            read_pixel_bgra8(&fb, 96 * 4, 20, 20)?,
            c1,
            "SurfaceLost 縮退フレーム欠落検出",
        )?;
    }

    renderer.notify_window_destroyed(win);
    pal.try_destroy_window(win).map_err(|_| "窓破棄失敗")
}

fn fb_04_pal_preference_headless_and_cascade() -> TestResult {
    let mut pal = GuiPal::try_create_with_preference(PalBackendPreference::Headless)
        .map_err(|_| "Headless PAL 生成失敗")?;
    ensure_eq(
        pal.backend_kind(),
        PalBackendKind::Headless,
        "Headless 指定時は PalBackendKind::Headless 期待",
    )?;
    let main_id = pal
        .try_create_window(
            &WindowDescriptor::new("pref-main", 64, 48).with_visibility(WindowVisibility::Hidden),
        )
        .map_err(|_| "MainWindow 生成失敗")?;
    let tool_id = pal
        .try_create_window(
            &WindowDescriptor::new("pref-tool", 32, 32)
                .with_kind(WindowKind::ToolWindow { owner: main_id })
                .with_visibility(WindowVisibility::Hidden),
        )
        .map_err(|_| "ToolWindow 生成失敗")?;

    let full = vec![0x77u8; 64 * 48 * 4];
    pal.try_present_dirty_rects(
        main_id,
        &full,
        64,
        48,
        64 * 4,
        &[DirtyRectPx::new(8, 8, 16, 16)],
    )
    .map_err(|_| "Headless dirty 矩形転送失敗")?;
    let px = pal
        .try_read_headless_pixels(main_id)
        .map_err(|_| "Headless ピクセル読取失敗")?;
    ensure_eq(px.len(), 64 * 48 * 4, "Headless バッファ長不一致")?;

    pal.try_destroy_window(main_id)
        .map_err(|_| "MainWindow 破棄失敗")?;
    ensure(
        !pal.is_window_alive(tool_id),
        "親破棄時に ToolWindow が連動破棄されていません",
    )
}

fn fb_05_pal_options_missing_soname_explicit_error_and_auto_cascade() -> TestResult {
    let missing_wl = PalCreateOptions::new(PalBackendPreference::Wayland)
        .with_wayland_soname("libdotrs_missing_wayland.so.999");
    ensure(
        GuiPal::try_create_with_options(missing_wl).is_err(),
        "存在しない Wayland SONAME 明示指定は Err 期待",
    )?;

    let missing_xcb = PalCreateOptions::new(PalBackendPreference::Xcb)
        .with_xcb_soname("libdotrs_missing_xcb.so.999");
    ensure(
        GuiPal::try_create_with_options(missing_xcb).is_err(),
        "存在しない XCB SONAME 明示指定は Err 期待",
    )?;

    let auto_missing = PalCreateOptions::new(PalBackendPreference::Auto)
        .with_wayland_soname("libdotrs_missing_wayland.so.999")
        .with_xcb_soname("libdotrs_missing_xcb.so.999");
    let mut pal =
        GuiPal::try_create_with_options(auto_missing).map_err(|_| "Auto カスケード生成失敗")?;
    ensure(
        matches!(
            pal.backend_kind(),
            PalBackendKind::Win32 | PalBackendKind::Headless
        ),
        "Auto カスケード到達バックエンドが想定外です",
    )?;

    let win = pal
        .try_create_window(
            &WindowDescriptor::new("cascade", 64, 48).with_visibility(WindowVisibility::Hidden),
        )
        .map_err(|_| "カスケード窓生成失敗")?;
    let buf = vec![0x88u8; 64 * 48 * 4];
    pal.try_present_dirty_rects(win, &buf, 64, 48, 64 * 4, &[DirtyRectPx::new(0, 0, 16, 16)])
        .map_err(|_| "カスケード dirty 矩形転送失敗")?;
    pal.try_destroy_window(win)
        .map_err(|_| "カスケード窓破棄失敗")
}
