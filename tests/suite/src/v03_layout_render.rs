//! `v0.3.0` FPU ゼロ整数レイアウト・HiDPI・Dark/Light テーマ・CPU/GPU 実描画結合テスト群です。

use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};

use dotrs_gui::{
    AnchorFlags, App, AsyncExecutionPolicy, ColorBgra8, PointPx, RectPx, Sense, Signal, SizeSpec,
    StreamSignal, Theme, Ui, UiMemory, scale_logical_to_px,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, KeyMod, MouseButton, PalEvent, PalWindowId};

use crate::{TestCase, TestResult, ensure, ensure_eq, read_pixel_bgra8};

#[cfg(not(feature = "gpu"))]
pub const CASES: &[TestCase] = &[
    (
        "v03_layout_dock_and_resizable_splitter_zero_gap",
        v03_layout_dock_and_resizable_splitter_zero_gap,
    ),
    (
        "v03_layout_flex_remainder_distribution_and_hidpi_scaling",
        v03_layout_flex_remainder_distribution_and_hidpi_scaling,
    ),
    (
        "v03_layout_anchor_flags_and_scroll_area_culling",
        v03_layout_anchor_flags_and_scroll_area_culling,
    ),
    (
        "v03_theme_runtime_dark_light_switch",
        v03_theme_runtime_dark_light_switch,
    ),
    (
        "v03_stream_signal_renderer_full_and_partial_blit",
        v03_stream_signal_renderer_full_and_partial_blit,
    ),
];

#[cfg(feature = "gpu")]
pub const CASES: &[TestCase] = &[
    (
        "v03_layout_dock_and_resizable_splitter_zero_gap",
        v03_layout_dock_and_resizable_splitter_zero_gap,
    ),
    (
        "v03_layout_flex_remainder_distribution_and_hidpi_scaling",
        v03_layout_flex_remainder_distribution_and_hidpi_scaling,
    ),
    (
        "v03_layout_anchor_flags_and_scroll_area_culling",
        v03_layout_anchor_flags_and_scroll_area_culling,
    ),
    (
        "v03_theme_runtime_dark_light_switch",
        v03_theme_runtime_dark_light_switch,
    ),
    (
        "v03_stream_signal_renderer_full_and_partial_blit",
        v03_stream_signal_renderer_full_and_partial_blit,
    ),
    (
        "v03_ui_cpu_vs_gpu_renderer_pixel_parity",
        v03_ui_cpu_vs_gpu_renderer_pixel_parity,
    ),
];

const WIN: PalWindowId = PalWindowId::from_parts(0, 1);

