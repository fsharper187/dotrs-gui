//! `v1.0.0` `dotrs-gpu` 遅延 GC・VRAM／外部メモリ完全回収監査。

#![cfg(feature = "gpu")]

use alloc::{format, string::String, vec::Vec};
use dotrs::System::Console;
use dotrs_font::DfntFont;
use dotrs_fontc::{CompileOptions, MemorySourceResolver, compile_pack_from_toml};
use dotrs_gpu::{
    BackendPreference, Device, DeviceDescriptor, DeviceResourceStats, Instance, InstanceDescriptor,
    TextureLayout, TransferBatch,
};
use dotrs_gui::gpu::{
    GlyphAcquireStatus, GpuGlyphAtlas, GpuGlyphAtlasConfig, GpuReadbackRing, GpuTextureTable,
    GpuTextureTableConfig,
};
use dotrs_gui::{
    ActiveBackendKind, App, ColorBgra8, CompositorGpuSurface, CompositorImportedSurface,
    DisplayList, DisplayListBuilder, DisplayListQuota, DlGlyphInstance, FrameCaptureConfig,
    FrameCaptureHub, GpuBackend, GpuBackendConfig, LoopMode, RectPx, ResourceStore, Sense, Signal,
    SizeSpec, SwapchainLifecycle, try_release_export_handle,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, GuiPal, WindowDescriptor, WindowVisibility};

use crate::{TestResult, ensure, ensure_eq};

const BG: ColorBgra8 = ColorBgra8::from_rgb(12, 18, 28);
const fn rgb(r: u8, g: u8, b: u8) -> ColorBgra8 {
    ColorBgra8::from_rgb(r, g, b)
}
const fn rc(x: i32, y: i32, w: u32, h: u32) -> RectPx {
    RectPx::new(x, y, w, h)
}
fn ok<T, E>(r: Result<T, E>, msg: &'static str) -> Result<T, &'static str> {
    r.map_err(|_| msg)
}
fn log_gc(line: &str) {
    Console::write_line(&format!("  [GC-AUDIT] {line}"));
}
fn fill_px(w: u32, h: u32, px: [u8; 4]) -> Vec<u8> {
    let n = (w as usize).saturating_mul(h as usize);
    let mut out = Vec::with_capacity(n.saturating_mul(4));
    for _ in 0..n {
        out.extend_from_slice(&px);
    }
    out
}
fn stats_eq(a: DeviceResourceStats, b: DeviceResourceStats) -> bool {
    a.live_buffers == b.live_buffers
        && a.live_textures == b.live_textures
        && a.live_texture_views == b.live_texture_views
        && a.live_samplers == b.live_samplers
        && a.live_bind_groups == b.live_bind_groups
        && a.live_bindless_tables == b.live_bindless_tables
        && a.live_pipelines == b.live_pipelines
        && a.live_swapchains == b.live_swapchains
}
fn wait_gc(dev: &Device) -> TestResult {
    let _ = ok(dev.try_wait_idle(), "GPU 待機失敗")?;
    let _ = ok(dev.try_collect_garbage(), "GPU GC 失敗")?;
    ensure_eq(dev.pending_retired_count(), 0, "遅延破棄残数が 0 以外")
}
fn gc_zero(dev: &Device, empty: DeviceResourceStats, tag: &'static str) -> TestResult {
    wait_gc(dev)?;
    ensure(stats_eq(ok(dev.try_resource_stats(), "統計")?, empty), tag)
}
fn create_dev(
    name: &str,
    mock: bool,
) -> Result<(Instance, Device, DeviceResourceStats), &'static str> {
    let mut d = InstanceDescriptor::new(name);
    if mock {
        d = d.with_backend(BackendPreference::Mock);
    }
    let inst = ok(Instance::try_create(&d), "Instance 失敗")?;
    let dev = ok(
        inst.try_create_device(&DeviceDescriptor::new()),
        "Device 失敗",
    )?;
    let empty = ok(dev.try_resource_stats(), "初期統計失敗")?;
    Ok((inst, dev, empty))
}
fn fin_dl(b: &DisplayListBuilder) -> Result<DisplayList, &'static str> {
    let raw = ok(b.try_finish_raw(), "DL 直列化失敗")?;
    ok(
        DisplayList::try_decode(&raw, &DisplayListQuota::new()),
        "DL 復号",
    )
}
fn render_os(
    gpu: &mut GpuBackend,
    w: u32,
    h: u32,
    dl: &DisplayList,
    res: &ResourceStore,
    out: &mut Vec<u8>,
) -> Result<dotrs_gui::GpuFrameStats, &'static str> {
    ok(
        gpu.try_render_offscreen_bgra8(w, h, dl, res, BG, out),
        "OS 描画",
    )
}

