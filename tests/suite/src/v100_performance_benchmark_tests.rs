//! `v1.0.0` 主要 6 ホットパスの純整数マイクロ秒パフォーマンス計測ベンチマークです。

use alloc::{format, vec, vec::Vec};
use core::hint::black_box;
use dotrs::System::Console;
use dotrs::System::Diagnostics::Stopwatch;
use dotrs::System::IO::Hashing::XxHash64;
#[cfg(feature = "gpu")]
use dotrs_gpu::{DeviceDescriptor, Instance, InstanceDescriptor};
#[cfg(feature = "gpu")]
use dotrs_gui::gpu::{
    GpuGlyphAtlas, GpuGlyphAtlasConfig, GpuPipelineSet, GpuReadbackRing, GpuTextureTable,
    GpuTextureTableConfig,
};
#[cfg(feature = "gpu")]
use dotrs_gui::{
    ActiveBackendKind, App, BorderSpec, FrameCaptureConfig, FrameCaptureHub, LoopMode,
    StreamScaleMode, StreamSignal, StreamView,
};
use dotrs_gui::{
    AtomicSpscCompositorRing, ColorBgra8, CompositorRingConfig, CpuBackend, DataGridColumn,
    DataGridState, DataGridView, DisplayList, DisplayListBuilder, DisplayListQuota, LayerId,
    Painter, PointPx, RectPx, RemoteMtuConfig, RemoteReassembleOutcome, RemoteReassembler,
    RemoteUiSender, ResourceStore, Signal, SizeSpec, Theme, Ui, UiMemory, VirtualList,
    try_init_shm_ring, try_shm_peek_frame, try_shm_publish_frame, try_shm_release_frame,
};
#[cfg(feature = "compression")]
use dotrs_gui::{
    DisplayListPlayer, DisplayListRecorder, REC_FLAG_ZSTD_FRAMES, RecorderConfig, RecordingQuota,
};
use dotrs_gui_pal::DPI_SCALE_100_Q8_8;
#[cfg(feature = "gpu")]
use dotrs_gui_pal::{GuiPal, WindowVisibility};

use crate::{TestResult, ensure, ensure_eq};

const fn rgb(r: u8, g: u8, b: u8) -> ColorBgra8 {
    ColorBgra8::from_rgb(r, g, b)
}
const fn rc(x: i32, y: i32, w: u32, h: u32) -> RectPx {
    RectPx::new(x, y, w, h)
}
fn ok<T, E>(r: Result<T, E>, msg: &'static str) -> Result<T, &'static str> {
    r.map_err(|_| msg)
}
fn elapsed_us(sw: &Stopwatch) -> u64 {
    (sw.elapsed_nanos().max(0) as u64) / 1_000
}
fn log_bench(line: &str) {
    Console::write_line(&format!("  [BENCH] {line}"));
}

fn build_rich_raw_dl(w: u32, h: u32, rects: u32, seed: u32) -> Result<Vec<u8>, &'static str> {
    let mut b = DisplayListBuilder::new(w, h, DPI_SCALE_100_Q8_8, rgb(18, 22, 32));
    let (sw, sh) = (w.saturating_sub(24).max(1), h.saturating_sub(16).max(1));
    for i in 0..rects {
        let x = ((i.wrapping_mul(17).wrapping_add(seed.wrapping_mul(3))) % sw) as i32;
        let y = ((i.wrapping_mul(13).wrapping_add(seed.wrapping_mul(5))) % sh) as i32;
        let col = rgb(
            (i * 7 + 40) as u8,
            (i * 11 + 80) as u8,
            (i * 19 + 120) as u8,
        );
        ok(b.try_fill_rect(0, rc(x, y, 20, 12), col), "矩形追加失敗")?;
    }
    ok(b.try_finish_raw(), "DL 直列化失敗")
}

fn paint_fg_rects(p: &mut Painter<'_>) {
    let fg = rgb(90, 180, 250);
    for i in 0..420u32 {
        p.fill_rect(
            rc(
                ((i % 30) * 32) as i32 + 16,
                ((i / 30) * 32) as i32 + 16,
                16,
                12,
            ),
            fg,
        );
    }
}

