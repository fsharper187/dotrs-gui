//! `v0.4.5` 全 31 公開シンボルと主要メソッド・ショートハンドの非リンク境界証明プローブ。

use alloc::vec;
use core::hint::black_box;

use dotrs_gui::{
    CanvasPaintCtx, CanvasPanButtons, CanvasState, CanvasTransform, CanvasView, CanvasViewResponse,
    CanvasWheelMode, ColorBgra8, ColorDragPart, ColorPicker, ColorPickerResponse, ColorPickerState,
    CpuBackend, DEFAULT_COLOR_SWATCHES, DialogButtons, DialogHost, DialogHostResponse,
    DialogResult, DialogState, HexAlphaOrder, HsvaInt, MessageBox, MessageBoxKind,
    MessageBoxResponse, PropertyChange, PropertyEntry, PropertyGrid, PropertyGridResponse,
    PropertyGridState, PropertyValue, ResourceStore, Rgba8Straight, Signal, Theme, Ui, UiCmd,
    UiMemory, ZOOM_STEPS_PERCENT, ZoomScale,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, GuiPal, WindowDescriptor, WindowVisibility};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProbeCmd {
    Dlg(DialogResult),
    Clr(Rgba8Straight),
    Zoom(ZoomScale),
    Click((i32, i32)),
    Prop,
}

impl UiCmd for ProbeCmd {}

fn map_prop(_chg: PropertyChange) -> ProbeCmd {
    ProbeCmd::Prop
}

fn probe_pure_integer_apis() -> u64 {
    let mut acc = 0u64;
    let c0 = black_box(Rgba8Straight::rgba(64, 156, 255, 180));
    let pm = black_box(c0.to_premul_bgra8());
    let back = black_box(Rgba8Straight::from_premul_bgra8(pm));
    let mut rgb_buf = [0u8; 7];
    let mut argb_buf = [0u8; 9];
    acc = acc.wrapping_add(black_box(back.write_hex_rgb(&mut rgb_buf).len() as u64));
    acc = acc.wrapping_add(black_box(back.write_hex_argb(&mut argb_buf).len() as u64));
    if let Some(p) = black_box(Rgba8Straight::try_parse_hex("#80409CFF")) {
        acc = acc.wrapping_add(p.r as u64);
    }
    if let Some(p) = black_box(Rgba8Straight::try_parse_hex_with_order(
        "#409CFF80",
        HexAlphaOrder::Rgba,
    )) {
        acc = acc.wrapping_add(p.a as u64);
    }
    let hsv = black_box(HsvaInt::from_rgba(c0));
    acc = acc.wrapping_add(black_box(hsv.to_rgba().b as u64));
    if let Some(sw) = black_box(DEFAULT_COLOR_SWATCHES.first()) {
        acc = acc.wrapping_add(sw.a as u64);
    }
    acc = acc.wrapping_add(black_box(ColorDragPart::SvField as u64));
    let z0 = black_box(ZoomScale::from_percent(100));
    let z1 = black_box(ZoomScale::try_ratio(300, 900).unwrap_or(z0));
    acc = acc
        .wrapping_add(black_box(z1.step_up().approx_percent() as u64))
        .wrapping_add(black_box(z1.step_down().approx_percent() as u64))
        .wrapping_add(black_box(ZOOM_STEPS_PERCENT.len() as u64));
    let mut cs = CanvasState::with_zoom(z0);
    let _ = black_box(cs.zoom_at_screen_point((0, 0), (120, 90), z1.step_up()));
    cs.fit_canvas_rect((320, 240), (0, 0, 640, 480), 8);
    let tr = CanvasTransform::new((0, 0), (320, 240), cs.zoom(), cs.pan_q8());
    let (sx, sy) = black_box(tr.canvas_to_screen_px(16, 16));
    acc = acc.wrapping_add((sx ^ sy) as u64);
    let _ = black_box(CanvasWheelMode::ZoomAtCursor);
    let _ = black_box(CanvasPanButtons::MiddleOnly);
    let _ = black_box(DialogButtons::YesNoCancel.button_count());
    let _ = black_box(DialogResult::Ok.is_affirmative());
    let _ = black_box(MessageBoxKind::Warning);
    acc
}