fn build_multi_glyph_dfnt() -> Result<(Vec<u8>, Vec<u32>), &'static str> {
    let mut resolver = MemorySourceResolver::new();
    let mut toml = String::from(concat!(
        "[pack]\nname = \"V100AtlasGc\"\nversion = \"1.0.0\"\nlicense = \"public_domain\"\n",
        "width_profile = \"ms_gothic_strict\"\ncompress_zstd = false\n[metrics]\n",
        "units_per_em = 1024\nhalf_advance_units = 512\nascender_units = 832\n",
        "descender_units = -192\nline_gap_units = 0\n[[strikes]]\nppem_y = 20\nhalf_cell_w = 10\n",
        "line_height_px = 20\nascender_px = 16\ndescender_px = -4\npixel_format = \"alpha_8bpp\"\n",
        "rasterize_vectors = false\n[[layers]]\nkind = \"tier0_builtin\"\nonly_notdef = true\n",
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
                let on =
                    row == 0 || row == 19 || col == 0 || col == 19 || (row + col + idx) % 4 == 0;
                dg.push(if on { '#' } else { '.' });
            }
            dg.push('\n');
        }
        dg.push_str("END_BITMAP\nCONTOUR\nM 64 64\nL 960 64\nL 960 768\nL 64 768\nZ\nEND_CONTOUR\nEND_GLYPH\n");
        resolver.insert_text(path.as_str(), dg.as_str());
        toml.push_str(&format!(
            "[[layers]]\nkind = \"dglyph\"\npath = \"{path}\"\n"
        ));
    }
    let opts = CompileOptions::default();
    let comp = ok(compile_pack_from_toml(&toml, &resolver, opts), "fontc 失敗")?;
    let dfnt = ok(DfntFont::try_load(&comp.dfnt_bytes), "dfnt ロード失敗")?;
    let ids = chars
        .iter()
        .map(|&c| dfnt.lookup_char(c).glyph_id.0)
        .collect();
    Ok((comp.dfnt_bytes, ids))
}

