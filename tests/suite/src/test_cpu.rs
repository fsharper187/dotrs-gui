use alloc::vec::Vec;

use dotrs_fontc::{CompileOptions, MemorySourceResolver, compile_pack_from_toml};
use dotrs_gui::{
    CPU_TILE_SIZE_PX, ColorBgra8, CpuBackend, DisplayList, DisplayListBuilder, DisplayListQuota,
    DlGlyphInstance, DlSrcRect, FontSlotId, PointPx, RectPx, ResourceStore,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, GuiPal, WindowDescriptor, WindowVisibility};

use crate::{TestCase, TestResult, ensure, ensure_eq, read_pixel_bgra8};

pub const CASES: &[TestCase] = &[
    (
        "cpu_01_clear_and_clipped_fill_rect",
        cpu_01_clear_and_clipped_fill_rect,
    ),
    (
        "cpu_02_border_rect_no_corner_double_blend",
        cpu_02_border_rect_no_corner_double_blend,
    ),
    (
        "cpu_03_rounded_rect_sdf_aa_and_border",
        cpu_03_rounded_rect_sdf_aa_and_border,
    ),
    (
        "cpu_04_draw_line_orth_and_thick_diagonal",
        cpu_04_draw_line_orth_and_thick_diagonal,
    ),
    (
        "cpu_05_fill_triangle_and_degenerate",
        cpu_05_fill_triangle_and_degenerate,
    ),
    (
        "cpu_06_glyph_run_tier0_multicolor",
        cpu_06_glyph_run_tier0_multicolor,
    ),
    (
        "cpu_07_glyph_run_inmemory_fontc_dfnt",
        cpu_07_glyph_run_inmemory_fontc_dfnt,
    ),
    (
        "cpu_08_blit_image_nearest_linear_tint_srcrect",
        cpu_08_blit_image_nearest_linear_tint_srcrect,
    ),
    (
        "cpu_09_blit_stream_partial_update_dirty",
        cpu_09_blit_stream_partial_update_dirty,
    ),
    (
        "cpu_10_dirty_tile_64x64_skip_and_merge",
        cpu_10_dirty_tile_64x64_skip_and_merge,
    ),
    (
        "cpu_11_headless_pal_write_only_sync",
        cpu_11_headless_pal_write_only_sync,
    ),
];

fn render_builder(
    cpu: &mut CpuBackend,
    b: &DisplayListBuilder,
    resources: &ResourceStore,
) -> Result<dotrs_gui::CpuRenderStats, &'static str> {
    let raw = b.try_finish_raw().map_err(|_| "DisplayList raw 失敗")?;
    let dl = DisplayList::try_decode(&raw, &DisplayListQuota::new())
        .map_err(|_| "DisplayList decode 失敗")?;
    cpu.try_render(&dl, resources)
        .map_err(|_| "CpuBackend try_render 失敗")
}

fn cpu_01_clear_and_clipped_fill_rect() -> TestResult {
    let bg = ColorBgra8::from_rgb(10, 20, 30);
    let fg = ColorBgra8::from_rgb(200, 100, 50);
    let mut b = DisplayListBuilder::new(64, 64, DPI_SCALE_100_Q8_8, bg);
    let sub = b
        .try_push_clip(RectPx::new(10, 10, 20, 20))
        .map_err(|_| "clip 失敗")?;
    b.try_fill_rect(sub, RectPx::new(0, 0, 50, 50), fg)
        .map_err(|_| "fill 失敗")?;
    let mut cpu = CpuBackend::new();
    let _ = render_builder(&mut cpu, &b, &ResourceStore::new())?;
    let fb = cpu.framebuffer_bgra8();
    let stride = cpu.stride_bytes();
    ensure_eq(
        read_pixel_bgra8(fb, stride, 9, 15)?,
        bg,
        "クリップ外左側不一致",
    )?;
    ensure_eq(
        read_pixel_bgra8(fb, stride, 10, 15)?,
        fg,
        "クリップ内左端不一致",
    )?;
    ensure_eq(
        read_pixel_bgra8(fb, stride, 29, 29)?,
        fg,
        "クリップ内右下端不一致",
    )?;
    ensure_eq(
        read_pixel_bgra8(fb, stride, 30, 29)?,
        bg,
        "クリップ外右側不一致",
    )
}

