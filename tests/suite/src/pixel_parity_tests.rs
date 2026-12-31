use alloc::vec::Vec;

use dotrs_font::DfntFont;
use dotrs_fontc::{CompileOptions, MemorySourceResolver, compile_pack_from_toml};
use dotrs_gui::{
    ColorBgra8, CpuBackend, DisplayList, DisplayListBuilder, DisplayListQuota, DlGlyphInstance,
    DlSrcRect, FontSlotId, GpuBackend, GpuBackendConfig, PointPx, RectPx, ResourceStore,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, GuiPal, WindowDescriptor, WindowVisibility};

use crate::{TestCase, TestResult, ensure, ensure_eq, max_buffer_diff, read_pixel_bgra8};

pub const CASES: &[TestCase] = &[
    (
        "parity_01_opaque_rects_borders_and_clip_exact",
        parity_01_opaque_rects_borders_and_clip_exact,
    ),
    (
        "parity_02_early_z_opaque_order_and_occluded_translucent_exact",
        parity_02_early_z_opaque_order_and_occluded_translucent_exact,
    ),
    (
        "parity_03_tier0_multicolor_glyph_run_exact",
        parity_03_tier0_multicolor_glyph_run_exact,
    ),
    (
        "parity_04_blit_image_and_stream_nearest_exact",
        parity_04_blit_image_and_stream_nearest_exact,
    ),
    (
        "parity_05_premul_alpha_blend_within_2lsb",
        parity_05_premul_alpha_blend_within_2lsb,
    ),
    (
        "parity_06_rounded_rect_opaque_and_semi_within_2lsb",
        parity_06_rounded_rect_opaque_and_semi_within_2lsb,
    ),
    (
        "parity_07_lines_triangle_and_dfnt_alpha8_within_2lsb",
        parity_07_lines_triangle_and_dfnt_alpha8_within_2lsb,
    ),
    (
        "parity_08_swapchain_readback_matches_cpu_exact",
        parity_08_swapchain_readback_matches_cpu_exact,
    ),
];

fn finish_dl(builder: &DisplayListBuilder) -> Result<DisplayList, &'static str> {
    let raw = builder.try_finish_raw().map_err(|_| "DL raw 直列化失敗")?;
    DisplayList::try_decode(&raw, &DisplayListQuota::new()).map_err(|_| "DL デコード失敗")
}

fn render_cpu_and_gpu(
    width: u32,
    height: u32,
    dl: &DisplayList,
    resources: &ResourceStore,
    clear: ColorBgra8,
    allow_subpixel: bool,
) -> Result<(Vec<u8>, Vec<u8>), &'static str> {
    let mut cpu = CpuBackend::new();
    let _ = cpu.try_render(dl, resources).map_err(|_| "CPU 描画失敗")?;
    let cpu_fb = cpu.framebuffer_bgra8().to_vec();

    let cfg = GpuBackendConfig {
        allow_subpixel_glyphs: allow_subpixel,
        ..GpuBackendConfig::new()
    };
    let mut gpu = GpuBackend::try_create(cfg).map_err(|_| "GPU 初期化失敗")?;
    let mut gpu_fb = Vec::new();
    let _ = gpu
        .try_render_offscreen_bgra8(width, height, dl, resources, clear, &mut gpu_fb)
        .map_err(|_| "GPU オフスクリーン描画失敗")?;
    Ok((cpu_fb, gpu_fb))
}

fn parity_01_opaque_rects_borders_and_clip_exact() -> TestResult {
    let bg = ColorBgra8::from_rgb(14, 22, 34);
    let mut b = DisplayListBuilder::new(96, 96, DPI_SCALE_100_Q8_8, bg);
    b.try_fill_rect(
        0,
        RectPx::new(4, 4, 30, 24),
        ColorBgra8::from_rgb(220, 50, 40),
    )
    .map_err(|_| "fill1 失敗")?;
    b.try_border_rect(
        0,
        RectPx::new(44, 6, 42, 30),
        3,
        ColorBgra8::from_rgb(40, 210, 90),
    )
    .map_err(|_| "border 失敗")?;
    let clip = b
        .try_push_clip(RectPx::new(20, 44, 44, 36))
        .map_err(|_| "clip 失敗")?;
    b.try_fill_rect(
        clip,
        RectPx::new(0, 30, 96, 66),
        ColorBgra8::from_rgb(50, 120, 240),
    )
    .map_err(|_| "clipped fill 失敗")?;
    b.try_border_rect(
        clip,
        RectPx::new(16, 40, 52, 44),
        2,
        ColorBgra8::from_rgb(250, 210, 30),
    )
    .map_err(|_| "clipped border 失敗")?;

    let dl = finish_dl(&b)?;
    let (cpu_fb, gpu_fb) = render_cpu_and_gpu(96, 96, &dl, &ResourceStore::new(), bg, false)?;
    ensure_eq(
        max_buffer_diff(&cpu_fb, &gpu_fb)?,
        0,
        "不透明矩形・枠線・クリップ境界が完全一致しません",
    )
}

