//! `v0.5.0` 全 4 モジュール公開 API の非リンク境界証明・実体リンクプローブ。

use alloc::vec;
use alloc::vec::Vec;
use core::hint::black_box;

use dotrs_gui::{
    App, AtomicSpscCompositorRing, CaptureTriggerKind, CapturedFrame, ColorBgra8,
    CompositorRingConfig, CompositorWindowPlacement, CpuBackend, DisplayList, DisplayListBuilder,
    DisplayListPlayer, DisplayListQuota, DisplayListRecorder, FrameCaptureConfig, FrameCaptureHub,
    FrameCaptureInfo, GuiRenderer, RecordedAssetKind, RecordedAssetMeta, RecorderConfig,
    RecordingQuota, RectPx, RemoteInputEvent, RemoteMtuConfig, RemotePacketView, RemoteReassembler,
    RemoteUiSender, ResourceStore, Sense, Signal, SizeSpec, StreamChunkDesc, TokenBucketPacer,
    packetize_stream_update, try_composite_shared_windows, try_encode_input_datagrams,
    try_init_shm_ring, try_shm_peek_frame, try_shm_publish_frame, try_shm_release_frame,
};
use dotrs_gui_pal::DPI_SCALE_100_Q8_8;

#[cfg(feature = "gpu")]
use dotrs_gui::{
    AUTO_EXTERNAL_HANDLE_KINDS, CompositorGpuSurface, CompositorImportedSurface,
    try_release_export_handle,
};

fn build_sample_dl() -> Option<(Vec<u8>, DisplayList)> {
    let mut builder =
        DisplayListBuilder::new(64, 48, DPI_SCALE_100_Q8_8, ColorBgra8::from_rgb(20, 28, 40));
    let _ = builder.try_fill_rect(
        0,
        RectPx::new(4, 4, 24, 16),
        ColorBgra8::from_rgb(64, 160, 240),
    );
    let raw = builder.try_finish_raw().ok()?;
    let dl = DisplayList::try_decode(&raw, &DisplayListQuota::new()).ok()?;
    Some((raw, dl))
}

fn probe_capture_and_bridge() -> u64 {
    let mut acc = 0u64;
    let cfg = FrameCaptureConfig::new(4).with_drop_oldest_on_full(true);
    let hub = FrameCaptureHub::new(cfg);
    hub.set_continuous(true);
    hub.request_one_shot();

    let sig = Signal::new(ColorBgra8::from_rgb(40, 120, 220));
    if let Ok(mut session) = App::<_, ()>::new("p50-cap", 64, 48, sig)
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
    let st = black_box(hub.stats());
    acc = acc.wrapping_add(st.presented_frames.wrapping_add(st.scheduled_readbacks));

    let info = FrameCaptureInfo {
        window_id: dotrs_gui_pal::PalWindowId::from_parts(0, 0),
        frame_seq: 1,
        pts_micros: 16_000,
        width_px: 8,
        height_px: 2,
        dirty_tile_count: 1,
        dropped_frames_delta: 0,
    };
    let mut strided = vec![0xAAu8; 64 * 2];
    for y in 0..2usize {
        if let Some(row) = strided.get_mut(y * 64..y * 64 + 32) {
            row.fill(128);
        }
    }
    if let Ok(cf) =
        CapturedFrame::try_from_strided_bgra8(info, 64, CaptureTriggerKind::OneShot, &strided)
    {
        if let Some(r0) = black_box(cf.row_bytes(0)) {
            acc = acc.wrapping_add(r0.len() as u64);
        }
        if let Some(px) = black_box(cf.pixel_bgra8(0, 0)) {
            acc = acc.wrapping_add(px.iter().map(|&v| v as u64).sum::<u64>());
        }
        acc = acc.wrapping_add(black_box(cf.to_tight_bgra8().len() as u64));
        let mut rgba = Vec::new();
        cf.write_unpremultiplied_rgba8(&mut rgba);
        acc = acc.wrapping_add(black_box(rgba.len() as u64));
    }
    acc
}

fn probe_record_and_player(dl: &DisplayList) -> u64 {
    let mut acc = 0u64;
    let fake_font = vec![0x44u8; 32];
    let fake_img = vec![0x88u8; 4 * 4 * 4];
    let meta_f = RecordedAssetMeta::from_font_bytes(1, 16, &fake_font);
    let meta_i = RecordedAssetMeta::from_image_bytes(2, 4, 4, &fake_img);
    let cfg = RecorderConfig::new(64, 48, DPI_SCALE_100_Q8_8);
    let mut rec = DisplayListRecorder::new(cfg);
    if rec.try_register_asset(meta_f).is_ok()
        && rec.try_register_asset(meta_i).is_ok()
        && rec.try_record_frame(1, 16_000, dl).is_ok()
        && let Ok(stream) = rec.try_finish()
    {
        acc = acc.wrapping_add(black_box(stream.len() as u64));
        if let Ok(mut player) = DisplayListPlayer::try_from_bytes(stream, RecordingQuota::new()) {
            acc = acc.wrapping_add(black_box(player.header().frame_count as u64));
            acc = acc.wrapping_add(black_box(player.assets().len() as u64));
            if let Ok(ok) =
                black_box(player.try_verify_asset_bytes(RecordedAssetKind::FontDfnt, 1, &fake_font))
            {
                acc = acc.wrapping_add(ok as u64);
            }
            let mut cpu = CpuBackend::new();
            let res = ResourceStore::new();
            if let Ok(Some(frame)) = black_box(player.try_replay_next_cpu_frame(&mut cpu, &res)) {
                acc = acc.wrapping_add(frame.width_px() as u64);
            }
        }
    }
    acc
}