fn cpu_02_border_rect_no_corner_double_blend() -> TestResult {
    let bg = ColorBgra8::from_rgb(20, 20, 20);
    let semi = ColorBgra8::from_rgba_straight(255, 0, 0, 128);
    let mut b = DisplayListBuilder::new(64, 64, DPI_SCALE_100_Q8_8, bg);
    b.try_border_rect(0, RectPx::new(8, 8, 40, 40), 4, semi)
        .map_err(|_| "border_rect 失敗")?;
    let mut cpu = CpuBackend::new();
    let _ = render_builder(&mut cpu, &b, &ResourceStore::new())?;
    let fb = cpu.framebuffer_bgra8();
    let stride = cpu.stride_bytes();
    let top_mid = read_pixel_bgra8(fb, stride, 28, 9)?;
    let tl = read_pixel_bgra8(fb, stride, 9, 9)?;
    let tr = read_pixel_bgra8(fb, stride, 46, 9)?;
    let bl = read_pixel_bgra8(fb, stride, 9, 46)?;
    let br = read_pixel_bgra8(fb, stride, 46, 46)?;
    ensure_eq(tl, top_mid, "左上隅二重ブレンド検出")?;
    ensure_eq(tr, top_mid, "右上隅二重ブレンド検出")?;
    ensure_eq(bl, top_mid, "左下隅二重ブレンド検出")?;
    ensure_eq(br, top_mid, "右下隅二重ブレンド検出")?;
    ensure_eq(
        read_pixel_bgra8(fb, stride, 28, 28)?,
        bg,
        "枠内側が塗られています",
    )
}

fn cpu_03_rounded_rect_sdf_aa_and_border() -> TestResult {
    let bg = ColorBgra8::from_rgb(0, 0, 0);
    let fill = ColorBgra8::from_rgb(0, 120, 240);
    let border = ColorBgra8::from_rgb(255, 255, 0);
    let mut b = DisplayListBuilder::new(100, 80, DPI_SCALE_100_Q8_8, bg);
    b.try_rounded_rect(0, RectPx::new(10, 10, 80, 60), 12, 2, fill, border)
        .map_err(|_| "rounded_rect 失敗")?;
    let mut cpu = CpuBackend::new();
    let _ = render_builder(&mut cpu, &b, &ResourceStore::new())?;
    let fb = cpu.framebuffer_bgra8();
    let stride = cpu.stride_bytes();
    ensure_eq(
        read_pixel_bgra8(fb, stride, 10, 10)?,
        bg,
        "角丸外隅が背景以外",
    )?;
    ensure_eq(
        read_pixel_bgra8(fb, stride, 50, 40)?,
        fill,
        "中心が fill 色以外",
    )?;
    ensure_eq(
        read_pixel_bgra8(fb, stride, 50, 11)?,
        border,
        "上辺枠が border 色以外",
    )?;

    let mut found_aa = false;
    for y in 10..24u32 {
        for x in 10..24u32 {
            let p = read_pixel_bgra8(fb, stride, x, y)?;
            if p != bg && p != fill && p != border {
                found_aa = true;
            }
        }
    }
    ensure(found_aa, "円弧境界に AA 中間色が検出されません")
}

fn cpu_04_draw_line_orth_and_thick_diagonal() -> TestResult {
    let bg = ColorBgra8::BLACK;
    let c_h = ColorBgra8::from_rgb(255, 0, 0);
    let c_v = ColorBgra8::from_rgb(0, 255, 0);
    let c_d = ColorBgra8::from_rgb(0, 0, 255);
    let mut b = DisplayListBuilder::new(80, 80, DPI_SCALE_100_Q8_8, bg);
    b.try_draw_line(0, PointPx::new(4, 10), PointPx::new(40, 10), 1, c_h)
        .map_err(|_| "水平線失敗")?;
    b.try_draw_line(0, PointPx::new(10, 20), PointPx::new(10, 60), 1, c_v)
        .map_err(|_| "垂直線失敗")?;
    b.try_draw_line(0, PointPx::new(20, 20), PointPx::new(70, 70), 5, c_d)
        .map_err(|_| "太斜線失敗")?;
    let mut cpu = CpuBackend::new();
    let _ = render_builder(&mut cpu, &b, &ResourceStore::new())?;
    let fb = cpu.framebuffer_bgra8();
    let stride = cpu.stride_bytes();
    ensure_eq(read_pixel_bgra8(fb, stride, 25, 10)?, c_h, "水平線欠落")?;
    ensure_eq(read_pixel_bgra8(fb, stride, 10, 40)?, c_v, "垂直線欠落")?;
    ensure_eq(read_pixel_bgra8(fb, stride, 45, 45)?, c_d, "斜線中点欠落")?;
    ensure_eq(read_pixel_bgra8(fb, stride, 70, 20)?, bg, "遠い背景が汚染")
}