/// 1. 動的画像 ＆ `StreamSlot` 48 反復の遅延 GC ＆ VRAM ゼロリーク監査。
pub fn test_v100_gpu_dynamic_texture_and_stream_gc_zero_leak() -> TestResult {
    let mut gpu = ok(GpuBackend::try_create(GpuBackendConfig::new()), "gpu")?;
    let (mut res, mut buf) = (ResourceStore::new(), Vec::new());
    let empty_dl = fin_dl(&DisplayListBuilder::new(128, 96, DPI_SCALE_100_Q8_8, BG))?;
    let _ = render_os(&mut gpu, 128, 96, &empty_dl, &res, &mut buf)?;
    wait_gc(gpu.device())?;
    let steady = ok(gpu.device().try_resource_stats(), "定常統計")?;

    let (img_px, st128) = (
        fill_px(64, 64, [40, 140, 220, 255]),
        fill_px(128, 128, [220, 120, 40, 255]),
    );
    let (st96, patch) = (
        fill_px(96, 96, [80, 200, 100, 255]),
        fill_px(16, 16, [255, 255, 255, 255]),
    );
    let mut churn = ResourceStore::new();
    let sid = ok(churn.try_create_stream_slot(128, 128), "sid")?;
    let mut b = DisplayListBuilder::new(128, 96, DPI_SCALE_100_Q8_8, BG);
    ok(
        b.try_blit_stream(0, rc(0, 0, 64, 48), sid, None, ColorBgra8::WHITE, false),
        "bs",
    )?;
    let dl1 = fin_dl(&b)?;
    for c in 0..48u32 {
        ok(churn.try_update_stream_full(sid, 128, 128, &st128), "128")?;
        let _ = render_os(&mut gpu, 128, 96, &dl1, &churn, &mut buf)?;
        ok(
            churn.try_update_stream_rect(sid, 8, 8, 16, 16, &patch, 64),
            "patch",
        )?;
        let _ = render_os(&mut gpu, 128, 96, &dl1, &churn, &mut buf)?;
        ok(churn.try_update_stream_full(sid, 96, 96, &st96), "96")?;
        let _ = render_os(&mut gpu, 128, 96, &dl1, &churn, &mut buf)?;
        if c % 8 == 7 {
            wait_gc(gpu.device())?;
        }
    }
    wait_gc(gpu.device())?;
    let after = ok(gpu.device().try_resource_stats(), "churn 後統計")?;
    let tex_ok = after.live_textures <= steady.live_textures.saturating_add(1)
        && after.live_texture_views <= steady.live_texture_views.saturating_add(1);
    ensure(tex_ok, "Stream リサイズ反復後に GPU テクスチャ増殖")?;
    drop(gpu);

    let (_inst, dev, empty) = create_dev("v100-gc-tex", false)?;
    let mut atlas = ok(
        GpuGlyphAtlas::try_create(&dev, GpuGlyphAtlasConfig::new(64, 64)),
        "atlas",
    )?;
    let mut table = ok(
        GpuTextureTable::try_create(&dev, GpuTextureTableConfig::new(), atlas.texture_view()),
        "table",
    )?;
    let mut tx = TransferBatch::new();
    for _ in 0..8u32 {
        let iid = ok(res.try_register_image_bgra8(64, 64, img_px.clone()), "iid")?;
        let s2 = ok(res.try_create_stream_slot(64, 64), "s2")?;
        ok(res.try_update_stream_full(s2, 64, 64, &img_px), "s2 full")?;
        let _ = ok(
            table.try_sync_image(&dev, &res, iid, false, &mut tx),
            "sync img",
        )?;
        let _ = ok(
            table.try_sync_stream(&dev, &res, s2, false, &mut tx),
            "sync st",
        )?;
        res = ResourceStore::new();
    }
    table.destroy(&dev);
    atlas.destroy(&dev);
    gc_zero(&dev, empty, "独立 Device テクスチャ/ビュー回収失敗")?;
    let d = after.live_textures.saturating_sub(steady.live_textures);
    log_gc(&format!(
        "dynamic_tex_stream_48 pending=0 live_tex_delta={d} independent_live=0"
    ));
    Ok(())
}

