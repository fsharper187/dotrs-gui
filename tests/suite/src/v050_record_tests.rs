//! `v0.5.0` `DisplayList` 圧縮録画・決定論的リプレイテスト（`v050_06`〜`v050_08`）。

use alloc::vec;
use alloc::vec::Vec;

#[cfg(feature = "compression")]
use dotrs::System::IO::Hashing::XxHash64;
use dotrs_gui::{
    CapturedFrame, ColorBgra8, CpuBackend, DisplayList, DisplayListBuilder, DisplayListPlayer,
    DisplayListQuota, DisplayListRecorder, RECORDING_HEADER_SIZE, RECORDING_MAGIC,
    RecordedAssetKind, RecordedAssetMeta, RecorderConfig, RecordingQuota, RectPx, ResourceStore,
};
#[cfg(feature = "compression")]
use dotrs_gui::{
    DISPLAY_LIST_HEADER_SIZE, DL_FLAG_BODY_ZSTD, DL_FLAG_KEYFRAME, DisplayListHeader,
    REC_FLAG_ZSTD_FRAMES, RECORDED_FRAME_PREFIX_SIZE, RECORDING_VERSION, RecordingHeader,
};

use crate::{TestCase, TestResult, ensure, ensure_eq, max_buffer_diff};

pub const CASES: &[TestCase] = &[
    (
        "v050_06_recorder_raw_deterministic_replay_and_asset_manifest",
        v050_06_recorder_raw_deterministic_replay_and_asset_manifest,
    ),
    #[cfg(feature = "compression")]
    (
        "v050_07_recorder_zstd_compression_ratio_and_roundtrip",
        v050_07_recorder_zstd_compression_ratio_and_roundtrip,
    ),
    (
        "v050_08_recorder_tamper_checksum_and_zstd_bomb_defense",
        v050_08_recorder_tamper_checksum_and_zstd_bomb_defense,
    ),
];

fn ok<T, E>(r: Result<T, E>, msg: &'static str) -> Result<T, &'static str> {
    r.map_err(|_| msg)
}

fn scene_dl(w: u32, h: u32, step: u32, n: u32) -> Result<DisplayList, &'static str> {
    let mut b = DisplayListBuilder::new(w, h, 256, ColorBgra8::from_rgb(16, 20, 30));
    let (mw, mh) = (w.saturating_sub(12).max(1), h.saturating_sub(10).max(1));
    for i in 0..n {
        let x = ((i.wrapping_mul(7).wrapping_add(step)) % mw) as i32;
        let y = ((i.wrapping_mul(5).wrapping_add(step)) % mh) as i32;
        let c = ColorBgra8::from_rgb(
            i.wrapping_mul(13).wrapping_add(step) as u8,
            i.wrapping_mul(29).wrapping_add(40) as u8,
            i.wrapping_mul(17).wrapping_add(100) as u8,
        );
        ok(b.try_fill_rect(0, RectPx::new(x, y, 10, 8), c), "fill")?;
    }
    let raw = ok(b.try_finish_raw(), "raw")?;
    ok(
        DisplayList::try_decode(&raw, &DisplayListQuota::new()),
        "dec",
    )
}

fn replay_one(
    p: &mut DisplayListPlayer,
    cpu: &mut CpuBackend,
    res: &ResourceStore,
) -> Result<CapturedFrame, &'static str> {
    ok(p.try_replay_next_cpu_frame(cpu, res), "replay")?.ok_or("eof")
}