fn v03_layout_dock_and_resizable_splitter_zero_gap() -> TestResult {
    let left_w = Signal::new(120i32);
    let mut mem = UiMemory::new();
    let split_t = Theme::dark().splitter_thickness_logical;

    let frame = |m: &mut UiMemory, ev: &[PalEvent], t: u64| {
        let rects = Cell::new([RectPx::default(); 5]);
        let _ = Ui::<()>::try_run_frame(
            m,
            640,
            480,
            DPI_SCALE_100_Q8_8,
            Theme::dark(),
            ev,
            t,
            |ui| {
                let mut r = [RectPx::default(); 5];
                ui.dock_top(32, |ui| {
                    if let Some(s) = r.get_mut(0) {
                        *s = ui.avail_rect();
                    }
                });
                ui.dock_bottom(24, |ui| {
                    if let Some(s) = r.get_mut(1) {
                        *s = ui.avail_rect();
                    }
                });
                ui.dock_left_resizable(&left_w, 80, 300, |ui| {
                    if let Some(s) = r.get_mut(2) {
                        *s = ui.avail_rect();
                    }
                });
                ui.dock_right(120, |ui| {
                    if let Some(s) = r.get_mut(3) {
                        *s = ui.avail_rect();
                    }
                });
                ui.dock_fill(|ui| {
                    if let Some(s) = r.get_mut(4) {
                        *s = ui.avail_rect();
                    }
                });
                rects.set(r);
            },
        )
        .map_err(|_| "dock フレーム失敗")?;
        Ok::<_, &'static str>(rects.get())
    };

    let r1 = frame(&mut mem, &[], 1_000)?;
    let (top, bottom, left, right, fill) = match r1 {
        [t, b, l, rg, f] => (t, b, l, rg, f),
    };
    ensure_eq(top, RectPx::new(0, 0, 640, 32), "dock_top 矩形不一致")?;
    ensure_eq(
        bottom,
        RectPx::new(0, 456, 640, 24),
        "dock_bottom 矩形不一致",
    )?;
    ensure_eq(left, RectPx::new(0, 32, 120, 424), "dock_left 矩形不一致")?;
    ensure_eq(
        right,
        RectPx::new(520, 32, 120, 424),
        "dock_right 矩形不一致",
    )?;
    let expected_fill_x = 120i32.saturating_add(split_t);
    let expected_fill_w = 640u32
        .saturating_sub(120)
        .saturating_sub(split_t as u32)
        .saturating_sub(120);
    ensure_eq(
        fill,
        RectPx::new(expected_fill_x, 32, expected_fill_w, 424),
        "dock_fill 矩形が隙間・重なりなく一致しません",
    )?;

    // スプリッタハンドル（x=120..124, y=100）をドラッグ
    let _ = frame(
        &mut mem,
        &[PalEvent::MouseDown {
            window: WIN,
            button: MouseButton::Left,
            x_px: 121,
            y_px: 100,
            modifiers: KeyMod::NONE,
        }],
        2_000,
    )?;
    let _ = frame(
        &mut mem,
        &[PalEvent::MouseMove {
            window: WIN,
            x_px: 161,
            y_px: 100,
            modifiers: KeyMod::NONE,
        }],
        3_000,
    )?;
    ensure_eq(left_w.get(), 160, "スプリッタドラッグ後の幅不一致")?;

    // 上限クランプ検証 (300)
    let _ = frame(
        &mut mem,
        &[PalEvent::MouseMove {
            window: WIN,
            x_px: 600,
            y_px: 100,
            modifiers: KeyMod::NONE,
        }],
        4_000,
    )?;
    ensure_eq(left_w.get(), 300, "スプリッタ上限クランプ不一致")?;

    // 下限クランプ検証 (80): Move と Up を別フレームに分離してドラッグ判定を実行
    let _ = frame(
        &mut mem,
        &[PalEvent::MouseMove {
            window: WIN,
            x_px: 10,
            y_px: 100,
            modifiers: KeyMod::NONE,
        }],
        5_000,
    )?;
    ensure_eq(left_w.get(), 80, "スプリッタ下限クランプ不一致")?;
    let _ = frame(
        &mut mem,
        &[PalEvent::MouseUp {
            window: WIN,
            button: MouseButton::Left,
            x_px: 10,
            y_px: 100,
            modifiers: KeyMod::NONE,
        }],
        6_000,
    )?;
    let r_after = frame(&mut mem, &[], 7_000)?;
    let fill_after = r_after.get(4).copied().unwrap_or_default();
    ensure_eq(
        fill_after.width,
        640u32
            .saturating_sub(80)
            .saturating_sub(split_t as u32)
            .saturating_sub(120),
        "スプリッタ移動後の dock_fill 幅連動不一致",
    )
}

fn verify_flex_partition(width_px: u32) -> TestResult {
    let mut mem = UiMemory::new();
    let cells: Rc<RefCell<Vec<RectPx>>> = Rc::new(RefCell::new(Vec::new()));
    let cells_ref = Rc::clone(&cells);
    let specs = [SizeSpec::flex(1), SizeSpec::flex(1), SizeSpec::flex(1)];
    let _ = Ui::<()>::try_run_frame(
        &mut mem,
        width_px,
        40,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        1_000,
        |ui| {
            ui.row_flex(0, &specs, |_idx, ui| {
                cells_ref.borrow_mut().push(ui.avail_rect());
            });
        },
    )
    .map_err(|_| "row_flex フレーム失敗")?;

    let list = cells.borrow();
    ensure_eq(list.len(), 3, "row_flex セル数 3 期待")?;
    let mut sum_w = 0u32;
    let mut expect_x = 0i32;
    for r in list.iter() {
        ensure_eq(r.x, expect_x, "row_flex セル境界に隙間または重なり検出")?;
        expect_x = expect_x.saturating_add(r.width as i32);
        sum_w = sum_w.saturating_add(r.width);
    }
    ensure_eq(sum_w, width_px, "row_flex 合計幅が親幅と一致しません")
}

