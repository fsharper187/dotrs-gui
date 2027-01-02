//! `v0.4.5` の `PropertyGrid`・`CanvasView`・非同期統合・CPU/GPU 一致テスト群。

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use dotrs_gui::{
    App, AsyncAction, AsyncExecutionPolicy, Button, CanvasPanButtons, CanvasState, CanvasTransform,
    CanvasView, CanvasWheelMode, ColorBgra8, CpuBackend, DecodedCommand, DialogButtons,
    DialogResult, DialogState, DisplayList, MessageBox, MessageBoxKind, PropertyChange,
    PropertyEntry, PropertyGrid, PropertyGridState, PropertyValue, ResourceStore, Rgba8Straight,
    Signal, SizeSpec, Theme, Trigger, Ui, UiCmd, UiFrameOutput, UiMemory, ZOOM_STEPS_PERCENT,
    ZoomScale,
};
#[cfg(feature = "gpu")]
use dotrs_gui::{ColorPicker, ColorPickerState, DialogHost, GpuBackend, GpuBackendConfig};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId};

use crate::{TestCase, TestResult, ensure, ensure_eq};

macro_rules! tc {
    ($f:ident) => {
        (stringify!($f), $f)
    };
}

pub const CASES: &[TestCase] = &[
    tc!(test_property_grid_category_collapse_and_virtual_culling),
    tc!(test_property_grid_splitter_and_all_six_inline_editors),
    tc!(test_zoom_scale_and_cursor_anchored_zoom_invariance),
    tc!(test_canvas_view_wheel_pan_and_strict_clip),
    tc!(test_v045_app_session_modal_confirm_and_async_workflow),
    #[cfg(feature = "gpu")]
    tc!(test_v045_dialog_and_color_picker_cpu_gpu_parity),
    #[cfg(feature = "gpu")]
    tc!(test_v045_property_grid_and_canvas_view_cpu_gpu_parity),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ev {
    Prop(u32),
}
impl UiCmd for Ev {}
fn map_prop(c: PropertyChange) -> Ev {
    Ev::Prop(c.id)
}

const N: KeyMod = KeyMod::NONE;
const L: MouseButton = MouseButton::Left;
fn w0() -> PalWindowId {
    PalWindowId::from_parts(0, 1)
}
fn rgb(r: u8, g: u8, b: u8) -> ColorBgra8 {
    ColorBgra8::from_rgb(r, g, b)
}
fn mvw(w: PalWindowId, x: i32, y: i32) -> PalEvent {
    let (window, x_px, y_px, modifiers) = (w, x, y, N);
    PalEvent::MouseMove {
        window,
        x_px,
        y_px,
        modifiers,
    }
}
fn mv(x: i32, y: i32) -> PalEvent {
    mvw(w0(), x, y)
}
fn mbw(w: PalWindowId, button: MouseButton, down: bool, x: i32, y: i32) -> PalEvent {
    let (window, x_px, y_px, modifiers) = (w, x, y, N);
    if down {
        PalEvent::MouseDown {
            window,
            button,
            x_px,
            y_px,
            modifiers,
        }
    } else {
        PalEvent::MouseUp {
            window,
            button,
            x_px,
            y_px,
            modifiers,
        }
    }
}
fn mb(btn: MouseButton, down: bool, x: i32, y: i32) -> PalEvent {
    mbw(w0(), btn, down, x, y)
}
fn clkw(w: PalWindowId, x: i32, y: i32) -> [PalEvent; 3] {
    [mvw(w, x, y), mbw(w, L, true, x, y), mbw(w, L, false, x, y)]
}
fn clk(x: i32, y: i32) -> [PalEvent; 3] {
    clkw(w0(), x, y)
}
fn wh(x: i32, y: i32, dy: i32, modifiers: KeyMod) -> [PalEvent; 2] {
    let (window, delta_x_q8, delta_y_q8) = (w0(), 0, dy);
    [
        mv(x, y),
        PalEvent::MouseWheel {
            window,
            delta_x_q8,
            delta_y_q8,
            modifiers,
        },
    ]
}
fn kd(window: PalWindowId, key: KeyCode) -> PalEvent {
    PalEvent::KeyDown {
        window,
        key,
        modifiers: N,
        repeat: false,
    }
}
fn rf(
    m: &mut UiMemory,
    w: u32,
    h: u32,
    ev: &[PalEvent],
    ts: u64,
    f: impl FnOnce(&mut Ui<Ev>),
) -> Result<UiFrameOutput<Ev>, &'static str> {
    Ui::try_run_frame(m, w, h, DPI_SCALE_100_Q8_8, Theme::dark(), ev, ts, f).map_err(|_| "UI失敗")
}
fn dl_contains_ascii(dl: &DisplayList, needle: &str) -> bool {
    let target: Vec<u32> = needle.chars().map(|c| c as u32).collect();
    dl.commands().iter().any(|cmd| {
        if let Ok(DecodedCommand::DrawGlyphRun {
            payload_offset,
            glyph_count,
            ..
        }) = cmd.try_decode()
            && let Ok(gs) = dl.try_glyph_run_slice(payload_offset, glyph_count)
        {
            let ids: Vec<u32> = gs.iter().map(|g| g.glyph_id).collect();
            return ids.windows(target.len()).any(|w| w == target.as_slice());
        }
        false
    })
}