fn paint_occ_scene(p: &mut Painter<'_>, with_occ: bool) {
    let bg = rgb(36, 48, 72);
    for i in 0..1_280u32 {
        p.fill_rect(
            rc(
                ((i % 64) * 16) as i32 + 40,
                ((i / 64) * 24) as i32 + 40,
                12,
                10,
            ),
            bg,
        );
    }
    if with_occ {
        p.with_layer(LayerId::Floating, |fp| {
            let panel = rc(0, 0, 1_280, 720);
            fp.fill_rect(panel, rgb(24, 28, 38));
            fp.register_opaque_occluder(panel);
            paint_fg_rects(fp);
        });
    } else {
        paint_fg_rects(p);
    }
}

fn run_occ_frame(mem: &mut UiMemory, occ: bool, ts: u64) -> Result<usize, &'static str> {
    let out = Ui::<()>::try_run_frame(mem, 1_280, 720, 256, Theme::dark(), &[], ts, |ui| {
        ui.dock_fill(|u| u.paint(|p| paint_occ_scene(p, occ)));
    });
    Ok(ok(out, "オクルージョン計測失敗")?
        .display_list
        .commands()
        .len())
}

/// 1. 大規模 `DisplayList` 構築・クォータ検証・64 矩形オクルージョンカリング計測。
pub fn test_v100_bench_display_list_and_occlusion_culling() -> TestResult {
    let mut mem_raw = UiMemory::new();
    let unculled = run_occ_frame(&mut mem_raw, false, 1_000)?;
    ensure(unculled >= 1_600, "非カリング数が 1,600 未満")?;
    let (quota, mut mem_occ, sw) = (
        DisplayListQuota::new(),
        UiMemory::new(),
        Stopwatch::start_new(),
    );
    let (mut total_cmds, mut last_cmds) = (0usize, 0usize);
    for f in 0..32u64 {
        let cmds = run_occ_frame(&mut mem_occ, true, 2_000 + f * 16_000)?;
        let raw = build_rich_raw_dl(1_280, 720, 64, f as u32)?;
        let dec = ok(DisplayList::try_decode(&raw, &quota), "DL クォータ失敗")?;
        total_cmds = total_cmds.saturating_add(cmds);
        last_cmds = black_box(cmds.saturating_add(dec.commands().len() * 0));
    }
    let total_us = elapsed_us(&sw);
    let avg_us = total_us / 32;
    let c_ms = black_box((total_cmds as u64).saturating_mul(1_000) / total_us.max(1));
    log_bench(&format!(
        "dl_occlusion unculled={unculled} culled={last_cmds} total_us={total_us} avg_us={avg_us} cmds_per_ms={c_ms}"
    ));
    ensure(last_cmds >= 420 && last_cmds < unculled, "カリング件数異常")?;
    ensure(avg_us <= 50_000, "DL 構築＋カリングが 50ms 超過")
}

fn bench_virtual_case(row_count: usize) -> Result<(u64, usize, usize), &'static str> {
    let cols = [
        DataGridColumn::new("Sym", 140),
        DataGridColumn::new("Bid", 140),
        DataGridColumn::new("Ask", 140),
        DataGridColumn::new("Last", 140),
        DataGridColumn::new("Vol", 140),
        DataGridColumn::new("Delta", 140),
    ];
    let (grid_sig, list_sc, mut mem) = (
        Signal::new(DataGridState::new()),
        Signal::new(0i32),
        UiMemory::new(),
    );
    let (max_row, mut max_cells, mut max_cmds) = (row_count.saturating_sub(25), 0usize, 0usize);
    let sw = Stopwatch::start_new();
    for f in 0..16usize {
        let row = match f {
            0..=4 => f.saturating_mul(4).min(max_row),
            5..=10 => (row_count / 2).saturating_add(f).min(max_row),
            _ => max_row,
        };
        let sy = (row as i32).saturating_mul(24);
        grid_sig.update(|s| s.set_scroll_px(0, sy));
        list_sc.set(sy);
        let mut eval = 0usize;
        let ts = (f as u64 + 1) * 16_000;
        let out =
            Ui::<()>::try_run_frame(&mut mem, 1_024, 600, 256, Theme::dark(), &[], ts, |ui| {
                ui.dock_left(220, |u| {
                    let _ = VirtualList::new(row_count)
                        .scroll_offset(&list_sc)
                        .row_height(24)
                        .size(SizeSpec::FILL)
                        .show(u, |cx, p| {
                            p.text(
                                PointPx::new(cx.rect_px.x + 6, cx.rect_px.y + 4),
                                "ITEM",
                                ColorBgra8::WHITE,
                            )
                        });
                });
                ui.dock_fill(|u| {
                    let _ = DataGridView::new(&grid_sig, &cols, row_count)
                        .size(SizeSpec::FILL)
                        .show(u, |ri, ci, w| {
                            eval = eval.saturating_add(1);
                            if ci == 0 {
                                w.set_text("DOT");
                            } else {
                                w.write_fixed_point((ri as i64).saturating_mul(125) + ci as i64, 2);
                            }
                        });
                });
            });
        max_cells = max_cells.max(eval);
        max_cmds = max_cmds.max(ok(out, "仮想グリッド失敗")?.display_list.commands().len());
    }
    Ok((elapsed_us(&sw), max_cells, max_cmds))
}

