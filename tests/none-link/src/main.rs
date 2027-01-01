#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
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
    ActiveBackendKind, AnchorFlags, App, AsyncAction, AsyncExecutionPolicy, BorderSpec, ColorBgra8,
    CpuBackend, DisplayList, DisplayListBuilder, DisplayListQuota, DlGlyphInstance, DlSrcRect,
    FontSlotId, FrameCaptureInfo, FrameCaptureTap, GuiRenderer, LayerId, LoopMode, OcclusionCuller,
    PointPx, RectPx, ResourceStore, Select2Choice, Sense, Signal, SizeSpec, StreamSignal,
    TextColorSpan, TextDoc, Theme, Trigger, Ui, UiMemory,
};
use dotrs_gui_pal::{
    BareMetalDisplayInfo, BareMetalGuiDriver, CursorIcon, DPI_SCALE_100_Q8_8, GuiPal, PalEvent,
    PalResult, WindowDescriptor, WindowKind, WindowVisibility, try_register_gui_driver,
    write_diagnostic_line,
};

#[cfg(feature = "gpu")]
use dotrs_gui::{
    FallbackReason, GpuBackend, GpuBackendConfig, gpu, try_surface_descriptor_from_token,
};
#[cfg(feature = "gpu")]
use dotrs_gui_pal::RawSurfaceToken;

struct StaticBmDriver;

impl BareMetalGuiDriver for StaticBmDriver {
    fn display_info(&self) -> PalResult<BareMetalDisplayInfo> {
        Ok(BareMetalDisplayInfo {
            display_id: 1,
            width_px: 320,
            height_px: 240,
            dpi_scale_q8_8: DPI_SCALE_100_Q8_8,
            framebuffer_token: 0x1000,
        })
    }

    fn present_rect(
        &self,
        _dst_x: u32,
        _dst_y: u32,
        _width: u32,
        _height: u32,
        src_bgra8: &[u8],
        _src_stride_bytes: u32,
    ) -> PalResult<()> {
        if let Some(&b) = src_bgra8.first() {
            let _ = black_box(b);
        }
        Ok(())
    }

    fn poll_event(&self) -> PalResult<Option<PalEvent>> {
        Ok(None)
    }
}

static STATIC_BM_DRIVER: StaticBmDriver = StaticBmDriver;

fn build_minimal_raw_dfnt() -> Result<Vec<u8>, &'static str> {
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

fn fill_solid_bgra8(width: u32, height: u32, color: ColorBgra8) -> Vec<u8> {
    let px = (width as usize).saturating_mul(height as usize);
    let mut buf = Vec::with_capacity(px.saturating_mul(4));
    let bytes = color.to_bytes();
    for _ in 0..px {
        buf.extend_from_slice(&bytes);
    }
    buf
}

