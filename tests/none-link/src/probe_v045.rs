//! `v0.4.5` Phase D（UEFI GOP 実描画 E2E）および Phase E（FPU ゼロ証明）プローブ。

use alloc::vec;
use core::hint::black_box;

use dotrs_gui::{
    CanvasState, CanvasTransform, ColorBgra8, ColorPicker, ColorPickerState, CpuBackend,
    DEFAULT_COLOR_SWATCHES, DialogButtons, DialogHost, DialogState, DisplayList, GuiRenderer,
    HsvaInt, MessageBox, MessageBoxKind, PropertyEntry, PropertyGrid, PropertyGridState,
    ResourceStore, Rgba8Straight, Signal, Theme, Ui, UiMemory, ZOOM_STEPS_PERCENT, ZoomScale,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, DirtyRectPx, GuiPal, PalWindowId};

fn build_v045_composite_dl(
    width_px: u32,
    height_px: u32,
    open_dialog: bool,
) -> Result<DisplayList, &'static str> {
    let entries = vec![
        PropertyEntry::bool(1, "General", "Snap", true),
        PropertyEntry::int(2, "General", "Steps", 12, 0, 100, 1),
        PropertyEntry::fixed_point(3, "General", "Bias", -25, 2, -500, 500, 5),
        PropertyEntry::text(4, "Style", "Name", "Layer"),
        PropertyEntry::choice(5, "Style", "Blend", 1, &["Norm", "Add"]),
        PropertyEntry::color(6, "Style", "Tint", Rgba8Straight::rgba(64, 156, 255, 200)),
    ];
    let mut pg_state = PropertyGridState::with_name_column_width(72);
    let _ = black_box(pg_state.toggle_category("Style"));
    let _ = black_box(pg_state.toggle_category("Style"));
    let pg_sig = Signal::new(pg_state);
    let prop_sig = Signal::new(entries);
    let clr_sig = Signal::new(ColorPickerState::new(Rgba8Straight::rgba(
        64, 156, 255, 192,
    )));
    let mut cstate = CanvasState::with_zoom(ZoomScale::from_percent(150));
    cstate.fit_canvas_rect((width_px / 2, height_px / 2), (0, 0, 96, 64), 4);
    let cnv_sig = Signal::new(cstate);
    let dlg_sig = Signal::new(if open_dialog {
        DialogState::open_default()
    } else {
        DialogState::closed()
    });
    let msg_sig = Signal::new(DialogState::closed());

    let mut mem = UiMemory::new();
    let out = Ui::<()>::try_run_frame(
        &mut mem,
        width_px,
        height_px,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        45_000,
        |ui| {
            let half_w = (width_px / 2).max(64);
            let top_h = (height_px / 2).max(64);
            ui.dock_left(half_w as i32, |ui| {
                ui.dock_top(top_h as i32, |ui| {
                    let _ = ui.canvas_view(&cnv_sig, half_w, top_h, |ctx| {
                        ctx.paint_checkerboard_canvas_rect(
                            0,
                            0,
                            96,
                            64,
                            8,
                            ColorBgra8::from_rgb(90, 96, 108),
                            ColorBgra8::from_rgb(52, 56, 64),
                        );
                        ctx.paint_grid(
                            16,
                            ColorBgra8::from_rgb(64, 72, 84),
                            4,
                            ColorBgra8::from_rgb(96, 108, 128),
                        );
                        ctx.paint_origin_axes(
                            ColorBgra8::from_rgb(220, 70, 70),
                            ColorBgra8::from_rgb(70, 220, 90),
                        );
                        ctx.fill_canvas_rect(12, 12, 32, 24, ColorBgra8::from_rgb(64, 156, 255));
                        ctx.paint_crosshair((32, 24), ColorBgra8::WHITE);
                    });
                });
                ui.dock_fill(|ui| {
                    let _ = PropertyGrid::new(&pg_sig, &prop_sig)
                        .height(height_px.saturating_sub(top_h))
                        .show(ui);
                });
            });
            ui.dock_fill(|ui| {
                let _ = ColorPicker::new(&clr_sig)
                    .width(width_px.saturating_sub(half_w).max(120))
                    .sv_height(72)
                    .show(ui);
            });
            let _ = MessageBox::new(&msg_sig, "Info", "Ready")
                .kind(MessageBoxKind::Info)
                .buttons(DialogButtons::Ok)
                .show(ui);
            let _ = DialogHost::new(&dlg_sig, "v0.4.5 Confirm")
                .kind(MessageBoxKind::Warning)
                .buttons(DialogButtons::OkCancel)
                .width(width_px.saturating_sub(48).min(240).max(100))
                .min_height(height_px.saturating_sub(48).min(128).max(80))
                .show(ui, |bui| {
                    let r = bui.avail_rect();
                    bui.paint(|p| {
                        p.fill_rect(r, ColorBgra8::from_rgb(44, 52, 68));
                    });
                });
        },
    )
    .map_err(|_| "v045 composite frame failed")?;

    if out.display_list.commands().is_empty() {
        return Err("v045 dl empty");
    }
    Ok(out.display_list)
}

