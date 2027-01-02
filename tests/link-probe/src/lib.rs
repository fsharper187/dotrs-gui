#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod probe_v041;
mod probe_v042;
mod probe_v043;
mod probe_v044;
mod probe_v045;
mod probe_v050;
mod probe_v100;
mod probe_v110;

use alloc::string::String;
use alloc::vec;
use core::hint::black_box;

use dotrs_gui::{
    App, AsyncAction, AsyncExecutionPolicy, Button, CheckBox, ColorBgra8, CpuBackend, DisplayList,
    DisplayListBuilder, DisplayListQuota, DlGlyphInstance, DlSrcRect, FontSlotId, GuiRenderer,
    GuiRendererConfig, Label, OcclusionCuller, Panel, PointPx, ProgressBar, RadioButton, RectPx,
    ResourceStore, ScrollBar, Sense, Signal, SizeSpec, Slider, StreamScaleMode, StreamSignal,
    StreamView, TextArea, TextBox, TextColorSpan, TextDoc, TextSelectionMode, Theme, Trigger, Ui,
    UiMemory,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, GuiPal, WindowDescriptor, WindowVisibility};

#[cfg(feature = "gpu")]
use dotrs_gui::{GpuBackend, GpuBackendConfig, try_surface_handle_from_token};
#[cfg(feature = "gpu")]
use dotrs_gui_pal::RawSurfaceToken;
use dotrs_gui_pal::{PalBackendPreference, PalCreateOptions};

#[used]
static LINK_ANCHOR: extern "C" fn(usize) -> usize =
    dotrs_gui_pal::probe::dotrs_gui_cdylib_probe_anchor;

#[used]
static PROBE_RUN_REF: extern "C" fn(u32) -> u64 = dotrs_gui_link_probe_run;

fn probe_v03_runtime(seed: u32) -> u64 {
    let sig = Signal::new(42i32);
    let mut acc = black_box(sig.get()) as u64;
    if black_box(sig.set_if_changed(seed as i32)) {
        acc = acc.wrapping_add(1);
    }
    let trig = Trigger::new();
    trig.fire();
    let act = AsyncAction::new();
    let _ = black_box(act.trigger());
    let stream = StreamSignal::new();
    acc = acc.wrapping_add(black_box(stream.generation()));
    let doc = TextDoc::from_text("probe");
    let _ = black_box(doc.try_replace_range(0, 5, "ok"));
    let _ = black_box(doc.undo());

    let dark = black_box(Theme::dark());
    let light = black_box(Theme::light());
    let mut mem = UiMemory::new();
    let theme = if seed % 2 == 0 { dark } else { light };
    if let Ok(out) = Ui::<()>::try_run_frame(
        &mut mem,
        64,
        64,
        DPI_SCALE_100_Q8_8,
        theme,
        &[],
        1_000,
        |ui| {
            ui.dock_top(16, |ui| {
                ui.control("top", SizeSpec::FILL, Sense::NONE, |ctx, p| {
                    p.fill_rect(ctx.rect(), ctx.theme().panel_bg);
                });
            });
            ui.dock_fill(|ui| {
                ui.row_flex(0, &[SizeSpec::flex(1), SizeSpec::flex(1)], |idx, ui| {
                    ui.control(idx, SizeSpec::FILL, Sense::CLICK, |ctx, p| {
                        p.fill_rect(ctx.rect(), ctx.theme().surface);
                        p.text(ctx.rect_origin(), "P", ctx.theme().fg);
                    });
                });
            });
        },
    ) {
        acc = acc.wrapping_add(out.display_list.commands().len() as u64);
    }
    acc
}

trait ProbeRectExt {
    fn rect_origin(&self) -> PointPx;
}

impl<C: dotrs_gui::UiCmd> ProbeRectExt for dotrs_gui::ControlCtx<'_, C> {
    fn rect_origin(&self) -> PointPx {
        PointPx::new(self.rect().x, self.rect().y)
    }
}

