//! `v1.1.0` Phase D（UEFI GOP）＆ Phase E（Bare-Metal / `+soft-float`）プローブ。

use alloc::string::String;
use alloc::vec;
use core::hint::black_box;

use dotrs_gui::{
    App, CanvasState, CanvasView, CaptionButtonMask, CaptureTriggerKind, CapturedFrame, ColorBgra8,
    DockStyle, FrameCaptureInfo, GuiRenderer, ImePreeditState, Insets, Margin, Padding, Panel,
    ResourceStore, Signal, SizeSpec, TabControl, TabItem, TextArea, TextBox, TextDoc, Theme,
    TitleBar, Ui, UiMemory, WindowFrame, WindowFrameStyle, WindowOptions,
};
use dotrs_gui_pal::{
    CursorIcon, DPI_SCALE_100_Q8_8, FileDropQuota, GuiPal, KeyCode, KeyMod, PalEvent, PalWindowId,
    ScreenPointPx, ScreenRectPx, WindowChromeMode, WindowState,
};

#[cfg(feature = "gpu")]
use dotrs_gui::{
    CompositorGpuSurface, ExportedGpuFrame, GPU_FRAME_EXPORT_RING_SLOTS, GpuFrameExportRing,
};

pub fn run_v110_uefi_gop_scene(
    pal: &mut GuiPal,
    main_win: PalWindowId,
    renderer: &mut GuiRenderer,
    resources: &ResourceStore,
    width_px: u32,
    height_px: u32,
) -> Result<u64, &'static str> {
    let mut mem = UiMemory::new();
    let tb_sig = Signal::new(String::from("dotrs"));
    let doc = TextDoc::from_text("os");
    let cnv_sig = Signal::new(CanvasState::new());
    let tab_sig = Signal::new(0usize);
    let tabs = [TabItem::new(1, "Main")];
    let ime_ev = [PalEvent::ImePreedit {
        window: main_win,
        text: String::from("かな"),
        target_byte_range: Some((0, 6)),
        cursor_byte: 6,
    }];
    let out = Ui::<()>::try_run_frame_with_resources(
        &mut mem,
        width_px,
        height_px,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &ime_ev,
        1_000,
        Some(resources),
        |ui| {
            let _ = WindowFrame::new("dotrs-os")
                .style(WindowFrameStyle::Minimal)
                .buttons(CaptionButtonMask::ALL)
                .show(ui, |ui| {
                    ui.pad(Padding::ltrb(4, 4, 4, 4), |ui| {
                        ui.dock(DockStyle::Top(22), Margin::ZERO, |ui| {
                            let _ = TitleBar::new("tb", "v1.1.0").show(ui);
                        });
                        ui.dock(DockStyle::Left(96), Margin::only_right(4), |ui| {
                            let _ = Panel::new().padding_insets(Insets::all(4)).show(ui, |ui| {
                                let _ = TextBox::new(&tb_sig).show(ui);
                                let _ = TextArea::new(&doc).accepts_tab(true).show(ui);
                            });
                        });
                        ui.dock(DockStyle::Fill, Margin::ZERO, |ui| {
                            let _ = TabControl::new(&tab_sig, &tabs)
                                .cross_window_group("os")
                                .show(ui, "tc", |_, ui| {
                                    let _ = CanvasView::new(&cnv_sig).size(SizeSpec::FILL).show(
                                        ui,
                                        |c| {
                                            c.fill_canvas_rect(0, 0, 16, 16, ColorBgra8::WHITE);
                                        },
                                    );
                                });
                        });
                    });
                });
        },
    )
    .map_err(|_| "v110 uefi frame failed")?;
    let _ = renderer
        .try_render_window(
            pal,
            main_win,
            &out.display_list,
            resources,
            ColorBgra8::from_rgb(18, 24, 38),
        )
        .map_err(|_| "v110 uefi render failed")?;
    let mut acc = out.display_list.commands().len() as u64;
    let info = FrameCaptureInfo {
        window_id: main_win,
        frame_seq: 1,
        pts_micros: 16_000,
        width_px: 8,
        height_px: 8,
        dirty_tile_count: 1,
        dropped_frames_delta: 0,
    };
    let buf = vec![0x66u8; 8 * 8 * 4];
    let frame = CapturedFrame::try_from_strided_bgra8(info, 32, CaptureTriggerKind::OneShot, &buf)
        .map_err(|_| "v110 frame wrap failed")?;
    let crop = frame
        .try_crop_rect(2, 2, 4, 4)
        .map_err(|_| "v110 crop failed")?;
    acc = acc.wrapping_add(crop.width_px() as u64);
    Ok(black_box(acc))
}

pub fn run_v110_bare_metal_probe(seed: u32) -> Result<u64, &'static str> {
    let mut acc = seed as u64;
    let pt = black_box(ScreenPointPx::new(5, 6));
    let r = black_box(ScreenRectPx::new(0, 0, 32, 32));
    if r.contains(pt) {
        acc = acc.wrapping_add(1);
    }
    let _ = black_box(FileDropQuota::DEFAULT);
    let _ = black_box(CursorIcon::Hidden);
    let _ = black_box(WindowChromeMode::Frameless);
    let _ = black_box(WindowState::Fullscreen);
    let _ = black_box(KeyCode::Numpad0);
    let _ = black_box(KeyMod::NONE);
    let _ = black_box(ImePreeditState::default());
    let _ = black_box(WindowOptions::new("bm", 128, 96));
    let _ = black_box(Insets::from((2, 4)));

    #[cfg(feature = "gpu")]
    {
        let _ring = black_box(GpuFrameExportRing::new());
        let _slots = black_box(GPU_FRAME_EXPORT_RING_SLOTS);
        let _ef_sz = black_box(core::mem::size_of::<ExportedGpuFrame>());
        let _surf_fn = black_box(CompositorGpuSurface::try_submit_display_list);
    }

    if black_box(seed) == u32::MAX {
        let _ = black_box(
            App::<u32, ()>::new("bm-m", 64, 64, 0).try_into_multi_headless_session(|_m, _w, _u| {}),
        );
    }
    Ok(black_box(acc))
}