/// 2. 10 万行 `DataGridView` ＆ `VirtualList` の `O(可視行数)` スケーリング計測。
pub fn test_v100_bench_100k_virtual_grid_and_list_scaling() -> TestResult {
    let (u1, c1, k1) = bench_virtual_case(1_000)?;
    let (u100, c100, k100) = bench_virtual_case(100_000)?;
    let avg = u100 / 16;
    log_bench(&format!(
        "virtual_100k 1k_us={u1} 1k_cells={c1} 1k_cmds={k1} 100k_us={u100} 100k_cells={c100} 100k_cmds={k100} avg_100k_us={avg}"
    ));
    ensure(
        c100 > 0 && c100 <= c1.saturating_add(6),
        "評価数が O(可視行数) 逸脱",
    )?;
    ensure(c100 <= 256 * 6, "評価数が上限超過")?;
    ensure(k100 <= k1.saturating_add(32), "DL コマンド肥大")?;
    ensure(avg <= 50_000, "仮想グリッド平均時間が 50ms 超過")
}

fn build_dashboard_dl(counter: u32) -> Result<DisplayList, &'static str> {
    let mut b = DisplayListBuilder::new(1_280, 720, DPI_SCALE_100_Q8_8, rgb(20, 24, 34));
    for i in 0..80u32 {
        let (x, y) = (((i % 16) * 76) as i32 + 12, ((i / 16) * 128) as i32 + 12);
        ok(
            b.try_fill_rect(
                0,
                rc(x, y, 68, 108),
                rgb(38, 46 + (i % 40) as u8, 70 + (i % 50) as u8),
            ),
            "card",
        )?;
    }
    let badge = rgb((counter.wrapping_mul(31) % 200 + 40) as u8, 140, 240);
    ok(b.try_fill_rect(0, rc(1_160, 664, 96, 40), badge), "badge")?;
    ok(b.try_build(), "DL 構築失敗")
}

/// 3. `CpuBackend` 64×64 Dirty Tile 差分ラスタライズ計測。
pub fn test_v100_bench_cpu_dirty_tile_differential_raster() -> TestResult {
    let (res, mut cpu, sw_f) = (
        ResourceStore::new(),
        CpuBackend::new(),
        Stopwatch::start_new(),
    );
    let st_f = ok(
        cpu.try_render(&build_dashboard_dl(0)?, &res),
        "初回描画失敗",
    )?;
    let full_us = elapsed_us(&sw_f);
    ensure_eq(
        (st_f.total_tiles, st_f.dirty_tiles),
        (240, 240),
        "初回タイル数",
    )?;
    let (sw_d, mut d_min, mut d_max) = (Stopwatch::start_new(), u32::MAX, 0u32);
    for s in 1..=32u32 {
        let st = ok(cpu.try_render(&build_dashboard_dl(s)?, &res), "差分描画")?;
        (d_min, d_max) = (d_min.min(st.dirty_tiles), d_max.max(st.dirty_tiles));
    }
    let avg_us = elapsed_us(&sw_d) / 32;
    let st_i = ok(
        cpu.try_render(&build_dashboard_dl(32)?, &res),
        "アイドル描画",
    )?;
    log_bench(&format!(
        "cpu_dirty_tile full_us={full_us} full_tiles=240 diff_tiles={d_min}..={d_max} diff_avg_us={avg_us} idle_tiles={}",
        st_i.dirty_tiles
    ));
    ensure(d_min >= 1 && d_max <= 24, "局所 Dirty Tile 範囲外")?;
    ensure_eq(st_i.dirty_tiles, 0, "アイドル時 Dirty Tile 発生")?;
    ensure(avg_us <= 50_000, "差分描画平均時間が 50ms 超過")
}