/// `v0.4.5` の全 31 公開シンボルと 1 フレーム描画を `black_box` 経由で実行します。
pub fn run_probe_v045() -> u64 {
    let mut acc = probe_pure_integer_apis();
    let dlg_sig = Signal::new(DialogState::open_default());
    let msg_sig = Signal::new(DialogState::closed());
    let clr_sig = Signal::new(ColorPickerState::default());
    let cnv_sig = Signal::new(CanvasState::new());
    let mut pgs = PropertyGridState::new();
    let _ = black_box(pgs.toggle_category("Appearance"));
    let _ = black_box(pgs.toggle_category("Appearance"));
    let pg_sig = Signal::new(pgs);
    let entries = vec![
        PropertyEntry::bool(1, "General", "Visible", true),
        PropertyEntry::int(2, "General", "Count", 10, 0, 100, 1),
        PropertyEntry::fixed_point(3, "General", "Offset", -25, 2, -500, 500, 5),
        PropertyEntry::text(4, "Appearance", "Title", "v045"),
        PropertyEntry::choice(5, "Appearance", "Mode", 0, &["A", "B"]),
        PropertyEntry::color(6, "Appearance", "Tint", Rgba8Straight::rgb(64, 156, 255)),
    ];
    let _ = black_box(matches!(
        entries.first().map(|e| &e.value),
        Some(PropertyValue::Bool(_))
    ));
    let prop_sig = Signal::new(entries.clone());

    let mut mem = UiMemory::new();
    let frame = Ui::<ProbeCmd>::try_run_frame(
        &mut mem,
        320,
        240,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        45_000,
        |ui| {
            let cv1: CanvasViewResponse =
                ui.canvas_view(&cnv_sig, 160, 120, |ctx: &mut CanvasPaintCtx<'_, '_>| {
                    ctx.paint_checkerboard_canvas_rect(
                        0,
                        0,
                        64,
                        48,
                        8,
                        ColorBgra8::from_rgb(72, 72, 72),
                        ColorBgra8::from_rgb(48, 48, 48),
                    );
                    ctx.paint_grid(
                        16,
                        ColorBgra8::from_rgb(56, 60, 68),
                        4,
                        ColorBgra8::from_rgb(80, 88, 100),
                    );
                    ctx.paint_origin_axes(
                        ColorBgra8::from_rgb(200, 70, 70),
                        ColorBgra8::from_rgb(70, 200, 70),
                    );
                    ctx.fill_canvas_rect(8, 8, 24, 16, ColorBgra8::from_rgb(64, 156, 255));
                    ctx.paint_crosshair((40, 40), ColorBgra8::WHITE);
                });
            let cv2: CanvasViewResponse = CanvasView::new(&cnv_sig)
                .width(80)
                .height(60)
                .wheel_mode(CanvasWheelMode::PanVerticalCtrlZoom)
                .pan_buttons(CanvasPanButtons::MiddleOrPrimary)
                .on_zoom_change(ProbeCmd::Zoom)
                .on_canvas_click(ProbeCmd::Click)
                .show(ui, |ctx| {
                    ctx.fill_canvas_rect(0, 0, 16, 16, ColorBgra8::WHITE);
                });
            let cp1: ColorPickerResponse = ui.color_picker(&clr_sig);
            let cp2: ColorPickerResponse = ColorPicker::new(&clr_sig)
                .width(160)
                .sv_height(72)
                .on_change(ProbeCmd::Clr)
                .show(ui);
            let pg1: PropertyGridResponse = ui.property_grid(&pg_sig, &prop_sig, 96);
            let pg2: PropertyGridResponse = ui.property_grid_slice(&pg_sig, &entries, 64);
            let pg3: PropertyGridResponse = PropertyGrid::new(&pg_sig, &prop_sig)
                .height(64)
                .on_change(map_prop)
                .show(ui);
            let mb: MessageBoxResponse = ui.message_box(
                &msg_sig,
                "Msg",
                "Info",
                MessageBoxKind::Info,
                DialogButtons::Ok,
            );
            let mb2: MessageBoxResponse = MessageBox::new(&msg_sig, "W", "Body")
                .kind(MessageBoxKind::Warning)
                .buttons(DialogButtons::YesNo)
                .show(ui);
            let dh1: DialogHostResponse =
                ui.dialog_host(&dlg_sig, "Dlg", DialogButtons::OkCancel, |_| {});
            let dh2: DialogHostResponse = DialogHost::new(&dlg_sig, "D2")
                .on_result(ProbeCmd::Dlg)
                .show(ui, |_| {});
            acc = acc
                .wrapping_add(black_box(cv1.hovered as u64 + cv2.panned as u64))
                .wrapping_add(black_box(cp1.changed as u64 + cp2.hex_committed as u64))
                .wrapping_add(black_box(
                    (pg1.total_visible_rows + pg2.visible_rendered_rows + pg3.total_visible_rows)
                        as u64,
                ))
                .wrapping_add(black_box(
                    (mb.is_open as u64)
                        + (mb2.confirmed as u64)
                        + (dh1.is_open as u64)
                        + (dh2.backdrop_clicked as u64),
                ));
        },
    );

    if let Ok(out) = frame {
        let dl = &out.display_list;
        acc = acc.wrapping_add(black_box(dl.commands().len() as u64));
        let mut pal = GuiPal::create_headless(DPI_SCALE_100_Q8_8);
        let desc =
            WindowDescriptor::new("p45-cpu", 320, 240).with_visibility(WindowVisibility::Hidden);
        if let Ok(win) = pal.try_create_window(&desc) {
            let mut cpu = CpuBackend::new();
            let res = ResourceStore::new();
            if let Ok(st) = cpu.try_present_to_pal(&mut pal, win, dl, &res) {
                acc = acc.wrapping_add(black_box(st.dirty_tiles as u64));
            }
            if let Ok(px) = pal.try_read_headless_pixels(win) {
                for ch in px.chunks_exact(64) {
                    if let Some(&b) = ch.first() {
                        acc = acc.wrapping_mul(1_099_511_628_211).wrapping_add(b as u64);
                    }
                }
            }
        }
    }
    black_box(acc)
}