fn test_property_grid_category_collapse_and_virtual_culling() -> TestResult {
    let cats = ["CatA", "CatB", "CatC", "CatD"];
    let entries: Vec<_> = (0..124u32)
        .map(|i| {
            let cat = cats
                .get((i as usize) % cats.len())
                .copied()
                .unwrap_or("CatA");
            PropertyEntry::int(i, cat, "Item", i as i64, 0, 500, 1)
        })
        .collect();
    let (pg, prop, mut mem) = (
        Signal::new(PropertyGridState::new()),
        Signal::new(entries),
        UiMemory::new(),
    );
    let mut step = |ev: &[PalEvent], ts: u64| {
        let mut out = None;
        let _ = rf(&mut mem, 320, 240, ev, ts, |u| {
            out = Some(PropertyGrid::new(&pg, &prop).height(180).show(u));
        })?;
        out.ok_or("resp")
    };
    let r0 = step(&[], 1_000)?;
    ensure_eq(r0.total_visible_rows, 128, "全展開行数")?;
    ensure(r0.visible_rendered_rows <= 16, "可視カリング<=16")?;
    let rc = step(&clk(30, 12), 2_000)?;
    ensure(
        rc.toggled_category == Some((String::from("CatA"), true)) && rc.total_visible_rows == 97,
        "カテゴリ折畳",
    )?;
    ensure_eq(step(&clk(30, 12), 3_000)?.total_visible_rows, 128, "再展開")?;
    pg.update(|s| {
        let _ = s.toggle_category("CatB");
    });
    ensure_eq(step(&[], 4_000)?.total_visible_rows, 97, "API折畳")
}

