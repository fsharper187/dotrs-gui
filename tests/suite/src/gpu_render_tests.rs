use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use dotrs_font::DfntFont;
use dotrs_fontc::{CompileOptions, MemorySourceResolver, compile_pack_from_toml};
use dotrs_gui::{
    ColorBgra8, DisplayList, DisplayListBuilder, DisplayListQuota, DlGlyphInstance, FontSlotId,
    GpuBackend, GpuBackendConfig, RectPx, ResourceStore, SwapchainLifecycle, WindowPresentOutcome,
    WindowRenderJob,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, GuiPal, WindowDescriptor, WindowKind, WindowVisibility};

use crate::{TestCase, TestResult, ensure, ensure_eq, max_buffer_diff, read_pixel_bgra8};

pub const CASES: &[TestCase] = &[
    (
        "gpu_01_single_device_multi_swapchain_dirty_only",
        gpu_01_single_device_multi_swapchain_dirty_only,
    ),
    (
        "gpu_02_swapchain_nonstop_resize_and_minimized_recovery",
        gpu_02_swapchain_nonstop_resize_and_minimized_recovery,
    ),
    (
        "gpu_03_pipeline_cache_48b_cold_to_warm_and_corrupt_fallback",
        gpu_03_pipeline_cache_48b_cold_to_warm_and_corrupt_fallback,
    ),
    (
        "gpu_04_glyph_atlas_forced_full_mid_frame_flush_and_subpixel_switch",
        gpu_04_glyph_atlas_forced_full_mid_frame_flush_and_subpixel_switch,
    ),
    (
        "gpu_05_stream_slot_partial_dirty_upload_and_bindgroup_fallback",
        gpu_05_stream_slot_partial_dirty_upload_and_bindgroup_fallback,
    ),
];

fn finish_dl(builder: &DisplayListBuilder) -> Result<DisplayList, &'static str> {
    let raw = builder.try_finish_raw().map_err(|_| "DL raw 直列化失敗")?;
    DisplayList::try_decode(&raw, &DisplayListQuota::new()).map_err(|_| "DL デコード失敗")
}

fn fill_bgra8_solid(width: u32, height: u32, color: ColorBgra8) -> Vec<u8> {
    let count = (width as usize).saturating_mul(height as usize);
    let mut out = Vec::with_capacity(count.saturating_mul(4));
    let px = color.to_bytes();
    for _ in 0..count {
        out.extend_from_slice(&px);
    }
    out
}

