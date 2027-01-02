//! `v0.5.0` UDP リモート UI フレーミングテスト（`v050_09`〜`v050_12`）。

use alloc::vec;
use alloc::vec::Vec;

use dotrs_gui::{
    ColorBgra8, CpuBackend, DisplayList, DisplayListBuilder, DisplayListQuota,
    REMOTE_FLAG_RETRANSMIT, REMOTE_PACKET_HEADER_SIZE, REMOTE_PACKET_MAGIC, RectPx,
    RemoteChannelKind, RemoteInputEvent, RemoteMtuConfig, RemotePacketView,
    RemoteReassembleOutcome, RemoteReassembler, RemoteUiSender, ResourceStore, StreamChunkDesc,
    TokenBucketPacer, packetize_payload, packetize_stream_update, try_encode_input_datagrams,
};

use crate::{TestCase, TestResult, ensure, ensure_eq, max_buffer_diff};

pub const CASES: &[TestCase] = &[
    (
        "v050_09_remote_mtu_bounds_crc32_and_out_of_order_ui_reassembly",
        v050_09_remote_mtu_bounds_crc32_and_out_of_order_ui_reassembly,
    ),
    (
        "v050_10_remote_ui_selective_nack_retransmit_and_keyframe_fast_forward",
        v050_10_remote_ui_selective_nack_retransmit_and_keyframe_fast_forward,
    ),
    (
        "v050_11_remote_stream_slot_latest_wins_and_partial_rect",
        v050_11_remote_stream_slot_latest_wins_and_partial_rect,
    ),
    (
        "v050_12_remote_input_serialization_and_integer_token_bucket_pacer",
        v050_12_remote_input_serialization_and_integer_token_bucket_pacer,
    ),
];

fn ok<T, E>(r: Result<T, E>, msg: &'static str) -> Result<T, &'static str> {
    r.map_err(|_| msg)
}

fn make_dl_raw(w: u32, h: u32, rects: u32, col: ColorBgra8) -> Result<Vec<u8>, &'static str> {
    let mut b = DisplayListBuilder::new(w, h, 256, ColorBgra8::from_rgb(16, 20, 28));
    for i in 0..rects {
        let x = ((i * 5) % w.saturating_sub(8).max(1)) as i32;
        let y = ((i * 3) % h.saturating_sub(8).max(1)) as i32;
        ok(b.try_fill_rect(0, RectPx::new(x, y, 8, 8), col), "fill")?;
    }
    ok(b.try_finish_raw(), "raw")
}

fn fill_px(len_px: usize, px: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::with_capacity(len_px * 4);
    for _ in 0..len_px {
        out.extend_from_slice(&px);
    }
    out
}

fn flip_bit(buf: &[u8], pos: usize) -> Vec<u8> {
    let mut out = buf.to_vec();
    if let Some(b) = out.get_mut(pos) {
        *b ^= 1;
    }
    out
}