fn v050_06_recorder_raw_deterministic_replay_and_asset_manifest() -> TestResult {
    let (font_d, img_d) = (vec![0x11u8; 40], vec![0x22u8; 64]);
    let mut bad_f = font_d.clone();
    if let Some(b) = bad_f.first_mut() {
        *b ^= 1;
    }
    let mut rec = DisplayListRecorder::new(RecorderConfig::new(64, 48, 256).with_zstd(false));
    ok(
        rec.try_register_asset(RecordedAssetMeta::from_font_bytes(1, 16, &font_d)),
        "font asset",
    )?;
    ok(
        rec.try_register_asset(RecordedAssetMeta::from_image_bytes(2, 4, 4, &img_d)),
        "image asset",
    )?;
    let (res, mut live_cpu, mut live) = (ResourceStore::new(), CpuBackend::new(), Vec::new());
    for i in 0..5u32 {
        let dl = scene_dl(64, 48, i * 6, 6)?;
        ok(live_cpu.try_render(&dl, &res), "live")?;
        live.push(live_cpu.framebuffer_bgra8().to_vec());
        ok(
            rec.try_record_frame(i as u64 + 1, (i as u64 + 1) * 16_000, &dl),
            "rec",
        )?;
    }
    let stream = ok(rec.try_finish(), "finish")?;
    ensure_eq(
        stream.get(..6),
        Some(RECORDING_MAGIC.as_slice()),
        "MAGIC 不正",
    )?;
    ensure_eq(RECORDING_HEADER_SIZE, 48, "ヘッダ長不正")?;
    let mut p = ok(
        DisplayListPlayer::try_from_bytes(stream, RecordingQuota::new()),
        "player",
    )?;
    ensure_eq(p.header().frame_count, 5, "frame_count 不正")?;
    ensure(
        ok(
            p.try_verify_asset_bytes(RecordedAssetKind::FontDfnt, 1, &font_d),
            "verify ok",
        )?,
        "一致アセット検証失敗",
    )?;
    ensure(
        !ok(
            p.try_verify_asset_bytes(RecordedAssetKind::FontDfnt, 1, &bad_f),
            "verify bad",
        )?,
        "改ざんアセット検証失敗",
    )?;
    let mut rep = CpuBackend::new();
    for (idx, exp) in live.iter().enumerate() {
        let cf = replay_one(&mut p, &mut rep, &res)?;
        ensure_eq(max_buffer_diff(&cf.to_tight_bgra8(), exp)?, 0, "再生不一致")?;
        ensure_eq(cf.frame_seq(), idx as u64 + 1, "seq 不一致")?;
    }
    p.rewind();
    let f0 = replay_one(&mut p, &mut rep, &res)?;
    ensure_eq(
        max_buffer_diff(&f0.to_tight_bgra8(), live.first().ok_or("l0")?)?,
        0,
        "rewind 不一致",
    )?;
    ok(p.try_seek_frame(2), "seek")?;
    let f2 = replay_one(&mut p, &mut rep, &res)?;
    ensure_eq(
        max_buffer_diff(&f2.to_tight_bgra8(), live.get(2).ok_or("l2")?)?,
        0,
        "seek 不一致",
    )
}

#[cfg(feature = "compression")]
fn v050_07_recorder_zstd_compression_ratio_and_roundtrip() -> TestResult {
    let mut raw_r = DisplayListRecorder::new(RecorderConfig::new(128, 96, 256).with_zstd(false));
    let mut z_r = DisplayListRecorder::new(
        RecorderConfig::new(128, 96, 256)
            .with_zstd(true)
            .with_force_zstd_body(true),
    );
    for i in 0..8u32 {
        let dl = scene_dl(128, 96, i * 3, 60)?;
        let (sq, pts) = (i as u64 + 1, (i as u64 + 1) * 16_000);
        ok(raw_r.try_record_frame(sq, pts, &dl), "raw")?;
        ok(z_r.try_record_frame(sq, pts, &dl), "zstd")?;
    }
    let (rb, zb) = (
        ok(raw_r.try_finish(), "raw finish")?,
        ok(z_r.try_finish(), "zstd finish")?,
    );
    let mut pr = ok(
        DisplayListPlayer::try_from_bytes(rb.clone(), RecordingQuota::new()),
        "pr",
    )?;
    let mut pz = ok(
        DisplayListPlayer::try_from_bytes(zb.clone(), RecordingQuota::new()),
        "pz",
    )?;
    ensure(
        (pz.header().flags & REC_FLAG_ZSTD_FRAMES) != 0,
        "REC Zstd フラグなし",
    )?;
    ensure(zb.len() < rb.len(), "Zstd 圧縮効果なし")?;
    let (res, mut cr, mut cz) = (ResourceStore::new(), CpuBackend::new(), CpuBackend::new());
    for i in 0..8u32 {
        ensure(
            ok(pz.try_decode_frame_at(i), "dz")?.was_zstd_compressed,
            "DL Zstd フラグなし",
        )?;
        let fr = replay_one(&mut pr, &mut cr, &res)?;
        let fz = replay_one(&mut pz, &mut cz, &res)?;
        ensure_eq(
            max_buffer_diff(&fr.to_tight_bgra8(), &fz.to_tight_bgra8())?,
            0,
            "展開不一致",
        )?;
    }
    Ok(())
}

