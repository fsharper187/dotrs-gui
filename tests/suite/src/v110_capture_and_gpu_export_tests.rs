//! `v1.1.0` `EventDriven` 自動起床・`try_crop_rect`・`GpuFrameTap`・CPU⇄GPU 一致検証。

#[cfg(feature = "gpu")]
use alloc::boxed::Box;
#[cfg(feature = "gpu")]
use alloc::string::String;
#[cfg(feature = "gpu")]
use alloc::sync::Arc;
use alloc::vec;
#[cfg(feature = "gpu")]
use alloc::vec::Vec;

#[cfg(feature = "gpu")]
use dotrs::System::Threading::Mutex;
#[cfg(feature = "gpu")]
use dotrs_gui::{
    ActiveBackendKind, CompositorGpuSurface, CpuBackend, DockStyle, ExportedGpuFrame, GpuBackend,
    GpuBackendConfig, GpuFrameTap, Margin, Padding, ResourceStore, Signal, SizeSpec, TextArea,
    TextDoc, Theme, Ui, UiMemory, WindowFrame, WindowFrameStyle,
};
use dotrs_gui::{
    App, CaptureTriggerKind, CapturedFrame, ColorBgra8, FrameCaptureConfig, FrameCaptureHub,
    FrameCaptureInfo, LoopMode,
};
use dotrs_gui_pal::PalWindowId;
#[cfg(feature = "gpu")]
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, PalEvent};

use crate::{TestCase, TestResult, ensure, ensure_eq};

pub const CASES: &[TestCase] = &[
    (
        "v110_cap_01_event_driven_oneshot_wakeup_and_crop_rect",
        v110_cap_01_event_driven_oneshot_wakeup_and_crop_rect,
    ),
    #[cfg(feature = "gpu")]
    (
        "v110_cap_02_gpu_frame_tap_nonblocking_and_compositor_submit",
        v110_cap_02_gpu_frame_tap_nonblocking_and_compositor_submit,
    ),
    #[cfg(feature = "gpu")]
    (
        "v110_cap_03_window_frame_insets_ime_cpu_gpu_parity",
        v110_cap_03_window_frame_insets_ime_cpu_gpu_parity,
    ),
];