fn cpu_05_fill_triangle_and_degenerate() -> TestResult {
    let bg = ColorBgra8::BLACK;
    let fill = ColorBgra8::from_rgb(200, 100, 255);
    let mut b = DisplayListBuilder::new(64, 64, DPI_SCALE_100_Q8_8, bg);
    b.try_fill_triangle(
        0,
        PointPx::new(10, 10),
        PointPx::new(50, 10),
        PointPx::new(30, 50),
        fill,
    )
    .map_err(|_| "三角形失敗")?;
    b.try_fill_triangle(
        0,
        PointPx::new(5, 58),
        PointPx::new(30, 58),
        PointPx::new(55, 58),
        ColorBgra8::from_rgb(255, 0, 0),
    )
    .map_err(|_| "縮退三角形失敗")?;
    let mut cpu = CpuBackend::new();
    let _ = render_builder(&mut cpu, &b, &ResourceStore::new())?;
    let fb = cpu.framebuffer_bgra8();
    let stride = cpu.stride_bytes();
    ensure_eq(
        read_pixel_bgra8(fb, stride, 30, 25)?,
        fill,
        "三角形内部未描画",
    )?;
    ensure_eq(read_pixel_bgra8(fb, stride, 5, 50)?, bg, "三角形外側汚染")?;
    ensure_eq(
        read_pixel_bgra8(fb, stride, 30, 58)?,
        bg,
        "縮退三角形が塗られました",
    )
}