#[cfg(feature = "compression")]
fn wrap_bomb(declared_payload: u32, raw_zeros: usize) -> Result<Vec<u8>, &'static str> {
    use dotrs::System::IO::Compression::{CompressionLevel, zstd_compress};
    let comp = ok(
        zstd_compress(&vec![0u8; raw_zeros], CompressionLevel::Fastest),
        "zstd bomb compress",
    )?;
    let dl_hdr = DisplayListHeader {
        abi_version: 1,
        flags: DL_FLAG_KEYFRAME | DL_FLAG_BODY_ZSTD,
        target_width_px: 64,
        target_height_px: 48,
        dpi_scale_q8_8: 256,
        pixel_format: 1,
        clear_bgra8: [0, 0, 0, 255],
        clip_count: 0,
        command_count: 0,
        payload_byte_len: declared_payload,
        stored_body_byte_len: comp.len() as u32,
        body_xxhash64: XxHash64::hash_to_u64(&comp),
    };
    let mut dl = Vec::with_capacity(DISPLAY_LIST_HEADER_SIZE + comp.len());
    dl.extend_from_slice(&dl_hdr.to_le_bytes());
    dl.extend_from_slice(&comp);
    let mut fr = Vec::with_capacity(RECORDED_FRAME_PREFIX_SIZE + dl.len());
    fr.extend_from_slice(&1u64.to_le_bytes());
    fr.extend_from_slice(&1_000u64.to_le_bytes());
    fr.extend_from_slice(&(dl.len() as u32).to_le_bytes());
    fr.extend_from_slice(&3u32.to_le_bytes());
    fr.extend_from_slice(&dl);
    let mut hdr = RecordingHeader {
        version: RECORDING_VERSION,
        flags: REC_FLAG_ZSTD_FRAMES,
        initial_width_px: 64,
        initial_height_px: 48,
        initial_dpi_scale_q8_8: 256,
        asset_count: 0,
        frame_count: 1,
        total_duration_micros: 0,
        manifest_byte_len: 0,
        frames_byte_len: fr.len() as u32,
        stream_xxhash64: 0,
    };
    let pre = hdr.to_le_bytes();
    let mut h = XxHash64::new();
    h.update(pre.get(..40).ok_or("pre")?);
    h.update(&fr);
    hdr.stream_xxhash64 = h.finalize();
    let mut out = Vec::with_capacity(RECORDING_HEADER_SIZE + fr.len());
    out.extend_from_slice(&hdr.to_le_bytes());
    out.extend_from_slice(&fr);
    Ok(out)
}

fn v050_08_recorder_tamper_checksum_and_zstd_bomb_defense() -> TestResult {
    let dl = scene_dl(64, 48, 0, 4)?;
    let mut rec = DisplayListRecorder::new(RecorderConfig::new(64, 48, 256).with_zstd(false));
    ok(rec.try_record_frame(1, 10_000, &dl), "f1")?;
    ensure(rec.try_record_frame(2, 5_000, &dl).is_err(), "逆転 PTS")?;
    let valid = ok(rec.try_finish(), "finish")?;
    let dq = RecordingQuota::new();
    let (mut m1, mut m2, mut m3) = (valid.clone(), valid.clone(), valid.clone());
    if let Some(b) = m1.first_mut() {
        *b ^= 0xFF;
    }
    if let Some(b) = m2.get_mut(6) {
        *b = 99;
    }
    if let Some(b) = m3.get_mut(RECORDING_HEADER_SIZE + 4) {
        *b ^= 1;
    }
    let q_cnt = RecordingQuota {
        max_frame_count: 0,
        ..dq
    };
    let q_len = RecordingQuota {
        max_stream_bytes: 64,
        ..dq
    };
    ensure(
        DisplayListPlayer::try_from_bytes(m1, dq).is_err(),
        "不正マジック",
    )?;
    ensure(DisplayListPlayer::try_from_bytes(m2, dq).is_err(), "未知版")?;
    ensure(
        DisplayListPlayer::try_from_bytes(m3, dq).is_err(),
        "1bit 改ざん",
    )?;
    ensure(
        DisplayListPlayer::try_from_bytes(valid.clone(), q_cnt).is_err(),
        "件数超過",
    )?;
    ensure(
        DisplayListPlayer::try_from_bytes(valid, q_len).is_err(),
        "容量超過",
    )?;
    #[cfg(feature = "compression")]
    {
        let sq = RecordingQuota {
            display_list_quota: DisplayListQuota {
                max_body_bytes: 8_192,
                ..DisplayListQuota::new()
            },
            ..dq
        };
        let mut p1 = ok(
            DisplayListPlayer::try_from_bytes(wrap_bomb(32_768, 32_768)?, sq),
            "p1",
        )?;
        let mut p2 = ok(
            DisplayListPlayer::try_from_bytes(wrap_bomb(64, 32_768)?, sq),
            "p2",
        )?;
        ensure(
            p1.try_next_frame().is_err() && p2.try_next_frame().is_err(),
            "爆弾遮断失敗",
        )?;
    }
    Ok(())
}