fn parity_02_early_z_opaque_order_and_occluded_translucent_exact() -> TestResult {
    let bg = ColorBgra8::from_rgb(8, 12, 16);
    let front_opaque = ColorBgra8::from_rgb(10, 220, 140);
    let mut b = DisplayListBuilder::new(96, 96, DPI_SCALE_100_Q8_8, bg);
    // 重なり合う 4 枚の不透明矩形（奥→手前）
    b.try_fill_rect(
        0,
        RectPx::new(8, 8, 56, 56),
        ColorBgra8::from_rgb(200, 40, 40),
    )
    .map_err(|_| "occ0 失敗")?;
    b.try_fill_rect(
        0,
        RectPx::new(20, 16, 56, 56),
        ColorBgra8::from_rgb(40, 80, 230),
    )
    .map_err(|_| "occ1 失敗")?;
    b.try_fill_rect(
        0,
        RectPx::new(32, 24, 52, 52),
        ColorBgra8::from_rgb(230, 190, 30),
    )
    .map_err(|_| "occ2 失敗")?;
    // 背面半透明矩形（次の完全不透明矩形に完全遮蔽される）
    b.try_fill_rect(
        0,
        RectPx::new(10, 40, 76, 46),
        ColorBgra8::from_rgba_straight(255, 0, 255, 160),
    )
    .map_err(|_| "semi behind 失敗")?;
    // 手前完全不透明矩形
    b.try_fill_rect(0, RectPx::new(24, 48, 48, 30), front_opaque)
        .map_err(|_| "front opaque 失敗")?;

    let dl = finish_dl(&b)?;
    let (cpu_fb, gpu_fb) = render_cpu_and_gpu(96, 96, &dl, &ResourceStore::new(), bg, false)?;
    ensure_eq(
        max_buffer_diff(&cpu_fb, &gpu_fb)?,
        0,
        "Early-Z 遮蔽勝敗（背面半透明の棄却含む）が完全一致しません",
    )?;
    ensure_eq(
        read_pixel_bgra8(&gpu_fb, 96 * 4, 40, 60)?,
        front_opaque,
        "背面半透明が手前不透明領域に混入しています",
    )
}

fn parity_03_tier0_multicolor_glyph_run_exact() -> TestResult {
    let bg = ColorBgra8::from_rgb(16, 18, 28);
    let text = "DOTRS-02";
    let palette = [
        ColorBgra8::from_rgb(255, 64, 64),
        ColorBgra8::from_rgb(64, 255, 64),
        ColorBgra8::from_rgb(80, 160, 255),
        ColorBgra8::from_rgb(255, 220, 40),
    ];
    let mut glyphs = Vec::new();
    for (i, ch) in text.chars().enumerate() {
        let fg = match palette.get(i % palette.len()) {
            Some(&c) => c,
            None => ColorBgra8::WHITE,
        };
        glyphs.push(DlGlyphInstance {
            glyph_id: ch as u32,
            x_px: 8i32.saturating_add((i as i32).saturating_mul(10)),
            baseline_y_px: 24,
            fg_bgra8: fg.to_bytes(),
        });
    }
    let mut b = DisplayListBuilder::new(96, 36, DPI_SCALE_100_Q8_8, bg);
    b.try_draw_glyph_run(0, FontSlotId::TIER0, 16, None, &glyphs, false)
        .map_err(|_| "Tier0 glyph run 失敗")?;

    let dl = finish_dl(&b)?;
    let (cpu_fb, gpu_fb) = render_cpu_and_gpu(96, 36, &dl, &ResourceStore::new(), bg, false)?;
    ensure_eq(
        max_buffer_diff(&cpu_fb, &gpu_fb)?,
        0,
        "Tier0Font 多色グリフランが完全一致しません",
    )
}