fn has_color_in_rect(
    fb: &[u8],
    stride: u32,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    target: ColorBgra8,
) -> Result<bool, &'static str> {
    for y in y0..y1 {
        for x in x0..x1 {
            if read_pixel_bgra8(fb, stride, x, y)? == target {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn cpu_06_glyph_run_tier0_multicolor() -> TestResult {
    let red = ColorBgra8::from_rgb(255, 0, 0);
    let green = ColorBgra8::from_rgb(0, 255, 0);
    let blue = ColorBgra8::from_rgb(0, 0, 255);
    let glyphs = [
        DlGlyphInstance {
            glyph_id: b'A' as u32,
            x_px: 4,
            baseline_y_px: 20,
            fg_bgra8: red.to_bytes(),
        },
        DlGlyphInstance {
            glyph_id: b'B' as u32,
            x_px: 20,
            baseline_y_px: 20,
            fg_bgra8: green.to_bytes(),
        },
        DlGlyphInstance {
            glyph_id: b'C' as u32,
            x_px: 36,
            baseline_y_px: 20,
            fg_bgra8: blue.to_bytes(),
        },
    ];
    let mut b = DisplayListBuilder::new(64, 32, DPI_SCALE_100_Q8_8, ColorBgra8::BLACK);
    b.try_draw_glyph_run(0, FontSlotId::TIER0, 16, None, &glyphs, false)
        .map_err(|_| "glyph run 失敗")?;
    let mut cpu = CpuBackend::new();
    let _ = render_builder(&mut cpu, &b, &ResourceStore::new())?;
    let fb = cpu.framebuffer_bgra8();
    let stride = cpu.stride_bytes();
    ensure(
        has_color_in_rect(fb, stride, 4, 0, 18, 32, red)?,
        "赤文字 'A' 未描画",
    )?;
    ensure(
        has_color_in_rect(fb, stride, 20, 0, 34, 32, green)?,
        "緑文字 'B' 未描画",
    )?;
    ensure(
        has_color_in_rect(fb, stride, 36, 0, 50, 32, blue)?,
        "青文字 'C' 未描画",
    )
}

fn cpu_07_glyph_run_inmemory_fontc_dfnt() -> TestResult {
    let mini_dglyph = concat!(
        "DGLYPH 1\n",
        "UNITS_PER_EM 1024\n",
        "GLYPH U+253C\n",
        "WIDTH 2\n",
        "FIT stretch_full_cell\n",
        "BITMAP 4 4\n",
        ".#..\n",
        "####\n",
        ".#..\n",
        ".#..\n",
        "END_BITMAP\n",
        "CONTOUR\n",
        "M 256 64\n",
        "Q 768 64 768 512\n",
        "Q 768 832 256 832\n",
        "L 256 64\n",
        "Z\n",
        "END_CONTOUR\n",
        "END_GLYPH\n",
    );
    let mini_toml = concat!(
        "[pack]\n",
        "name = \"GuiSuiteFontc\"\n",
        "version = \"0.1.0\"\n",
        "license = \"public_domain\"\n",
        "width_profile = \"ms_gothic_strict\"\n",
        "compress_zstd = false\n",
        "[metrics]\n",
        "units_per_em = 1024\n",
        "half_advance_units = 512\n",
        "ascender_units = 832\n",
        "descender_units = -192\n",
        "line_gap_units = 0\n",
        "[[strikes]]\n",
        "ppem_y = 16\n",
        "half_cell_w = 8\n",
        "line_height_px = 16\n",
        "ascender_px = 13\n",
        "descender_px = -3\n",
        "pixel_format = \"alpha_8bpp\"\n",
        "rasterize_vectors = false\n",
        "[[layers]]\n",
        "kind = \"tier0_builtin\"\n",
        "only_notdef = true\n",
        "[[layers]]\n",
        "kind = \"dglyph\"\n",
        "path = \"mini.dglyph\"\n",
    );
    let mut resolver = MemorySourceResolver::new();
    resolver.insert_text("mini.dglyph", mini_dglyph);
    let compiled = compile_pack_from_toml(mini_toml, &resolver, CompileOptions::default())
        .map_err(|_| "fontc インメモリコンパイル失敗")?;
    let dfnt = dotrs_font::DfntFont::try_load(&compiled.dfnt_bytes)
        .map_err(|_| "生成 .dfnt ロード失敗")?;
    let lk = dfnt.lookup_char('┼');
    ensure(lk.is_present, "合成グリフ U+253C が見つかりません")?;

    let mut resources = ResourceStore::new();
    resources
        .try_register_dfnt(FontSlotId(1), compiled.dfnt_bytes)
        .map_err(|_| "try_register_dfnt 失敗")?;

    let fg16 = ColorBgra8::from_rgb(255, 220, 0);
    let fg24 = ColorBgra8::from_rgb(0, 240, 255);
    let mut b = DisplayListBuilder::new(96, 64, DPI_SCALE_100_Q8_8, ColorBgra8::BLACK);
    b.try_draw_glyph_run(
        0,
        FontSlotId(1),
        16,
        None,
        &[DlGlyphInstance {
            glyph_id: lk.glyph_id.0,
            x_px: 8,
            baseline_y_px: 24,
            fg_bgra8: fg16.to_bytes(),
        }],
        false,
    )
    .map_err(|_| "16px glyph run 失敗")?;
    b.try_draw_glyph_run(
        0,
        FontSlotId(1),
        24,
        None,
        &[DlGlyphInstance {
            glyph_id: lk.glyph_id.0,
            x_px: 48,
            baseline_y_px: 40,
            fg_bgra8: fg24.to_bytes(),
        }],
        false,
    )
    .map_err(|_| "24px glyph run 失敗")?;
    let mut cpu = CpuBackend::new();
    let _ = render_builder(&mut cpu, &b, &resources)?;
    let fb = cpu.framebuffer_bgra8();
    let stride = cpu.stride_bytes();
    ensure(
        has_color_in_rect(fb, stride, 0, 0, 40, 40, fg16)?,
        "16px dfnt 未描画",
    )?;
    ensure(
        has_color_in_rect(fb, stride, 40, 0, 96, 64, fg24)?,
        "24px dfnt 未描画",
    )
}

fn cpu_08_blit_image_nearest_linear_tint_srcrect() -> TestResult {
    let mut resources = ResourceStore::new();
    let mut px = Vec::with_capacity(16);
    px.extend_from_slice(&ColorBgra8::from_rgb(255, 0, 0).to_bytes());
    px.extend_from_slice(&ColorBgra8::from_rgb(0, 0, 255).to_bytes());
    px.extend_from_slice(&ColorBgra8::from_rgb(0, 255, 0).to_bytes());
    px.extend_from_slice(&ColorBgra8::from_rgb(255, 255, 255).to_bytes());
    let img_id = resources
        .try_register_image_bgra8(2, 2, px)
        .map_err(|_| "画像登録失敗")?;

    let mut b = DisplayListBuilder::new(64, 32, DPI_SCALE_100_Q8_8, ColorBgra8::BLACK);
    b.try_blit_image(
        0,
        RectPx::new(0, 0, 16, 16),
        img_id,
        None,
        ColorBgra8::WHITE,
        false,
    )
    .map_err(|_| "nearest blit 失敗")?;
    b.try_blit_image(
        0,
        RectPx::new(20, 0, 16, 16),
        img_id,
        None,
        ColorBgra8::WHITE,
        true,
    )
    .map_err(|_| "linear blit 失敗")?;
    b.try_blit_image(
        0,
        RectPx::new(40, 0, 8, 8),
        img_id,
        Some(DlSrcRect {
            x: 1,
            y: 1,
            width: 1,
            height: 1,
        }),
        ColorBgra8::from_rgb(128, 64, 32),
        false,
    )
    .map_err(|_| "src_rect + tint blit 失敗")?;

    let mut cpu = CpuBackend::new();
    let _ = render_builder(&mut cpu, &b, &resources)?;
    let fb = cpu.framebuffer_bgra8();
    let stride = cpu.stride_bytes();
    let n_mid = read_pixel_bgra8(fb, stride, 7, 2)?;
    let l_mid = read_pixel_bgra8(fb, stride, 27, 2)?;
    ensure(n_mid != l_mid, "Nearest と Linear 補間に差がありません")?;
    let tinted = read_pixel_bgra8(fb, stride, 42, 2)?;
    ensure_eq(
        tinted,
        ColorBgra8::from_rgb(128, 64, 32),
        "src_rect/tint 色不一致",
    )
}

fn cpu_09_blit_stream_partial_update_dirty() -> TestResult {
    let mut resources = ResourceStore::new();
    let sid = resources
        .try_create_stream_slot(16, 16)
        .map_err(|_| "stream 作成失敗")?;
    let red_px = ColorBgra8::from_rgb(255, 0, 0).to_bytes();
    let mut full = Vec::with_capacity(16 * 16 * 4);
    for _ in 0..(16 * 16) {
        full.extend_from_slice(&red_px);
    }
    resources
        .try_update_stream_full(sid, 16, 16, &full)
        .map_err(|_| "stream 全更新失敗")?;

    let mut b = DisplayListBuilder::new(128, 64, DPI_SCALE_100_Q8_8, ColorBgra8::BLACK);
    b.try_blit_stream(
        0,
        RectPx::new(0, 0, 16, 16),
        sid,
        None,
        ColorBgra8::WHITE,
        false,
    )
    .map_err(|_| "blit_stream 失敗")?;
    let raw = b.try_finish_raw().map_err(|_| "raw 失敗")?;
    let dl = DisplayList::try_decode(&raw, &DisplayListQuota::new()).map_err(|_| "decode 失敗")?;

    let mut cpu = CpuBackend::new();
    let s1 = cpu
        .try_render(&dl, &resources)
        .map_err(|_| "render1 失敗")?;
    ensure_eq(s1.dirty_tiles, 2, "初回全タイル描画不一致")?;

    let green = ColorBgra8::from_rgb(0, 255, 0);
    let mut patch = Vec::with_capacity(4 * 4 * 4);
    for _ in 0..16 {
        patch.extend_from_slice(&green.to_bytes());
    }
    resources
        .try_update_stream_rect(sid, 4, 4, 4, 4, &patch, 16)
        .map_err(|_| "stream 部分更新失敗")?;
    let s2 = cpu
        .try_render(&dl, &resources)
        .map_err(|_| "render2 失敗")?;
    ensure_eq(s2.dirty_tiles, 1, "部分更新で該当 1 タイルのみ再描画期待")?;
    ensure_eq(
        read_pixel_bgra8(cpu.framebuffer_bgra8(), cpu.stride_bytes(), 5, 5)?,
        green,
        "更新後ピクセル色不一致",
    )
}

fn cpu_10_dirty_tile_64x64_skip_and_merge() -> TestResult {
    ensure_eq(CPU_TILE_SIZE_PX, 64, "CPU_TILE_SIZE_PX != 64")?;
    let resources = ResourceStore::new();
    let mut cpu = CpuBackend::new();

    let mut b1 = DisplayListBuilder::new(256, 192, DPI_SCALE_100_Q8_8, ColorBgra8::BLACK);
    b1.try_fill_rect(0, RectPx::new(8, 8, 8, 8), ColorBgra8::WHITE)
        .map_err(|_| "fill1 失敗")?;
    let s1 = render_builder(&mut cpu, &b1, &resources)?;
    ensure_eq(s1.total_tiles, 12, "4x3=12 タイル期待")?;
    ensure_eq(s1.dirty_tiles, 12, "初回は全 12 タイル dirty 期待")?;
    ensure_eq(s1.dirty_rect_count, 1, "初回は 1 矩形マージ期待")?;

    let s2 = render_builder(&mut cpu, &b1, &resources)?;
    ensure_eq(s2.dirty_tiles, 0, "同一フレーム dirty 0 期待")?;
    ensure_eq(s2.dirty_rect_count, 0, "同一フレーム rect 0 期待")?;

    let mut b3 = DisplayListBuilder::new(256, 192, DPI_SCALE_100_Q8_8, ColorBgra8::BLACK);
    b3.try_fill_rect(0, RectPx::new(8, 8, 8, 8), ColorBgra8::from_rgb(255, 0, 0))
        .map_err(|_| "fill3 失敗")?;
    let s3 = render_builder(&mut cpu, &b3, &resources)?;
    ensure_eq(s3.dirty_tiles, 1, "左上 8x8 変更は 1 タイル dirty 期待")?;
    let r3 = cpu.dirty_rects().first().copied().ok_or("r3 欠落")?;
    ensure_eq(r3.width, 64, "r3 幅 64 期待")?;
    ensure_eq(r3.height, 64, "r3 高 64 期待")?;

    let mut b4 = b3;
    b4.try_fill_rect(
        0,
        RectPx::new(56, 8, 20, 8),
        ColorBgra8::from_rgb(0, 255, 0),
    )
    .map_err(|_| "fill4 失敗")?;
    let s4 = render_builder(&mut cpu, &b4, &resources)?;
    ensure_eq(s4.dirty_tiles, 2, "境界 x=64 またぎは 2 タイル dirty 期待")?;
    ensure_eq(s4.dirty_rect_count, 1, "水平結合で 1 矩形期待")?;
    let r4 = cpu.dirty_rects().first().copied().ok_or("r4 欠落")?;
    ensure_eq(r4.width, 128, "r4 幅 128 期待")?;
    ensure_eq(r4.height, 64, "r4 高 64 期待")
}

fn cpu_11_headless_pal_write_only_sync() -> TestResult {
    let mut pal = GuiPal::create_headless(DPI_SCALE_100_Q8_8);
    let win = pal
        .try_create_window(
            &WindowDescriptor::new("sync", 128, 64).with_visibility(WindowVisibility::Hidden),
        )
        .map_err(|_| "window 生成失敗")?;
    let mut cpu = CpuBackend::new();
    let resources = ResourceStore::new();

    let mut b = DisplayListBuilder::new(
        128,
        64,
        DPI_SCALE_100_Q8_8,
        ColorBgra8::from_rgb(10, 20, 30),
    );
    b.try_fill_rect(
        0,
        RectPx::new(4, 4, 30, 30),
        ColorBgra8::from_rgb(240, 80, 40),
    )
    .map_err(|_| "fill 失敗")?;
    let raw1 = b.try_finish_raw().map_err(|_| "raw1 失敗")?;
    let dl1 = DisplayList::try_decode(&raw1, &DisplayListQuota::new()).map_err(|_| "dl1 失敗")?;
    let _ = cpu
        .try_present_to_pal(&mut pal, win, &dl1, &resources)
        .map_err(|_| "present1 失敗")?;
    ensure_eq(
        pal.try_read_headless_pixels(win)
            .map_err(|_| "read1 失敗")?,
        cpu.framebuffer_bgra8(),
        "frame1 同期不一致",
    )?;

    b.try_fill_rect(
        0,
        RectPx::new(72, 12, 24, 24),
        ColorBgra8::from_rgb(40, 220, 120),
    )
    .map_err(|_| "fill2 失敗")?;
    let raw2 = b.try_finish_raw().map_err(|_| "raw2 失敗")?;
    let dl2 = DisplayList::try_decode(&raw2, &DisplayListQuota::new()).map_err(|_| "dl2 失敗")?;
    let _ = cpu
        .try_present_to_pal(&mut pal, win, &dl2, &resources)
        .map_err(|_| "present2 失敗")?;
    ensure_eq(
        pal.try_read_headless_pixels(win)
            .map_err(|_| "read2 失敗")?,
        cpu.framebuffer_bgra8(),
        "frame2 同期不一致",
    )
}