fn build_all_opcode_scene(
    render_w: u32,
    render_h: u32,
    img_id: dotrs_gui::ImageId,
    stream_id: dotrs_gui::StreamSlotId,
) -> Result<DisplayListBuilder, &'static str> {
    let mut culler = OcclusionCuller::new();
    culler.register_opaque_rect(RectPx::new(0, 0, 64, 64));
    let _ = black_box(culler.is_occluded(RectPx::new(8, 8, 16, 16)));
    culler.register_rounded_rect(RectPx::new(100, 100, 60, 40), 8);
    let _ = black_box(culler.is_occluded(RectPx::new(112, 112, 20, 16)));

    let mut builder = DisplayListBuilder::new(
        render_w,
        render_h,
        DPI_SCALE_100_Q8_8,
        ColorBgra8::from_rgb(18, 24, 38),
    );
    let clip = builder
        .try_push_clip(RectPx::new(0, 0, render_w, render_h))
        .map_err(|_| "try_push_clip failed")?;
    builder
        .try_fill_rect(
            clip,
            RectPx::new(80, 12, 48, 32),
            ColorBgra8::from_rgb(220, 70, 50),
        )
        .map_err(|_| "try_fill_rect failed")?;
    builder
        .try_border_rect(
            clip,
            RectPx::new(80, 56, 64, 32),
            3,
            ColorBgra8::from_rgb(70, 210, 110),
        )
        .map_err(|_| "try_border_rect failed")?;
    builder
        .try_rounded_rect(
            clip,
            RectPx::new(140, 12, 80, 48),
            10,
            2,
            ColorBgra8::from_rgb(50, 95, 210),
            ColorBgra8::WHITE,
        )
        .map_err(|_| "try_rounded_rect failed")?;
    builder
        .try_draw_line(
            clip,
            PointPx::new(80, 120),
            PointPx::new(220, 180),
            3,
            ColorBgra8::from_rgb(255, 220, 40),
        )
        .map_err(|_| "try_draw_line failed")?;
    builder
        .try_fill_triangle(
            clip,
            PointPx::new(230, 80),
            PointPx::new(280, 140),
            PointPx::new(190, 140),
            ColorBgra8::from_rgb(190, 70, 220),
        )
        .map_err(|_| "try_fill_triangle failed")?;

    let title = "DOTRS-GUI v0.1.0 UEFI GOP";
    let mut tier0_glyphs = Vec::new();
    let mut cx = 72i32;
    for ch in title.chars() {
        tier0_glyphs.push(DlGlyphInstance {
            glyph_id: ch as u32,
            x_px: cx,
            baseline_y_px: 196,
            fg_bgra8: ColorBgra8::WHITE.to_bytes(),
        });
        cx = cx.saturating_add(8);
    }
    builder
        .try_draw_glyph_run(clip, FontSlotId::TIER0, 16, None, &tier0_glyphs, false)
        .map_err(|_| "tier0 glyph run failed")?;

    let dfnt_glyphs = [DlGlyphInstance {
        glyph_id: 1,
        x_px: 140,
        baseline_y_px: 150,
        fg_bgra8: ColorBgra8::from_rgb(0, 240, 200).to_bytes(),
    }];
    builder
        .try_draw_glyph_run(clip, FontSlotId(1), 16, None, &dfnt_glyphs, false)
        .map_err(|_| "dfnt glyph run failed")?;

    builder
        .try_blit_image(
            clip,
            RectPx::new(80, 150, 24, 24),
            img_id,
            Some(DlSrcRect {
                x: 0,
                y: 0,
                width: 4,
                height: 4,
            }),
            ColorBgra8::WHITE,
            false,
        )
        .map_err(|_| "try_blit_image failed")?;

    // StreamSlot をタイル (0, 0) 内部のみに配置し、部分更新時の 1 タイル差分を保証
    builder
        .try_blit_stream(
            clip,
            RectPx::new(8, 8, 16, 16),
            stream_id,
            None,
            ColorBgra8::WHITE,
            false,
        )
        .map_err(|_| "try_blit_stream failed")?;

    Ok(builder)
}

fn prepare_resources()
-> Result<(ResourceStore, dotrs_gui::ImageId, dotrs_gui::StreamSlotId), &'static str> {
    let mut resources = ResourceStore::new();
    let dfnt_bytes = build_minimal_raw_dfnt()?;
    resources
        .try_register_dfnt(FontSlotId(1), dfnt_bytes)
        .map_err(|_| "try_register_dfnt failed")?;
    let img_px = fill_solid_bgra8(8, 8, ColorBgra8::from_rgb(240, 128, 32));
    let img_id = resources
        .try_register_image_bgra8(8, 8, img_px)
        .map_err(|_| "try_register_image_bgra8 failed")?;
    let stream_id = resources
        .try_create_stream_slot(16, 16)
        .map_err(|_| "try_create_stream_slot failed")?;
    let stream_px = fill_solid_bgra8(16, 16, ColorBgra8::from_rgb(32, 180, 240));
    resources
        .try_update_stream_full(stream_id, 16, 16, &stream_px)
        .map_err(|_| "try_update_stream_full failed")?;
    Ok((resources, img_id, stream_id))
}

struct NullCaptureTap;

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