fn build_asymmetric_pattern_4x4() -> Vec<u8> {
    let colors = [
        ColorBgra8::from_rgb(255, 0, 0),
        ColorBgra8::from_rgb(0, 255, 0),
        ColorBgra8::from_rgb(0, 0, 255),
        ColorBgra8::from_rgb(255, 255, 0),
        ColorBgra8::from_rgb(255, 0, 255),
        ColorBgra8::from_rgb(0, 255, 255),
        ColorBgra8::from_rgb(200, 120, 40),
        ColorBgra8::from_rgb(40, 200, 120),
        ColorBgra8::from_rgb(120, 40, 200),
        ColorBgra8::from_rgb(240, 240, 240),
        ColorBgra8::from_rgb(30, 30, 30),
        ColorBgra8::from_rgb(180, 90, 90),
        ColorBgra8::from_rgb(90, 180, 90),
        ColorBgra8::from_rgb(90, 90, 180),
        ColorBgra8::from_rgb(220, 180, 60),
        ColorBgra8::from_rgb(60, 180, 220),
    ];
    let mut out = Vec::with_capacity(16 * 4);
    for c in colors {
        out.extend_from_slice(&c.to_bytes());
    }
    out
}

fn parity_04_blit_image_and_stream_nearest_exact() -> TestResult {
    let mut resources = ResourceStore::new();
    let pat = build_asymmetric_pattern_4x4();
    let img_id = resources
        .try_register_image_bgra8(4, 4, pat.clone())
        .map_err(|_| "画像登録失敗")?;
    let sid = resources
        .try_create_stream_slot(4, 4)
        .map_err(|_| "stream 作成失敗")?;
    resources
        .try_update_stream_full(sid, 4, 4, &pat)
        .map_err(|_| "stream 更新失敗")?;

    let bg = ColorBgra8::from_rgb(12, 12, 12);
    let mut b = DisplayListBuilder::new(64, 32, DPI_SCALE_100_Q8_8, bg);
    // 1:1 等倍
    b.try_blit_image(
        0,
        RectPx::new(4, 4, 4, 4),
        img_id,
        None,
        ColorBgra8::WHITE,
        false,
    )
    .map_err(|_| "1:1 image 失敗")?;
    // 2x 整数拡大
    b.try_blit_image(
        0,
        RectPx::new(12, 4, 8, 8),
        img_id,
        None,
        ColorBgra8::WHITE,
        false,
    )
    .map_err(|_| "2x image 失敗")?;
    // DlSrcRect 部分切り出し 2x 拡大
    b.try_blit_image(
        0,
        RectPx::new(24, 4, 4, 4),
        img_id,
        Some(DlSrcRect {
            x: 1,
            y: 2,
            width: 2,
            height: 2,
        }),
        ColorBgra8::WHITE,
        false,
    )
    .map_err(|_| "srcrect image 失敗")?;
    // StreamSlot 2x 拡大
    b.try_blit_stream(
        0,
        RectPx::new(36, 4, 8, 8),
        sid,
        None,
        ColorBgra8::WHITE,
        false,
    )
    .map_err(|_| "2x stream 失敗")?;

    let dl = finish_dl(&b)?;
    let (cpu_fb, gpu_fb) = render_cpu_and_gpu(64, 32, &dl, &resources, bg, false)?;
    ensure_eq(
        max_buffer_diff(&cpu_fb, &gpu_fb)?,
        0,
        "Nearest BlitImage / BlitStream が完全一致しません",
    )
}

fn parity_05_premul_alpha_blend_within_2lsb() -> TestResult {
    let bg = ColorBgra8::from_rgb(30, 50, 70);
    let mut b = DisplayListBuilder::new(80, 64, DPI_SCALE_100_Q8_8, bg);
    b.try_fill_rect(
        0,
        RectPx::new(8, 8, 48, 36),
        ColorBgra8::from_rgba_straight(255, 60, 40, 128),
    )
    .map_err(|_| "semi1 失敗")?;
    b.try_fill_rect(
        0,
        RectPx::new(24, 18, 44, 36),
        ColorBgra8::from_rgba_straight(40, 220, 100, 160),
    )
    .map_err(|_| "semi2 失敗")?;
    b.try_border_rect(
        0,
        RectPx::new(16, 12, 48, 40),
        4,
        ColorBgra8::from_rgba_straight(60, 120, 255, 192),
    )
    .map_err(|_| "semi border 失敗")?;

    let dl = finish_dl(&b)?;
    let (cpu_fb, gpu_fb) = render_cpu_and_gpu(80, 64, &dl, &ResourceStore::new(), bg, false)?;
    let diff = max_buffer_diff(&cpu_fb, &gpu_fb)?;
    ensure(diff <= 2, "Premultiplied Alpha ブレンド誤差が 2 LSB を超過")
}