fn v03_layout_flex_remainder_distribution_and_hidpi_scaling() -> TestResult {
    verify_flex_partition(100)?;
    verify_flex_partition(301)?;

    // HiDPI スケール (100% / 150% / 200%)
    let scales = [(256u16, 40i32), (384, 60), (512, 80)];
    for (dpi, expected_px) in scales {
        ensure_eq(
            scale_logical_to_px(40, dpi),
            expected_px,
            "scale_logical_to_px 結果不一致",
        )?;
        let mut session = App::<_, ()>::new("dpi", 300, 200, ())
            .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
            .with_prefer_cpu_renderer(true)
            .try_into_headless_session(|_, ui| {
                ui.control("panel", SizeSpec::fixed(40, 20), Sense::NONE, |ctx, p| {
                    p.fill_rect(ctx.rect(), ctx.theme().accent);
                });
            })
            .map_err(|_| "DPI セッション生成失敗")?;
        let win = session.main_window();
        session
            .try_inject_event(PalEvent::DpiChanged {
                window: win,
                dpi_scale_q8_8: dpi,
                suggested_x: 0,
                suggested_y: 0,
                suggested_w: 300,
                suggested_h: 200,
            })
            .map_err(|_| "DpiChanged 注入失敗")?;
        let _ = session.try_tick(1_000).map_err(|_| "DPI ティック失敗")?;
        ensure_eq(session.dpi_scale_q8_8(), dpi, "セッション DPI 更新不一致")?;
        let fb = session
            .try_read_headless_pixels()
            .map_err(|_| "DPI ピクセル読取失敗")?;
        let inside = read_pixel_bgra8(fb, 300 * 4, (expected_px - 1) as u32, 4)?;
        let outside = read_pixel_bgra8(fb, 300 * 4, expected_px as u32, 4)?;
        ensure_eq(inside, Theme::dark().accent, "DPI スケール内側色不一致")?;
        ensure_eq(outside, Theme::dark().window_bg, "DPI スケール外側色不一致")?;
    }
    Ok(())
}

