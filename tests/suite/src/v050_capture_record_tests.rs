//! `v0.5.0` 非同期キャプチャ・3 面リング Readback テスト（`v050_01`〜`v050_05`）。

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use dotrs::System::Threading::Mutex;
#[cfg(feature = "gpu")]
use dotrs_gui::{
    ActiveBackendKind, CpuBackend, DisplayList, DisplayListBuilder, DisplayListQuota,
    DlGlyphInstance, FontSlotId, GpuBackend, GpuBackendConfig, PointPx, RectPx, ResourceStore,
};
use dotrs_gui::{
    App, CaptureTriggerKind, CapturedFrame, ColorBgra8, FrameCaptureConfig, FrameCaptureHub,
    FrameCaptureInfo, FrameCaptureTap, LoopMode, Sense, Signal, SizeSpec,
};
#[cfg(feature = "gpu")]
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, GuiPal, WindowVisibility};

#[cfg(feature = "gpu")]
use crate::max_buffer_diff;
use crate::{TestCase, TestResult, ensure, ensure_eq};

pub const CASES: &[TestCase] = &[
    (
        "v050_01_captured_frame_strided_padding_and_unpremul_rgba8",
        v050_01_captured_frame_strided_padding_and_unpremul_rgba8,
    ),
    (
        "v050_02_capture_hub_zero_idle_oneshot_and_continuous_coexistence",
        v050_02_capture_hub_zero_idle_oneshot_and_continuous_coexistence,
    ),
    (
        "v050_03_v030_legacy_frame_capture_tap_backward_compat",
        v050_03_v030_legacy_frame_capture_tap_backward_compat,
    ),
    #[cfg(feature = "gpu")]
    (
        "v050_04_gpu_async_3slot_ring_readback_oneshot_and_continuous",
        v050_04_gpu_async_3slot_ring_readback_oneshot_and_continuous,
    ),
    #[cfg(feature = "gpu")]
    (
        "v050_05_gpu_copy_src_offscreen_fallback_and_cpu_gpu_capture_parity",
        v050_05_gpu_copy_src_offscreen_fallback_and_cpu_gpu_capture_parity,
    ),
];