fn v050_09_remote_mtu_bounds_crc32_and_out_of_order_ui_reassembly() -> TestResult {
    ensure(RemoteMtuConfig::try_with_mtu(1_199).is_err(), "1199 拒絶")?;
    ensure(RemoteMtuConfig::try_with_mtu(1_401).is_err(), "1401 拒絶")?;
    ensure(RemoteMtuConfig::try_with_mtu(1_400).is_ok(), "1400 受理")?;
    let mtu = ok(RemoteMtuConfig::try_with_mtu(1_200), "1200")?;
    let raw = make_dl_raw(128, 96, 200, ColorBgra8::from_rgb(64, 150, 230))?;
    ensure(raw.len() > 6_000, "大型 DL 不足")?;

    let mut pkts = Vec::new();
    let cnt = ok(
        packetize_payload(RemoteChannelKind::UiDisplayList, 1, 1, &raw, mtu, &mut pkts),
        "packetize",
    )?;
    ensure(
        cnt as usize == pkts.len() && pkts.len() >= 6,
        "チャンク数不正",
    )?;
    for p in &pkts {
        ensure(
            p.len() <= 1_200 && REMOTE_PACKET_HEADER_SIZE == 24,
            "MTU 超過",
        )?;
        ensure_eq(p.get(..6), Some(REMOTE_PACKET_MAGIC.as_slice()), "magic")?;
    }
    let p0 = pkts.first().ok_or("pkt0")?;
    ensure(
        RemotePacketView::try_parse(&flip_bit(p0, 8)).is_err(),
        "ヘッダ改ざん遮断失敗",
    )?;
    ensure(
        RemotePacketView::try_parse(&flip_bit(p0, 24)).is_err(),
        "本文改ざん遮断失敗",
    )?;

    let mut rx = RemoteReassembler::new();
    let mut ready = None;
    for p in pkts.iter().rev() {
        match ok(rx.try_ingest_datagram(p), "ingest")? {
            RemoteReassembleOutcome::UiDisplayListReady {
                display_list_bytes, ..
            } => {
                ready = Some(display_list_bytes);
            }
            RemoteReassembleOutcome::Incomplete { .. } => {
                ensure(p.as_slice() != p0.as_slice(), "先頭到着で未完了")?;
                let dup = ok(rx.try_ingest_datagram(p), "dup")?;
                ensure_eq(
                    dup,
                    RemoteReassembleOutcome::DroppedStaleOrDuplicate,
                    "重複処理不正",
                )?;
            }
            _ => return Err("unexpected outcome"),
        }
    }
    let rebuilt = ready.ok_or("再構成未完了")?;
    ensure_eq(&rebuilt, &raw, "再構成バイト不一致")?;
    let q = DisplayListQuota::new();
    let (d0, d1) = (
        ok(DisplayList::try_decode(&raw, &q), "d0")?,
        ok(DisplayList::try_decode(&rebuilt, &q), "d1")?,
    );
    let (res, mut c0, mut c1) = (ResourceStore::new(), CpuBackend::new(), CpuBackend::new());
    ok(c0.try_render(&d0, &res), "c0")?;
    ok(c1.try_render(&d1, &res), "c1")?;
    ensure_eq(
        max_buffer_diff(c0.framebuffer_bgra8(), c1.framebuffer_bgra8())?,
        0,
        "描画差",
    )
}

fn v050_10_remote_ui_selective_nack_retransmit_and_keyframe_fast_forward() -> TestResult {
    let mtu = ok(RemoteMtuConfig::try_with_mtu(1_200), "mtu")?;
    let mut tx = RemoteUiSender::new(mtu).with_keyframe_interval(0);
    let dl10 = make_dl_raw(128, 96, 180, ColorBgra8::from_rgb(200, 80, 40))?;
    let mut p10 = Vec::new();
    let _ = ok(tx.try_send_ui_frame(10, true, &dl10, &mut p10), "s10")?;
    ensure(p10.len() >= 5, "5 チャンク未満")?;

    let mut rx = RemoteReassembler::new();
    for (idx, p) in p10.iter().enumerate() {
        if idx != 1 && idx != 3 {
            let _ = ok(rx.try_ingest_datagram(p), "in10")?;
        }
    }
    let nacks = rx.build_selective_nacks(10);
    let nack = nacks.first().ok_or("NACK 未生成")?;
    ensure_eq(nack.missing_chunk_indices(), vec![1u16, 3], "欠損番号不正")?;
    let nack_dg = ok(nack.try_encode_datagram(1), "enc nack")?;
    let RemoteReassembleOutcome::SelectiveNackReceived(dec_nack) =
        ok(rx.try_ingest_datagram(&nack_dg), "dec nack")?
    else {
        return Err("NACK 受信不正");
    };
    let mut retx = Vec::new();
    ensure_eq(
        ok(tx.try_collect_retransmits(&dec_nack, &mut retx), "retx")?,
        2,
        "再送件数不正",
    )?;
    let mut recovered = None;
    for r in &retx {
        let v = ok(RemotePacketView::try_parse(r), "parse")?;
        ensure(
            (v.header.packet_flags & REMOTE_FLAG_RETRANSMIT) != 0,
            "RETX フラグなし",
        )?;
        if let RemoteReassembleOutcome::UiDisplayListReady {
            frame_seq: 10,
            display_list_bytes,
            ..
        } = ok(rx.try_ingest_datagram(r), "retx ingest")?
        {
            recovered = Some(display_list_bytes);
        }
    }
    ensure_eq(recovered.as_ref(), Some(&dl10), "選択再送回復失敗")?;

    let mut p11 = Vec::new();
    let _ = ok(tx.try_send_ui_frame(11, false, &dl10, &mut p11), "s11")?;
    for p in p11.iter().take(p11.len().saturating_sub(1)) {
        let o = ok(rx.try_ingest_datagram(p), "in11")?;
        ensure(
            matches!(o, RemoteReassembleOutcome::Incomplete { .. }),
            "11 が完了",
        )?;
    }
    let dl12 = make_dl_raw(128, 96, 180, ColorBgra8::from_rgb(40, 220, 120))?;
    let mut p12 = Vec::new();
    let _ = ok(tx.try_send_ui_frame(12, true, &dl12, &mut p12), "s12")?;
    let mut got12 = false;
    for p in &p12 {
        if let RemoteReassembleOutcome::UiDisplayListReady {
            frame_seq: 12,
            is_keyframe: true,
            display_list_bytes,
        } = ok(rx.try_ingest_datagram(p), "in12")?
        {
            ensure_eq(&display_list_bytes, &dl12, "12 内容不正")?;
            got12 = true;
        }
    }
    ensure(
        got12 && rx.build_selective_nacks(11).is_empty(),
        "KF 追い越し失敗",
    )
}