fn run_v03_cooperative_e2e(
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

fn run_phase_d_uefi_gop() -> Result<(), &'static str> {
    write_diagnostic_line("DOTRS_GUI_UEFI_STAGE_BEGIN");

    let mut pal = GuiPal::try_create_uefi_gop().map_err(|_| "try_create_uefi_gop failed")?;
    let main_desc =
        WindowDescriptor::new("uefi-main", 320, 240).with_visibility(WindowVisibility::Visible);
    let main_win = pal
        .try_create_window(&main_desc)
        .map_err(|_| "create main window failed")?;
    let tool_desc = WindowDescriptor::new("uefi-tool", 120, 80)
        .with_kind(WindowKind::ToolWindow { owner: main_win })
        .with_visibility(WindowVisibility::Hidden);
    let _tool_win = pal
        .try_create_window(&tool_desc)
        .map_err(|_| "create tool window failed")?;

    let win_size = pal
        .try_window_size(main_win)
        .map_err(|_| "try_window_size failed")?;
    if win_size.width_px == 0 || win_size.height_px == 0 {
        return Err("GOP resolution is zero");
    }
    let render_w = win_size.width_px.min(320).max(128);
    let render_h = win_size.height_px.min(240).max(128);

    let (mut resources, img_id, stream_id) = prepare_resources()?;
    let builder = build_all_opcode_scene(render_w, render_h, img_id, stream_id)?;
    let quota = DisplayListQuota::new();
    let raw_bytes = builder
        .try_finish_raw()
        .map_err(|_| "try_finish_raw failed")?;
    let decoded =
        DisplayList::try_decode(&raw_bytes, &quota).map_err(|_| "try_decode raw failed")?;

    #[cfg(feature = "compression")]
    {
        let zbytes = builder
            .try_finish_zstd()
            .map_err(|_| "try_finish_zstd failed")?;
        let _ = DisplayList::try_decode(&zbytes, &quota).map_err(|_| "try_decode zstd failed")?;
    }

    let clear = ColorBgra8::from_rgb(18, 24, 38);
    let mut renderer =
        GuiRenderer::try_create_default().map_err(|_| "GuiRenderer try_create_default failed")?;
    if renderer.active_backend() != ActiveBackendKind::Cpu {
        return Err("UEFI did not fallback to CpuBackend");
    }
    #[cfg(feature = "gpu")]
    if renderer.fallback_reason() != FallbackReason::UnsupportedPlatform {
        return Err("UEFI fallback reason mismatch");
    }
    let rep1 = renderer
        .try_render_window(&mut pal, main_win, &decoded, &resources, clear)
        .map_err(|_| "frame 1 present failed")?;
    if rep1.rendered_by != ActiveBackendKind::Cpu || rep1.frame_index != 0 {
        return Err("frame 1 report invalid");
    }

    // Boot Services 離脱（Bare-Metal 一方向遷移）後もスナップショット GOP への差分転送を継続確認
    let heap: &'static mut [u8] = Box::leak(vec![0u8; 2 * 1024 * 1024].into_boxed_slice());
    let _ =
        dotrs::runtime::try_init_bare_metal(dotrs::runtime::BareMetalConfig::new().with_heap(heap));
    let _ = dotrs::runtime::try_enter_bare_metal_mode();

    let patch = fill_solid_bgra8(4, 4, ColorBgra8::from_rgb(255, 48, 48));
    resources
        .try_update_stream_rect(stream_id, 2, 2, 4, 4, &patch, 4 * 4)
        .map_err(|_| "stream partial update failed")?;
    let rep2 = renderer
        .try_render_window(&mut pal, main_win, &decoded, &resources, clear)
        .map_err(|_| "frame 2 present failed")?;
    if rep2.rendered_by != ActiveBackendKind::Cpu || rep2.frame_index != 1 {
        return Err("frame 2 report invalid");
    }

    run_v03_cooperative_e2e(img_id, stream_id, AsyncExecutionPolicy::Auto, false)?;
    Ok(())
}