/// 2. `GpuGlyphAtlas` 満杯リセット（世代更新 >= 8 回）の遅延 GC 完全回収監査。
pub fn test_v100_gpu_glyph_atlas_generation_reset_gc_audit() -> TestResult {
    let (dfnt_bytes, gids) = build_multi_glyph_dfnt()?;
    let mut res = ResourceStore::new();
    let slot = dotrs_gui::FontSlotId(1);
    ok(res.try_register_dfnt(slot, dfnt_bytes), "dfnt 登録")?;
    let (_inst, dev, empty) = create_dev("v100-gc-atlas", false)?;
    let acfg = GpuGlyphAtlasConfig::new(64, 64).with_allow_subpixel(false);
    let mut atlas = ok(GpuGlyphAtlas::try_create(&dev, acfg), "64x64 atlas")?;
    let init_tex = ok(dev.try_resource_stats(), "init")?.live_textures;
    for round in 0..10u32 {
        for &gid in &gids {
            let st = ok(atlas.try_acquire_glyph(&res, slot, 20, gid, false), "acq")?;
            if matches!(st, GlyphAcquireStatus::NeedFlushAndRetry) {
                let mut tb = TransferBatch::new();
                let _ = ok(atlas.try_flush_uploads(&dev, &mut tb), "flush")?;
                let _ = atlas.reset_next_generation();
                let _ = ok(atlas.try_acquire_glyph(&res, slot, 20, gid, false), "retry")?;
            }
        }
        if round % 2 == 0 {
            let _ = atlas.reset_next_generation();
        }
    }
    let resets = atlas.generation_resets();
    let after_tex = ok(dev.try_resource_stats(), "after")?.live_textures;
    ensure(resets >= 8, "世代リセット回数 < 8")?;
    ensure_eq(after_tex, init_tex, "アトラス枚数増殖")?;
    atlas.destroy(&dev);
    gc_zero(&dev, empty, "アトラス破棄後残存")?;

    let gcfg = GpuBackendConfig {
        atlas_width: 64,
        atlas_height: 64,
        allow_subpixel_glyphs: false,
        ..GpuBackendConfig::new()
    };
    let mut gpu = ok(GpuBackend::try_create(gcfg), "gpu atlas")?;
    let white = ColorBgra8::WHITE.to_bytes();
    let glyphs: Vec<_> = gids
        .iter()
        .enumerate()
        .map(|(i, &glyph_id)| DlGlyphInstance {
            glyph_id,
            x_px: (i as i32) * 16,
            baseline_y_px: 24,
            fg_bgra8: white,
        })
        .collect();
    let mut b = DisplayListBuilder::new(220, 48, DPI_SCALE_100_Q8_8, BG);
    ok(
        b.try_draw_glyph_run(0, slot, 20, None, &glyphs, false),
        "glyphs",
    )?;
    let mut out = Vec::new();
    let st = render_os(&mut gpu, 220, 48, &fin_dl(&b)?, &res, &mut out)?;
    wait_gc(gpu.device())?;
    log_gc(&format!(
        "glyph_atlas_resets resets={resets} mid_flushes={} live_tex_eq=1",
        st.atlas_mid_frame_flushes
    ));
    Ok(())
}

/// 3. Swapchain / ターゲット連続リサイズ ＆ `0x0` 最小化復帰 32 ステップ GC 監査。
pub fn test_v100_gpu_swapchain_or_target_resize_minimize_gc_audit() -> TestResult {
    let mut pal = ok(GuiPal::try_create_default(), "PAL")?;
    let desc =
        WindowDescriptor::new("v100-gc-sw", 200, 150).with_visibility(WindowVisibility::Hidden);
    let wid = ok(pal.try_create_window(&desc), "窓生成")?;
    let mut gpu = ok(GpuBackend::try_create(GpuBackendConfig::new()), "gpu")?;
    let (res, bg) = (ResourceStore::new(), rgb(20, 28, 40));
    let pat = [(200u32, 150u32), (320, 200), (0, 0), (160, 120), (256, 192)];
    let mut min_cnt = 0u32;
    for step in 0..32usize {
        let &(w, h) = pat.get(step % pat.len()).ok_or("pat")?;
        if w == 0 || h == 0 {
            let lc = ok(gpu.try_resize_window(wid, 0, 0), "min")?;
            ensure_eq(lc, SwapchainLifecycle::Minimized, "最小化遷移不正")?;
            min_cnt = min_cnt.saturating_add(1);
            continue;
        }
        let mut b = DisplayListBuilder::new(w, h, DPI_SCALE_100_Q8_8, bg);
        ok(
            b.try_fill_rect(0, rc(8, 8, 64, 48), rgb(60, 160, 240)),
            "opaque",
        )?;
        let al = ColorBgra8::from_rgba_straight(240, 80, 60, 160);
        ok(b.try_fill_rect(0, rc(24, 24, 64, 48), al), "alpha")?;
        let _ = ok(gpu.try_resize_window(wid, w, h), "resize")?;
        let _ = ok(
            gpu.try_render_window(&pal, wid, &fin_dl(&b)?, &res, bg),
            "render",
        )?;
    }
    wait_gc(gpu.device())?;
    gpu.notify_window_destroyed(wid);
    ok(pal.try_destroy_window(wid), "窓破棄")?;
    wait_gc(gpu.device())?;
    let st = ok(gpu.device().try_resource_stats(), "final stats")?;
    ensure_eq(
        (gpu.swapchain_window_count(), st.live_swapchains),
        (0, 0),
        "Swapchain 残存",
    )?;
    ensure(min_cnt >= 6, "最小化遷移回数不足")?;
    log_gc(&format!(
        "swapchain_resize_32 minimized_seen={min_cnt} live_swapchains=0 pending=0"
    ));
    Ok(())
}