fn v050_11_remote_stream_slot_latest_wins_and_partial_rect() -> TestResult {
    let mtu = ok(RemoteMtuConfig::try_with_mtu(1_200), "mtu")?;
    let full = StreamChunkDesc {
        slot_id: 7,
        full_width_px: 32,
        full_height_px: 16,
        rect_x_px: 0,
        rect_y_px: 0,
        rect_w_px: 32,
        rect_h_px: 16,
        stride_bytes: 128,
    };
    let part = StreamChunkDesc {
        rect_x_px: 4,
        rect_y_px: 2,
        rect_w_px: 24,
        rect_h_px: 14,
        stride_bytes: 96,
        ..full
    };
    let (px1, px2, px3) = (
        fill_px(32 * 16, [10, 20, 30, 255]),
        fill_px(24 * 14, [40, 200, 80, 255]),
        fill_px(32 * 16, [220, 60, 40, 255]),
    );
    let (mut s1, mut s2, mut s3) = (Vec::new(), Vec::new(), Vec::new());
    ok(
        packetize_stream_update(1, &full, &px1, 0, mtu, &mut s1),
        "s1",
    )?;
    ok(
        packetize_stream_update(2, &part, &px2, 0, mtu, &mut s2),
        "s2",
    )?;
    ok(
        packetize_stream_update(3, &full, &px3, 0, mtu, &mut s3),
        "s3",
    )?;
    ensure(s1.len() >= 2 && s2.len() >= 2, "2 チャンク未満")?;

    let mut rx = RemoteReassembler::new();
    let o1 = ok(rx.try_ingest_datagram(s1.first().ok_or("s1p0")?), "i1")?;
    ensure(
        matches!(o1, RemoteReassembleOutcome::Incomplete { frame_seq: 1, .. }),
        "s1p0",
    )?;
    let o2a = ok(rx.try_ingest_datagram(s2.first().ok_or("s2p0")?), "i2a")?;
    ensure(
        matches!(
            o2a,
            RemoteReassembleOutcome::Incomplete { frame_seq: 2, .. }
        ),
        "s2p0",
    )?;
    let stale = ok(rx.try_ingest_datagram(s1.get(1).ok_or("s1p1")?), "stale")?;
    ensure_eq(
        stale,
        RemoteReassembleOutcome::DroppedStaleOrDuplicate,
        "遅延 s1 破棄失敗",
    )?;
    let RemoteReassembleOutcome::StreamFrameReady {
        frame_seq: 2,
        is_partial_rect: true,
        desc,
        pixels_bgra8,
    } = ok(rx.try_ingest_datagram(s2.get(1).ok_or("s2p1")?), "i2b")?
    else {
        return Err("部分矩形再構成失敗");
    };
    ensure(desc == part && pixels_bgra8 == px2, "部分矩形内容不正")?;
    let mut got3 = false;
    for p in &s3 {
        if let RemoteReassembleOutcome::StreamFrameReady {
            frame_seq: 3,
            is_partial_rect: false,
            pixels_bgra8,
            ..
        } = ok(rx.try_ingest_datagram(p), "i3")?
        {
            ensure_eq(&pixels_bgra8, &px3, "全体矩形内容不正")?;
            got3 = true;
        }
    }
    ensure(got3, "全体矩形未完了")
}