fn run_phase_e_bare_metal() -> i32 {
    let mut score = 0u32;

    if try_register_gui_driver(black_box(&STATIC_BM_DRIVER)).is_ok()
        && let Ok(mut bm_pal) = GuiPal::try_create_default()
    {
        let desc = WindowDescriptor::new("bm-win", 320, 240);
        if let Ok(win) = bm_pal.try_create_window(&desc) {
            let _ = black_box(bm_pal.try_window_size(win));
            let _ = black_box(bm_pal.try_poll_event());
            let _ = black_box(bm_pal.try_set_cursor_icon(win, CursorIcon::Arrow));
            let _ = black_box(bm_pal.try_set_ime_cursor_rect(win, 0, 0, 16, 16));
            let _ = black_box(bm_pal.try_destroy_window(win));
            score = score.saturating_add(1);
        }
    }

    let mut headless = GuiPal::create_headless(DPI_SCALE_100_Q8_8);
    let hdesc = WindowDescriptor::new("hl-win", 256, 192).with_visibility(WindowVisibility::Hidden);
    if let Ok(hwin) = headless.try_create_window(&hdesc)
        && let Ok((mut resources, img_id, stream_id)) = prepare_resources()
        && let Ok(builder) = build_all_opcode_scene(256, 192, img_id, stream_id)
    {
        let quota = DisplayListQuota::new();
        if let Ok(raw_bytes) = builder.try_finish_raw()
            && let Ok(dl) = DisplayList::try_decode(&raw_bytes, &quota)
        {
            if let Ok(mut renderer) = GuiRenderer::try_create_default()
                && renderer.active_backend() == ActiveBackendKind::Cpu
                && renderer
                    .try_render_window(
                        &mut headless,
                        hwin,
                        &dl,
                        &resources,
                        ColorBgra8::from_rgb(18, 24, 38),
                    )
                    .is_ok()
            {
                score = score.saturating_add(1);
            }
            let mut cpu = CpuBackend::new();
            if let Ok(st1) = cpu.try_present_to_pal(&mut headless, hwin, &dl, &resources)
                && st1.dirty_tiles > 0
            {
                let patch = fill_solid_bgra8(4, 4, ColorBgra8::from_rgb(20, 240, 60));
                if resources
                    .try_update_stream_rect(stream_id, 0, 0, 4, 4, &patch, 16)
                    .is_ok()
                    && cpu
                        .try_present_to_pal(&mut headless, hwin, &dl, &resources)
                        .is_ok()
                {
                    score = score.saturating_add(1);
                }
            }
        }
        if run_v03_cooperative_e2e(img_id, stream_id, AsyncExecutionPolicy::Auto, true).is_ok() {
            score = score.saturating_add(1);
        }
        #[cfg(feature = "compression")]
        if let Ok(zbytes) = builder.try_finish_zstd()
            && DisplayList::try_decode(&zbytes, &quota).is_ok()
        {
            score = score.saturating_add(1);
        }
    }

    #[cfg(feature = "gpu")]
    {
        if try_surface_descriptor_from_token(black_box(RawSurfaceToken::BareMetal {
            display_id: 1,
            framebuffer_token: 0x1000,
        }))
        .is_ok()
        {
            score = score.saturating_add(1);
        }
        let bits = black_box(gpu::shader_abi::unorm8_to_f32_bits(black_box(128)));
        if bits != 0 {
            score = score.saturating_add(1);
        }
        let mut word_acc = 0usize;
        if let Ok(w) = black_box(gpu::shader_prim::build_gui_vertex_spirv()) {
            word_acc = word_acc.saturating_add(w.len());
        }
        if let Ok(w) = black_box(gpu::shader_prim::build_opaque_solid_frag_spirv()) {
            word_acc = word_acc.saturating_add(w.len());
        }
        if let Ok(w) = black_box(gpu::shader_prim::build_translucent_prim_frag_spirv()) {
            word_acc = word_acc.saturating_add(w.len());
        }
        if let Ok(w) = black_box(gpu::shader_media::build_textured_quad_frag_spirv(
            true, 1024,
        )) {
            word_acc = word_acc.saturating_add(w.len());
        }
        if let Ok(w) = black_box(gpu::shader_media::build_glyph_r8_frag_spirv(false, 0)) {
            word_acc = word_acc.saturating_add(w.len());
        }
        if let Ok(w) = black_box(gpu::shader_media::build_glyph_subpixel_frag_spirv(false, 0)) {
            word_acc = word_acc.saturating_add(w.len());
        }
        if black_box(word_acc) > 0 {
            score = score.saturating_add(1);
        }
        if black_box(score) == u32::MAX {
            let _ = black_box(GpuBackend::try_create(GpuBackendConfig::new()));
        }
    }

    if black_box(score) >= 2 { 0 } else { 1 }
}

fn app_main() -> i32 {
    if dotrs::runtime::uefi_context().is_some() {
        match run_phase_d_uefi_gop() {
            Ok(()) => {
                write_diagnostic_line("DOTRS_GUI_UEFI_GOP_E2E_PASS");
                dotrs::runtime::exit_process(0);
            }
            Err(reason) => {
                write_diagnostic_line("DOTRS_GUI_UEFI_GOP_E2E_FAIL");
                write_diagnostic_line(reason);
                dotrs::runtime::exit_process(1);
            }
        }
    } else {
        run_phase_e_bare_metal()
    }
}

dotrs::entry!(app_main);