fn ok<T, E>(r: Result<T, E>, msg: &'static str) -> Result<T, &'static str> {
    r.map_err(|_| msg)
}

const fn info(seq: u64, pts: u64, w: u32, h: u32) -> FrameCaptureInfo {
    FrameCaptureInfo {
        window_id: dotrs_gui_pal::PalWindowId::from_parts(0, 0),
        frame_seq: seq,
        pts_micros: pts,
        width_px: w,
        height_px: h,
        dirty_tile_count: 1,
        dropped_frames_delta: 0,
    }
}

fn v050_01_captured_frame_strided_padding_and_unpremul_rgba8() -> TestResult {
    let (w, h, stride, one) = (50u32, 4u32, 256u32, CaptureTriggerKind::OneShot);
    let mut src = vec![0xAAu8; (stride * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let px = match (y, x) {
                (0, 0) => [10u8, 20, 30, 0],
                (0, 1) => [5, 100, 200, 255],
                (0, 2) => [0, 64, 128, 128],
                _ => [x as u8, y as u8, (x + y) as u8, 255],
            };
            let off = (y * stride + x * 4) as usize;
            if let Some(d) = src.get_mut(off..off + 4) {
                d.copy_from_slice(&px);
            }
        }
    }
    let inf = info(1, 10_000, w, h);
    let cf = ok(
        CapturedFrame::try_from_strided_bgra8(inf, stride, one, &src),
        "cf",
    )?;
    ensure(!cf.is_tightly_packed(), "密充填判定が誤り")?;
    for y in 0..h {
        let row = cf.row_bytes(y).ok_or("row_bytes 取得失敗")?;
        ensure(
            row.len() == 200 && !row.contains(&0xAA),
            "row_bytes 番兵混入",
        )?;
    }
    ensure_eq(cf.pixel_bgra8(1, 0), Some([5, 100, 200, 255]), "画素不正")?;
    let (tight, owned) = (cf.to_tight_bgra8(), cf.clone().into_tight_bgra8());
    ensure(tight.len() == 800 && tight == owned, "tight 不一致")?;
    let tf = ok(CapturedFrame::try_from_tight_bgra8(inf, one, owned), "tf")?;
    ensure(tf.is_tightly_packed(), "密充填フラグ false")?;

    let mut rgba = Vec::new();
    cf.write_unpremultiplied_rgba8(&mut rgba);
    ensure_eq(rgba.get(0..4), Some([0u8, 0, 0, 0].as_slice()), "a=0 不正")?;
    ensure_eq(
        rgba.get(4..8),
        Some([200u8, 100, 5, 255].as_slice()),
        "a=255 不正",
    )?;
    let &[r, g, b, a] = rgba.get(8..12).ok_or("p2 範囲外")? else {
        return Err("p2 長不正");
    };
    ensure(
        r >= 254 && g.abs_diff(128) <= 1 && b == 0 && a == 128,
        "a=128 誤差",
    )?;
    let bad0 = CapturedFrame::try_from_strided_bgra8(info(2, 1, 0, 4), 16, one, &src);
    let bad1 = CapturedFrame::try_from_strided_bgra8(info(3, 1, 16_385, 1), 65_540, one, &src);
    let bad2 =
        CapturedFrame::try_from_strided_bgra8(inf, stride, one, src.get(..100).unwrap_or(&[]));
    ensure(
        bad0.is_err() && bad1.is_err() && bad2.is_err(),
        "不正寸法/長拒絶失敗",
    )
}

fn v050_02_capture_hub_zero_idle_oneshot_and_continuous_coexistence() -> TestResult {
    let hub = FrameCaptureHub::new(FrameCaptureConfig::new(3).with_drop_oldest_on_full(true));
    let sig = Signal::new(ColorBgra8::from_rgb(10, 20, 30));
    let mut ses = ok(
        App::<_, ()>::new("v050-hub", 64, 48, sig.clone())
            .with_loop_mode(LoopMode::Continuous)
            .with_continuous_interval_micros(16_000)
            .with_prefer_cpu_renderer(true)
            .with_capture_hub(&hub)
            .try_into_headless_session(|s, ui| {
                let c = s.get();
                ui.dock_fill(|ui| {
                    ui.control("bg", SizeSpec::FILL, Sense::NONE, |ctx, p| {
                        p.fill_rect(ctx.rect(), c);
                    });
                });
            }),
        "session",
    )?;
    for i in 1..=3u64 {
        sig.set(ColorBgra8::from_rgb((i * 20) as u8, 30, 40));
        let _ = ok(ses.try_tick(i * 20_000), "idle tick")?;
    }
    let st = hub.stats();
    ensure(
        st.presented_frames == 3 && st.scheduled_readbacks == 0,
        "アイドル時読戻し発生",
    )?;
    ensure(
        hub.try_pop_frame().is_none() && hub.try_take_one_shot().is_none(),
        "混入",
    )?;
    let shot_col = ColorBgra8::from_rgb(200, 100, 50);
    hub.request_one_shot();
    sig.set(shot_col);
    let _ = ok(ses.try_tick(80_000), "shot tick")?;
    ensure(!hub.has_pending_one_shot(), "ワンショット未解除")?;
    let shot = hub.try_take_one_shot().ok_or("ワンショット未取得")?;
    ensure_eq(shot.trigger_kind(), CaptureTriggerKind::OneShot, "種別不正")?;
    ensure_eq(
        shot.pixel_bgra8(16, 16),
        Some(shot_col.to_bytes()),
        "色不正",
    )?;
    let _ = ok(ses.try_tick(100_000), "post-shot")?;
    ensure_eq(hub.stats().scheduled_readbacks, 1, "自動解除後に再取得")?;

    hub.set_continuous(true);
    let cols = [
        ColorBgra8::from_rgb(10, 0, 0),
        ColorBgra8::from_rgb(0, 200, 0),
        ColorBgra8::from_rgb(0, 0, 220),
        ColorBgra8::from_rgb(220, 220, 0),
    ];
    for (idx, &col) in cols.iter().enumerate() {
        if idx == 1 {
            hub.request_one_shot();
        }
        sig.set(col);
        let _ = ok(ses.try_tick(120_000 + (idx as u64) * 20_000), "cont")?;
    }
    let co = hub.try_take_one_shot().ok_or("共存ワンショット未取得")?;
    let (c1, c3) = (
        cols.get(1).map(|c| c.to_bytes()),
        cols.get(3).map(|c| c.to_bytes()),
    );
    ensure_eq(co.pixel_bgra8(16, 16), c1, "共存ワンショット色不正")?;
    ensure_eq(hub.queued_frame_count(), 3, "上限 3 退避不正")?;
    let (f0, f1, f2) = (
        hub.try_pop_frame().ok_or("f0 なし")?,
        hub.try_pop_frame().ok_or("f1 なし")?,
        hub.try_pop_frame().ok_or("f2 なし")?,
    );
    ensure(
        f0.pts_micros() < f1.pts_micros() && f1.pts_micros() < f2.pts_micros(),
        "PTS 逆転",
    )?;
    ensure(
        f0.pixel_bgra8(16, 16) == c1 && f2.pixel_bgra8(16, 16) == c3,
        "FIFO 退避色不正",
    )
}

fn v050_03_v030_legacy_frame_capture_tap_backward_compat() -> TestResult {
    struct LegacyTap(Arc<Mutex<Vec<(FrameCaptureInfo, bool)>>>);
    impl FrameCaptureTap for LegacyTap {
        fn on_frame_presented(&mut self, i: &FrameCaptureInfo, cpu: Option<&[u8]>) {
            self.0.lock().push((*i, cpu.is_some()));
        }
    }
    let log = Arc::new(Mutex::new(Vec::new()));
    let sig = Signal::new(0u32);
    let mut ses = ok(
        App::<_, ()>::new("v050-legacy", 48, 32, sig.clone())
            .with_loop_mode(LoopMode::Continuous)
            .with_continuous_interval_micros(16_000)
            .with_prefer_cpu_renderer(true)
            .with_capture_tap(Box::new(LegacyTap(Arc::clone(&log))))
            .try_into_headless_session(|s, ui| {
                let v = s.get();
                ui.control("b", SizeSpec::fixed(16, 16), Sense::NONE, |ctx, p| {
                    p.fill_rect(ctx.rect(), ColorBgra8::from_rgb(v as u8, 80, 160));
                });
            }),
        "legacy session",
    )?;
    sig.set(10);
    let _ = ok(ses.try_tick(10_000), "tick1")?;
    sig.set(20);
    let _ = ok(ses.try_tick(30_000), "tick2")?;
    let items = log.lock();
    ensure_eq(items.len(), 2, "legacy 通知回数不正")?;
    let (Some(&(i0, ok0)), Some(&(i1, ok1))) = (items.first(), items.get(1)) else {
        return Err("legacy 記録不足");
    };
    ensure(ok0 && ok1 && i0.frame_seq < i1.frame_seq, "legacy 内容不正")
}

#[cfg(feature = "gpu")]
fn v050_04_gpu_async_3slot_ring_readback_oneshot_and_continuous() -> TestResult {
    let pal = ok(GuiPal::try_create_default(), "PAL 失敗")?;
    let hub = FrameCaptureHub::new(FrameCaptureConfig::new(8).with_drop_oldest_on_full(true));
    let sig = Signal::new(ColorBgra8::from_rgb(12, 16, 24));
    let mut ses = ok(
        App::<_, ()>::new("v050-gpu-rb", 128, 96, sig.clone())
            .with_loop_mode(LoopMode::Continuous)
            .with_continuous_interval_micros(16_000)
            .with_capture_hub(&hub)
            .try_into_session_with_pal(pal, WindowVisibility::Hidden, |s, ui| {
                let c = s.get();
                ui.dock_fill(|ui| {
                    ui.control("bg", SizeSpec::FILL, Sense::NONE, |ctx, p| {
                        p.fill_rect(ctx.rect(), c);
                    });
                });
            }),
        "GPU AppSession",
    )?;
    ensure_eq(
        ses.renderer().active_backend(),
        ActiveBackendKind::Gpu,
        "非 GPU",
    )?;
    let _ = ok(ses.try_tick(20_000), "idle1")?;
    let _ = ok(ses.try_tick(40_000), "idle2")?;
    ensure_eq(hub.stats().scheduled_readbacks, 0, "アイドル readback 発生")?;

    let shot_col = ColorBgra8::from_rgb(240, 80, 40);
    hub.request_one_shot();
    sig.set(shot_col);
    let _ = ok(ses.try_tick(60_000), "shot")?;
    let _ = ok(ses.try_flush_captures(500_000_000), "flush")?;
    ensure(!hub.has_pending_one_shot(), "GPU ワンショット未解除")?;
    let shot = hub.try_take_one_shot().ok_or("GPU ワンショット未回収")?;
    let px = shot.pixel_bgra8(shot.width_px() / 2, shot.height_px() / 2);
    ensure_eq(px, Some(shot_col.to_bytes()), "GPU ワンショット色不一致")?;
    let _ = ok(ses.try_tick(80_000), "post-shot")?;
    ensure_eq(hub.stats().scheduled_readbacks, 1, "自動解除後に再予約")?;

    let pal6 = [
        ColorBgra8::from_rgb(220, 40, 40),
        ColorBgra8::from_rgb(40, 220, 40),
        ColorBgra8::from_rgb(40, 80, 240),
        ColorBgra8::from_rgb(240, 220, 40),
        ColorBgra8::from_rgb(220, 40, 220),
        ColorBgra8::from_rgb(40, 220, 220),
    ];
    let mut seq_cols = Vec::new();
    hub.set_continuous(true);
    for (idx, &col) in pal6.iter().enumerate() {
        sig.set(col);
        if ok(ses.try_tick(100_000 + (idx as u64) * 20_000), "cont")? {
            seq_cols.push((ses.rendered_frame_count(), col));
        }
        let _ = ok(ses.try_poll_captures(), "poll")?;
    }
    let _ = ok(ses.try_flush_captures(500_000_000), "cflush")?;
    let (mut count, mut prev_s, mut prev_p) = (0usize, 0u64, 0u64);
    while let Some(fr) = hub.try_pop_frame() {
        ensure(
            fr.frame_seq() > prev_s && fr.pts_micros() > prev_p,
            "FIFO 違反",
        )?;
        (prev_s, prev_p) = (fr.frame_seq(), fr.pts_micros());
        let exp = seq_cols
            .iter()
            .find(|(s, _)| *s == prev_s)
            .map(|(_, c)| *c)
            .ok_or("未知 seq")?;
        ensure_eq(
            fr.pixel_bgra8(fr.width_px() / 2, fr.height_px() / 2),
            Some(exp.to_bytes()),
            "連続回収色不一致",
        )?;
        count = count.saturating_add(1);
    }
    ensure(count >= 1, "連続 Readback フレーム 0 件")
}

#[cfg(feature = "gpu")]
fn v050_05_gpu_copy_src_offscreen_fallback_and_cpu_gpu_capture_parity() -> TestResult {
    let pal = ok(GuiPal::try_create_default(), "PAL 失敗")?;
    let hub = FrameCaptureHub::new(FrameCaptureConfig::new(4));
    let fg = ColorBgra8::from_rgb(64, 180, 240);
    let mut ses = ok(
        App::<_, ()>::new("v050-offfb", 96, 64, fg)
            .with_capture_hub(&hub)
            .try_into_session_with_pal(pal, WindowVisibility::Hidden, |col, ui| {
                let c = *col;
                ui.dock_fill(|ui| {
                    ui.control("p", SizeSpec::FILL, Sense::NONE, |ctx, p| {
                        p.fill_rect(ctx.rect(), c);
                    });
                });
            }),
        "offscreen session",
    )?;
    ses.renderer_mut()
        .set_force_offscreen_capture_fallback(true);
    hub.request_one_shot();
    let _ = ok(ses.try_tick(20_000), "offfb tick")?;
    let _ = ok(ses.try_flush_captures(500_000_000), "offfb flush")?;
    let shot = hub.try_take_one_shot().ok_or("offfb 未取得")?;
    ensure_eq(
        shot.pixel_bgra8(shot.width_px() / 2, shot.height_px() / 2),
        Some(fg.to_bytes()),
        "offfb 色不一致",
    )?;
    drop(ses);

    let bg = ColorBgra8::from_rgb(18, 22, 32);
    let mut b = DisplayListBuilder::new(128, 96, DPI_SCALE_100_Q8_8, bg);
    ok(
        b.try_fill_rect(
            0,
            RectPx::new(4, 4, 40, 32),
            ColorBgra8::from_rgb(40, 80, 140),
        ),
        "p",
    )?;
    ok(
        b.try_rounded_rect(
            0,
            RectPx::new(56, 6, 60, 36),
            8,
            2,
            ColorBgra8::from_rgb(60, 120, 80),
            ColorBgra8::WHITE,
        ),
        "rr",
    )?;
    ok(
        b.try_fill_triangle(
            0,
            PointPx::new(16, 80),
            PointPx::new(48, 48),
            PointPx::new(64, 84),
            ColorBgra8::from_rgb(220, 90, 60),
        ),
        "tri",
    )?;
    ok(
        b.try_draw_line(
            0,
            PointPx::new(72, 52),
            PointPx::new(118, 86),
            2,
            ColorBgra8::from_rgb(240, 210, 40),
        ),
        "ln",
    )?;
    let gb = ColorBgra8::WHITE.to_bytes();
    let glyphs = [
        DlGlyphInstance {
            glyph_id: b'O' as u32,
            x_px: 10,
            baseline_y_px: 24,
            fg_bgra8: gb,
        },
        DlGlyphInstance {
            glyph_id: b'K' as u32,
            x_px: 18,
            baseline_y_px: 24,
            fg_bgra8: gb,
        },
    ];
    ok(
        b.try_draw_glyph_run(0, FontSlotId::TIER0, 16, None, &glyphs, false),
        "gl",
    )?;
    let raw = ok(b.try_finish_raw(), "raw")?;
    let dl = ok(
        DisplayList::try_decode(&raw, &DisplayListQuota::new()),
        "dl",
    )?;
    let (res, mut cpu, inf, one) = (
        ResourceStore::new(),
        CpuBackend::new(),
        info(1, 1_000, 128, 96),
        CaptureTriggerKind::OneShot,
    );
    ok(cpu.try_render(&dl, &res), "cpu")?;
    let c_cf = ok(
        CapturedFrame::try_from_strided_bgra8(
            inf,
            cpu.stride_bytes(),
            one,
            cpu.framebuffer_bgra8(),
        ),
        "ccf",
    )?;
    let mut gpu = ok(
        GpuBackend::try_create(GpuBackendConfig {
            allow_subpixel_glyphs: false,
            ..GpuBackendConfig::new()
        }),
        "gpu",
    )?;
    let mut gbuf = Vec::new();
    ok(
        gpu.try_render_offscreen_bgra8(128, 96, &dl, &res, bg, &mut gbuf),
        "goff",
    )?;
    let g_cf = ok(CapturedFrame::try_from_tight_bgra8(inf, one, gbuf), "gcf")?;
    ensure_eq(
        c_cf.pixel_bgra8(34, 16),
        g_cf.pixel_bgra8(34, 16),
        "不透明誤差",
    )?;
    for y in 8..28u32 {
        for x in 8..28u32 {
            ensure_eq(c_cf.pixel_bgra8(x, y), g_cf.pixel_bgra8(x, y), "Tier0 誤差")?;
        }
    }
    ensure(
        max_buffer_diff(&c_cf.to_tight_bgra8(), &g_cf.to_tight_bgra8())? <= 2,
        "誤差 > 2",
    )
}
