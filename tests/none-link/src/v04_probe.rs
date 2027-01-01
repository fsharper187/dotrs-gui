//! `v0.3.0` 協調ランタイムおよび `v0.4.0` 全 11 標準コントロール検証プローブです。

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::hint::black_box;

use dotrs_font::{
    BuilderCompression, BuilderContour, BuilderStrike, BuilderStrikeGlyph, CellWidth,
    DFNT_GLYPH_FLAG_HAS_BITMAP, DFNT_GLYPH_FLAG_HAS_VECTOR, DFNT_GLYPH_FLAG_IS_TOFU,
    DFNT_HEADER_FLAG_HAS_STRIKES, DFNT_HEADER_FLAG_HAS_VECTORS, DFNT_HEADER_FLAG_PURE_PROPRIETARY,
    DfntBuilder, FontLicenseTag, FontMetrics, HmtxEntry, OutlineSegment, PixelFormat, WidthProfile,
};
use dotrs_gui::{
    AnchorFlags, App, AsyncAction, AsyncExecutionPolicy, BorderSpec, Button, CheckBox, ColorBgra8,
    DisplayListQuota, DlGlyphInstance, FontSlotId, FrameCaptureInfo, FrameCaptureTap, GuiRenderer,
    Label, LayerId, LoopMode, Panel, PointPx, ProgressBar, RadioButton, RectPx, ResourceStore,
    ScrollBar, Select2Choice, Sense, Signal, SizeSpec, Slider, StreamScaleMode, StreamSignal,
    StreamView, TextArea, TextBox, TextColorSpan, TextDoc, TextSelectionMode, Theme, Trigger, Ui,
    UiMemory, try_sync_stream_bindings,
};
use dotrs_gui_pal::{
    DPI_SCALE_100_Q8_8, GuiPal, KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId,
};

pub fn fill_solid_bgra8(width: u32, height: u32, color: ColorBgra8) -> Vec<u8> {
    let px = (width as usize).saturating_mul(height as usize);
    let mut buf = Vec::with_capacity(px.saturating_mul(4));
    let bytes = color.to_bytes();
    for _ in 0..px {
        buf.extend_from_slice(&bytes);
    }
    buf
}

pub fn build_minimal_raw_dfnt() -> Result<Vec<u8>, &'static str> {
    let metrics = FontMetrics {
        units_per_em: 1024,
        half_advance_units: 512,
        ascender_units: 832,
        descender_units: -192,
        line_gap_units: 0,
    };
    let mut b = DfntBuilder::new(
        metrics,
        FontLicenseTag::ProprietaryClean,
        WidthProfile::MsGothicStrict,
    );
    b.set_flags(
        DFNT_HEADER_FLAG_HAS_STRIKES
            | DFNT_HEADER_FLAG_HAS_VECTORS
            | DFNT_HEADER_FLAG_PURE_PROPRIETARY,
    );
    b.set_compression(BuilderCompression::all_raw());
    b.add_meta("family_name", "GuiNoneLink");
    let g0 = b.add_glyph(HmtxEntry {
        cell_width: CellWidth::Half,
        glyph_flags: DFNT_GLYPH_FLAG_HAS_VECTOR | DFNT_GLYPH_FLAG_IS_TOFU,
        advance_units: 512,
        bbox_xmin: 64,
        bbox_ymin: 0,
        bbox_xmax: 448,
        bbox_ymax: 640,
    });
    let g1 = b.add_glyph(HmtxEntry {
        cell_width: CellWidth::Half,
        glyph_flags: DFNT_GLYPH_FLAG_HAS_BITMAP | DFNT_GLYPH_FLAG_HAS_VECTOR,
        advance_units: 512,
        bbox_xmin: 32,
        bbox_ymin: 0,
        bbox_xmax: 480,
        bbox_ymax: 512,
    });
    b.map_char('G', g1, false);
    b.set_glyph_outline(
        g0,
        vec![BuilderContour::new(
            64,
            0,
            vec![
                OutlineSegment::LineTo { x1: 64, y1: 640 },
                OutlineSegment::LineTo { x1: 448, y1: 640 },
                OutlineSegment::LineTo { x1: 448, y1: 0 },
            ],
        )],
    );
    b.set_glyph_outline(
        g1,
        vec![BuilderContour::new(
            256,
            0,
            vec![
                OutlineSegment::QuadTo {
                    cx: 480,
                    cy: 0,
                    x1: 480,
                    y1: 256,
                },
                OutlineSegment::QuadTo {
                    cx: 480,
                    cy: 512,
                    x1: 256,
                    y1: 512,
                },
                OutlineSegment::QuadTo {
                    cx: 32,
                    cy: 512,
                    x1: 32,
                    y1: 256,
                },
                OutlineSegment::QuadTo {
                    cx: 32,
                    cy: 0,
                    x1: 256,
                    y1: 0,
                },
            ],
        )],
    );
    b.add_strike(BuilderStrike {
        ppem_y: 16,
        half_cell_w: 8,
        line_height_px: 16,
        ascender_px: 13,
        descender_px: -3,
        pixel_format: PixelFormat::Alpha8bpp,
        glyphs: vec![
            BuilderStrikeGlyph::Unbaked,
            BuilderStrikeGlyph::Bitmap {
                bearing_x: 1,
                bearing_y: 10,
                width: 6,
                height: 6,
                pixels: vec![255u8; 36],
            },
        ],
    });
    b.try_build().map_err(|_| "dfnt build failed")
}