fn parity_06_rounded_rect_opaque_and_semi_within_2lsb() -> TestResult {
    let bg = ColorBgra8::from_rgb(16, 20, 28);
    let opaque_fill = ColorBgra8::from_rgb(40, 130, 230);
    let opaque_border = ColorBgra8::from_rgb(245, 210, 40);
    let mut b = DisplayListBuilder::new(160, 80, DPI_SCALE_100_Q8_8, bg);
    b.try_rounded_rect(
        0,
        RectPx::new(8, 10, 64, 56),
        12,
        2,
        opaque_fill,
        opaque_border,
    )
    .map_err(|_| "opaque rounded 失敗")?;
    b.try_rounded_rect(
        0,
        RectPx::new(84, 10, 64, 56),
        10,
        3,
        ColorBgra8::from_rgba_straight(220, 60, 80, 160),
        ColorBgra8::from_rgba_straight(255, 255, 255, 200),
    )
    .map_err(|_| "semi rounded 失敗")?;

    let dl = finish_dl(&b)?;
    let (cpu_fb, gpu_fb) = render_cpu_and_gpu(160, 80, &dl, &ResourceStore::new(), bg, false)?;
    // 内接コア領域は完全一致 (max_diff == 0)
    ensure_eq(
        read_pixel_bgra8(&gpu_fb, 160 * 4, 40, 38)?,
        read_pixel_bgra8(&cpu_fb, 160 * 4, 40, 38)?,
        "不透明角丸の内接コア色が一致しません",
    )?;
    let diff = max_buffer_diff(&cpu_fb, &gpu_fb)?;
    ensure(diff <= 2, "角丸矩形 SDF AA 誤差が 2 LSB を超過")
}

fn build_single_dfnt_alpha8() -> Result<(Vec<u8>, u32), &'static str> {
    let mini_dglyph = concat!(
        "DGLYPH 1\n",
        "UNITS_PER_EM 1024\n",
        "GLYPH U+0041\n",
        "WIDTH 2\n",
        "FIT stretch_full_cell\n",
        "BITMAP 8 8\n",
        "..####..\n",
        ".##..##.\n",
        "##....##\n",
        "########\n",
        "##....##\n",
        "##....##\n",
        "##....##\n",
        "........\n",
        "END_BITMAP\n",
        "CONTOUR\n",
        "M 128 64\n",
        "L 896 64\n",
        "L 896 768\n",
        "L 128 768\n",
        "Z\n",
        "END_CONTOUR\n",
        "END_GLYPH\n",
    );
    let mini_toml = concat!(
        "[pack]\n",
        "name = \"ParityDfnt\"\n",
        "version = \"0.2.0\"\n",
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
        "path = \"a.dglyph\"\n",
    );
    let mut resolver = MemorySourceResolver::new();
    resolver.insert_text("a.dglyph", mini_dglyph);
    let compiled = compile_pack_from_toml(mini_toml, &resolver, CompileOptions::default())
        .map_err(|_| "ParityDfnt 合成失敗")?;
    let dfnt = DfntFont::try_load(&compiled.dfnt_bytes).map_err(|_| "ParityDfnt ロード失敗")?;
    let lk = dfnt.lookup_char('A');
    ensure(lk.is_present, "ParityDfnt 'A' 欠落")?;
    Ok((compiled.dfnt_bytes, lk.glyph_id.0))
}