/// 4. `DGUIRP` UDP 分割／再構成 ＆ SPSC 共有メモリリング転送スループット計測。
pub fn test_v100_bench_udp_dguirp_and_spsc_compositor_throughput() -> TestResult {
    let payload = build_rich_raw_dl(640, 360, 320, 7)?;
    ensure(payload.len() >= 8_192, "ペイロードが 8 KiB 未満")?;
    let exp_h = XxHash64::hash_to_u64(&payload);
    let mtu = ok(RemoteMtuConfig::try_with_mtu(1_200), "MTU")?;
    let (mut tx, mut rx) = (
        RemoteUiSender::new(mtu).with_keyframe_interval(0),
        RemoteReassembler::new(),
    );
    let (mut dgs, sw_u) = (Vec::new(), Stopwatch::start_new());
    for seq in 1..=128u32 {
        dgs.clear();
        let _ = ok(
            tx.try_send_ui_frame(seq, true, &payload, &mut dgs),
            "UDP 分割",
        )?;
        let mut rebuilt = None;
        for dg in &dgs {
            if let RemoteReassembleOutcome::UiDisplayListReady {
                display_list_bytes, ..
            } = ok(rx.try_ingest_datagram(dg), "UDP 再構成")?
            {
                rebuilt = Some(display_list_bytes);
            }
        }
        ensure_eq(
            XxHash64::hash_to_u64(&rebuilt.ok_or("UDP 未完")?),
            exp_h,
            "UDP ハッシュ",
        )?;
    }
    let udp_us = elapsed_us(&sw_u);
    let kib_ms =
        ((payload.len() as u64).saturating_mul(128) / 1_024).saturating_mul(1_000) / udp_us.max(1);

    let cfg = ok(
        CompositorRingConfig::try_new(700, 4, payload.len().max(512) as u32, 640, 360, 256),
        "cfg",
    )?;
    let spsc = ok(AtomicSpscCompositorRing::try_new(cfg), "SPSC")?;
    let mut shm = vec![0u8; ok(cfg.try_required_bytes(), "SHM 長")?];
    ok(try_init_shm_ring(&mut shm, &cfg), "SHM 初期化")?;
    let (quota, mut out_dl, sw_s) = (DisplayListQuota::new(), Vec::new(), Stopwatch::start_new());
    for seq in 1..=256u64 {
        ensure(
            ok(spsc.try_publish(seq, seq * 1_000, 1, &payload), "pub")?,
            "SPSC 満杯",
        )?;
        let sl = ok(spsc.try_consume_into(&mut out_dl, &quota), "consume")?.ok_or("SPSC 空")?;
        ensure_eq(sl.display_list_xxhash64, exp_h, "SPSC ハッシュ")?;
        ensure(
            ok(
                try_shm_publish_frame(&mut shm, seq, seq * 1_000, 1, &payload),
                "spub",
            )?,
            "SHM 満杯",
        )?;
        let vw = ok(try_shm_peek_frame(&shm, &quota), "peek")?.ok_or("SHM 空")?;
        ensure_eq(vw.slot.display_list_xxhash64, exp_h, "SHM ハッシュ")?;
        let _ = ok(try_shm_release_frame(&mut shm), "rel")?;
    }
    let (spsc_us, au, as_) = (elapsed_us(&sw_s), udp_us / 128, elapsed_us(&sw_s) / 256);
    log_bench(&format!(
        "udp_spsc payload_bytes={} udp_total_us={udp_us} udp_avg_us={au} udp_kib_ms={kib_ms} spsc_total_us={spsc_us} spsc_avg_us={as_}",
        payload.len()
    ));
    ensure(
        au <= 20_000 && as_ <= 20_000,
        "UDP / SPSC 平均時間が 20ms 超過",
    )
}