pub struct NullCaptureTap;

impl FrameCaptureTap for NullCaptureTap {
    fn on_frame_presented(&mut self, info: &FrameCaptureInfo, px: Option<&[u8]>) {
        let _ = black_box((info.pts_micros, px.map_or(0, |s| s.len())));
    }
}

#[derive(Clone)]
struct V03Model {
    start: Trigger,
    alt: Trigger,
    act: AsyncAction,
    done: Signal<u32>,
    split_w: Signal<i32>,
    stream: StreamSignal,
    doc: TextDoc,
}

pub fn run_v03_cooperative_e2e(
    img_id: dotrs_gui::ImageId,
    slot_id: dotrs_gui::StreamSlotId,
    policy: AsyncExecutionPolicy,
    probe_all: bool,
) -> Result<(), &'static str> {
    let model = V03Model {
        start: Trigger::new(),
        alt: Trigger::new(),
        act: AsyncAction::new(),
        done: Signal::new(0),
        split_w: Signal::new(48),
        stream: StreamSignal::new(),
        doc: TextDoc::from_text("v03"),
    };
    let full = fill_solid_bgra8(4, 4, ColorBgra8::from_rgb(30, 120, 220));
    model
        .stream
        .submit_bgra8(4, 4, &full)
        .map_err(|_| "v03 stream full failed")?;
    let patch = fill_solid_bgra8(2, 2, ColorBgra8::from_rgb(40, 220, 60));
    model
        .stream
        .submit_rect_bgra8(1, 1, 2, 2, &patch)
        .map_err(|_| "v03 stream rect failed")?;
    let _ = black_box(model.doc.try_replace_range(0, 3, "gui"));
    let _ = black_box(model.doc.undo());
    let _ = black_box(model.doc.redo());
    model.doc.set_color_spans(vec![TextColorSpan {
        start_byte: 0,
        end_byte: 2,
        fg_bgra8: ColorBgra8::WHITE.to_bytes(),
    }]);
    let _ = black_box(model.act.trigger());
    let mut mem = UiMemory::new();
    let _ = black_box(Ui::<()>::try_run_frame(
        &mut mem,
        128,
        96,
        DPI_SCALE_100_Q8_8,
        Theme::light(),
        &[],
        1_000,
        |ui| {
            ui.dock_top(16, |ui| {
                ui.control("t", SizeSpec::FILL, Sense::CLICK, |ctx, p| {
                    p.fill_rect(ctx.rect(), ctx.theme().panel_bg);
                    ctx.set_drag_payload(7u32);
                    let _ = black_box(ctx.drag_payload::<u32>());
                    let _ = black_box(ctx.take_dropped_payload::<u32>());
                });
            });
            ui.dock_left_resizable(&model.split_w, 24, 72, |ui| {
                ui.scroll_area("sc", SizeSpec::fixed(32, 32), |ui| {
                    ui.col_flex(0, &[SizeSpec::flex(1), SizeSpec::flex(1)], |i, ui| {
                        ui.control(i, SizeSpec::FILL, Sense::NONE, |ctx, p| {
                            let r = ctx.rect();
                            p.rounded_rect(
                                r,
                                4,
                                ctx.theme().surface,
                                BorderSpec::px(1, ctx.theme().border),
                            );
                            p.border_rect(r, 1, ctx.theme().border_strong);
                            p.line(
                                PointPx::new(r.x, r.y),
                                PointPx::new(r.x.saturating_add(8), r.y.saturating_add(8)),
                                1,
                                ctx.theme().fg,
                            );
                            p.fill_triangle(
                                PointPx::new(r.x, r.y),
                                PointPx::new(r.x.saturating_add(6), r.y),
                                PointPx::new(r.x, r.y.saturating_add(6)),
                                ctx.theme().accent,
                            );
                        });
                    });
                });
            });
            ui.dock_fill(|ui| {
                ui.anchored((128, 96), (0, 0, 24, 24), AnchorFlags::ALL, |ui| {
                    ui.row_flex(0, &[SizeSpec::flex(1)], |_, ui| {
                        ui.control("p", SizeSpec::FILL, Sense::NONE, |ctx, p| {
                            let r = ctx.rect();
                            p.text(PointPx::new(r.x, r.y), "V3", ctx.theme().fg);
                            p.text_centered(r, "OK", ctx.theme().fg);
                            if probe_all {
                                let g = [DlGlyphInstance {
                                    glyph_id: b'A' as u32,
                                    x_px: r.x,
                                    baseline_y_px: r.y.saturating_add(12),
                                    fg_bgra8: ColorBgra8::WHITE.to_bytes(),
                                }];
                                p.glyph_run(FontSlotId::TIER0, 16, r, &g, false);
                                p.image(r, img_id, None, ColorBgra8::WHITE, false);
                                p.stream(r, slot_id, None, ColorBgra8::WHITE, false);
                            }
                            p.stream_signal(r, &model.stream, None, ColorBgra8::WHITE, false);
                        });
                    });
                });
                ui.with_layer(LayerId::Floating, |_| {});
                ui.with_layer(LayerId::Popup, |_| {});
                ui.with_layer(LayerId::Overlay, |_| {});
            });
        },
    ));
    let _ = black_box(AsyncExecutionPolicy::SingleThreadCooperative);
    let mut session = App::new("v03-nm", 128, 96, model.clone())
        .with_loop_mode(LoopMode::EventDriven)
        .with_execution_policy(policy)
        .with_theme(Theme::dark())
        .with_capture_tap(Box::new(NullCaptureTap))
        .with_prefer_cpu_renderer(true)
        .bind_async(
            |m| &m.act,
            |m| async move {
                m.done.update(|v| *v = v.saturating_add(1));
                Ok(())
            },
        )
        .on_cmd_async(|m, _c: ()| async move {
            m.done.update(|v| *v = v.saturating_add(1));
            Ok(())
        })
        .spawn_async(|m| async move {
            m.start.wait_async().await;
            let _ = black_box(if m.done.get() == u32::MAX {
                Trigger::select2_async(&m.start, &m.alt).await
            } else {
                Select2Choice::First
            });
            m.done.set(42);
            Ok(())
        })
        .try_into_headless_session(|m, ui| {
            ui.dock_top(16, |ui| {
                ui.control("hdr", SizeSpec::FILL, Sense::NONE, |ctx, p| {
                    p.fill_rect(ctx.rect(), ctx.theme().panel_bg);
                });
            });
            ui.dock_fill(|ui| {
                ui.control("body", SizeSpec::FILL, Sense::NONE, |ctx, p| {
                    let c = if m.done.get() == 42 {
                        ctx.theme().success
                    } else {
                        ctx.theme().surface
                    };
                    p.fill_rect(ctx.rect(), c);
                });
            });
        })
        .map_err(|_| "v03 AppSession create failed")?;
    let _ = session.try_tick(1_000).map_err(|_| "v03 tick 1 failed")?;
    model.start.fire();
    let _ = session.try_tick(2_000).map_err(|_| "v03 tick 2 failed")?;
    let _ = session.try_tick(3_000).map_err(|_| "v03 tick 3 failed")?;
    session.set_loop_mode(LoopMode::Continuous);
    let _ = session.try_tick(20_000).map_err(|_| "v03 tick 4 failed")?;
    if session.model().done.get() != 42 || session.rendered_frame_count() == 0 {
        return Err("v03 cooperative state mismatch");
    }
    Ok(())
}