fn test_property_grid_splitter_and_all_six_inline_editors() -> TestResult {
    let entries = vec![
        PropertyEntry::bool(1, "G", "Flag", false),
        PropertyEntry::int(2, "G", "Int", 10, 0, 12, 2),
        PropertyEntry::fixed_point(3, "G", "Fix", -25, 2, -30, 10, 10),
        PropertyEntry::text(4, "G", "Txt", "hi"),
        PropertyEntry::choice(5, "G", "Ch", 0, &["One", "Two", "Three"]),
        PropertyEntry::color(6, "G", "Clr", Rgba8Straight::rgb(0, 0, 0)),
        PropertyEntry::bool(7, "G", "RO", false).read_only(true),
    ];
    let (pg, prop, mut mem) = (
        Signal::new(PropertyGridState::new()),
        Signal::new(entries),
        UiMemory::new(),
    );
    let mut step = |ev: &[PalEvent], ts: u64| {
        let mut r = None;
        let o = rf(&mut mem, 360, 260, ev, ts, |u| {
            r = Some(
                PropertyGrid::new(&pg, &prop)
                    .width(320)
                    .height(240)
                    .on_change(map_prop)
                    .show(u),
            );
        })?;
        Ok::<_, &'static str>((o, r.ok_or("resp")?))
    };
    let (o0, _) = step(&[], 1_000)?;
    ensure(
        dl_contains_ascii(&o0.display_list, "-0.25"),
        "負の固定小数点-0.25",
    )?;
    let (gp, gr) = (pg.generation(), prop.generation());
    let _ = step(&[], 1_500)?;
    ensure(
        pg.generation() == gp && prop.generation() == gr,
        "無操作世代不変",
    )?;

    let _ = step(&[mv(149, 36), mb(L, true, 149, 36)], 2_000)?;
    ensure_eq(
        step(&[mv(20, 36)], 2_500)?.1.splitter_resized,
        Some(64),
        "最小幅クランプ",
    )?;
    let _ = step(&[mb(L, false, 20, 36)], 3_000)?;
    pg.update(|s| s.set_name_column_width_px(148));
    let _ = step(&[], 3_200)?;

    let pv = |i: usize| prop.with(|v| v.get(i).map(|e| e.value.clone()));
    ensure_eq(
        step(&clk(180, 36), 4_000)?.0.emitted_cmds.as_slice(),
        [Ev::Prop(1)].as_slice(),
        "Bool",
    )?;
    let _ = step(&clk(309, 60), 4_500)?;
    ensure_eq(pv(1).and_then(|v| v.as_int()), Some(12), "Intクランプ")?;
    let _ = step(&clk(289, 84), 5_000)?;
    ensure_eq(
        pv(2).and_then(|v| v.as_fixed_raw()),
        Some((-30, 2)),
        "Fixedクランプ",
    )?;
    let _ = step(&clk(180, 108), 5_500)?;
    let _ = step(
        &[
            PalEvent::TextInput {
                window: w0(),
                ch: '!',
            },
            kd(w0(), KeyCode::Enter),
        ],
        6_000,
    )?;
    ensure_eq(
        pv(3).as_ref().and_then(PropertyValue::as_text),
        Some("hi!"),
        "Text確定",
    )?;
    let _ = step(&clk(250, 132), 6_500)?;
    ensure_eq(pv(4).and_then(|v| v.as_choice_index()), Some(1), "Choice")?;
    let _ = step(&clk(160, 156), 7_000)?;
    ensure_eq(
        pv(5).and_then(|v| v.as_color()),
        Some(Rgba8Straight::rgb(96, 96, 96)),
        "Color",
    )?;
    let (oro, _) = step(&clk(180, 180), 7_500)?;
    ensure(oro.emitted_cmds.is_empty(), "read_only拒否")?;
    ensure_eq(
        pv(6).and_then(|v| v.as_bool()),
        Some(false),
        "read_only不変",
    )
}