#[cfg(feature = "gpu")]
fn draw_gpu_bench_ui(tick: u32, stream: &StreamSignal, ui: &mut Ui<()>) {
    ui.dock_fill(|u| {
        u.paint(|p| {
            p.fill_rect(rc(0, 0, 640, 360), rgb(20, 26, 38));
            for i in 0..24u32 {
                let (x, y) = (((i % 6) * 96) as i32 + 16, ((i / 6) * 76) as i32 + 16);
                p.fill_rect(rc(x, y, 80, 56), rgb(40 + (i * 5) as u8, 80, 140));
            }
            let al = ColorBgra8::from_rgba_straight(50, 140, 240, 200);
            p.rounded_rect(
                rc(24, 24, 240, 120),
                10,
                al,
                BorderSpec::px(2, ColorBgra8::WHITE),
            );
            p.line(
                PointPx::new(32, 220),
                PointPx::new(380, 320),
                2,
                rgb(240, 210, 60),
            );
            p.text(PointPx::new(40, 48), "dotrs-gui v1.0.0", ColorBgra8::WHITE);
            p.fill_rect(
                rc(460 + ((tick % 12) * 8) as i32, 260, 48, 48),
                rgb(240, 90, 60),
            );
        });
        let _ = StreamView::new(stream)
            .scale_mode(StreamScaleMode::Stretch)
            .size(SizeSpec::fixed(128, 96))
            .show(u);
    });
}

/// 5. `GpuBackend` Early-Z 2 パス描画 ＋ 3 面非同期 Readback スループット計測。
#[cfg(feature = "gpu")]
pub fn test_v100_bench_gpu_early_z_and_triple_readback_throughput() -> TestResult {
    let pal = ok(GuiPal::try_create_default(), "PAL 失敗")?;
    let hub = FrameCaptureHub::new(FrameCaptureConfig::new(8).with_drop_oldest_on_full(true));
    hub.set_continuous(true);
    let stream = ok(StreamSignal::try_with_dimensions(64, 48), "StreamSignal")?;
    let mut spx = vec![0xD0u8; 64 * 48 * 4];
    for (i, px) in spx.chunks_exact_mut(4).enumerate() {
        px.copy_from_slice(&[(i * 3) as u8, 160, 220, 255]);
    }
    ok(stream.submit_bgra8(64, 48, &spx), "Stream 転送")?;
    let (frame_sig, sv_sig) = (Signal::new(0u32), stream.clone());
    let mut ses = ok(
        App::<_, ()>::new("v100-gpu-bench", 640, 360, frame_sig.clone())
            .with_loop_mode(LoopMode::Continuous)
            .with_continuous_interval_micros(16_000)
            .with_capture_hub(&hub)
            .try_into_session_with_pal(pal, WindowVisibility::Hidden, move |s, u| {
                draw_gpu_bench_ui(s.get(), &sv_sig, u)
            }),
        "GPU ベンチセッション",
    )?;
    ensure_eq(
        ses.renderer().active_backend(),
        ActiveBackendKind::Gpu,
        "GPU 必須",
    )?;
    let sw = Stopwatch::start_new();
    for f in 1..=24u32 {
        frame_sig.set(f);
        let _ = ok(ses.try_tick(f as u64 * 20_000), "tick")?;
        let _ = ok(ses.try_poll_captures(), "poll")?;
    }
    let _ = ok(ses.try_flush_captures(500_000_000), "flush")?;
    let (total_us, avg_us) = (elapsed_us(&sw), elapsed_us(&sw) / 24);
    let (mut cap, mut prev_pts, mut non_solid) = (0usize, 0u64, false);
    while let Some(cf) = hub.try_pop_frame() {
        ensure(cf.pts_micros() > prev_pts, "PTS 非単調")?;
        prev_pts = cf.pts_micros();
        if let (Some(p0), Some(p1)) = (cf.pixel_bgra8(4, 4), cf.pixel_bgra8(48, 48)) {
            non_solid |= p0 != p1;
        }
        cap = cap.saturating_add(1);
    }
    if let Some(gpu) = ses.renderer().gpu_backend() {
        let _ = ok(gpu.device().try_wait_idle(), "待機")?;
        let _ = ok(gpu.device().try_collect_garbage(), "GC")?;
        ensure_eq(gpu.device().pending_retired_count(), 0, "GPU 退避残存")?;
    }
    drop(ses);

    let inst = ok(
        Instance::try_create(&InstanceDescriptor::new("v100-bench-gc")),
        "inst",
    )?;
    let dev = ok(inst.try_create_device(&DeviceDescriptor::new()), "dev")?;
    let e = ok(dev.try_resource_stats(), "e")?;
    let mut atlas = ok(
        GpuGlyphAtlas::try_create(&dev, GpuGlyphAtlasConfig::new(256, 256)),
        "atlas",
    )?;
    let mut table = ok(
        GpuTextureTable::try_create(&dev, GpuTextureTableConfig::new(), atlas.texture_view()),
        "table",
    )?;
    let (bgl, bl, mt) = (
        table.media_bind_group_layout(),
        table.use_bindless(),
        table.max_bindless_textures(),
    );
    let mut ps = ok(GpuPipelineSet::try_create(&dev, bgl, bl, mt, None), "ps")?;
    let mut ring = GpuReadbackRing::new();
    ring.destroy_resources(&dev);
    ps.destroy(&dev);
    table.destroy(&dev);
    atlas.destroy(&dev);
    let _ = ok(dev.try_wait_idle(), "待機2")?;
    let _ = ok(dev.try_collect_garbage(), "GC2")?;
    ensure_eq(dev.pending_retired_count(), 0, "独立退避残存")?;
    let end = ok(dev.try_resource_stats(), "end")?;
    let ok0 = end.live_buffers == e.live_buffers
        && end.live_textures == e.live_textures
        && end.live_texture_views == e.live_texture_views
        && end.live_bind_groups == e.live_bind_groups
        && end.live_pipelines == e.live_pipelines;
    ensure(ok0, "破棄後 0 未復帰")?;
    log_bench(&format!(
        "gpu_early_z_readback frames={cap} total_us={total_us} avg_us={avg_us} live_after_destroy=0"
    ));
    ensure(cap >= 1 && non_solid, "GPU Readback 不正")
}