/// 全 11 標準コントロール・整数スケール・編集・クリップボード/IME を実行するプローブです。
pub fn run_v04_widgets_probe(
    pal: &mut GuiPal,
    win: PalWindowId,
    renderer: &mut GuiRenderer,
    resources: &mut ResourceStore,
    width_px: u32,
    height_px: u32,
) -> Result<(), &'static str> {
    let outer = RectPx::new(0, 0, 200, 160);
    let _ = black_box(StreamScaleMode::IntegerScale.compute_dest_rect(outer, 64, 48));
    let _ = black_box(StreamScaleMode::AspectFit.compute_dest_rect(outer, 64, 48));
    let _ = black_box(StreamScaleMode::Stretch.compute_dest_rect(outer, 64, 48));

    let label_sig = Signal::new(String::from("v0.4"));
    let checked = Signal::new(true);
    let radio = Signal::new(1u32);
    let slider_val = Signal::new(50i32);
    let scroll_v = Signal::new(16i32);
    let scroll_h = Signal::new(8i32);
    let trig = Trigger::new();
    let action = AsyncAction::new();
    let input_sig = Signal::new(String::from("abc"));
    let doc = TextDoc::from_text("row1\nrow2\nrow3");
    doc.set_color_spans(vec![
        TextColorSpan::new(0, 2, ColorBgra8::from_rgb(80, 160, 255)),
        TextColorSpan::new(2, 4, ColorBgra8::from_rgb(80, 220, 120)),
    ]);
    let stream = StreamSignal::new();
    let px = fill_solid_bgra8(8, 8, ColorBgra8::from_rgb(40, 180, 240));
    stream
        .submit_bgra8(8, 8, &px)
        .map_err(|_| "v04 stream submit failed")?;

    let _ = pal.try_set_clipboard_text("v04-clip");
    let _ = black_box(pal.try_clipboard_text());

    let mut mem = UiMemory::new();
    let events = [
        PalEvent::TextInput {
            window: win,
            ch: 'X',
        },
        PalEvent::KeyDown {
            window: win,
            key: KeyCode::Down,
            modifiers: KeyMod(KeyMod::ALT.0 | KeyMod::SHIFT.0),
            repeat: false,
        },
        PalEvent::MouseMove {
            window: win,
            x_px: 12,
            y_px: 12,
            modifiers: KeyMod::NONE,
        },
        PalEvent::MouseDown {
            window: win,
            button: MouseButton::Left,
            x_px: 12,
            y_px: 12,
            modifiers: KeyMod::NONE,
        },
        PalEvent::MouseUp {
            window: win,
            button: MouseButton::Left,
            x_px: 12,
            y_px: 12,
            modifiers: KeyMod::NONE,
        },
    ];
    let mut saw_rect_mode = false;
    let output = Ui::<()>::try_run_frame_with_resources(
        &mut mem,
        width_px,
        height_px,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &events,
        10_000,
        Some(resources),
        |ui| {
            Panel::new().padding(4).show(ui, |ui| {
                Label::new("GUI").show(ui);
                Label::new(&label_sig).show(ui);
                Button::new("T", &trig).show(ui);
                Button::new("A", &action).show(ui);
                CheckBox::new("C", &checked).show(ui);
                RadioButton::new("R1", &radio, 1).show(ui);
                RadioButton::new("R2", &radio, 2).show(ui);
                Slider::new(&slider_val, 0..=100).step(5).show(ui);
                ProgressBar::new(&slider_val, 0..=100)
                    .show_percentage(true)
                    .show(ui);
                ScrollBar::vertical(&scroll_v, 200, 60).show(ui);
                ScrollBar::horizontal(&scroll_h, 200, 60).show(ui);
                StreamView::new(&stream)
                    .scale_mode(StreamScaleMode::IntegerScale)
                    .size(SizeSpec::fixed(32, 24))
                    .show(ui);
                let _ = black_box(TextBox::new(&input_sig).show(ui));
                let ta = TextArea::new(&doc).size(SizeSpec::fixed(120, 48)).show(ui);
                saw_rect_mode = matches!(
                    ta.selection_mode,
                    TextSelectionMode::RectangularBlock { .. }
                );
                let _ = black_box((ta.total_rows, ta.emitted_glyph_count, saw_rect_mode));
            });
        },
    )
    .map_err(|_| "v04 frame build failed")?;

    try_sync_stream_bindings(&output.stream_bindings, resources)
        .map_err(|_| "v04 stream sync failed")?;
    let _ = black_box((
        output.display_list.commands().len(),
        DisplayListQuota::new().max_commands,
    ));

    let clear = Theme::dark().window_bg;
    let _ = renderer
        .try_render_window(pal, win, &output.display_list, resources, clear)
        .map_err(|_| "v04 render failed")?;
    Ok(())
}