fn probe_v03_app_link() -> u64 {
    #[derive(Clone)]
    struct Model {
        btn: Trigger,
        val: Signal<u32>,
    }
    let m = Model {
        btn: Trigger::new(),
        val: Signal::new(0),
    };
    let res = App::new("probe", 64, 64, m)
        .with_execution_policy(AsyncExecutionPolicy::Auto)
        .with_prefer_cpu_renderer(true)
        .bind_async(
            |st| &st.btn,
            |st| async move {
                st.val.set(1);
                Ok(())
            },
        )
        .on_cmd_async(|st, _c: ()| async move {
            st.val.update(|v| *v = v.saturating_add(1));
            Ok(())
        })
        .spawn_async(|st| async move {
            st.btn.wait_async().await;
            Ok(())
        })
        .try_into_headless_session(|st, ui| {
            let _ = st.val.get();
            ui.control("b", SizeSpec::fixed(32, 16), Sense::CLICK, |ctx, p| {
                p.fill_rect(ctx.rect(), ctx.theme().accent);
            });
        });
    if let Ok(mut session) = res {
        let _ = black_box(session.try_tick(1_000));
        black_box(session.rendered_frame_count())
    } else {
        0
    }
}

fn probe_v04_widgets(seed: u32) -> u64 {
    let mut acc = 0u64;
    let outer = RectPx::new(0, 0, 200, 160);
    if let Some(r) = black_box(StreamScaleMode::IntegerScale.compute_dest_rect(outer, 64, 48)) {
        acc = acc.wrapping_add(r.width as u64);
    }
    let _ = black_box(StreamScaleMode::AspectFit.compute_dest_rect(outer, 64, 48));
    let _ = black_box(StreamScaleMode::Stretch.compute_dest_rect(outer, 64, 48));

    let label_sig = Signal::new(String::from("L"));
    let checked = Signal::new(seed % 2 == 0);
    let radio = Signal::new(1u32);
    let slider_val = Signal::new(25i32);
    let scroll_v = Signal::new(0i32);
    let scroll_h = Signal::new(0i32);
    let trig = Trigger::new();
    let act = AsyncAction::new();
    let tb_sig = Signal::new(String::from("tb"));
    let doc = TextDoc::from_text("a\nb\nc");
    doc.set_color_spans(vec![TextColorSpan::new(0, 1, ColorBgra8::WHITE)]);
    let stream = StreamSignal::new();
    let mut mem = UiMemory::new();
    if let Ok(out) = Ui::<()>::try_run_frame(
        &mut mem,
        240,
        200,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        2_000,
        |ui| {
            Panel::new().padding(4).show(ui, |ui| {
                Label::new("static").show(ui);
                Label::new(&label_sig).show(ui);
                Button::new("cmd", ()).show(ui);
                Button::new("trig", &trig).show(ui);
                Button::new("act", &act).show(ui);
                CheckBox::new("cb", &checked).show(ui);
                RadioButton::new("r1", &radio, 1).show(ui);
                RadioButton::new("r2", &radio, 2).show(ui);
                Slider::new(&slider_val, 0..=100).step(5).show(ui);
                ProgressBar::new(&slider_val, 0..=100)
                    .show_percentage(true)
                    .show(ui);
                ScrollBar::vertical(&scroll_v, 200, 50).show(ui);
                ScrollBar::horizontal(&scroll_h, 200, 50).show(ui);
                StreamView::new(&stream)
                    .scale_mode(StreamScaleMode::IntegerScale)
                    .size(SizeSpec::fixed(32, 24))
                    .show(ui);
                let _ = black_box(TextBox::new(&tb_sig).show(ui));
                let ta = TextArea::new(&doc).size(SizeSpec::fixed(120, 48)).show(ui);
                let is_rect = matches!(
                    ta.selection_mode,
                    TextSelectionMode::RectangularBlock { .. }
                );
                acc = acc.wrapping_add(is_rect as u64);
            });
        },
    ) {
        acc = acc.wrapping_add(out.display_list.commands().len() as u64);
    }
    acc
}