fn v050_12_remote_input_serialization_and_integer_token_bucket_pacer() -> TestResult {
    let evs = [
        RemoteInputEvent::PointerMove {
            window_id: 1,
            x_px: -120,
            y_px: -40,
        },
        RemoteInputEvent::PointerButton {
            window_id: 1,
            button: 1,
            pressed: true,
            modifiers: 3,
            x_px: -10,
            y_px: 20,
        },
        RemoteInputEvent::PointerWheel {
            window_id: 1,
            delta_x_px: 0,
            delta_y_px: -256,
            modifiers: 0,
        },
        RemoteInputEvent::Key {
            window_id: 1,
            key_code: 16,
            pressed: true,
            repeat: false,
            modifiers: 1,
        },
        RemoteInputEvent::TextInput {
            window_id: 1,
            ch: 'あ',
        },
        RemoteInputEvent::TextInput {
            window_id: 1,
            ch: '😀',
        },
        RemoteInputEvent::WindowResized {
            window_id: 1,
            width_px: 800,
            height_px: 600,
            dpi_scale_q8_8: 256,
        },
    ];
    for ev in &evs {
        let raw = ok(ev.try_encode_bytes(), "enc")?;
        ensure_eq(
            ok(RemoteInputEvent::try_decode_bytes(&raw), "dec")?,
            *ev,
            "24B 往復",
        )?;
        let pe = ev.to_pal_event().ok_or("to_pal")?;
        ensure_eq(RemoteInputEvent::from_pal_event(&pe), Some(*ev), "PAL 往復")?;
    }
    let mtu = ok(RemoteMtuConfig::try_with_mtu(1_200), "mtu")?;
    let dgrams = ok(try_encode_input_datagrams(9, &evs, mtu), "dgrams")?;
    let mut rx = RemoteReassembler::new();
    let mut decoded = None;
    for d in &dgrams {
        if let RemoteReassembleOutcome::InputEventsReceived {
            frame_seq: 9,
            events,
        } = ok(rx.try_ingest_datagram(d), "in d")?
        {
            decoded = Some(events);
        }
    }
    ensure_eq(decoded.as_deref(), Some(evs.as_slice()), "UDP 入力往復")?;
    let mut bad = ok(evs.get(4).ok_or("ev4")?.try_encode_bytes(), "b")?;
    if let Some(s) = bad.get_mut(12..16) {
        s.copy_from_slice(&0xD800u32.to_le_bytes());
    }
    ensure(
        RemoteInputEvent::try_decode_bytes(&bad).is_err(),
        "不正サロゲート遮断失敗",
    )?;

    let mut p = TokenBucketPacer::new(1_200_000, 2_400, 0);
    ensure(
        p.try_acquire(1_200, 0).is_ok() && p.try_acquire(1_200, 0).is_ok(),
        "バースト通過",
    )?;
    ensure_eq(p.try_acquire(1_200, 0), Err(1_000), "wait 1000")?;
    ensure_eq(p.try_acquire(1_200, 500), Err(500), "wait 500")?;
    ensure(p.try_acquire(1_200, 1_000).is_ok(), "refill 通過")?;
    p.refill(10_000_000);
    ensure_eq(p.available_bytes(), 2_400, "飽和クランプ失敗")
}