/// 4. 3 面非同期 Readback リング 36 フレーム連続稼働リサイクル有界性 ＆ 回収監査。
pub fn test_v100_gpu_triple_readback_ring_recycle_and_gc_audit() -> TestResult {
    let pal = ok(GuiPal::try_create_default(), "PAL")?;
    let hub = FrameCaptureHub::new(FrameCaptureConfig::new(8).with_drop_oldest_on_full(true));
    hub.set_continuous(true);
    let col_sig = Signal::new(rgb(20, 40, 80));
    let mut ses = ok(
        App::<_, ()>::new("v100-gc-rb", 128, 96, col_sig.clone())
            .with_loop_mode(LoopMode::Continuous)
            .with_continuous_interval_micros(16_000)
            .with_capture_hub(&hub)
            .try_into_session_with_pal(pal, WindowVisibility::Hidden, |s, ui| {
                let c = s.get();
                ui.dock_fill(|u| {
                    let _ = u.control("bg", SizeSpec::FILL, Sense::NONE, |cx, p| {
                        p.fill_rect(cx.rect(), c)
                    });
                });
            }),
        "Readback セッション",
    )?;
    ensure_eq(
        ses.renderer().active_backend(),
        ActiveBackendKind::Gpu,
        "GPU 必須",
    )?;
    let (mut snap6, mut snap36) = (None, None);
    let (mut prev_pts, mut prev_px, mut changes, mut cap_cnt) = (0u64, None, 0u32, 0usize);
    for frame in 1..=36u32 {
        col_sig.set(rgb((frame * 6) as u8, 80, (240 - frame * 5) as u8));
        let _ = ok(ses.try_tick(frame as u64 * 20_000), "tick")?;
        let _ = ok(ses.try_poll_captures(), "poll")?;
        if frame != 6 && frame != 36 {
            continue;
        }
        let _ = ok(ses.try_flush_captures(500_000_000), "flush")?;
        while let Some(cf) = hub.try_pop_frame() {
            ensure(cf.pts_micros() > prev_pts, "PTS 非単調")?;
            prev_pts = cf.pts_micros();
            let px = cf.pixel_bgra8(64, 48);
            if prev_px.is_some() && px != prev_px {
                changes = changes.saturating_add(1);
            }
            (prev_px, cap_cnt) = (px, cap_cnt.saturating_add(1));
        }
        if let Some(gpu) = ses.renderer().gpu_backend() {
            wait_gc(gpu.device())?;
            let stats = ok(gpu.device().try_resource_stats(), "stats")?;
            if frame == 6 {
                snap6 = Some(stats);
            } else {
                snap36 = Some(stats);
            }
        }
    }
    let (s6, s36) = (snap6.ok_or("s6")?, snap36.ok_or("s36")?);
    let ok_rec = s36.live_buffers <= s6.live_buffers
        && s36.used_suballocated_bytes <= s6.used_suballocated_bytes;
    ensure(ok_rec, "Readback バッファまたはサブアロケータ増殖")?;
    ensure(cap_cnt >= 2 && changes >= 1, "Readback 回収不足")?;
    drop(ses);

    let (_inst, dev, empty) = create_dev("v100-gc-rb-ind", false)?;
    let mut ring = GpuReadbackRing::new();
    ring.destroy_resources(&dev);
    gc_zero(&dev, empty, "ReadbackRing 破棄後残存")?;
    let (b6, b36) = (s6.live_buffers, s36.live_buffers);
    log_gc(&format!(
        "triple_readback_36 captured={cap_cnt} live_buf_6={b6} live_buf_36={b36} pending=0"
    ));
    Ok(())
}