fn probe_v04_app_clip_ime() -> u64 {
    let tb = Signal::new(String::from("clip"));
    let res = App::<_, ()>::new("clip-probe", 128, 64, tb)
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .try_into_headless_session(|sig, ui| {
            let _ = black_box(TextBox::new(sig).show(ui));
        });
    if let Ok(mut session) = res {
        session.set_clipboard_text("probe-clip");
        let _ = black_box(session.clipboard_text());
        let _ = black_box(session.try_tick(1_000));
        let _ = black_box(session.active_ime_cursor_rect());
        let _ = black_box(session.last_ime_cursor_rect());
        black_box(session.rendered_frame_count())
    } else {
        0
    }
}

/// 非リンク境界証明用に全主要パスを `black_box` 経由で実行するプローブ関数です。
pub extern "C" fn dotrs_gui_link_probe_run(seed: u32) -> u64 {
    let mut acc = seed as u64;
    let width = 128u32;
    let height = 128u32;

    let mut pal = GuiPal::create_headless(DPI_SCALE_100_Q8_8);
    let desc = WindowDescriptor::new("link-probe", width, height)
        .with_visibility(WindowVisibility::Hidden);
    let Ok(win) = pal.try_create_window(&desc) else {
        return acc;
    };

    let mut resources = ResourceStore::new();
    let img_px = vec![0xCCu8; 4 * 4 * 4];
    let img_id = match resources.try_register_image_bgra8(4, 4, img_px) {
        Ok(id) => id,
        Err(_) => return acc,
    };
    let stream_id = match resources.try_create_stream_slot(4, 4) {
        Ok(id) => id,
        Err(_) => return acc,
    };
    let stream_px = vec![0x55u8; 4 * 4 * 4];
    let _ = resources.try_update_stream_full(stream_id, 4, 4, &stream_px);

    let mut culler = OcclusionCuller::new();
    let occ_rect = RectPx::new(0, 0, 32, 32);
    culler.register_opaque_rect(occ_rect);
    if culler.is_occluded(RectPx::new(4, 4, 8, 8)) {
        acc = acc.wrapping_add(1);
    }

    let mut builder = DisplayListBuilder::new(
        width,
        height,
        DPI_SCALE_100_Q8_8,
        ColorBgra8::from_rgb(16, 24, 32),
    );
    let clip = match builder.try_push_clip(RectPx::new(0, 0, width, height)) {
        Ok(c) => c,
        Err(_) => 0,
    };
    let _ = builder.try_fill_rect(
        clip,
        RectPx::new(4, 4, 24, 24),
        ColorBgra8::from_rgb(220, 40, 40),
    );
    let _ = builder.try_border_rect(
        clip,
        RectPx::new(8, 8, 40, 32),
        2,
        ColorBgra8::from_rgb(40, 200, 80),
    );
    let _ = builder.try_rounded_rect(
        clip,
        RectPx::new(16, 48, 48, 28),
        6,
        2,
        ColorBgra8::from_rgb(40, 80, 200),
        ColorBgra8::WHITE,
    );
    let _ = builder.try_draw_line(
        clip,
        PointPx::new(4, 96),
        PointPx::new(120, 120),
        2,
        ColorBgra8::from_rgb(255, 220, 0),
    );
    let _ = builder.try_fill_triangle(
        clip,
        PointPx::new(80, 12),
        PointPx::new(116, 48),
        PointPx::new(68, 48),
        ColorBgra8::from_rgb(200, 60, 220),
    );
    let glyphs = [
        DlGlyphInstance {
            glyph_id: b'O' as u32,
            x_px: 10,
            baseline_y_px: 88,
            fg_bgra8: ColorBgra8::WHITE.to_bytes(),
        },
        DlGlyphInstance {
            glyph_id: b'K' as u32,
            x_px: 20,
            baseline_y_px: 88,
            fg_bgra8: ColorBgra8::from_rgb(0, 255, 180).to_bytes(),
        },
    ];
    let _ = builder.try_draw_glyph_run(clip, FontSlotId::TIER0, 16, None, &glyphs, false);
    let _ = builder.try_blit_image(
        clip,
        RectPx::new(84, 60, 16, 16),
        img_id,
        Some(DlSrcRect {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
        }),
        ColorBgra8::WHITE,
        false,
    );
    let _ = builder.try_blit_stream(
        clip,
        RectPx::new(84, 84, 16, 16),
        stream_id,
        None,
        ColorBgra8::WHITE,
        true,
    );

    let quota = DisplayListQuota::new();
    let raw_bytes = match builder.try_finish_raw() {
        Ok(b) => b,
        Err(_) => return acc,
    };
    let decoded = match DisplayList::try_decode(&raw_bytes, &quota) {
        Ok(dl) => dl,
        Err(_) => return acc,
    };

    #[cfg(feature = "compression")]
    if let Ok(zbytes) = builder.try_finish_zstd() {
        let _ = black_box(DisplayList::try_decode(&zbytes, &quota));
        acc = acc.wrapping_add(zbytes.len() as u64);
    }

    let mut cpu = CpuBackend::new();
    if let Ok(stats) = cpu.try_present_to_pal(&mut pal, win, &decoded, &resources) {
        acc = acc.wrapping_add(stats.dirty_tiles as u64);
    }
    if let Ok(pixels) = pal.try_read_headless_pixels(win) {
        for chunk in pixels.chunks_exact(64) {
            if let Some(&b) = chunk.first() {
                acc = acc.wrapping_mul(1_099_511_628_211).wrapping_add(b as u64);
            }
        }
    }

    acc = acc.wrapping_add(probe_v03_runtime(seed));
    acc = acc.wrapping_add(probe_v04_widgets(seed));
    acc = acc.wrapping_add(probe_v041::probe_v041_controls(seed));
    acc = acc.wrapping_add(probe_v042::probe_v042_controls(seed));
    acc = acc.wrapping_add(probe_v043::run_v043_link_probe(seed));
    acc = acc.wrapping_add(probe_v044::run_v044_link_probe(seed));
    acc = acc.wrapping_add(probe_v045::run_probe_v045());
    acc = acc.wrapping_add(probe_v050::run_probe_v050());
    if let Ok(v100) = probe_v100::run_v100_full_api_probe(seed ^ 0x0100_0000) {
        acc = acc.wrapping_add(black_box(v100));
    }
    if let Ok(v110) = probe_v110::run_v110_full_api_probe(seed ^ 0x0110_0000) {
        acc = acc.wrapping_add(black_box(v110));
    }

    #[cfg(feature = "gpu")]
    {
        let _ = black_box(try_surface_handle_from_token(black_box(
            RawSurfaceToken::Headless,
        )));
    }

    // 通常到達しないガード分岐で既定 PAL / Linux 動的ローダ / GuiRenderer / GpuBackend / App 経路も実体リンク
    if black_box(seed) == u32::MAX {
        let _ = black_box(GuiPal::try_create_default());
        let opts = PalCreateOptions::new(PalBackendPreference::Auto);
        let _ = black_box(GuiPal::try_create_with_options(opts));
        let _ = black_box(GuiRenderer::try_create(GuiRendererConfig::new()));
        acc = acc.wrapping_add(black_box(probe_v03_app_link()));
        acc = acc.wrapping_add(black_box(probe_v04_app_clip_ime()));
        acc = acc.wrapping_add(black_box(probe_v041::probe_v041_app_link()));
        acc = acc.wrapping_add(black_box(probe_v042::probe_v042_app_link()));
        acc = acc.wrapping_add(black_box(probe_v043::probe_v043_app_link()));
        acc = acc.wrapping_add(black_box(probe_v044::probe_v044_app_link()));
        #[cfg(feature = "gpu")]
        {
            let _ = black_box(GpuBackend::try_create(GpuBackendConfig::new()));
        }
    }

    black_box(acc)
}

#[panic_handler]
fn probe_panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    let _ = black_box(dotrs_gui_link_probe_run(black_box(0)));
    let _ = black_box(PROBE_RUN_REF);
    let _ = black_box(LINK_ANCHOR(32));
    dotrs_gui_pal::probe::probe_exit(101)
}
