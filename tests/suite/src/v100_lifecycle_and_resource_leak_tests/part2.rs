//! `v1.0.0` キャプチャ・録画器・UDP 再構成クォータ・SPSC 周回のゼロリーク監査（後半 2 テスト）。

use alloc::{vec, vec::Vec};
use dotrs::System::IO::Hashing::XxHash64;
use dotrs_gui::{
    AtomicSpscCompositorRing as Spsc, CaptureTriggerKind as Ctk, CapturedFrame,
    CompositorRingConfig as Rcg, CompositorRingHeader, DisplayList as Dl,
    DisplayListBuilder as Dlb, DisplayListQuota as DlQ, DisplayListRecorder as DlR,
    FrameCaptureConfig, FrameCaptureHub, FrameCaptureInfo, FrameCaptureTap, GuiErrorKind,
    REMOTE_FLAG_KEYFRAME, RecorderConfig, RecordingQuota, RectPx, RemoteChannelKind,
    RemoteMtuConfig, RemoteReassembleOutcome as Rro, RemoteReassembler as Rx,
    RemoteReassemblerQuota, packetize_payload, try_init_shm_ring, try_shm_peek_frame,
    try_shm_publish_frame, try_shm_release_frame,
};

use super::{px, rgb};
use crate::{TestResult, ensure, ensure_eq};

macro_rules! ok {
    ($e:expr) => {
        $e.map_err(|_| "audit2 error")?
    };
}

fn mk_dl(w: u32, h: u32, n: u32, sd: u32) -> Result<Vec<u8>, &'static str> {
    let mut b = Dlb::new(w, h, 256, rgb(14, 18, 26));
    let (mx, my) = (w.saturating_sub(8).max(1), h.saturating_sub(8).max(1));
    for i in 0..n {
        let r = RectPx::new(((i * 7 + sd) % mx) as i32, ((i * 5 + sd) % my) as i32, 8, 8);
        ok!(b.try_fill_rect(0, r, rgb((i * 19 + sd) as u8, (i * 31 + 40) as u8, 120)));
    }
    Ok(ok!(b.try_finish_raw()))
}
fn nacks(rx: &Rx, max: u32) -> usize {
    (1..=max)
        .filter(|&s| !rx.build_selective_nacks(s).is_empty())
        .count()
}
fn take2(shm: &mut [u8], rg: &Spsc, out: &mut Vec<u8>, q: &DlQ, sq: u64, ex: &[u8]) -> TestResult {
    let (idx, xh) = (((sq - 1) % 4) as u32, XxHash64::hash_to_u64(ex));
    let v = ok!(try_shm_peek_frame(shm, q)).ok_or("shm空")?;
    let m = (v.slot_index, v.slot.frame_seq, v.slot.display_list_xxhash64) == (idx, sq, xh);
    ensure(m && v.display_list_bytes == ex, "SHM")?;
    let _ = ok!(try_shm_release_frame(shm));
    let s = ok!(rg.try_consume_into(out, q)).ok_or("spsc空")?;
    ensure(
        (s.frame_seq, s.display_list_xxhash64) == (sq, xh) && out == ex,
        "SPSC",
    )
}

