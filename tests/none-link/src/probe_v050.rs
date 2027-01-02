//! `v0.5.0` Phase D（UEFI GOP 一気通貫 E2E）および Phase E（FPU ゼロ証明）プローブ。

use alloc::vec;
use alloc::vec::Vec;
use core::hint::black_box;

use dotrs_gui::{
    App, AtomicSpscCompositorRing, CaptureTriggerKind, CapturedFrame, ColorBgra8,
    CompositorRingConfig, CompositorWindowPlacement, CpuBackend, DisplayList, DisplayListBuilder,
    DisplayListPlayer, DisplayListQuota, DisplayListRecorder, FrameCaptureConfig, FrameCaptureHub,
    FrameCaptureInfo, GuiRenderer, RecordedAssetKind, RecordedAssetMeta, RecorderConfig,
    RecordingQuota, RectPx, RemoteInputEvent, RemoteMtuConfig, RemotePacketView,
    RemoteReassembleOutcome, RemoteReassembler, RemoteUiSender, ResourceStore, Sense, Signal,
    SizeSpec, StreamChunkDesc, TokenBucketPacer, packetize_stream_update,
    try_composite_shared_windows, try_encode_input_datagrams, try_init_shm_ring,
    try_shm_peek_frame, try_shm_publish_frame, try_shm_release_frame,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, DirtyRectPx, GuiPal, PalWindowId};

#[cfg(feature = "gpu")]
use dotrs_gui::{
    AUTO_EXTERNAL_HANDLE_KINDS, CompositorGpuSurface, CompositorImportedSurface,
    try_release_export_handle,
};

fn build_window_dl(
    width_px: u32,
    height_px: u32,
    clear: ColorBgra8,
    rect: RectPx,
    fg: ColorBgra8,
) -> Result<(Vec<u8>, DisplayList), &'static str> {
    let mut b = DisplayListBuilder::new(width_px, height_px, DPI_SCALE_100_Q8_8, clear);
    b.try_fill_rect(0, rect, fg)
        .map_err(|_| "v050 fill_rect 失敗")?;
    let raw = b.try_finish_raw().map_err(|_| "v050 DL raw 失敗")?;
    let dl = DisplayList::try_decode(&raw, &DisplayListQuota::new())
        .map_err(|_| "v050 DL decode 失敗")?;
    Ok((raw, dl))
}