fn v03_layout_anchor_flags_and_scroll_area_culling() -> TestResult {
    let mut mem = UiMemory::new();
    let capture_anchors = |m: &mut UiMemory, w: u32, h: u32| {
        let out = Cell::new([RectPx::default(); 5]);
        let _ = Ui::<()>::try_run_frame(
            m,
            w,
            h,
            DPI_SCALE_100_Q8_8,
            Theme::dark(),
            &[],
            1_000,
            |ui| {
                let mut r = [RectPx::default(); 5];
                let flags = [
                    AnchorFlags::TOP_LEFT,
                    AnchorFlags::BOTTOM_RIGHT,
                    AnchorFlags::HORIZONTAL_STRETCH,
                    AnchorFlags::TOP | AnchorFlags::HORIZONTAL_STRETCH,
                    AnchorFlags::ALL,
                ];
                for (i, fl) in flags.into_iter().enumerate() {
                    ui.anchored((200, 100), (10, 10, 40, 20), fl, |ui| {
                        if let Some(slot) = r.get_mut(i) {
                            *slot = ui.avail_rect();
                        }
                    });
                }
                out.set(r);
            },
        )
        .map_err(|_| "anchored フレーム失敗")?;
        Ok::<_, &'static str>(out.get())
    };

    let resized = capture_anchors(&mut mem, 300, 160)?;
    ensure_eq(
        resized.first().copied(),
        Some(RectPx::new(10, 10, 40, 20)),
        "TOP_LEFT アンカー不一致",
    )?;
    ensure_eq(
        resized.get(1).copied(),
        Some(RectPx::new(110, 70, 40, 20)),
        "BOTTOM_RIGHT アンカー不一致",
    )?;
    ensure_eq(
        resized.get(2).copied(),
        Some(RectPx::new(10, 40, 140, 20)),
        "HORIZONTAL_STRETCH アンカー（垂直中央追従）不一致",
    )?;
    ensure_eq(
        resized.get(3).copied(),
        Some(RectPx::new(10, 10, 140, 20)),
        "TOP | HORIZONTAL_STRETCH アンカー不一致",
    )?;
    ensure_eq(
        resized.get(4).copied(),
        Some(RectPx::new(10, 10, 140, 80)),
        "ALL アンカー不一致",
    )?;

    // scroll_area のホイール移動・不可視判定・物理クリップ境界漏れゼロ検証
    let mut smem = UiMemory::new();
    let item_color = ColorBgra8::from_rgb(240, 100, 40);
    let draw_scroll = |m: &mut UiMemory, ev: &[PalEvent], t: u64| {
        let state = Cell::new((PointPx::new(0, 0), false));
        let out = Ui::<()>::try_run_frame(
            m,
            160,
            120,
            DPI_SCALE_100_Q8_8,
            Theme::dark(),
            ev,
            t,
            |ui| {
                let mut off_screen_vis = true;
                let off = ui.scroll_area("list", SizeSpec::fixed(120, 60), |ui| {
                    for idx in 0..100u32 {
                        let r = ui.control(idx, SizeSpec::fixed(100, 16), Sense::NONE, |ctx, p| {
                            if ui_vis_check(ctx.clip_rect(), ctx.rect()) {
                                p.fill_rect(ctx.rect(), item_color);
                            }
                        });
                        if idx == 99 {
                            off_screen_vis = ui.is_rect_visible(r.rect);
                        }
                    }
                });
                state.set((off, off_screen_vis));
            },
        )
        .map_err(|_| "scroll_area フレーム失敗")?;
        Ok::<_, &'static str>((out, state.get()))
    };

    let _ = draw_scroll(&mut smem, &[], 1_000)?;
    let (out2, (off, last_vis)) = draw_scroll(
        &mut smem,
        &[
            PalEvent::MouseMove {
                window: WIN,
                x_px: 20,
                y_px: 20,
                modifiers: KeyMod::NONE,
            },
            PalEvent::MouseWheel {
                window: WIN,
                delta_x_q8: 0,
                delta_y_q8: -256,
                modifiers: KeyMod::NONE,
            },
        ],
        2_000,
    )?;
    ensure(off.y > 0, "ホイールでスクロール位置が進みませんでした")?;
    ensure(
        !last_vis,
        "ビューポート外項目に対して is_rect_visible=false 期待",
    )?;

    let mut cpu = dotrs_gui::CpuBackend::new();
    let _ = cpu
        .try_render(&out2.display_list, &dotrs_gui::ResourceStore::new())
        .map_err(|_| "scroll CPU 描画失敗")?;
    let fb = cpu.framebuffer_bgra8();
    // ビューポート下端 (y=60) の直下は背景色のまま漏れゼロ
    ensure_eq(
        read_pixel_bgra8(fb, 160 * 4, 20, 60)?,
        Theme::dark().window_bg,
        "scroll_area クリップ下端外に要素が漏れています",
    )
}

fn ui_vis_check(clip: RectPx, rect: RectPx) -> bool {
    rect.intersect(&clip).is_some()
}