/// 6. `DisplayListRecorder` Zstd 圧縮率 ＆ 圧縮・展開リプレイスループット計測。
#[cfg(feature = "compression")]
pub fn test_v100_bench_zstd_recorder_compression_and_replay() -> TestResult {
    let mut frames = Vec::with_capacity(32);
    for i in 0..32u32 {
        let raw = build_rich_raw_dl(1_024, 600, 120, i)?;
        frames.push(ok(
            DisplayList::try_decode(&raw, &DisplayListQuota::new()),
            "DL",
        )?);
    }
    let mut raw_r = DisplayListRecorder::new(RecorderConfig::new(1_024, 600, 256).with_zstd(false));
    for (i, dl) in frames.iter().enumerate() {
        ok(
            raw_r.try_record_frame(i as u64 + 1, (i as u64 + 1) * 16_000, dl),
            "raw",
        )?;
    }
    let raw_s = ok(raw_r.try_finish(), "raw finish")?;
    let sw_c = Stopwatch::start_new();
    let cfg_z = RecorderConfig::new(1_024, 600, 256)
        .with_zstd(true)
        .with_force_zstd_body(true);
    let mut zr = DisplayListRecorder::new(cfg_z);
    for (i, dl) in frames.iter().enumerate() {
        ok(
            zr.try_record_frame(i as u64 + 1, (i as u64 + 1) * 16_000, dl),
            "zstd",
        )?;
    }
    let z_s = ok(zr.try_finish(), "z finish")?;
    let comp_us = elapsed_us(&sw_c);
    let sw_d = Stopwatch::start_new();
    let mut pl = ok(
        DisplayListPlayer::try_from_bytes(z_s.clone(), RecordingQuota::new()),
        "pl",
    )?;
    ensure(
        (pl.header().flags & REC_FLAG_ZSTD_FRAMES) != 0,
        "REC Zstd フラグなし",
    )?;
    for orig in &frames {
        let dec = ok(pl.try_next_frame(), "dec")?.ok_or("EOF")?;
        ensure_eq(dec.display_list.commands(), orig.commands(), "展開不一致")?;
    }
    let (dc_us, rl, zl) = (elapsed_us(&sw_d), raw_s.len() as u64, z_s.len() as u64);
    let (pct, ac, ad) = (zl.saturating_mul(100) / rl.max(1), comp_us / 32, dc_us / 32);
    log_bench(&format!(
        "zstd_recorder raw_bytes={rl} zstd_bytes={zl} ratio_pct={pct}% comp_avg_us={ac} decomp_avg_us={ad}"
    ));
    ensure(
        zl.saturating_mul(100) < rl.saturating_mul(80),
        "Zstd 圧縮率 >= 80%",
    )?;
    ensure(ac <= 50_000 && ad <= 50_000, "Zstd 圧縮・展開が 50ms 超過")
}
