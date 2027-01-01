//! `v0.4.0` 数値・範囲・スクロール・映像 4 標準コントロールの動作・境界安全性テスト群です。

use alloc::vec;

use dotrs_gui::{
    ColorBgra8, CpuBackend, ProgressBar, RectPx, ResourceStore, ScrollBar, Signal, SizeSpec,
    Slider, StreamScaleMode, StreamSignal, StreamView, Theme, Ui, UiMemory,
    try_sync_stream_bindings,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId};

use crate::{TestCase, TestResult, ensure, ensure_eq, read_pixel_bgra8};

pub const CASES: &[TestCase] = &[
    (
        "w04_slider_drag_capture_step_keys_and_bounds",
        w04_slider_drag_capture_step_keys_and_bounds,
    ),
    (
        "w04_progress_bar_static_signal_and_degenerate",
        w04_progress_bar_static_signal_and_degenerate,
    ),
    (
        "w04_scroll_bar_vert_horiz_grab_page_and_clamp",
        w04_scroll_bar_vert_horiz_grab_page_and_clamp,
    ),
    (
        "w04_stream_view_scale_modes_and_partial_blit",
        w04_stream_view_scale_modes_and_partial_blit,
    ),
];

const WIN: PalWindowId = PalWindowId::from_parts(0, 1);

fn mv(w: PalWindowId, x: i32, y: i32) -> PalEvent {
    PalEvent::MouseMove {
        window: w,
        x_px: x,
        y_px: y,
        modifiers: KeyMod::NONE,
    }
}
fn md(w: PalWindowId, x: i32, y: i32) -> PalEvent {
    PalEvent::MouseDown {
        window: w,
        button: MouseButton::Left,
        x_px: x,
        y_px: y,
        modifiers: KeyMod::NONE,
    }
}
fn mu(w: PalWindowId, x: i32, y: i32) -> PalEvent {
    PalEvent::MouseUp {
        window: w,
        button: MouseButton::Left,
        x_px: x,
        y_px: y,
        modifiers: KeyMod::NONE,
    }
}
fn click_ev(x: i32, y: i32) -> [PalEvent; 3] {
    [mv(WIN, x, y), md(WIN, x, y), mu(WIN, x, y)]
}
fn key_ev(key: KeyCode) -> PalEvent {
    PalEvent::KeyDown {
        window: WIN,
        key,
        modifiers: KeyMod::NONE,
        repeat: false,
    }
}

fn w04_slider_drag_capture_step_keys_and_bounds() -> TestResult {
    let val = Signal::new(0i32);
    let mut mem = UiMemory::new();
    let step =
        |m: &mut UiMemory, r: core::ops::RangeInclusive<i32>, st: i32, ev: &[PalEvent], t: u64| {
            Ui::<()>::try_run_frame(m, 220, 80, DPI_SCALE_100_Q8_8, Theme::dark(), ev, t, |ui| {
                Slider::new(&val, r)
                    .step(st)
                    .size(SizeSpec::fixed(200, 24))
                    .show(ui);
            })
            .map_err(|_| "Slider 失敗")
        };
    let _ = step(&mut mem, 0..=100, 5, &[], 1)?;
    let _ = step(&mut mem, 0..=100, 5, &[md(WIN, 100, 12)], 2)?;
    ensure_eq(val.get() % 5, 0, "step(5) 丸め不一致")?;
    let _ = step(&mut mem, 0..=100, 5, &[mv(WIN, 280, 60)], 3)?;
    ensure_eq(val.get(), 100, "領域外右ドラッグ max 期待")?;
    let _ = step(&mut mem, 0..=100, 5, &[mu(WIN, 280, 60)], 4)?;
    let _ = step(&mut mem, 0..=100, 5, &[key_ev(KeyCode::Left)], 5)?;
    ensure_eq(val.get(), 95, "Left 不一致")?;
    let _ = step(&mut mem, 0..=100, 5, &[key_ev(KeyCode::Home)], 6)?;
    ensure_eq(val.get(), 0, "Home 不一致")?;
    let _ = step(&mut mem, 0..=100, 5, &[key_ev(KeyCode::PageUp)], 7)?;
    ensure_eq(val.get(), 50, "PageUp 不一致")?;
    let _ = step(&mut mem, 0..=100, 5, &[key_ev(KeyCode::End)], 8)?;
    ensure_eq(val.get(), 100, "End 不一致")?;
    let _ = step(&mut mem, 10..=10, 1, &click_ev(100, 12), 9)?;
    let _ = step(&mut mem, 20..=10, 1, &click_ev(100, 12), 10)?;
    let _ = step(
        &mut mem,
        i32::MIN..=i32::MAX,
        1,
        &[key_ev(KeyCode::End)],
        11,
    )?;
    ensure_eq(val.get(), i32::MAX, "極値 End 不一致")?;
    let _ = step(
        &mut mem,
        i32::MIN..=i32::MAX,
        1,
        &[key_ev(KeyCode::Home)],
        12,
    )?;
    ensure_eq(val.get(), i32::MIN, "極値 Home 不一致")
}