fn v03_theme_runtime_dark_light_switch() -> TestResult {
    let mut session = App::<_, ()>::new("theme", 120, 80, ())
        .with_theme(Theme::dark())
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .try_into_headless_session(|_, ui| {
            ui.control("card", SizeSpec::fixed(80, 40), Sense::NONE, |ctx, p| {
                p.fill_rect(ctx.rect(), ctx.theme().surface);
                p.text(
                    PointPx::new(
                        ctx.rect().x.saturating_add(4),
                        ctx.rect().y.saturating_add(8),
                    ),
                    "AB",
                    ctx.theme().fg,
                );
            });
        })
        .map_err(|_| "Theme セッション生成失敗")?;

    let _ = session.try_tick(1_000).map_err(|_| "Dark 描画失敗")?;
    let dark_fb = session
        .try_read_headless_pixels()
        .map_err(|_| "Dark 読取失敗")?;
    ensure_eq(
        read_pixel_bgra8(dark_fb, 120 * 4, 110, 70)?,
        Theme::dark().window_bg,
        "Dark 背景色不一致",
    )?;
    ensure_eq(
        read_pixel_bgra8(dark_fb, 120 * 4, 2, 2)?,
        Theme::dark().surface,
        "Dark サーフェス色不一致",
    )?;

    session.set_theme(Theme::light());
    ensure(
        session.try_tick(2_000).map_err(|_| "Light 切替描画失敗")?,
        "テーマ切替で再描画されませんでした",
    )?;
    let light_fb = session
        .try_read_headless_pixels()
        .map_err(|_| "Light 読取失敗")?;
    ensure_eq(
        read_pixel_bgra8(light_fb, 120 * 4, 110, 70)?,
        Theme::light().window_bg,
        "Light 背景色不一致",
    )?;
    ensure_eq(
        read_pixel_bgra8(light_fb, 120 * 4, 2, 2)?,
        Theme::light().surface,
        "Light サーフェス色不一致",
    )
}

fn build_checker_64() -> Vec<u8> {
    let c0 = ColorBgra8::from_rgb(30, 60, 200).to_bytes();
    let c1 = ColorBgra8::from_rgb(200, 180, 30).to_bytes();
    let mut out = Vec::with_capacity(64 * 64 * 4);
    for y in 0..64u32 {
        for x in 0..64u32 {
            let px = if ((x / 8) + (y / 8)) % 2 == 0 { c0 } else { c1 };
            out.extend_from_slice(&px);
        }
    }
    out
}

fn build_solid_patch(w: u32, h: u32, color: ColorBgra8) -> Vec<u8> {
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    let b = color.to_bytes();
    for _ in 0..(w * h) {
        out.extend_from_slice(&b);
    }
    out
}

fn v03_stream_signal_renderer_full_and_partial_blit() -> TestResult {
    let stream = StreamSignal::new();
    let checker = build_checker_64();
    stream
        .submit_bgra8(64, 64, &checker)
        .map_err(|_| "チェッカー投入失敗")?;

    let mut session = App::<_, ()>::new("stream", 80, 80, stream.clone())
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .try_into_headless_session(|s, ui| {
            ui.control("canvas", SizeSpec::fixed(64, 64), Sense::NONE, |ctx, p| {
                p.stream_signal(ctx.rect(), s, None, ColorBgra8::WHITE, false);
            });
        })
        .map_err(|_| "Stream セッション生成失敗")?;

    let _ = session
        .try_tick(1_000)
        .map_err(|_| "初回 Stream 描画失敗")?;
    let green = ColorBgra8::from_rgb(20, 220, 40);
    let patch = build_solid_patch(16, 16, green);
    stream
        .submit_rect_bgra8(16, 16, 16, 16, &patch)
        .map_err(|_| "16x16 部分更新失敗")?;
    let _ = session.try_tick(2_000).map_err(|_| "部分更新描画失敗")?;

    let fb = session
        .try_read_headless_pixels()
        .map_err(|_| "Stream ピクセル読取失敗")?;
    ensure_eq(
        read_pixel_bgra8(fb, 80 * 4, 24, 24)?,
        green,
        "部分更新矩形内が緑色に更新されていません",
    )?;
    ensure_eq(
        read_pixel_bgra8(fb, 80 * 4, 2, 2)?,
        ColorBgra8::from_rgb(30, 60, 200),
        "非更新チェッカー画素 (2,2) が破損しました",
    )?;
    ensure_eq(
        read_pixel_bgra8(fb, 80 * 4, 10, 2)?,
        ColorBgra8::from_rgb(200, 180, 30),
        "非更新チェッカー画素 (10,2) が破損しました",
    )
}