/// Phase D（UEFI GOP）で録画→リモート再構成→2 窓共有リング合成→提示まで完走させます。
pub fn run_v050_uefi_gop_e2e(
    pal: &mut GuiPal,
    win: PalWindowId,
    renderer: &mut GuiRenderer,
    resources: &ResourceStore,
    width_px: u32,
    height_px: u32,
) -> Result<(), &'static str> {
    let bg_color = ColorBgra8::from_rgb(16, 24, 38);
    let fg_back = ColorBgra8::from_rgb(48, 120, 220);
    let fg_front = ColorBgra8::from_rgb(230, 96, 56);
    let (raw_back, dl_back) = build_window_dl(
        width_px,
        height_px,
        bg_color,
        RectPx::new(8, 8, width_px / 2, height_px / 2),
        fg_back,
    )?;
    let (raw_front, _dl_front) = build_window_dl(
        width_px / 2,
        height_px / 2,
        ColorBgra8::from_rgb(36, 44, 60),
        RectPx::new(4, 4, (width_px / 2).saturating_sub(8), 24),
        fg_front,
    )?;

    let asset_bytes = vec![0x33u8; 16];
    let meta = RecordedAssetMeta::from_font_bytes(1, 16, &asset_bytes);
    let rec_cfg = RecorderConfig::new(width_px, height_px, DPI_SCALE_100_Q8_8);
    let mut recorder = DisplayListRecorder::new(rec_cfg);
    recorder
        .try_register_asset(meta)
        .map_err(|_| "v050 アセット登録失敗")?;
    recorder
        .try_record_frame(1, 16_000, &dl_back)
        .map_err(|_| "v050 フレーム録画失敗")?;
    let rec_stream = recorder.try_finish().map_err(|_| "v050 録画完了失敗")?;
    let mut player = DisplayListPlayer::try_from_bytes(rec_stream, RecordingQuota::new())
        .map_err(|_| "v050 録画再生初期化失敗")?;
    let ok_asset = player
        .try_verify_asset_bytes(RecordedAssetKind::FontDfnt, 1, &asset_bytes)
        .map_err(|_| "v050 アセット検証失敗")?;
    if !ok_asset {
        return Err("v050 アセットハッシュ不一致");
    }
    let rec_frame = player
        .try_next_frame()
        .map_err(|_| "v050 録画デコード失敗")?
        .ok_or("v050 録画フレームなし")?;

    let mtu = RemoteMtuConfig::try_with_mtu(1_200).map_err(|_| "v050 MTU 設定失敗")?;
    let mut sender = RemoteUiSender::new(mtu);
    let mut tx_dgrams = Vec::new();
    sender
        .try_send_ui_frame(1, true, &rec_frame.raw_display_list_bytes, &mut tx_dgrams)
        .map_err(|_| "v050 リモート分割失敗")?;
    let mut reassembler = RemoteReassembler::new();
    let mut rebuilt_dl: Option<Vec<u8>> = None;
    for dgram in &tx_dgrams {
        if let RemoteReassembleOutcome::UiDisplayListReady {
            display_list_bytes, ..
        } = reassembler
            .try_ingest_datagram(dgram)
            .map_err(|_| "v050 リモート再構成失敗")?
        {
            rebuilt_dl = Some(display_list_bytes);
        }
    }
    let remote_back_bytes = rebuilt_dl.ok_or("v050 リモート UI 未完了")?;
    if remote_back_bytes != raw_back {
        return Err("v050 リモート往復不一致");
    }

    let quota = DisplayListQuota::new();
    let slot_cap = remote_back_bytes.len().max(raw_front.len()).max(512) as u32;
    let cfg1 = CompositorRingConfig::try_new(10, 3, slot_cap, width_px, height_px, 256)
        .map_err(|_| "v050 ring1 構成失敗")?;
    let cfg2 = CompositorRingConfig::try_new(20, 3, slot_cap, width_px / 2, height_px / 2, 256)
        .map_err(|_| "v050 ring2 構成失敗")?;
    let mut shm1 = vec![0u8; cfg1.try_required_bytes().map_err(|_| "v050 req1 失敗")?];
    let mut shm2 = vec![0u8; cfg2.try_required_bytes().map_err(|_| "v050 req2 失敗")?];
    try_init_shm_ring(&mut shm1, &cfg1).map_err(|_| "v050 init1 失敗")?;
    try_init_shm_ring(&mut shm2, &cfg2).map_err(|_| "v050 init2 失敗")?;
    let _ = try_shm_publish_frame(&mut shm1, 1, 16_000, 1, &remote_back_bytes)
        .map_err(|_| "v050 pub1 失敗")?;
    let _ =
        try_shm_publish_frame(&mut shm2, 1, 16_000, 1, &raw_front).map_err(|_| "v050 pub2 失敗")?;
    let placements = [
        CompositorWindowPlacement {
            window_id: 10,
            x_px: 0,
            y_px: 0,
            z_order: 0,
            visible: true,
        },
        CompositorWindowPlacement {
            window_id: 20,
            x_px: 24,
            y_px: 24,
            z_order: 1,
            visible: true,
        },
    ];
    let composed = try_composite_shared_windows(
        width_px,
        height_px,
        [10, 14, 22, 255],
        16_000,
        &[&shm1, &shm2],
        &placements,
        resources,
        &quota,
    )
    .map_err(|_| "v050 2 窓合成失敗")?;
    let px_back = composed.pixel_bgra8(12, 12).ok_or("v050 背面画素範囲外")?;
    let px_front = composed.pixel_bgra8(32, 32).ok_or("v050 前面画素範囲外")?;
    if px_back != fg_back.to_bytes() || px_front != fg_front.to_bytes() {
        return Err("v050 合成画素不一致");
    }
    let _ = try_shm_release_frame(&mut shm1).map_err(|_| "v050 rel1 失敗")?;
    let _ = try_shm_release_frame(&mut shm2).map_err(|_| "v050 rel2 失敗")?;

    let _ = renderer
        .try_render_window(pal, win, &dl_back, resources, bg_color)
        .map_err(|_| "v050 レンダラ描画失敗")?;
    let dirty = [DirtyRectPx::new(0, 0, width_px, height_px)];
    let _ = pal
        .try_present_dirty_rects(
            win,
            composed.pixels(),
            width_px,
            height_px,
            composed.stride_bytes(),
            &dirty,
        )
        .map_err(|_| "v050 GOP 提示失敗")?;
    Ok(())
}