fn w04_progress_bar_static_signal_and_degenerate() -> TestResult {
    let sig = Signal::new(50i32);
    let mut mem = UiMemory::new();
    let out = Ui::<()>::try_run_frame(
        &mut mem,
        200,
        120,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        1,
        |ui| {
            ProgressBar::new(0i32, 0..=100)
                .show_percentage(true)
                .show(ui);
            ProgressBar::new(&sig, 0..=100)
                .show_percentage(true)
                .show(ui);
            ProgressBar::new(100i32, 0..=100)
                .show_percentage(true)
                .show(ui);
            ProgressBar::new(5i32, 10..=10).show(ui);
            ProgressBar::new(15i32, 20..=10).show(ui);
        },
    )
    .map_err(|_| "ProgressBar 失敗")?;
    ensure(
        out.display_list.commands().len() >= 5,
        "ProgressBar コマンド不足",
    )
}

fn w04_scroll_bar_vert_horiz_grab_page_and_clamp() -> TestResult {
    let (v_off, h_off) = (Signal::new(0i32), Signal::new(0i32));
    let mut mem = UiMemory::new();
    let sv = |m: &mut UiMemory, c: i32, vp: i32, ev: &[PalEvent], t: u64| {
        Ui::<()>::try_run_frame(
            m,
            160,
            140,
            DPI_SCALE_100_Q8_8,
            Theme::dark(),
            ev,
            t,
            |ui| {
                ScrollBar::vertical(&v_off, c, vp)
                    .size(SizeSpec::fixed(16, 100))
                    .show(ui);
            },
        )
        .map_err(|_| "ScrollBar V 失敗")
    };
    let _ = sv(&mut mem, 400, 100, &[], 1)?;
    let _ = sv(&mut mem, 400, 100, &[md(WIN, 8, 12)], 2)?;
    ensure_eq(v_off.get(), 0, "掴み時ジャンプ検出")?;
    let _ = sv(&mut mem, 400, 100, &[mv(WIN, 8, 37)], 3)?;
    ensure_eq(v_off.get(), 100, "ドラッグ移動不一致")?;
    let _ = sv(&mut mem, 400, 100, &[mu(WIN, 8, 37)], 4)?;
    let _ = sv(&mut mem, 400, 100, &click_ev(8, 70), 5)?;
    ensure_eq(v_off.get(), 200, "ページ送り不一致")?;
    let _ = sv(&mut mem, 400, 100, &click_ev(8, 10), 6)?;
    ensure_eq(v_off.get(), 100, "ページ戻り不一致")?;
    let before = v_off.get();
    ensure(
        sv(&mut mem, 80, 100, &click_ev(8, 50), 7)?
            .display_list
            .commands()
            .len()
            >= 2,
        "退化 SB",
    )?;
    ensure_eq(v_off.get(), before, "content<=viewport 不変期待")?;

    let sh = |m: &mut UiMemory, ev: &[PalEvent], t: u64| {
        Ui::<()>::try_run_frame(m, 160, 80, DPI_SCALE_100_Q8_8, Theme::dark(), ev, t, |ui| {
            ScrollBar::horizontal(&h_off, 400, 100)
                .size(SizeSpec::fixed(100, 16))
                .show(ui);
        })
        .map_err(|_| "ScrollBar H 失敗")
    };
    let _ = sh(&mut mem, &[], 8)?;
    let _ = sh(&mut mem, &[md(WIN, 12, 8)], 9)?;
    ensure_eq(h_off.get(), 0, "水平掴みジャンプ検出")?;
    let _ = sh(&mut mem, &[mv(WIN, 37, 8)], 10)?;
    ensure_eq(h_off.get(), 100, "水平ドラッグ不一致")
}

