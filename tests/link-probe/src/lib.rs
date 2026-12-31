#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::vec;
use core::hint::black_box;

use dotrs_gui::{
    ColorBgra8, CpuBackend, DisplayList, DisplayListBuilder, DisplayListQuota, DlGlyphInstance,
    DlSrcRect, FontSlotId, OcclusionCuller, PointPx, RectPx, ResourceStore,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, GuiPal, WindowDescriptor, WindowVisibility};

#[cfg(feature = "gpu")]
use dotrs_gui::{GpuBackend, GpuBackendConfig, try_surface_handle_from_token};
use dotrs_gui::{GuiRenderer, GuiRendererConfig};
#[cfg(feature = "gpu")]
use dotrs_gui_pal::RawSurfaceToken;
use dotrs_gui_pal::{PalBackendPreference, PalCreateOptions};

#[used]
static LINK_ANCHOR: extern "C" fn(usize) -> usize =
    dotrs_gui_pal::probe::dotrs_gui_cdylib_probe_anchor;

#[used]
static PROBE_RUN_REF: extern "C" fn(u32) -> u64 = dotrs_gui_link_probe_run;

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

    #[cfg(feature = "gpu")]
    {
        let _ = black_box(try_surface_handle_from_token(black_box(
            RawSurfaceToken::Headless,
        )));
    }

    // 通常到達しないガード分岐で既定 PAL / Linux 動的ローダ / GuiRenderer / GpuBackend 経路も実体リンク
    if black_box(seed) == u32::MAX {
        let _ = black_box(GuiPal::try_create_default());
        let opts = PalCreateOptions::new(PalBackendPreference::Auto);
        let _ = black_box(GuiPal::try_create_with_options(opts));
        let _ = black_box(GuiRenderer::try_create(GuiRendererConfig::new()));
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