#[cfg(feature = "gpu")]
fn retain_gpu_compositor(acc: u64) -> u64 {
    let mut out = acc;
    if black_box(acc) == u64::MAX
        && let Ok(mut renderer) = black_box(GuiRenderer::try_create_default())
    {
        renderer.set_force_offscreen_capture_fallback(true);
        out = out.wrapping_add(black_box(AUTO_EXTERNAL_HANDLE_KINDS.len() as u64));
        if let Some(gpu) = renderer.gpu_backend() {
            let dev = gpu.device();
            if let Ok(surf) = black_box(CompositorGpuSurface::try_create_auto(dev, 64, 48)) {
                if let Ok(export) = black_box(surf.try_export(dev, 1_000)) {
                    let imported = black_box(CompositorImportedSurface::try_import(dev, &export));
                    let consumed = imported.is_ok();
                    if let Ok(imp) = imported {
                        let _ = black_box(imp.try_destroy(dev));
                    }
                    let _ = black_box(try_release_export_handle(
                        dev,
                        export.external_handle,
                        consumed,
                    ));
                }
                let _ = black_box(surf.try_destroy(dev));
            }
        }
    }
    black_box(out)
}

/// Phase E（ベアメタル）向けに `v0.5.0` 全 4 モジュール API を FPU ゼロで保持します。
pub fn retain_v050_symbols_no_fpu() -> u64 {
    let mut acc = 0u64;
    let hub = FrameCaptureHub::new(FrameCaptureConfig::new(4).with_drop_oldest_on_full(true));
    hub.set_continuous(true);
    hub.request_one_shot();
    let sig = Signal::new(ColorBgra8::from_rgb(32, 128, 224));
    if let Ok(mut session) = App::<_, ()>::new("bm-v050", 64, 48, sig)
        .with_prefer_cpu_renderer(true)
        .with_capture_hub(&hub)
        .try_into_headless_session(|s, ui| {
            let c = s.get();
            ui.control("p", SizeSpec::fixed(32, 24), Sense::NONE, |ctx, p| {
                p.fill_rect(ctx.rect(), c);
            });
        })
    {
        let _ = black_box(session.try_tick(10_000));
    }
    if let Some(shot) = black_box(hub.try_take_one_shot()) {
        acc = acc.wrapping_add(shot.frame_seq());
    }
    if let Some(frame) = black_box(hub.try_pop_frame()) {
        acc = acc.wrapping_add(frame.pts_micros());
    }
    acc = acc.wrapping_add(black_box(hub.stats().presented_frames));

    let info = FrameCaptureInfo {
        window_id: dotrs_gui_pal::PalWindowId::from_parts(0, 0),
        frame_seq: 1,
        pts_micros: 1_000,
        width_px: 4,
        height_px: 2,
        dirty_tile_count: 1,
        dropped_frames_delta: 0,
    };
    let buf = vec![0x80u8; 64];
    if let Ok(cf) =
        CapturedFrame::try_from_strided_bgra8(info, 32, CaptureTriggerKind::OneShot, &buf)
    {
        let _ = black_box(cf.row_bytes(0));
        let _ = black_box(cf.pixel_bgra8(0, 0));
        acc = acc.wrapping_add(black_box(cf.to_tight_bgra8().len() as u64));
        let mut rgba = Vec::new();
        cf.write_unpremultiplied_rgba8(&mut rgba);
        acc = acc.wrapping_add(black_box(rgba.len() as u64));
    }

    if let Ok((raw_dl, dl)) = build_window_dl(
        64,
        48,
        ColorBgra8::from_rgb(12, 16, 24),
        RectPx::new(4, 4, 16, 16),
        ColorBgra8::WHITE,
    ) {
        let mut rec = DisplayListRecorder::new(RecorderConfig::new(64, 48, DPI_SCALE_100_Q8_8));
        let fake_img = vec![0x55u8; 64];
        let _ = rec.try_register_asset(RecordedAssetMeta::from_image_bytes(1, 4, 4, &fake_img));
        if rec.try_record_frame(1, 16_000, &dl).is_ok()
            && let Ok(stream) = rec.try_finish()
            && let Ok(mut player) = DisplayListPlayer::try_from_bytes(stream, RecordingQuota::new())
        {
            acc = acc.wrapping_add(black_box(player.header().frame_count as u64));
            let _ = black_box(player.assets().len());
            let mut cpu = CpuBackend::new();
            let res = ResourceStore::new();
            if let Ok(Some(f)) = black_box(player.try_replay_next_cpu_frame(&mut cpu, &res)) {
                acc = acc.wrapping_add(f.width_px() as u64);
            }
        }
        if let Ok(mtu) = RemoteMtuConfig::try_with_mtu(1_200) {
            let mut sender = RemoteUiSender::new(mtu);
            let mut tx = Vec::new();
            let _ = black_box(sender.try_send_ui_frame(1, true, &raw_dl, &mut tx));
            let mut rx = RemoteReassembler::new();
            for pkt in &tx {
                let _ = black_box(RemotePacketView::try_parse(pkt));
                let _ = black_box(rx.try_ingest_datagram(pkt));
            }
            let nacks = rx.build_selective_nacks(1);
            let mut retx = Vec::new();
            for nack in &nacks {
                let _ = black_box(sender.try_collect_retransmits(nack, &mut retx));
            }
            let desc = StreamChunkDesc {
                slot_id: 1,
                full_width_px: 4,
                full_height_px: 4,
                rect_x_px: 0,
                rect_y_px: 0,
                rect_w_px: 4,
                rect_h_px: 4,
                stride_bytes: 16,
            };
            let mut stx = Vec::new();
            let _ = black_box(packetize_stream_update(
                2, &desc, &fake_img, 0, mtu, &mut stx,
            ));
            let ev = RemoteInputEvent::PointerMove {
                window_id: 1,
                x_px: -4,
                y_px: 8,
            };
            let _ = black_box(try_encode_input_datagrams(3, &[ev], mtu));
            if let Ok(enc) = ev.try_encode_bytes()
                && let Ok(dec) = RemoteInputEvent::try_decode_bytes(&enc)
                && let Some(pe) = dec.to_pal_event()
            {
                let _ = black_box(RemoteInputEvent::from_pal_event(&pe));
            }
            let mut pacer = TokenBucketPacer::new(1_200_000, 2_400, 0);
            pacer.refill(1_000);
            let _ = black_box(pacer.try_acquire(1_200, 1_000));
            acc = acc.wrapping_add(black_box(pacer.available_bytes()));
        }
        let quota = DisplayListQuota::new();
        if let Ok(cfg) = CompositorRingConfig::try_new(1, 3, 1_024, 64, 48, DPI_SCALE_100_Q8_8) {
            if let Ok(req) = cfg.try_required_bytes() {
                let mut shm = vec![0u8; req];
                if try_init_shm_ring(&mut shm, &cfg).is_ok()
                    && try_shm_publish_frame(&mut shm, 1, 1_000, 1, &raw_dl).is_ok()
                {
                    let _ = black_box(try_shm_peek_frame(&shm, &quota));
                    let _ = black_box(try_shm_release_frame(&mut shm));
                }
            }
            if let Ok(ring) = AtomicSpscCompositorRing::try_new(cfg) {
                let _ = black_box(ring.try_publish(1, 1_000, 1, &raw_dl));
                let mut out_dl = Vec::new();
                let _ = black_box(ring.try_consume_into(&mut out_dl, &quota));
                acc = acc.wrapping_add(black_box(ring.snapshot_header().write_seq));
            }
        }
    }

    #[cfg(feature = "gpu")]
    {
        acc = acc.wrapping_add(retain_gpu_compositor(acc));
    }
    black_box(acc)
}