fn parity_07_lines_triangle_and_dfnt_alpha8_within_2lsb() -> TestResult {
    let bg = ColorBgra8::from_rgb(10, 14, 20);
    let c_h = ColorBgra8::from_rgb(255, 80, 80);
    let c_v = ColorBgra8::from_rgb(80, 255, 80);
    let c_tri = ColorBgra8::from_rgb(180, 80, 255);
    let (dfnt_bytes, gid) = build_single_dfnt_alpha8()?;
    let mut resources = ResourceStore::new();
    resources
        .try_register_dfnt(FontSlotId(1), dfnt_bytes)
        .map_err(|_| "ParityDfnt 登録失敗")?;

    let mut b = DisplayListBuilder::new(96, 80, DPI_SCALE_100_Q8_8, bg);
    b.try_draw_line(0, PointPx::new(6, 10), PointPx::new(42, 10), 1, c_h)
        .map_err(|_| "水平線失敗")?;
    b.try_draw_line(0, PointPx::new(10, 18), PointPx::new(10, 62), 1, c_v)
        .map_err(|_| "垂直線失敗")?;
    b.try_draw_line(
        0,
        PointPx::new(18, 60),
        PointPx::new(44, 74),
        4,
        ColorBgra8::from_rgb(240, 160, 40),
    )
    .map_err(|_| "斜め太線失敗")?;
    b.try_fill_triangle(
        0,
        PointPx::new(30, 24),
        PointPx::new(72, 24),
        PointPx::new(50, 64),
        c_tri,
    )
    .map_err(|_| "三角形失敗")?;
    b.try_draw_glyph_run(
        0,
        FontSlotId(1),
        16,
        None,
        &[DlGlyphInstance {
            glyph_id: gid,
            x_px: 70,
            baseline_y_px: 20,
            fg_bgra8: ColorBgra8::from_rgb(255, 230, 90).to_bytes(),
        }],
        false,
    )
    .map_err(|_| "Alpha8 dfnt 失敗")?;

    let dl = finish_dl(&b)?;
    let (cpu_fb, gpu_fb) = render_cpu_and_gpu(96, 80, &dl, &resources, bg, false)?;
    // 水平・垂直 1px 線分と三角形内部は厳密一致
    ensure_eq(
        read_pixel_bgra8(&gpu_fb, 96 * 4, 24, 10)?,
        c_h,
        "水平 1px 線分不一致",
    )?;
    ensure_eq(
        read_pixel_bgra8(&gpu_fb, 96 * 4, 10, 40)?,
        c_v,
        "垂直 1px 線分不一致",
    )?;
    ensure_eq(
        read_pixel_bgra8(&gpu_fb, 96 * 4, 50, 40)?,
        c_tri,
        "三角形内部色不一致",
    )?;
    let diff = max_buffer_diff(&cpu_fb, &gpu_fb)?;
    ensure(diff <= 2, "線分・三角形・Alpha8 dfnt の誤差が 2 LSB を超過")
}

fn parity_08_swapchain_readback_matches_cpu_exact() -> TestResult {
    let mut pal = GuiPal::try_create_default().map_err(|_| "default PAL 初期化失敗")?;
    let win = pal
        .try_create_window(
            &WindowDescriptor::new("parity-swp", 128, 96).with_visibility(WindowVisibility::Hidden),
        )
        .map_err(|_| "Swapchain 窓作成失敗")?;
    let bg = ColorBgra8::from_rgb(20, 26, 36);
    let mut b = DisplayListBuilder::new(128, 96, DPI_SCALE_100_Q8_8, bg);
    b.try_fill_rect(
        0,
        RectPx::new(8, 8, 56, 48),
        ColorBgra8::from_rgb(230, 70, 50),
    )
    .map_err(|_| "fill1 失敗")?;
    b.try_fill_rect(
        0,
        RectPx::new(28, 24, 60, 44),
        ColorBgra8::from_rgb(50, 190, 110),
    )
    .map_err(|_| "fill2 失敗")?;
    b.try_draw_glyph_run(
        0,
        FontSlotId::TIER0,
        16,
        None,
        &[DlGlyphInstance {
            glyph_id: b'Z' as u32,
            x_px: 40,
            baseline_y_px: 52,
            fg_bgra8: ColorBgra8::WHITE.to_bytes(),
        }],
        false,
    )
    .map_err(|_| "glyph 失敗")?;
    let dl = finish_dl(&b)?;
    let resources = ResourceStore::new();

    let mut cpu = CpuBackend::new();
    let _ = cpu
        .try_render(&dl, &resources)
        .map_err(|_| "CPU 描画失敗")?;
    let mut gpu = GpuBackend::try_create(GpuBackendConfig::new()).map_err(|_| "GPU 初期化失敗")?;
    let mut gpu_fb = Vec::new();
    let _ = gpu
        .try_render_window_and_readback_bgra8(&pal, win, &dl, &resources, bg, &mut gpu_fb)
        .map_err(|_| "Swapchain readback 失敗")?;
    gpu.notify_window_destroyed(win);
    pal.try_destroy_window(win).map_err(|_| "窓破棄失敗")?;

    ensure_eq(
        max_buffer_diff(cpu.framebuffer_bgra8(), &gpu_fb)?,
        0,
        "実 Swapchain Readback が CpuBackend と完全一致しません",
    )
}