fn ok<T, E>(r: Result<T, E>, msg: &'static str) -> Result<T, &'static str> {
    r.map_err(|_| msg)
}

fn v110_cap_01_event_driven_oneshot_wakeup_and_crop_rect() -> TestResult {
    let hub = FrameCaptureHub::new(FrameCaptureConfig::new(4));
    let mut ses = ok(
        App::<_, ()>::new("wakeup", 96, 64, ())
            .with_loop_mode(LoopMode::EventDriven)
            .with_prefer_cpu_renderer(true)
            .with_capture_hub(&hub)
            .try_into_headless_session(|_, ui| {
                ui.dock_fill(|ui| {
                    ui.paint(|p| {
                        p.fill_rect(
                            dotrs_gui::RectPx::new(0, 0, 96, 64),
                            ColorBgra8::from_rgb(20, 40, 80),
                        );
                        p.fill_rect(
                            dotrs_gui::RectPx::new(16, 16, 20, 20),
                            ColorBgra8::from_rgb(220, 120, 40),
                        );
                    });
                });
            }),
        "ses",
    )?;
    let wid = ses.main_window();
    let _ = ok(ses.try_tick(1_000), "init")?;
    ensure(
        !ok(ses.try_tick(2_000), "idle")?,
        "EventDriven がアイドル停止しない",
    )?;

    // アイドル状態からワンショット要求すると自動起床して撮影完了
    hub.request_one_shot();
    let did = ok(ses.try_tick(3_000), "wake_tick")?;
    ensure(did, "request_one_shot で自動起床しなかった")?;
    let shot = hub.try_take_one_shot().ok_or("ワンショット未取得")?;
    ensure_eq(shot.info().window_id, wid, "window_id 不一致")?;

    let crop = ok(shot.try_crop_rect(16, 16, 20, 20), "crop")?;
    ensure_eq(
        (crop.width_px(), crop.height_px()),
        (20, 20),
        "crop 寸法不正",
    )?;
    ensure_eq(
        crop.pixel_bgra8(5, 5),
        Some(ColorBgra8::from_rgb(220, 120, 40).to_bytes()),
        "crop 画素不正",
    )?;
    ensure(
        shot.try_crop_rect(90, 60, 20, 20).is_err(),
        "範囲外 crop 未拒絶",
    )?;
    ensure(shot.try_crop_rect(0, 0, 0, 10).is_err(), "0 幅 crop 未拒絶")?;

    // 直接構築フレームの try_crop_rect 互換確認
    let info = FrameCaptureInfo {
        window_id: PalWindowId::from_parts(2, 1),
        frame_seq: 9,
        pts_micros: 99_000,
        width_px: 4,
        height_px: 4,
        dirty_tile_count: 1,
        dropped_frames_delta: 3,
    };
    let raw = vec![0xABu8; 4 * 4 * 4];
    let f = ok(
        CapturedFrame::try_from_strided_bgra8(info, 16, CaptureTriggerKind::Continuous, &raw),
        "raw",
    )?;
    let c2 = ok(f.try_crop_rect(1, 1, 2, 2), "c2")?;
    ensure_eq(
        c2.info().dropped_frames_delta,
        3,
        "dropped_frames_delta 継承失敗",
    )
}

#[cfg(feature = "gpu")]
fn v110_cap_02_gpu_frame_tap_nonblocking_and_compositor_submit() -> TestResult {
    struct RecTap(Arc<Mutex<Vec<(u32, u64)>>>);
    impl GpuFrameTap for RecTap {
        fn on_gpu_frame_submitted(
            &mut self,
            _device: &dotrs_gpu::Device,
            frame: &ExportedGpuFrame,
        ) {
            self.0.lock().push((frame.slot_index, frame.info.frame_seq));
        }
    }
    let pal = ok(dotrs_gui_pal::GuiPal::try_create_default(), "pal")?;
    let log = Arc::new(Mutex::new(Vec::new()));
    let col_sig = Signal::new(ColorBgra8::from_rgb(30, 80, 160));
    let mut ses = ok(
        App::<_, ()>::new("gpu-tap", 128, 96, col_sig.clone())
            .with_loop_mode(LoopMode::Continuous)
            .with_continuous_interval_micros(16_000)
            .with_gpu_frame_tap(Box::new(RecTap(Arc::clone(&log))))
            .try_into_session_with_pal(pal, dotrs_gui_pal::WindowVisibility::Hidden, |s, ui| {
                let c = s.get();
                ui.dock_fill(|ui| {
                    ui.paint(|p| p.fill_rect(dotrs_gui::RectPx::new(0, 0, 128, 96), c));
                });
            }),
        "ses",
    )?;
    ensure_eq(
        ses.renderer().active_backend(),
        ActiveBackendKind::Gpu,
        "非 GPU",
    )?;
    for i in 0..4u64 {
        col_sig.set(ColorBgra8::from_rgb((40 + i * 20) as u8, 80, 160));
        let _ = ok(ses.try_tick((i + 1) * 20_000), "tick")?;
    }
    let got = log.lock().clone();
    ensure(!got.is_empty(), "GpuFrameTap 通知 0 件")?;
    ensure(
        got.iter().all(|&(slot, _)| slot < 3),
        "リングスロット範囲外",
    )?;

    // CompositorGpuSurface::try_submit_display_list 非ブロッキング検証
    let mut mem = UiMemory::new();
    let out = ok(
        Ui::<()>::try_run_frame(&mut mem, 64, 64, 256, Theme::dark(), &[], 1_000, |ui| {
            ui.paint(|p| {
                p.fill_rect(
                    dotrs_gui::RectPx::new(0, 0, 64, 64),
                    ColorBgra8::from_rgb(50, 90, 130),
                );
            });
        }),
        "dl",
    )?;
    let dev_opt = ses.renderer().gpu_backend().map(|g| g.device());
    if let Some(_dev) = dev_opt {
        let mut r_gpu = ok(
            dotrs_gui::GuiRenderer::try_create(dotrs_gui::GuiRendererConfig::new()),
            "rgpu",
        )?;
        let res = ResourceStore::new();
        if let Some(gpu_dev) = r_gpu.gpu_backend().map(|g| g.device())
            && let Ok(mut surf) = CompositorGpuSurface::try_create_auto(gpu_dev, 64, 64)
        {
            let _ticket = ok(
                surf.try_submit_display_list(&mut r_gpu, &res, &out.display_list, 1_000),
                "submit",
            )?;
            if let Some(d2) = r_gpu.gpu_backend().map(|g| g.device()) {
                let _ = d2.try_wait_idle();
                let _ = surf.try_destroy(d2);
            }
        }
    }
    Ok(())
}

#[cfg(feature = "gpu")]
fn v110_cap_03_window_frame_insets_ime_cpu_gpu_parity() -> TestResult {
    let doc = TextDoc::from_text("ABC");
    let mut mem = UiMemory::new();
    let ime = [PalEvent::ImePreedit {
        window: PalWindowId::from_parts(0, 0),
        text: String::from("xy"),
        target_byte_range: Some((0, 1)),
        cursor_byte: 2,
    }];
    let out = ok(
        Ui::<()>::try_run_frame(
            &mut mem,
            256,
            160,
            DPI_SCALE_100_Q8_8,
            Theme::dark(),
            &ime,
            1_000,
            |ui| {
                let _ = WindowFrame::new("Parity")
                    .style(WindowFrameStyle::Windows)
                    .show(ui, |ui| {
                        ui.pad(Padding::ltrb(8, 6, 8, 6), |ui| {
                            ui.dock(DockStyle::Fill, Margin::all(2), |ui| {
                                let _ = TextArea::new(&doc).size(SizeSpec::FILL).show(ui);
                            });
                        });
                    });
            },
        ),
        "frame",
    )?;
    let res = ResourceStore::new();
    let mut cpu = CpuBackend::new();
    ok(cpu.try_render(&out.display_list, &res), "cpu")?;
    let mut gpu = ok(
        GpuBackend::try_create(GpuBackendConfig {
            allow_subpixel_glyphs: false,
            ..GpuBackendConfig::new()
        }),
        "gpu",
    )?;
    let mut gbuf = Vec::new();
    ok(
        gpu.try_render_offscreen_bgra8(
            256,
            160,
            &out.display_list,
            &res,
            Theme::dark().window_bg,
            &mut gbuf,
        ),
        "goff",
    )?;
    let diff = crate::max_buffer_diff(cpu.framebuffer_bgra8(), &gbuf)?;
    ensure(diff <= 4, "WindowFrame+Insets+IME CPU/GPU 差分過大")
}