fn test_zoom_scale_and_cursor_anchored_zoom_invariance() -> TestResult {
    let half = ZoomScale::from_percent(50);
    let third = ZoomScale::try_ratio(300, 900).ok_or("1/3")?;
    ensure_eq((half.numerator(), half.denominator()), (1, 2), "50%->1/2")?;
    ensure_eq(
        (third.numerator(), third.denominator()),
        (1, 3),
        "300/900->1/3",
    )?;
    ensure(
        ZoomScale::try_ratio(0, 10).is_none() && ZoomScale::try_ratio(10, 0).is_none(),
        "0拒否",
    )?;
    ensure(third < half, "有理数Ord")?;
    let mut z = ZoomScale::from_percent(10);
    for &p in ZOOM_STEPS_PERCENT.iter().skip(1) {
        z = z.step_up();
        ensure_eq(z.approx_percent(), p, "step_up")?;
    }
    for &p in ZOOM_STEPS_PERCENT.iter().rev().skip(1) {
        z = z.step_down();
        ensure_eq(z.approx_percent(), p, "step_down")?;
    }
    let mut st = CanvasState::with_zoom(ZoomScale::from_percent(100));
    st.set_pan_px(-47, 83);
    let cursor = (237, 163);
    let anchor = CanvasTransform::new((0, 0), (480, 320), st.zoom(), st.pan_q8())
        .screen_to_canvas_q8(cursor.0, cursor.1);
    for pct in [200u32, 300, 75, 33, 800] {
        let _ = st.zoom_at_screen_point((0, 0), cursor, ZoomScale::from_percent(pct));
        let tr = CanvasTransform::new((0, 0), (480, 320), st.zoom(), st.pan_q8());
        let (sx, sy) = tr.canvas_to_screen_q8(anchor.0, anchor.1);
        let (px, py) = (((sx + 128) >> 8) as i32, ((sy + 128) >> 8) as i32);
        ensure(
            (px - cursor.0).abs() <= 1 && (py - cursor.1).abs() <= 1,
            "カーソル基準不変",
        )?;
        let rt = tr.screen_to_canvas_q8(cursor.0, cursor.1);
        ensure(
            (rt.0 - anchor.0).abs() <= 1024 && (rt.1 - anchor.1).abs() <= 1024,
            "Q8往復",
        )?;
        let b = tr.visible_canvas_bounds_px();
        ensure(b.0 < b.2 && b.1 < b.3, "可視境界")?;
    }
    st.fit_canvas_rect((400, 300), (0, 0, 800, 600), 10);
    ensure(st.zoom() <= ZoomScale::from_percent(50), "fit_canvas_rect")
}

fn test_canvas_view_wheel_pan_and_strict_clip() -> TestResult {
    let (cs, mut mem) = (Signal::new(CanvasState::new()), UiMemory::new());
    let (zc, pc) = (
        CanvasWheelMode::ZoomAtCursor,
        CanvasWheelMode::PanVerticalCtrlZoom,
    );
    let draw = |u: &mut Ui<Ev>, wm: CanvasWheelMode| {
        let b = CanvasView::new(&cs).width(120).height(100);
        b.wheel_mode(wm)
            .pan_buttons(CanvasPanButtons::MiddleOnly)
            .show(u, |ctx| {
                ctx.paint_grid(10, rgb(70, 74, 80), 4, rgb(120, 126, 136));
                ctx.fill_canvas_rect(-500, -500, 2000, 2000, rgb(240, 40, 40));
            })
    };
    let mut run = |ev: &[PalEvent], ts: u64, wm: CanvasWheelMode| {
        let mut out = None;
        let f = rf(&mut mem, 200, 160, ev, ts, |u| out = Some(draw(u, wm)))?;
        Ok::<_, &'static str>((f, out.ok_or("resp")?))
    };
    let _ = run(&[], 1_000, zc)?;
    let _ = run(&wh(60, 50, 256, N), 2_000, zc)?;
    ensure(cs.get().zoom() > ZoomScale::ONE, "ホイール拡大")?;
    let py0 = cs.get().pan_px().1;
    let _ = run(&wh(60, 50, -256, N), 3_000, pc)?;
    ensure(cs.get().pan_px().1 != py0, "通常ホイールパン")?;
    let zb = cs.get().zoom();
    let _ = run(&wh(60, 50, -256, KeyMod::CTRL), 3_500, pc)?;
    ensure(cs.get().zoom() < zb, "Ctrl+ホイール縮小")?;

    let px0 = cs.get().pan_px();
    let _ = run(&[mb(MouseButton::Middle, true, 50, 50)], 4_000, zc)?;
    ensure(cs.get().is_panning(), "中ボタン開始")?;
    let _ = run(&[mv(70, 62)], 4_500, zc)?;
    ensure_eq(cs.get().pan_px(), (px0.0 + 20, px0.1 + 12), "パン移動量")?;
    let _ = run(&[mb(MouseButton::Middle, false, 70, 62)], 5_000, zc)?;
    ensure(!cs.get().is_panning(), "中ボタン終了")?;
    ensure(
        run(&clk(40, 30), 5_500, zc)?.1.clicked_canvas_px.is_some(),
        "左クリック座標",
    )?;

    cs.update(|s| s.set_zoom(ZoomScale::from_percent(10)));
    let (out, _) = run(&[], 6_000, zc)?;
    let mut cpu = CpuBackend::new();
    cpu.try_render(&out.display_list, &ResourceStore::new())
        .map_err(|_| "CPU描画")?;
    let outside = crate::read_pixel_bgra8(cpu.framebuffer_bgra8(), 200 * 4, 150, 120)?;
    ensure_eq(outside, Theme::dark().window_bg, "外周厳密クリップ")
}