/// 5. `CompositorGpuSurface` / `ExternalMemoryHandle` 16 反復ゼロリーク監査。
pub fn test_v100_gpu_compositor_external_memory_lifecycle_gc_audit() -> TestResult {
    let (inst, mut c_dev, mut c_empty) = create_dev("v100-gc-ext", false)?;
    let mut m_dev = ok(inst.try_create_device(&DeviceDescriptor::new()), "m_dev")?;
    let mut m_empty = ok(m_dev.try_resource_stats(), "m_empty")?;
    let mut using_mock = false;
    let mut _mock_inst = None;
    match CompositorGpuSurface::try_create_auto(&c_dev, 96, 64) {
        Ok(probe) => {
            let _ = probe.try_destroy(&c_dev);
        }
        Err(_) => {
            let (mi, cd, ce) = create_dev("v100-gc-ext-mock", true)?;
            m_dev = ok(mi.try_create_device(&DeviceDescriptor::new()), "mock m_dev")?;
            m_empty = ok(m_dev.try_resource_stats(), "mock m_empty")?;
            (c_dev, c_empty, using_mock, _mock_inst) = (cd, ce, true, Some(mi));
        }
    }
    let (px, mut completed) = (fill_px(96, 64, [40, 180, 240, 255]), 0u32);
    for i in 0..16u32 {
        let mut surf = match CompositorGpuSurface::try_create_auto(&c_dev, 96, 64) {
            Ok(s) => s,
            Err(_) if using_mock => break,
            Err(_) => return Err("外部メモリサーフェス生成失敗"),
        };
        let pts = (i as u64 + 1) * 1_000;
        let tk = ok(surf.try_upload_bgra8_pixels(&c_dev, 96 * 4, &px, pts), "up")?;
        ensure(ok(c_dev.try_wait(tk, 5_000_000_000), "wait")?, "timeout")?;
        let exp = ok(surf.try_export(&c_dev, pts), "export")?;
        if i % 2 == 0 {
            let imp_res = CompositorImportedSurface::try_import(&m_dev, &exp);
            let consumed = imp_res.is_ok();
            let mut check = Ok(());
            if let Ok(imp) = imp_res {
                match imp.try_readback_captured_frame(&m_dev, TextureLayout::ShaderReadOnly) {
                    Ok(cf) if cf.to_tight_bgra8() != px => check = Err("画素不一致"),
                    Err(_) => check = Err("readback 失敗"),
                    Ok(_) => {}
                }
                let _ = imp.try_destroy(&m_dev);
            }
            let _ = try_release_export_handle(&c_dev, exp.external_handle, consumed);
            let _ = surf.try_destroy(&c_dev);
            check?;
        } else {
            let _ = try_release_export_handle(&c_dev, exp.external_handle, false);
            let _ = surf.try_destroy(&c_dev);
        }
        completed = completed.saturating_add(1);
    }
    gc_zero(&c_dev, c_empty, "client Device 外部メモリ残存")?;
    gc_zero(&m_dev, m_empty, "compositor Device 外部メモリ残存")?;
    log_gc(&format!(
        "ext_mem_lifecycle cycles={completed} mock={using_mock} client_pending=0 comp_pending=0"
    ));
    Ok(())
}
