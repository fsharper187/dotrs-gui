//! `v1.1.0` 全新規公開 API の実体リンク・非リンク境界証明プローブです。

use alloc::string::String;
use alloc::vec;
use core::hint::black_box;

use dotrs_gui::{
    App, CanvasState, CanvasView, CaptionButtonMask, CaptionButtons, CaptureTriggerKind,
    CapturedFrame, ColorBgra8, ColorPicker, ColorPickerState, DockStyle, FrameCaptureInfo,
    GuiResult, ImePreeditState, Insets, Margin, MultiWindowSession, Padding, Panel, PropertyEntry,
    PropertyGrid, PropertyGridState, Signal, SizeSpec, TabControl, TabExternalDropEvent, TabItem,
    TabTearOffEvent, TextArea, TextBox, TextDoc, Theme, TitleBar, Ui, UiMemory, WindowFrame,
    WindowFrameStyle, WindowOptions,
};
use dotrs_gui_pal::{
    CursorIcon, DPI_SCALE_100_Q8_8, FileDropQuota, KeyCode, KeyMod, PalEvent, PalWindowId,
    ScreenPointPx, ScreenRectPx, WindowChromeMode, WindowState,
};

#[cfg(feature = "gpu")]
use dotrs_gui::{
    CompositorGpuSurface, ExportedGpuFrame, GPU_FRAME_EXPORT_RING_SLOTS, GpuFrameExportRing,
};

pub fn run_v110_full_api_probe(seed: u32) -> GuiResult<u64> {
    let mut acc = seed as u64;
    let pt = black_box(ScreenPointPx::new(10, 20).offset(2, 3));
    let rect = black_box(ScreenRectPx::new(0, 0, 100, 100));
    if rect.contains(pt) {
        acc = acc.wrapping_add(1);
    }
    let _quota = black_box(FileDropQuota::DEFAULT);
    let _quota_mm = black_box(FileDropQuota::MULTIMEDIA);
    let _icon = black_box(CursorIcon::Hidden);
    let _mode = black_box(WindowChromeMode::Frameless);
    let _state = black_box(WindowState::Fullscreen);
    let _k = black_box(KeyCode::Numpad5);
    let _insets = black_box(Insets::from((4, 6, 8, 10)));
    let _pad: Padding = black_box(Padding::all(8));
    let _mgn: Margin = black_box(Margin::xy(4, 2));
    let _opts = black_box(
        WindowOptions::new("v110", 320, 240)
            .with_chrome_mode(WindowChromeMode::Frameless)
            .with_resizable(true)
            .with_background_drag_move(true)
            .with_alt_enter_fullscreen(true)
            .with_file_drop_quota(FileDropQuota::MULTIMEDIA),
    );
    let _pre = black_box(ImePreeditState::default());
    let _ev_state = black_box(PalEvent::WindowStateChanged {
        window: PalWindowId::from_parts(0, 0),
        state: WindowState::Normal,
    });
    let _ev_drop = black_box(PalEvent::FilesDropped {
        window: PalWindowId::from_parts(0, 0),
        paths: vec![String::from("a.png")],
        x_px: 10,
        y_px: 10,
    });
    let _ev_ime = black_box(PalEvent::ImePreedit {
        window: PalWindowId::from_parts(0, 0),
        text: String::from("あ"),
        target_byte_range: Some((0, 3)),
        cursor_byte: 3,
    });
    let _tear_sz = black_box(core::mem::size_of::<TabTearOffEvent>());
    let _drop_sz = black_box(core::mem::size_of::<TabExternalDropEvent>());
    let _multi_sz = black_box(core::mem::size_of::<MultiWindowSession<u32, ()>>());

    let tb_sig = Signal::new(String::from("abc"));
    let doc = TextDoc::from_text("hello");
    let cnv_sig = Signal::new(CanvasState::new());
    let clr_sig = Signal::new(ColorPickerState::default());
    let pg_sig = Signal::new(PropertyGridState::new());
    let entries = Signal::new(vec![PropertyEntry::bool(1, "G", "B", true)]);
    let tab_sig = Signal::new(0usize);
    let tabs = [TabItem::new(1, "T1")];
    let mut mem = UiMemory::new();
    let out = Ui::<()>::try_run_frame(
        &mut mem,
        320,
        240,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[PalEvent::KeyDown {
            window: PalWindowId::from_parts(0, 0),
            key: KeyCode::Minus,
            modifiers: KeyMod::NONE,
            repeat: false,
        }],
        1_000,
        |ui| {
            let _ = WindowFrame::new("v110")
                .style(WindowFrameStyle::OsDefault)
                .buttons(CaptionButtonMask::ALL)
                .show(ui, |ui| {
                    ui.pad(Padding::ltrb(4, 4, 4, 4), |ui| {
                        ui.dock(DockStyle::Top(24), Margin::ZERO, |ui| {
                            let _ = TitleBar::new("tb", "sub").show(ui);
                        });
                        ui.dock(DockStyle::Bottom(24), Margin::ZERO, |ui| {
                            let _ = CaptionButtons::new("cb").show(ui);
                        });
                        ui.dock(DockStyle::Left(80), Margin::only_right(4), |ui| {
                            let _ = Panel::new().padding_insets((4, 2, 4, 2)).show(ui, |ui| {
                                let _ = TextBox::new(&tb_sig).show(ui);
                                let _ = TextArea::new(&doc).accepts_tab(true).show(ui);
                            });
                        });
                        ui.dock(DockStyle::Right(80), Margin::ZERO, |ui| {
                            let _ = PropertyGrid::new(&pg_sig, &entries)
                                .size(SizeSpec::FILL)
                                .show(ui);
                        });
                        ui.dock(DockStyle::Fill, Margin::ZERO, |ui| {
                            let _ = TabControl::new(&tab_sig, &tabs)
                                .cross_window_group("g")
                                .show(ui, "tc", |_, ui| {
                                    let _ = CanvasView::new(&cnv_sig).size(SizeSpec::FILL).show(
                                        ui,
                                        |c| {
                                            c.fill_canvas_rect(0, 0, 8, 8, ColorBgra8::WHITE);
                                        },
                                    );
                                    let _ =
                                        ColorPicker::new(&clr_sig).size(SizeSpec::FILL).show(ui);
                                });
                        });
                    });
                });
        },
    )?;
    acc = acc.wrapping_add(out.display_list.commands().len() as u64);

    let info = FrameCaptureInfo {
        window_id: PalWindowId::from_parts(0, 0),
        frame_seq: 1,
        pts_micros: 16_000,
        width_px: 8,
        height_px: 8,
        dirty_tile_count: 1,
        dropped_frames_delta: 0,
    };
    let buf = vec![0x77u8; 8 * 8 * 4];
    let frame = CapturedFrame::try_from_strided_bgra8(info, 32, CaptureTriggerKind::OneShot, &buf)?;
    let cropped = frame.try_crop_rect(2, 2, 4, 4)?;
    acc = acc.wrapping_add(cropped.width_px() as u64);

    #[cfg(feature = "gpu")]
    {
        let _ring = black_box(GpuFrameExportRing::new());
        let _slots = black_box(GPU_FRAME_EXPORT_RING_SLOTS);
        let _ef_sz = black_box(core::mem::size_of::<ExportedGpuFrame>());
        let _surf_fn = black_box(CompositorGpuSurface::try_submit_display_list);
    }

    if black_box(seed) == u32::MAX {
        let _ = black_box(
            App::<u32, ()>::new("m", 64, 64, 0).try_into_multi_headless_session(|_m, _wid, _ui| {}),
        );
    }
    Ok(black_box(acc))
}