#[cfg(feature = "gpu")]
fn max_rect_diff(a: &[u8], b: &[u8], stride: u32, rect: RectPx) -> Result<u8, &'static str> {
    let mut best = 0u8;
    let x0 = rect.x.max(0) as u32;
    let y0 = rect.y.max(0) as u32;
    let x1 = x0.saturating_add(rect.width);
    let y1 = y0.saturating_add(rect.height);
    for y in y0..y1 {
        for x in x0..x1 {
            let pa = read_pixel_bgra8(a, stride, x, y)?;
            let pb = read_pixel_bgra8(b, stride, x, y)?;
            let d = crate::max_channel_diff(pa, pb);
            if d > best {
                best = d;
            }
        }
    }
    Ok(best)
}

#[cfg(feature = "gpu")]
fn build_parity_view(stream: &StreamSignal, ui: &mut Ui<()>) {
    ui.dock_top(28, |ui| {
        ui.control("bar", SizeSpec::FILL, Sense::NONE, |ctx, p| {
            p.fill_rect(ctx.rect(), ctx.theme().panel_bg);
            p.text(
                PointPx::new(
                    ctx.rect().x.saturating_add(8),
                    ctx.rect().y.saturating_add(6),
                ),
                "PARITY",
                ctx.theme().fg,
            );
        });
    });
    ui.dock_fill(|ui| {
        ui.row_flex(4, &[SizeSpec::flex(1), SizeSpec::flex(1)], |idx, ui| {
            if idx == 0 {
                ui.control("btn", SizeSpec::FILL, Sense::NONE, |ctx, p| {
                    p.rounded_rect(
                        ctx.rect(),
                        6,
                        ctx.theme().accent,
                        dotrs_gui::BorderSpec::px(1, ctx.theme().border_strong),
                    );
                    p.fill_rect(
                        RectPx::new(
                            ctx.rect().x.saturating_add(8),
                            ctx.rect().y.saturating_add(8),
                            24,
                            24,
                        ),
                        ColorBgra8::from_rgb(230, 80, 60),
                    );
                });
            } else {
                ui.control("cv", SizeSpec::fixed(64, 64), Sense::NONE, |ctx, p| {
                    p.stream_signal(ctx.rect(), stream, None, ColorBgra8::WHITE, false);
                });
            }
        });
    });
    ui.with_layer_rect(
        dotrs_gui::LayerId::Popup,
        RectPx::new(16, 60, 72, 36),
        true,
        |ui| {
            ui.control("pop", SizeSpec::FILL, Sense::NONE, |ctx, p| {
                p.fill_rect(ctx.rect(), ColorBgra8::from_rgb(40, 160, 90));
            });
        },
    );
    ui.with_layer_rect(
        dotrs_gui::LayerId::Overlay,
        RectPx::new(50, 70, 96, 48),
        false,
        |ui| {
            ui.control("ov", SizeSpec::FILL, Sense::NONE, |ctx, p| {
                p.fill_rect(
                    ctx.rect(),
                    ColorBgra8::from_rgba_straight(60, 140, 255, 110),
                );
            });
        },
    );
}