fn has_color_in_rect(
    fb: &[u8],
    stride: u32,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    expected: ColorBgra8,
) -> Result<bool, &'static str> {
    for y in y0..y1 {
        for x in x0..x1 {
            if read_pixel_bgra8(fb, stride, x, y)? == expected {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn build_multi_glyph_dfnt_for_flush() -> Result<(Vec<u8>, Vec<u32>), &'static str> {
    let mut resolver = MemorySourceResolver::new();
    let mut toml = String::from(concat!(
        "[pack]\n",
        "name = \"GuiAtlasFlush\"\n",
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
        "ppem_y = 20\n",
        "half_cell_w = 10\n",
        "line_height_px = 20\n",
        "ascender_px = 16\n",
        "descender_px = -4\n",
        "pixel_format = \"alpha_8bpp\"\n",
        "rasterize_vectors = false\n",
        "[[layers]]\n",
        "kind = \"tier0_builtin\"\n",
        "only_notdef = true\n",
    ));

    let chars = ['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L'];
    for (idx, ch) in chars.iter().enumerate() {
        let code = *ch as u32;
        let path = format!("g{idx}.dglyph");
        let mut dg = format!(
            "DGLYPH 1\nUNITS_PER_EM 1024\nGLYPH U+{code:04X}\nWIDTH 2\nFIT stretch_full_cell\nBITMAP 20 20\n"
        );
        for row in 0..20usize {
            for col in 0..20usize {
                let border = row == 0 || row == 19 || col == 0 || col == 19;
                let diag = (row.saturating_add(idx)) % 5 == 0 || (col.saturating_add(idx)) % 5 == 0;
                dg.push(if border || diag { '#' } else { '.' });
            }
            dg.push('\n');
        }
        dg.push_str(concat!(
            "END_BITMAP\n",
            "CONTOUR\n",
            "M 64 64\n",
            "L 960 64\n",
            "L 960 768\n",
            "L 64 768\n",
            "Z\n",
            "END_CONTOUR\n",
            "END_GLYPH\n",
        ));
        resolver.insert_text(path.as_str(), dg.as_str());
        toml.push_str(&format!(
            "[[layers]]\nkind = \"dglyph\"\npath = \"{path}\"\n"
        ));
    }

    let compiled = compile_pack_from_toml(&toml, &resolver, CompileOptions::default())
        .map_err(|_| "fontc 複数グリフ合成失敗")?;
    let dfnt = DfntFont::try_load(&compiled.dfnt_bytes).map_err(|_| "合成 .dfnt ロード失敗")?;
    let mut glyph_ids = Vec::with_capacity(chars.len());
    for ch in chars {
        let lk = dfnt.lookup_char(ch);
        ensure(lk.is_present, "合成グリフが見つかりません")?;
        glyph_ids.push(lk.glyph_id.0);
    }
    Ok((compiled.dfnt_bytes, glyph_ids))
}

fn gpu_01_single_device_multi_swapchain_dirty_only() -> TestResult {
    let mut pal = GuiPal::try_create_default().map_err(|_| "default PAL 初期化失敗")?;
    let main_desc =
        WindowDescriptor::new("gpu-main", 128, 96).with_visibility(WindowVisibility::Hidden);
    let main_id = pal
        .try_create_window(&main_desc)
        .map_err(|_| "MainWindow 生成失敗")?;
    let tool_desc = WindowDescriptor::new("gpu-tool", 96, 64)
        .with_kind(WindowKind::ToolWindow { owner: main_id })
        .with_visibility(WindowVisibility::Hidden);
    let tool_id = pal
        .try_create_window(&tool_desc)
        .map_err(|_| "ToolWindow 生成失敗")?;

    let mut gpu =
        GpuBackend::try_create(GpuBackendConfig::new()).map_err(|_| "GpuBackend 初期化失敗")?;
    let resources = ResourceStore::new();

    let bg = ColorBgra8::from_rgb(12, 24, 36);
    let rect_color = ColorBgra8::from_rgb(220, 60, 40);
    let mut b_main = DisplayListBuilder::new(128, 96, DPI_SCALE_100_Q8_8, bg);
    b_main
        .try_fill_rect(0, RectPx::new(16, 16, 48, 32), rect_color)
        .map_err(|_| "main fill 失敗")?;
    let dl_main = finish_dl(&b_main)?;

    let mut b_tool = DisplayListBuilder::new(96, 64, DPI_SCALE_100_Q8_8, bg);
    b_tool
        .try_fill_rect(
            0,
            RectPx::new(8, 8, 32, 24),
            ColorBgra8::from_rgb(40, 200, 100),
        )
        .map_err(|_| "tool fill 失敗")?;
    let dl_tool = finish_dl(&b_tool)?;

    let jobs_both = [
        WindowRenderJob {
            window_id: main_id,
            dl: &dl_main,
            clear_bgra8: bg,
            is_dirty: true,
        },
        WindowRenderJob {
            window_id: tool_id,
            dl: &dl_tool,
            clear_bgra8: bg,
            is_dirty: true,
        },
    ];
    let n1 = gpu
        .try_render_dirty_windows(&pal, &jobs_both, &resources)
        .map_err(|_| "初回 2 窓描画失敗")?;
    ensure_eq(n1, 2, "初回 dirty 描画窓数は 2 期待")?;
    ensure_eq(gpu.swapchain_window_count(), 2, "Swapchain 管理数 2 期待")?;

    let jobs_one = [
        WindowRenderJob {
            window_id: main_id,
            dl: &dl_main,
            clear_bgra8: bg,
            is_dirty: true,
        },
        WindowRenderJob {
            window_id: tool_id,
            dl: &dl_tool,
            clear_bgra8: bg,
            is_dirty: false,
        },
    ];
    let n2 = gpu
        .try_render_dirty_windows(&pal, &jobs_one, &resources)
        .map_err(|_| "第 2 フレーム選択描画失敗")?;
    ensure_eq(n2, 1, "非 dirty 窓スキップ時は 1 窓のみ描画期待")?;

    let mut readback = Vec::new();
    let _stats = gpu
        .try_render_window_and_readback_bgra8(
            &pal,
            main_id,
            &dl_main,
            &resources,
            bg,
            &mut readback,
        )
        .map_err(|_| "Swapchain readback 失敗")?;
    ensure_eq(readback.len(), 128 * 96 * 4, "readback バイト長不一致")?;
    let stride = 128 * 4;
    ensure_eq(
        read_pixel_bgra8(&readback, stride, 24, 24)?,
        rect_color,
        "描画矩形色が不一致",
    )?;
    ensure_eq(
        read_pixel_bgra8(&readback, stride, 4, 4)?,
        bg,
        "背景クリア色が不一致",
    )?;

    gpu.notify_window_destroyed(tool_id);
    gpu.notify_window_destroyed(main_id);
    ensure_eq(gpu.swapchain_window_count(), 0, "破棄後 Swapchain 0 期待")?;
    pal.try_destroy_window(main_id)
        .map_err(|_| "MainWindow 破棄失敗")
}

fn gpu_02_swapchain_nonstop_resize_and_minimized_recovery() -> TestResult {
    let mut pal = GuiPal::try_create_default().map_err(|_| "default PAL 初期化失敗")?;
    let win_id = pal
        .try_create_window(
            &WindowDescriptor::new("gpu-resize", 160, 120)
                .with_visibility(WindowVisibility::Hidden),
        )
        .map_err(|_| "resize 窓生成失敗")?;
    let mut gpu =
        GpuBackend::try_create(GpuBackendConfig::new()).map_err(|_| "GpuBackend 初期化失敗")?;
    let resources = ResourceStore::new();

    let c1 = ColorBgra8::from_rgb(30, 60, 180);
    let bg = ColorBgra8::from_rgb(10, 10, 14);
    let mut b1 = DisplayListBuilder::new(160, 120, DPI_SCALE_100_Q8_8, bg);
    b1.try_fill_rect(0, RectPx::new(20, 20, 60, 40), c1)
        .map_err(|_| "fill1 失敗")?;
    let dl1 = finish_dl(&b1)?;

    let mut out1 = Vec::new();
    let st1 = gpu
        .try_render_window_and_readback_bgra8(&pal, win_id, &dl1, &resources, bg, &mut out1)
        .map_err(|_| "160x120 描画失敗")?;
    ensure(
        matches!(
            st1.outcome,
            WindowPresentOutcome::Presented | WindowPresentOutcome::PresentedSuboptimal
        ),
        "初期描画 Present 失敗",
    )?;
    ensure_eq(out1.len(), 160 * 120 * 4, "160x120 バイト長不一致")?;
    ensure_eq(
        read_pixel_bgra8(&out1, 160 * 4, 30, 30)?,
        c1,
        "160x120 矩形色不一致",
    )?;

    let min_state = gpu
        .try_resize_window(win_id, 0, 0)
        .map_err(|_| "0x0 最小化遷移失敗")?;
    ensure_eq(
        min_state,
        SwapchainLifecycle::Minimized,
        "0x0 リサイズ時は Minimized 期待",
    )?;

    let active_state = gpu
        .try_resize_window(win_id, 200, 140)
        .map_err(|_| "200x140 復帰リサイズ失敗")?;
    ensure_eq(
        active_state,
        SwapchainLifecycle::Active,
        "復帰リサイズ時は Active 期待",
    )?;

    let c2 = ColorBgra8::from_rgb(240, 140, 20);
    let mut b2 = DisplayListBuilder::new(200, 140, DPI_SCALE_100_Q8_8, bg);
    b2.try_fill_rect(0, RectPx::new(100, 60, 80, 60), c2)
        .map_err(|_| "fill2 失敗")?;
    let dl2 = finish_dl(&b2)?;

    let mut out2 = Vec::new();
    let _st2 = gpu
        .try_render_window_and_readback_bgra8(&pal, win_id, &dl2, &resources, bg, &mut out2)
        .map_err(|_| "200x140 復帰後描画失敗")?;
    ensure_eq(out2.len(), 200 * 140 * 4, "200x140 バイト長不一致")?;
    ensure_eq(
        read_pixel_bgra8(&out2, 200 * 4, 140, 90)?,
        c2,
        "200x140 矩形色不一致",
    )?;

    gpu.notify_window_destroyed(win_id);
    pal.try_destroy_window(win_id)
        .map_err(|_| "resize 窓破棄失敗")
}

fn gpu_03_pipeline_cache_48b_cold_to_warm_and_corrupt_fallback() -> TestResult {
    let resources = ResourceStore::new();
    let bg = ColorBgra8::from_rgb(8, 16, 24);
    let fg = ColorBgra8::from_rgb(200, 180, 40);
    let mut b = DisplayListBuilder::new(64, 64, DPI_SCALE_100_Q8_8, bg);
    b.try_fill_rect(0, RectPx::new(8, 8, 24, 24), fg)
        .map_err(|_| "fill 失敗")?;
    let dl = finish_dl(&b)?;

    let mut gpu_cold =
        GpuBackend::try_create(GpuBackendConfig::new()).map_err(|_| "Cold GpuBackend 失敗")?;
    ensure(
        !gpu_cold.was_pipeline_cache_warm_loaded(),
        "Cold 時は warm_loaded=false 期待",
    )?;
    let mut fb = Vec::new();
    let _ = gpu_cold
        .try_render_offscreen_bgra8(64, 64, &dl, &resources, bg, &mut fb)
        .map_err(|_| "Cold 描画失敗")?;
    let cache_bytes = gpu_cold
        .try_export_pipeline_cache_bytes()
        .map_err(|_| "PipelineCache エクスポート失敗")?;
    ensure(cache_bytes.len() >= 48, "48B 未満の PipelineCache 出力")?;
    ensure_eq(
        cache_bytes.get(..6),
        Some(b"DGPUPC".as_slice()),
        "DGPUPC マジック不一致",
    )?;

    let warm_cfg = GpuBackendConfig {
        initial_pipeline_cache: Some(&cache_bytes),
        ..GpuBackendConfig::new()
    };
    let mut gpu_warm = GpuBackend::try_create(warm_cfg).map_err(|_| "Warm GpuBackend 失敗")?;
    ensure(
        gpu_warm.was_pipeline_cache_warm_loaded(),
        "Warm 再読込時は warm_loaded=true 期待",
    )?;
    let _ = gpu_warm
        .try_render_offscreen_bgra8(64, 64, &dl, &resources, bg, &mut fb)
        .map_err(|_| "Warm 描画失敗")?;
    ensure_eq(
        read_pixel_bgra8(&fb, 64 * 4, 12, 12)?,
        fg,
        "Warm 描画色不一致",
    )?;

    let mut corrupt = cache_bytes.clone();
    if let Some(last) = corrupt.last_mut() {
        *last ^= 0xFF;
    }
    let bad_cfg = GpuBackendConfig {
        initial_pipeline_cache: Some(&corrupt),
        ..GpuBackendConfig::new()
    };
    let mut gpu_bad =
        GpuBackend::try_create(bad_cfg).map_err(|_| "破損キャッシュ時はコールド縮退期待")?;
    ensure(
        !gpu_bad.was_pipeline_cache_warm_loaded(),
        "破損キャッシュで warm_loaded=true になりました",
    )?;
    let _ = gpu_bad
        .try_render_offscreen_bgra8(64, 64, &dl, &resources, bg, &mut fb)
        .map_err(|_| "破損後コールド描画失敗")?;
    ensure_eq(
        read_pixel_bgra8(&fb, 64 * 4, 12, 12)?,
        fg,
        "破損後コールド描画色不一致",
    )
}

fn gpu_04_glyph_atlas_forced_full_mid_frame_flush_and_subpixel_switch() -> TestResult {
    let (dfnt_bytes, glyph_ids) = build_multi_glyph_dfnt_for_flush()?;
    let mut resources = ResourceStore::new();
    resources
        .try_register_dfnt(FontSlotId(1), dfnt_bytes)
        .map_err(|_| "dfnt 登録失敗")?;

    let bg = ColorBgra8::from_rgb(10, 12, 18);
    let panel = ColorBgra8::from_rgb(24, 48, 96);
    let fg_first = ColorBgra8::from_rgb(255, 64, 64);
    let fg_last = ColorBgra8::from_rgb(64, 255, 128);
    let fg_mid = ColorBgra8::from_rgb(240, 220, 40);

    let mut glyphs = Vec::with_capacity(glyph_ids.len());
    for (idx, &gid) in glyph_ids.iter().enumerate() {
        let color = if idx == 0 {
            fg_first
        } else if idx.saturating_add(1) == glyph_ids.len() {
            fg_last
        } else {
            fg_mid
        };
        let x_px = 8i32.saturating_add((idx as i32).saturating_mul(26));
        glyphs.push(DlGlyphInstance {
            glyph_id: gid,
            x_px,
            baseline_y_px: 44,
            fg_bgra8: color.to_bytes(),
        });
    }

    let mut b = DisplayListBuilder::new(340, 64, DPI_SCALE_100_Q8_8, bg);
    b.try_fill_rect(0, RectPx::new(0, 0, 340, 64), panel)
        .map_err(|_| "背景パネル描画失敗")?;
    b.try_draw_glyph_run(0, FontSlotId(1), 20, None, &glyphs, false)
        .map_err(|_| "R8 glyph run 失敗")?;
    let dl_r8 = finish_dl(&b)?;

    let cfg_r8 = GpuBackendConfig {
        atlas_width: 64,
        atlas_height: 64,
        allow_subpixel_glyphs: false,
        ..GpuBackendConfig::new()
    };
    let mut gpu_r8 = GpuBackend::try_create(cfg_r8).map_err(|_| "小アトラス R8 Gpu 失敗")?;
    ensure(
        !gpu_r8.is_subpixel_atlas_enabled(),
        "allow_subpixel=false でサブピクセル無効期待",
    )?;

    let mut fb = Vec::new();
    let st_r8 = gpu_r8
        .try_render_offscreen_bgra8(340, 64, &dl_r8, &resources, bg, &mut fb)
        .map_err(|_| "R8 アトラスフラッシュ描画失敗")?;
    ensure(
        st_r8.atlas_mid_frame_flushes >= 1,
        "64x64 アトラス途中フラッシュ >= 1 期待",
    )?;
    ensure(
        st_r8.atlas_generation_resets >= 1,
        "64x64 アトラス世代リセット >= 1 期待",
    )?;
    ensure(
        !st_r8.used_dual_source_subpixel,
        "R8 モードで Dual-Source が使われました",
    )?;

    let stride = 340 * 4;
    ensure(
        has_color_in_rect(&fb, stride, 4, 20, 32, 56, fg_first)?,
        "先頭グリフ描画欠落",
    )?;
    let last_x =
        8u32.saturating_add(((glyph_ids.len().saturating_sub(1)) as u32).saturating_mul(26));
    ensure(
        has_color_in_rect(
            &fb,
            stride,
            last_x.saturating_sub(4),
            20,
            last_x.saturating_add(24),
            56,
            fg_last,
        )?,
        "世代リセット後の末尾グリフ描画欠落",
    )?;
    // 不透明背景パネル色とグリフ間ガター余白の非汚染を確認
    ensure_eq(
        read_pixel_bgra8(&fb, stride, 32, 40)?,
        panel,
        "先頭グリフ右余白・ガター汚染またはパネル消去検出",
    )?;

    let mut b_sub = DisplayListBuilder::new(340, 64, DPI_SCALE_100_Q8_8, bg);
    b_sub
        .try_fill_rect(0, RectPx::new(0, 0, 340, 64), panel)
        .map_err(|_| "サブピクセル背景パネル失敗")?;
    b_sub
        .try_draw_glyph_run(0, FontSlotId(1), 20, None, &glyphs, true)
        .map_err(|_| "Subpixel glyph run 失敗")?;
    let dl_sub = finish_dl(&b_sub)?;

    let cfg_sub = GpuBackendConfig {
        atlas_width: 64,
        atlas_height: 64,
        allow_subpixel_glyphs: true,
        ..GpuBackendConfig::new()
    };
    let mut gpu_sub = GpuBackend::try_create(cfg_sub).map_err(|_| "小アトラス Sub Gpu 失敗")?;
    let st_sub = gpu_sub
        .try_render_offscreen_bgra8(340, 64, &dl_sub, &resources, bg, &mut fb)
        .map_err(|_| "Subpixel アトラスフラッシュ描画失敗")?;
    if gpu_sub.is_subpixel_atlas_enabled() {
        ensure(
            st_sub.used_dual_source_subpixel,
            "Dual-Source 対応時は used_dual_source_subpixel=true 期待",
        )?;
    }
    ensure(
        st_sub.atlas_mid_frame_flushes >= 1,
        "Subpixel 小アトラス途中フラッシュ >= 1 期待",
    )
}

fn gpu_05_stream_slot_partial_dirty_upload_and_bindgroup_fallback() -> TestResult {
    let mut resources = ResourceStore::new();
    let sid = resources
        .try_create_stream_slot(256, 256)
        .map_err(|_| "StreamSlot 256x256 作成失敗")?;
    let base_col = ColorBgra8::from_rgb(20, 80, 200);
    let patch_col = ColorBgra8::from_rgb(20, 220, 60);
    let init_px = fill_bgra8_solid(256, 256, base_col);
    resources
        .try_update_stream_full(sid, 256, 256, &init_px)
        .map_err(|_| "StreamSlot 初期転送失敗")?;

    let bg = ColorBgra8::BLACK;
    let mut b = DisplayListBuilder::new(256, 256, DPI_SCALE_100_Q8_8, bg);
    b.try_blit_stream(
        0,
        RectPx::new(0, 0, 256, 256),
        sid,
        None,
        ColorBgra8::WHITE,
        false,
    )
    .map_err(|_| "blit_stream 失敗")?;
    let dl = finish_dl(&b)?;

    let mut gpu_auto =
        GpuBackend::try_create(GpuBackendConfig::new()).map_err(|_| "Gpu auto 作成失敗")?;
    let mut fb_auto = Vec::new();
    let _st1 = gpu_auto
        .try_render_offscreen_bgra8(256, 256, &dl, &resources, bg, &mut fb_auto)
        .map_err(|_| "Stream 初回描画失敗")?;

    let patch = fill_bgra8_solid(16, 16, patch_col);
    resources
        .try_update_stream_rect(sid, 40, 48, 16, 16, &patch, 16 * 4)
        .map_err(|_| "Stream 16x16 部分更新失敗")?;
    let st2 = gpu_auto
        .try_render_offscreen_bgra8(256, 256, &dl, &resources, bg, &mut fb_auto)
        .map_err(|_| "Stream 部分更新描画失敗")?;
    ensure_eq(
        st2.stream_upload_regions,
        1,
        "Stream 部分転送矩形件数は 1 期待",
    )?;
    ensure_eq(
        st2.stream_upload_bytes,
        1024,
        "16x16 部分転送バイト数は 1024 期待",
    )?;
    ensure_eq(
        read_pixel_bgra8(&fb_auto, 256 * 4, 48, 56)?,
        patch_col,
        "更新領域ピクセル色不一致",
    )?;
    ensure_eq(
        read_pixel_bgra8(&fb_auto, 256 * 4, 10, 10)?,
        base_col,
        "非更新領域ピクセル色不一致",
    )?;

    let bg_cfg = GpuBackendConfig {
        force_bind_group_fallback: true,
        ..GpuBackendConfig::new()
    };
    let mut gpu_bg = GpuBackend::try_create(bg_cfg).map_err(|_| "Gpu BindGroup 作成失敗")?;
    ensure(!gpu_bg.use_bindless(), "BindGroup フォールバック強制失敗")?;
    let mut fb_bg = Vec::new();
    let _st_bg = gpu_bg
        .try_render_offscreen_bgra8(256, 256, &dl, &resources, bg, &mut fb_bg)
        .map_err(|_| "BindGroup 描画失敗")?;
    ensure_eq(
        max_buffer_diff(&fb_auto, &fb_bg)?,
        0,
        "Bindless と BindGroup フォールバックの出力不一致",
    )
}