/// 4. `FrameCaptureHub`・`DisplayListRecorder`・欠損攻撃下 `RemoteReassembler` 512 反復監査。
pub fn test_v100_capture_recorder_and_remote_reassembler_quota_audit() -> TestResult {
    let mut hub = FrameCaptureHub::new(FrameCaptureConfig::new(3).with_drop_oldest_on_full(true));
    hub.set_continuous(true);
    let (p, ct) = (px(16, 12, rgb(50, 130, 210)), Ctk::Continuous);
    for sq in 1..=512u64 {
        let inf = FrameCaptureInfo {
            frame_seq: sq,
            pts_micros: sq * 10_000,
            width_px: 16,
            height_px: 12,
            dirty_tile_count: 1,
            window_id: dotrs_gui_pal::PalWindowId::from_parts(0, 1),
            dropped_frames_delta: 0,
        };
        hub.on_readback_scheduled(ct);
        hub.on_captured_frame(ok!(CapturedFrame::try_from_tight_bgra8(inf, ct, p.clone())));
        ensure(hub.queued_frame_count() <= 3, "上限3")?;
        if sq % 16 == 0 {
            let (mut pp, mut n) = (0u64, 0usize);
            while let Some(fr) = hub.try_pop_frame() {
                ensure(fr.pts_micros() > pp, "PTS")?;
                (pp, n) = (fr.pts_micros(), n + 1);
            }
            ensure(n == 3 && hub.queued_frame_count() == 0, "ドレイン")?;
        }
    }
    let rq = RecordingQuota {
        max_stream_bytes: 768,
        max_frame_count: 3,
        max_assets: 2,
        ..RecordingQuota::new()
    };
    let ds = ok!(Dl::try_decode(&mk_dl(64, 48, 2, 1)?, &DlQ::new()));
    let (hg, rc_cfg) = (
        mk_dl(64, 48, 40, 2)?,
        RecorderConfig::new(64, 48, 256)
            .with_zstd(false)
            .with_quota(rq),
    );
    let qe = Some(GuiErrorKind::QuotaExceeded);
    for r in 0..32u64 {
        let mut rec = DlR::new(rc_cfg);
        ok!(rec.try_record_frame(1, (r + 1) * 1_000, &ds));
        let e1 = rec
            .try_record_raw_dl_bytes(2, (r + 2) * 1_000, &hg)
            .err()
            .map(|e| e.kind());
        ensure(e1 == qe && rec.frame_count() == 1, "容量")?;
        ok!(rec.try_record_frame(2, (r + 2) * 1_000, &ds));
        ok!(rec.try_record_frame(3, (r + 3) * 1_000, &ds));
        let e2 = rec
            .try_record_frame(4, (r + 4) * 1_000, &ds)
            .err()
            .map(|e| e.kind());
        ensure(e2 == qe && ok!(rec.try_finish()).len() <= 768, "件数")?;
    }
    let rxq = RemoteReassemblerQuota {
        max_ui_frame_bytes: 16 * 1024,
        max_stream_frame_bytes: 32 * 1024,
        max_concurrent_ui_frames: 8,
    };
    let (mut rx, mtu) = (
        Rx::with_quota(rxq),
        ok!(RemoteMtuConfig::try_with_mtu(1_200)),
    );
    let (ch, ml, mut pk) = (
        RemoteChannelKind::UiDisplayList,
        mk_dl(128, 96, 160, 7)?,
        Vec::new(),
    );
    ensure(
        ml.len() > 4_800 && ml.len() < rxq.max_ui_frame_bytes,
        "DL長",
    )?;
    for sq in 1..=512u32 {
        pk.clear();
        ensure(
            ok!(packetize_payload(ch, sq, 0, &ml, mtu, &mut pk)) >= 5,
            "ch<5",
        )?;
        for dt in pk.iter().take(pk.len().saturating_sub(1)) {
            let out = ok!(rx.try_ingest_datagram(dt));
            ensure(matches!(out, Rro::Incomplete { .. }), "未完")?;
        }
        if sq <= 16 || sq % 64 == 0 || sq == 512 {
            ensure(nacks(&rx, sq) <= 8, "保持>8")?;
            ensure(
                sq <= 8 || rx.build_selective_nacks(sq - 8).is_empty(),
                "旧残存",
            )?;
        }
    }
    ensure_eq(nacks(&rx, 512), 8, "保持8")?;
    let kf = mk_dl(128, 96, 150, 99)?;
    pk.clear();
    let _ = ok!(packetize_payload(
        ch,
        513,
        REMOTE_FLAG_KEYFRAME,
        &kf,
        mtu,
        &mut pk
    ));
    let mut got = None;
    for dt in &pk {
        if let Rro::UiDisplayListReady {
            frame_seq: 513,
            is_keyframe: true,
            display_list_bytes,
        } = ok!(rx.try_ingest_datagram(dt))
        {
            got = Some(display_list_bytes);
        }
    }
    ensure(got.as_ref() == Some(&kf) && nacks(&rx, 513) == 0, "KF")
}

/// 5. 共有メモリリング ＆ `AtomicSpscCompositorRing` 512 周回 Wrap-Around 整合監査。
pub fn test_v100_shm_and_atomic_spsc_compositor_wraparound_audit() -> TestResult {
    let (q, cfg) = (DlQ::new(), ok!(Rcg::try_new(77, 4, 1_024, 64, 48, 256)));
    let len = ok!(cfg.try_required_bytes());
    let mut shm = vec![0u8; len];
    let ih = ok!(try_init_shm_ring(&mut shm, &cfg)).config_xxhash64;
    let rg = ok!(Spsc::try_new(cfg));
    let (ov, mut br, mut out, mut done) = (
        mk_dl(64, 48, 2, 999)?,
        Vec::with_capacity(4),
        Vec::new(),
        0u64,
    );
    for sq in 1..=512u64 {
        let (raw, pts) = (
            mk_dl(64, 48, ((sq % 7) as u32) + 1, sq as u32)?,
            sq * 16_666,
        );
        let sp = ok!(try_shm_publish_frame(&mut shm, sq, pts, 1, &raw));
        let ap = ok!(rg.try_publish(sq, pts, 1, &raw));
        ensure(sp && ap, "pub")?;
        let rem = (sq - 1) % 32;
        if rem < 4 {
            br.push((sq, raw));
            if rem == 3 {
                let sf = ok!(try_shm_publish_frame(&mut shm, 90_000 + sq, pts, 1, &ov));
                let af = ok!(rg.try_publish(90_000 + sq, pts, 1, &ov));
                ensure(!sf && !af, "満杯")?;
                for (es, eb) in br.drain(..) {
                    take2(&mut shm, &rg, &mut out, &q, es, &eb)?;
                    done += 1;
                }
            }
        } else {
            take2(&mut shm, &rg, &mut out, &q, sq, &raw)?;
            done += 1;
        }
    }
    ensure(done == 512 && shm.len() == len, "数")?;
    for h in [
        ok!(CompositorRingHeader::try_read_from_shm(&shm)),
        rg.snapshot_header(),
    ] {
        let eq_h = (h.write_seq, h.read_seq, h.dropped_frames) == (512, 512, 16);
        ensure(
            h.in_flight_count() == 0 && h.is_empty() && eq_h && h.config_xxhash64 == ih,
            "hdr",
        )?;
    }
    ensure(
        ok!(try_shm_peek_frame(&shm, &q)).is_none()
            && ok!(rg.try_consume_into(&mut out, &q)).is_none(),
        "余剰",
    )
}