#[cfg(feature = "gpu")]
fn v03_ui_cpu_vs_gpu_renderer_pixel_parity() -> TestResult {
    let stream = StreamSignal::new();
    stream
        .submit_bgra8(64, 64, &build_checker_64())
        .map_err(|_| "Parity 初期チェッカー投入失敗")?;

    let gpu_pal =
        dotrs_gui_pal::GuiPal::try_create_default().map_err(|_| "default PAL 初期化失敗")?;
    let mut gpu_session = App::new("parity-gpu", 240, 160, stream.clone())
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_frame_readback(true)
        .try_into_session_with_pal(gpu_pal, dotrs_gui_pal::WindowVisibility::Hidden, |s, ui| {
            build_parity_view(s, ui);
        })
        .map_err(|_| "GPU AppSession 作成失敗")?;

    let (w, h) = gpu_session.window_size_px();
    let dpi = gpu_session.dpi_scale_q8_8();
    let cpu_pal = dotrs_gui_pal::GuiPal::create_headless(dpi);
    let mut cpu_session = App::new("parity-cpu", w, h, stream.clone())
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .with_frame_readback(true)
        .try_into_session_with_pal(cpu_pal, dotrs_gui_pal::WindowVisibility::Hidden, |s, ui| {
            build_parity_view(s, ui);
        })
        .map_err(|_| "CPU AppSession 作成失敗")?;

    let _ = gpu_session
        .try_tick(1_000)
        .map_err(|_| "GPU 初回描画失敗")?;
    let _ = cpu_session
        .try_tick(1_000)
        .map_err(|_| "CPU 初回描画失敗")?;

    // 部分更新を実施して 2 フレーム目を比較
    let patch = build_solid_patch(16, 16, ColorBgra8::from_rgb(20, 220, 40));
    stream
        .submit_rect_bgra8(16, 16, 16, 16, &patch)
        .map_err(|_| "Parity 部分更新失敗")?;
    let _ = gpu_session
        .try_tick(2_000)
        .map_err(|_| "GPU 2 回目描画失敗")?;
    let _ = cpu_session
        .try_tick(2_000)
        .map_err(|_| "CPU 2 回目描画失敗")?;

    let gpu_fb = gpu_session
        .last_rendered_pixels_bgra8()
        .ok_or("GPU リードバック画素が空")?;
    let cpu_fb = cpu_session
        .last_rendered_pixels_bgra8()
        .ok_or("CPU リードバック画素が空")?;
    ensure_eq(gpu_fb.len(), cpu_fb.len(), "CPU/GPU バッファ長不一致")?;
    let stride = w.saturating_mul(4);

    // 1bpp Tier0Font ツールバー領域（完全一致 0 LSB）
    ensure_eq(
        max_rect_diff(cpu_fb, gpu_fb, stride, RectPx::new(0, 0, w.min(120), 24))?,
        0,
        "Tier0Font ツールバー領域が完全一致しません",
    )?;
    // 非重複 Popup 不透明領域（完全一致 0 LSB）
    ensure_eq(
        max_rect_diff(cpu_fb, gpu_fb, stride, RectPx::new(16, 60, 30, 30))?,
        0,
        "不透明 Popup 遮蔽領域が完全一致しません",
    )?;
    // 非重複 StreamSignal Nearest 領域（完全一致 0 LSB）
    let gap_px = scale_logical_to_px(4, dpi).max(0) as u32;
    let bar_h = scale_logical_to_px(28, dpi).max(0) as u32;
    if bar_h < 68 {
        let cv_x = (w.saturating_sub(gap_px) / 2).saturating_add(gap_px);
        let cv_w = w.saturating_sub(cv_x).min(64);
        let cv_h = 68u32.saturating_sub(bar_h).min(64);
        if cv_w > 0 && cv_h > 0 {
            ensure_eq(
                max_rect_diff(
                    cpu_fb,
                    gpu_fb,
                    stride,
                    RectPx::new(cv_x as i32, bar_h as i32, cv_w, cv_h),
                )?,
                0,
                "Nearest StreamSignal 領域が完全一致しません",
            )?;
        }
    }
    // 全フレーム最大誤差（角丸 AA 外周および半透明 Overlay 含む <= 2 LSB）
    let full_diff = crate::max_buffer_diff(cpu_fb, gpu_fb)?;
    ensure(
        full_diff <= 2,
        "CPU/GPU 複合 UI シーン全体誤差が 2 LSB を超過しました",
    )
}