fn probe_remote(raw_dl: &[u8]) -> u64 {
    let mut acc = 0u64;
    let Ok(mtu) = RemoteMtuConfig::try_with_mtu(1_200) else {
        return 0;
    };
    let mut sender = RemoteUiSender::new(mtu);
    let mut tx = Vec::new();
    let _ = black_box(sender.try_send_ui_frame(1, true, raw_dl, &mut tx));
    let mut rx = RemoteReassembler::new();
    for pkt in &tx {
        if let Ok(view) = black_box(RemotePacketView::try_parse(pkt)) {
            acc = acc.wrapping_add(view.payload.len() as u64);
        }
        let _ = black_box(rx.try_ingest_datagram(pkt));
    }
    let nacks = black_box(rx.build_selective_nacks(1));
    let mut retx = Vec::new();
    for nack in &nacks {
        let _ = black_box(sender.try_collect_retransmits(nack, &mut retx));
    }
    acc = acc.wrapping_add(retx.len() as u64);

    let desc = StreamChunkDesc {
        slot_id: 1,
        full_width_px: 8,
        full_height_px: 8,
        rect_x_px: 0,
        rect_y_px: 0,
        rect_w_px: 4,
        rect_h_px: 4,
        stride_bytes: 16,
    };
    let px = vec![0x66u8; 64];
    let mut stx = Vec::new();
    let _ = black_box(packetize_stream_update(2, &desc, &px, 0, mtu, &mut stx));
    for pkt in &stx {
        let _ = black_box(rx.try_ingest_datagram(pkt));
    }

    let ev = RemoteInputEvent::PointerMove {
        window_id: 1,
        x_px: -12,
        y_px: 34,
    };
    if let Ok(enc) = black_box(ev.try_encode_bytes())
        && let Ok(dec) = black_box(RemoteInputEvent::try_decode_bytes(&enc))
    {
        if let Some(pe) = black_box(dec.to_pal_event()) {
            let _ = black_box(RemoteInputEvent::from_pal_event(&pe));
        }
        acc = acc.wrapping_add(enc.len() as u64);
    }
    if let Ok(in_dgrams) = black_box(try_encode_input_datagrams(3, &[ev], mtu)) {
        acc = acc.wrapping_add(in_dgrams.len() as u64);
    }

    let mut pacer = TokenBucketPacer::new(1_200_000, 2_400, 0);
    pacer.refill(500);
    if pacer.try_acquire(1_200, 500).is_ok() {
        acc = acc.wrapping_add(1);
    }
    acc = acc.wrapping_add(black_box(pacer.available_bytes()));
    acc
}

fn probe_compositor(raw_dl: &[u8]) -> u64 {
    let mut acc = 0u64;
    let quota = DisplayListQuota::new();
    let Ok(cfg) = CompositorRingConfig::try_new(10, 3, 2_048, 64, 48, DPI_SCALE_100_Q8_8) else {
        return 0;
    };
    let Ok(req) = cfg.try_required_bytes() else {
        return 0;
    };
    let mut shm = vec![0u8; req];
    if try_init_shm_ring(&mut shm, &cfg).is_ok()
        && try_shm_publish_frame(&mut shm, 1, 1_000, 1, raw_dl).is_ok()
    {
        if let Ok(Some(view)) = black_box(try_shm_peek_frame(&shm, &quota)) {
            acc = acc.wrapping_add(view.slot.frame_seq);
        }
        let res = ResourceStore::new();
        let pl = CompositorWindowPlacement {
            window_id: 10,
            x_px: 0,
            y_px: 0,
            z_order: 0,
            visible: true,
        };
        if let Ok(comp) = black_box(try_composite_shared_windows(
            64,
            48,
            [16, 20, 28, 255],
            1_000,
            &[&shm],
            &[pl],
            &res,
            &quota,
        )) {
            acc = acc.wrapping_add(comp.width_px() as u64);
        }
        let _ = black_box(try_shm_release_frame(&mut shm));
    }

    if let Ok(ring) = AtomicSpscCompositorRing::try_new(cfg) {
        let _ = black_box(ring.try_publish(2, 2_000, 1, raw_dl));
        let mut out_dl = Vec::new();
        if let Ok(Some(slot)) = black_box(ring.try_consume_into(&mut out_dl, &quota)) {
            acc = acc.wrapping_add(slot.frame_seq);
        }
        acc = acc.wrapping_add(black_box(ring.snapshot_header().write_seq));
    }
    acc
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

/// `v0.5.0` 全 4 モジュールの実処理パスを `black_box` 経由で実体リンクします。
pub fn run_probe_v050() -> u64 {
    let mut acc = probe_capture_and_bridge();
    if let Some((raw_dl, dl)) = build_sample_dl() {
        acc = acc.wrapping_add(probe_record_and_player(&dl));
        acc = acc.wrapping_add(probe_remote(&raw_dl));
        acc = acc.wrapping_add(probe_compositor(&raw_dl));
    }
    #[cfg(feature = "gpu")]
    {
        acc = acc.wrapping_add(retain_gpu_compositor(acc));
    }
    #[cfg(not(feature = "gpu"))]
    {
        let _ = black_box(GuiRenderer::has_in_flight_captures);
    }
    black_box(acc)
}