fn test_v045_app_session_modal_confirm_and_async_workflow() -> TestResult {
    #[derive(Clone)]
    struct M {
        dlg: Signal<DialogState>,
        cnv: Signal<CanvasState>,
        prop: Signal<Vec<PropertyEntry>>,
        pg: Signal<PropertyGridState>,
        ask: Trigger,
        seen_ask: Signal<u64>,
        act: AsyncAction,
        clicks: Signal<u32>,
    }
    let m = M {
        dlg: Signal::new(DialogState::closed()),
        cnv: Signal::new(CanvasState::with_zoom(ZoomScale::from_percent(200))),
        prop: Signal::new(vec![PropertyEntry::int(1, "G", "K", 50, 0, 100, 1)]),
        pg: Signal::new(PropertyGridState::new()),
        ask: Trigger::new(),
        seen_ask: Signal::new(0),
        act: AsyncAction::new(),
        clicks: Signal::new(0),
    };
    let mut s = App::<_, ()>::new("v045-e2e", 320, 260, m)
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .bind_async(
            |st| &st.act,
            |st| async move {
                st.cnv.update(CanvasState::reset_view);
                st.prop.update(|l| {
                    if let Some(e) = l.first_mut() {
                        let (value, min, max, step) = (0, 0, 100, 1);
                        e.value = PropertyValue::Int {
                            value,
                            min,
                            max,
                            step,
                        };
                    }
                });
                Ok(())
            },
        )
        .try_into_headless_session(|st, ui| {
            let mut seen = st.seen_ask.get();
            if st.ask.try_consume_since(&mut seen) {
                st.seen_ask.set(seen);
                st.dlg.update(DialogState::open);
            }
            let _ = Button::new("Reset", &st.ask)
                .size(SizeSpec::fixed(80, 24))
                .show(ui);
            let r = ui.canvas_view(&st.cnv, 120, 80, |c| {
                c.fill_canvas_rect(0, 0, 32, 32, rgb(64, 156, 255));
            });
            if r.clicked_canvas_px.is_some() {
                st.clicks.update(|c| *c = c.saturating_add(1));
            }
            let _ = PropertyGrid::new(&st.pg, &st.prop).height(64).show(ui);
            let mb = MessageBox::new(&st.dlg, "Reset", "Reset?")
                .kind(MessageBoxKind::Question)
                .buttons(DialogButtons::YesNo)
                .show(ui);
            if mb.result == Some(DialogResult::Yes) {
                let _ = st.act.trigger();
            }
        })
        .map_err(|_| "AppSession")?;
    let w = s.main_window();
    let _ = s.try_tick(1_000).map_err(|_| "t1")?;
    for ev in clkw(w, 40, 12) {
        let _ = s.try_inject_event(ev);
    }
    let _ = s.try_tick(2_000).map_err(|_| "t2")?;
    let _ = s.try_tick(2_500).map_err(|_| "t2b")?;
    ensure(s.model().dlg.get().is_open(), "確認ダイアログ展開")?;
    for ev in clkw(w, 40, 50) {
        let _ = s.try_inject_event(ev);
    }
    let _ = s.try_tick(3_000).map_err(|_| "t3")?;
    ensure_eq(s.model().clicks.get(), 0, "モーダル中Canvas遮断")?;
    let _ = s.try_inject_event(kd(w, KeyCode::Enter));
    let _ = s.try_tick(4_000).map_err(|_| "t4")?;
    let _ = s.try_tick(5_000).map_err(|_| "t5")?;
    let (z_now, v_now) = (
        s.model().cnv.get().zoom(),
        s.model()
            .prop
            .with(|v| v.first().and_then(|e| e.value.as_int())),
    );
    ensure_eq((z_now, v_now), (ZoomScale::ONE, Some(0)), "リセット後状態")
}