/// Phase E（Bare-Metal）で全整数アルゴリズムと全 4 系統描画経路を保持します。
pub fn retain_v045_symbols_no_fpu() -> u64 {
    let mut acc = 0u64;
    let rgba = black_box(Rgba8Straight::rgba(64, 156, 255, 128));
    let pm = black_box(rgba.to_premul_bgra8());
    let back = black_box(Rgba8Straight::from_premul_bgra8(pm));
    let hsv = black_box(HsvaInt::from_rgba(back));
    acc = acc.wrapping_add(black_box(hsv.to_rgba().r as u64));
    if let Some(parsed) = black_box(Rgba8Straight::try_parse_hex("#80409CFF")) {
        acc = acc.wrapping_add(parsed.g as u64);
    }
    if let Some(sw) = black_box(DEFAULT_COLOR_SWATCHES.get(4)) {
        acc = acc.wrapping_add(sw.r as u64);
    }

    let z_a = black_box(ZoomScale::try_ratio(300, 900).unwrap_or(ZoomScale::ONE));
    let z_b = black_box(ZoomScale::from_percent(100));
    let z_up = black_box(z_a.step_up());
    let z_dn = black_box(z_b.step_down());
    acc = acc
        .wrapping_add(black_box(z_up.approx_percent() as u64))
        .wrapping_add(black_box(z_dn.approx_percent() as u64))
        .wrapping_add(black_box(ZOOM_STEPS_PERCENT.len() as u64));

    let mut cstate = CanvasState::with_zoom(z_b);
    let _ = black_box(cstate.zoom_at_screen_point((0, 0), (111, 77), z_up));
    cstate.fit_canvas_rect((320, 240), (0, 0, 640, 480), 8);
    let tr = CanvasTransform::new((0, 0), (320, 240), cstate.zoom(), cstate.pan_q8());
    let q = black_box(tr.canvas_to_screen_q8(2560, 1280));
    let _ = black_box(tr.screen_to_canvas_q8((q.0 >> 8) as i32, (q.1 >> 8) as i32));
    let b = black_box(tr.visible_canvas_bounds_px());
    acc = acc.wrapping_add((b.0 ^ b.1 ^ b.2 ^ b.3) as u64);

    if let Ok(dl) = build_v045_composite_dl(320, 240, true) {
        let mut cpu = CpuBackend::new();
        let res = ResourceStore::new();
        if cpu.try_render(&dl, &res).is_ok() {
            for ch in cpu.framebuffer_bgra8().chunks_exact(256) {
                if let Some(&v) = ch.first() {
                    acc = acc.wrapping_add(v as u64);
                }
            }
        }
        acc = acc.wrapping_add(dl.commands().len() as u64);
    }
    black_box(acc)
}

fn sample_pixel_u32(fb: &[u8], stride: u32, x: u32, y: u32) -> Option<u32> {
    let off = (y as usize)
        .checked_mul(stride as usize)?
        .checked_add((x as usize).checked_mul(4)?)?;
    let s = fb.get(off..off.checked_add(4)?)?;
    match s {
        &[b, g, r, a] => Some(u32::from_le_bytes([b, g, r, a])),
        _ => None,
    }
}

/// Phase D（UEFI GOP 実機）で `v0.4.5` 複合シーンを描画・サンプリング検証・提示します。
pub fn render_v045_uefi_gop_scene(
    pal: &mut GuiPal,
    win: PalWindowId,
    renderer: &mut GuiRenderer,
    resources: &ResourceStore,
    width_px: u32,
    height_px: u32,
) -> Result<(), &'static str> {
    let dl = build_v045_composite_dl(width_px, height_px, true)?;
    let clear = Theme::dark().window_bg;
    let clear_u32 = clear.to_u32_le();
    let _ = renderer
        .try_render_window(pal, win, &dl, resources, clear)
        .map_err(|_| "v045 uefi render failed")?;
    let mut cpu = CpuBackend::new();
    cpu.try_render(&dl, resources)
        .map_err(|_| "v045 uefi cpu render failed")?;
    let fb = cpu.framebuffer_bgra8();
    let stride = width_px.saturating_mul(4);
    let pts = [
        (width_px / 8, height_px / 8),
        (width_px / 2, height_px / 2),
        (width_px * 3 / 4, height_px / 4),
        (width_px / 2, height_px / 2 + height_px / 8),
    ];
    let mut non_clear = 0usize;
    let mut first_col: Option<u32> = None;
    let mut varied = false;
    for (x, y) in pts {
        if let Some(px) = sample_pixel_u32(fb, stride, x, y) {
            if px != clear_u32 {
                non_clear += 1;
            }
            match first_col {
                Some(prev) if prev != px => varied = true,
                None => first_col = Some(px),
                _ => {}
            }
        }
    }
    if non_clear < 2 || !varied {
        return Err("v045 uefi framebuffer uniform");
    }
    let dirty = [DirtyRectPx::new(0, 0, width_px, height_px)];
    let _ = pal
        .try_present_dirty_rects(win, fb, width_px, height_px, stride, &dirty)
        .map_err(|_| "v045 uefi dirty present failed")?;
    Ok(())
}