fn w04_stream_view_scale_modes_and_partial_blit() -> TestResult {
    ensure_eq(
        StreamScaleMode::IntegerScale.compute_dest_rect(RectPx::new(10, 20, 200, 160), 64, 48),
        Some(RectPx::new(14, 28, 192, 144)),
        "IntegerScale 3x",
    )?;
    ensure_eq(
        StreamScaleMode::IntegerScale.compute_dest_rect(RectPx::new(0, 0, 32, 24), 64, 48),
        Some(RectPx::new(0, 0, 32, 24)),
        "IntegerScale 縮小",
    )?;
    ensure_eq(
        StreamScaleMode::AspectFit.compute_dest_rect(RectPx::new(0, 0, 200, 100), 64, 48),
        Some(RectPx::new(33, 0, 133, 100)),
        "AspectFit",
    )?;
    ensure_eq(
        StreamScaleMode::Stretch.compute_dest_rect(RectPx::new(5, 6, 90, 70), 64, 48),
        Some(RectPx::new(5, 6, 90, 70)),
        "Stretch",
    )?;

    let stream = StreamSignal::new();
    let mut mem = UiMemory::new();
    let o0 = Ui::<()>::try_run_frame(
        &mut mem,
        64,
        64,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        1,
        |ui| {
            StreamView::new(&stream)
                .background(Some(ColorBgra8::from_rgb(12, 18, 24)))
                .size(SizeSpec::fixed(32, 32))
                .show(ui);
        },
    )
    .map_err(|_| "空 StreamView 失敗")?;
    ensure_eq(
        o0.display_list.commands().len(),
        1,
        "空 StreamView は背景のみ期待",
    )?;

    let (blue, green) = (
        ColorBgra8::from_rgb(20, 80, 220),
        ColorBgra8::from_rgb(20, 220, 60),
    );
    let full = vec![blue.to_bytes(); 16 * 16].concat();
    let patch = vec![green.to_bytes(); 4 * 4].concat();
    stream.submit_bgra8(16, 16, &full).map_err(|_| "full")?;
    stream
        .submit_rect_bgra8(4, 4, 4, 4, &patch)
        .map_err(|_| "rect")?;
    let out = Ui::<()>::try_run_frame(
        &mut mem,
        64,
        64,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        2,
        |ui| {
            StreamView::new(&stream)
                .scale_mode(StreamScaleMode::IntegerScale)
                .size(SizeSpec::fixed(32, 32))
                .show(ui);
        },
    )
    .map_err(|_| "StreamView 描画失敗")?;
    let mut store = ResourceStore::new();
    try_sync_stream_bindings(&out.stream_bindings, &mut store).map_err(|_| "sync")?;
    let mut cpu = CpuBackend::new();
    let _ = cpu
        .try_render(&out.display_list, &store)
        .map_err(|_| "CPU 描画失敗")?;
    ensure_eq(
        read_pixel_bgra8(cpu.framebuffer_bgra8(), 64 * 4, 2, 2)?,
        blue,
        "非更新青画素不一致",
    )?;
    ensure_eq(
        read_pixel_bgra8(cpu.framebuffer_bgra8(), 64 * 4, 10, 10)?,
        green,
        "部分更新緑画素不一致",
    )
}