#[cfg(feature = "gpu")]
fn check_cpu_gpu_parity(dl: &DisplayList, msg: &'static str) -> TestResult {
    let (res, mut cpu, mut gfb) = (ResourceStore::new(), CpuBackend::new(), Vec::new());
    let mut gpu = GpuBackend::try_create(GpuBackendConfig::new()).map_err(|_| "GPU初期化")?;
    cpu.try_render(dl, &res).map_err(|_| "CPU描画")?;
    gpu.try_render_offscreen_bgra8(512, 384, dl, &res, Theme::dark().window_bg, &mut gfb)
        .map_err(|_| "GPU描画")?;
    ensure(
        crate::max_buffer_diff(cpu.framebuffer_bgra8(), &gfb)? <= 2,
        msg,
    )
}

#[cfg(feature = "gpu")]
fn test_v045_dialog_and_color_picker_cpu_gpu_parity() -> TestResult {
    let clr = Signal::new(ColorPickerState::new(Rgba8Straight::rgba(
        64, 156, 255, 192,
    )));
    let dlg = Signal::new(DialogState::open_default());
    let mut mem = UiMemory::new();
    let out = rf(&mut mem, 512, 384, &[], 1_000, |u| {
        let _ = ColorPicker::new(&clr).show(u);
        let d = DialogHost::new(&dlg, "Parity Dialog")
            .kind(MessageBoxKind::Warning)
            .buttons(DialogButtons::OkCancel)
            .width(240)
            .min_height(128);
        let _ = d.show(u, |bui| {
            let r = bui.avail_rect();
            bui.paint(|p| p.fill_rect(r, rgb(48, 56, 72)));
        });
    })?;
    check_cpu_gpu_parity(&out.display_list, "Dialog/ColorPicker CPU-GPU一致")
}

#[cfg(feature = "gpu")]
fn test_v045_property_grid_and_canvas_view_cpu_gpu_parity() -> TestResult {
    let entries = vec![
        PropertyEntry::bool(1, "General", "Snap", true),
        PropertyEntry::int(2, "General", "Step", 8, 0, 64, 1),
        PropertyEntry::fixed_point(3, "General", "Bias", -25, 2, -500, 500, 5),
        PropertyEntry::text(4, "Style", "Tag", "Demo"),
        PropertyEntry::choice(5, "Style", "Mode", 0, &["A", "B"]),
        PropertyEntry::color(6, "Style", "Fill", Rgba8Straight::rgba(64, 156, 255, 180)),
    ];
    let (pg, prop) = (Signal::new(PropertyGridState::new()), Signal::new(entries));
    let cs = Signal::new(CanvasState::with_zoom(ZoomScale::from_percent(150)));
    let mut mem = UiMemory::new();
    let out = rf(&mut mem, 512, 384, &[], 1_000, |u| {
        u.dock_left(240, |ui| {
            let _ = PropertyGrid::new(&pg, &prop).height(320).show(ui);
        });
        u.dock_fill(|ui| {
            let _ = CanvasView::new(&cs).width(260).height(320).show(ui, |c| {
                let (c1, c2) = (rgb(92, 98, 108), rgb(54, 58, 66));
                c.paint_checkerboard_canvas_rect(0, 0, 120, 90, 8, c1, c2);
                c.paint_grid(16, rgb(64, 72, 84), 4, rgb(100, 112, 128));
                c.paint_origin_axes(rgb(220, 70, 70), rgb(70, 220, 90));
                c.paint_crosshair((80, 60), ColorBgra8::WHITE);
                c.fill_canvas_rect(20, 20, 48, 32, rgb(64, 156, 255));
            });
        });
    })?;
    check_cpu_gpu_parity(&out.display_list, "PropertyGrid/CanvasView CPU-GPU一致")
}
