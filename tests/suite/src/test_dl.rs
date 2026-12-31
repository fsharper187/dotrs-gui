use dotrs::System::IO::Hashing::XxHash64;
use dotrs_gui::{
    ColorBgra8, DISPLAY_LIST_ABI_VERSION, DISPLAY_LIST_HEADER_SIZE, DISPLAY_LIST_MAGIC,
    DL_PIXEL_FORMAT_BGRA8_UNORM_PREMUL, DecodedCommand, DisplayList, DisplayListBuilder,
    DisplayListHeader, DisplayListQuota, DlGlyphInstance, DlSrcRect, FontSlotId, GuiErrorKind,
    ImageId, MAX_OCCLUDERS, OcclusionCuller, PointPx, RectPx, StreamSlotId,
};

use crate::{TestCase, TestResult, ensure, ensure_eq};

pub const CASES: &[TestCase] = &[
    (
        "dl_01_header_48b_abi_and_magic",
        dl_01_header_48b_abi_and_magic,
    ),
    (
        "dl_02_all_8_opcodes_roundtrip",
        dl_02_all_8_opcodes_roundtrip,
    ),
    (
        "dl_03_color_bgra8_premul_math",
        dl_03_color_bgra8_premul_math,
    ),
    (
        "dl_04_reject_bad_magic_version_pixfmt",
        dl_04_reject_bad_magic_version_pixfmt,
    ),
    (
        "dl_05_reject_corrupted_xxhash64",
        dl_05_reject_corrupted_xxhash64,
    ),
    (
        "dl_06_reject_quota_and_zero_dimension",
        dl_06_reject_quota_and_zero_dimension,
    ),
    (
        "dl_07_reject_invalid_clip_opcode_payload",
        dl_07_reject_invalid_clip_opcode_payload,
    ),
    (
        "dl_08_zstd_roundtrip_and_bomb_guard",
        dl_08_zstd_roundtrip_and_bomb_guard,
    ),
    (
        "dl_09_occlusion_adjacent_merge",
        dl_09_occlusion_adjacent_merge,
    ),
    (
        "dl_10_occlusion_rounded_rect_core",
        dl_10_occlusion_rounded_rect_core,
    ),
    (
        "dl_11_occlusion_64_limit_safety",
        dl_11_occlusion_64_limit_safety,
    ),
    (
        "dl_12_deterministic_serialization",
        dl_12_deterministic_serialization,
    ),
];

fn read_u16_le(buf: &[u8], off: usize) -> Result<u16, &'static str> {
    let s = buf
        .get(off..off.saturating_add(2))
        .ok_or("u16 読み取り範囲外")?;
    let arr = <[u8; 2]>::try_from(s).map_err(|_| "u16 長不正")?;
    Ok(u16::from_le_bytes(arr))
}

fn read_u32_le(buf: &[u8], off: usize) -> Result<u32, &'static str> {
    let s = buf
        .get(off..off.saturating_add(4))
        .ok_or("u32 読み取り範囲外")?;
    let arr = <[u8; 4]>::try_from(s).map_err(|_| "u32 長不正")?;
    Ok(u32::from_le_bytes(arr))
}

fn read_u64_le(buf: &[u8], off: usize) -> Result<u64, &'static str> {
    let s = buf
        .get(off..off.saturating_add(8))
        .ok_or("u64 読み取り範囲外")?;
    let arr = <[u8; 8]>::try_from(s).map_err(|_| "u64 長不正")?;
    Ok(u64::from_le_bytes(arr))
}

fn write_u32_le(buf: &mut [u8], off: usize, val: u32) -> TestResult {
    let s = buf
        .get_mut(off..off.saturating_add(4))
        .ok_or("u32 書き込み範囲外")?;
    s.copy_from_slice(&val.to_le_bytes());
    Ok(())
}

fn build_all_8_builder() -> Result<DisplayListBuilder, &'static str> {
    let mut b = DisplayListBuilder::new(320, 240, 256, ColorBgra8::from_rgb(10, 20, 30));
    let clip1 = b
        .try_push_clip(RectPx::new(8, 8, 200, 180))
        .map_err(|_| "clip 登録失敗")?;
    b.try_fill_rect(
        0,
        RectPx::new(1, 2, 30, 40),
        ColorBgra8::from_rgb(200, 0, 0),
    )
    .map_err(|_| "FillRect 失敗")?;
    b.try_border_rect(
        clip1,
        RectPx::new(10, 12, 50, 30),
        3,
        ColorBgra8::from_rgb(0, 200, 0),
    )
    .map_err(|_| "BorderRect 失敗")?;
    b.try_rounded_rect(
        clip1,
        RectPx::new(20, 30, 80, 40),
        10,
        2,
        ColorBgra8::from_rgb(0, 0, 200),
        ColorBgra8::WHITE,
    )
    .map_err(|_| "RoundedRect 失敗")?;
    b.try_draw_line(
        clip1,
        PointPx::new(5, 5),
        PointPx::new(100, 50),
        4,
        ColorBgra8::from_rgb(255, 255, 0),
    )
    .map_err(|_| "DrawLine 失敗")?;
    b.try_fill_triangle(
        clip1,
        PointPx::new(10, 10),
        PointPx::new(60, 10),
        PointPx::new(35, 55),
        ColorBgra8::from_rgb(255, 0, 255),
    )
    .map_err(|_| "FillTriangle 失敗")?;
    let glyphs = [
        DlGlyphInstance {
            glyph_id: b'A' as u32,
            x_px: 12,
            baseline_y_px: 90,
            fg_bgra8: ColorBgra8::from_rgb(255, 0, 0).to_bytes(),
        },
        DlGlyphInstance {
            glyph_id: b'B' as u32,
            x_px: 24,
            baseline_y_px: 90,
            fg_bgra8: ColorBgra8::from_rgb(0, 255, 0).to_bytes(),
        },
    ];
    b.try_draw_glyph_run(clip1, FontSlotId::TIER0, 16, None, &glyphs, true)
        .map_err(|_| "DrawGlyphRun 失敗")?;
    b.try_blit_image(
        clip1,
        RectPx::new(40, 40, 24, 24),
        ImageId(7),
        Some(DlSrcRect {
            x: 1,
            y: 2,
            width: 3,
            height: 4,
        }),
        ColorBgra8::WHITE,
        true,
    )
    .map_err(|_| "BlitImage 失敗")?;
    b.try_blit_stream(
        clip1,
        RectPx::new(80, 40, 24, 24),
        StreamSlotId(9),
        None,
        ColorBgra8::from_rgba_straight(200, 150, 100, 255),
        false,
    )
    .map_err(|_| "BlitStream 失敗")?;
    Ok(b)
}

fn dl_01_header_48b_abi_and_magic() -> TestResult {
    let b = DisplayListBuilder::new(640, 360, 384, ColorBgra8::from_premul(1, 2, 3, 4));
    let bytes = b.try_finish_raw().map_err(|_| "try_finish_raw 失敗")?;
    ensure(bytes.len() >= DISPLAY_LIST_HEADER_SIZE, "ヘッダ長不足")?;
    ensure_eq(
        bytes.get(0..6),
        Some(DISPLAY_LIST_MAGIC.as_slice()),
        "magic 不一致",
    )?;
    ensure_eq(
        bytes.get(6).copied(),
        Some(DISPLAY_LIST_ABI_VERSION),
        "version 不一致",
    )?;
    ensure_eq(read_u32_le(&bytes, 8)?, 640, "width 不一致")?;
    ensure_eq(read_u32_le(&bytes, 12)?, 360, "height 不一致")?;
    ensure_eq(read_u16_le(&bytes, 16)?, 384, "dpi 不一致")?;
    ensure_eq(
        read_u16_le(&bytes, 18)?,
        DL_PIXEL_FORMAT_BGRA8_UNORM_PREMUL,
        "pixel_format 不一致",
    )?;
    ensure_eq(
        bytes.get(20..24),
        Some([1u8, 2, 3, 4].as_slice()),
        "clear 色不一致",
    )?;
    ensure_eq(read_u32_le(&bytes, 24)?, 1, "clip_count 不一致")?;
    ensure_eq(read_u32_le(&bytes, 28)?, 0, "command_count 不一致")?;
    ensure_eq(read_u32_le(&bytes, 32)?, 0, "payload_len 不一致")?;
    let stored = read_u32_le(&bytes, 36)?;
    let body = bytes
        .get(DISPLAY_LIST_HEADER_SIZE..)
        .ok_or("ボディスライス取得失敗")?;
    ensure_eq(stored as usize, body.len(), "stored_body_byte_len 不一致")?;
    ensure_eq(
        read_u64_le(&bytes, 40)?,
        XxHash64::hash_to_u64(body),
        "xxhash64 不一致",
    )?;
    let _parsed = DisplayListHeader::try_from_le_bytes(&bytes).map_err(|_| "header decode 失敗")?;
    Ok(())
}

fn dl_02_all_8_opcodes_roundtrip() -> TestResult {
    let b = build_all_8_builder()?;
    let raw = b.try_finish_raw().map_err(|_| "raw 直列化失敗")?;
    let dl = DisplayList::try_decode(&raw, &DisplayListQuota::new()).map_err(|_| "decode 失敗")?;
    ensure_eq(dl.clips().len(), 2, "clip 数不一致")?;
    ensure_eq(dl.commands().len(), 8, "command 数不一致")?;

    let mut seen_mask = 0u8;
    for cmd in dl.commands() {
        let dec = cmd.try_decode().map_err(|_| "cmd decode 失敗")?;
        match dec {
            DecodedCommand::FillRect { .. } => seen_mask |= 1 << 0,
            DecodedCommand::BorderRect { .. } => seen_mask |= 1 << 1,
            DecodedCommand::RoundedRect { .. } => seen_mask |= 1 << 2,
            DecodedCommand::DrawLine { .. } => seen_mask |= 1 << 3,
            DecodedCommand::FillTriangle { .. } => seen_mask |= 1 << 4,
            DecodedCommand::DrawGlyphRun {
                payload_offset,
                glyph_count,
                ..
            } => {
                let gs = dl
                    .try_glyph_run_slice(payload_offset, glyph_count)
                    .map_err(|_| "glyph slice 取得失敗")?;
                ensure_eq(gs.len(), 2, "glyph 件数不一致")?;
                let g0 = gs.first().ok_or("glyph0 欠落")?;
                let g1 = gs.get(1).ok_or("glyph1 欠落")?;
                ensure_eq(
                    g0.fg_bgra8,
                    ColorBgra8::from_rgb(255, 0, 0).to_bytes(),
                    "g0 色不一致",
                )?;
                ensure_eq(
                    g1.fg_bgra8,
                    ColorBgra8::from_rgb(0, 255, 0).to_bytes(),
                    "g1 色不一致",
                )?;
                seen_mask |= 1 << 5;
            }
            DecodedCommand::BlitImage {
                src_rect_offset_or_0,
                ..
            } => {
                ensure(src_rect_offset_or_0 != 0, "BlitImage src_rect offset が 0")?;
                ensure_eq(
                    src_rect_offset_or_0 & 15,
                    0,
                    "BlitImage src_rect 非 16B 整列",
                )?;
                let sr = dl
                    .try_src_rect(src_rect_offset_or_0)
                    .map_err(|_| "try_src_rect 失敗")?;
                ensure_eq(
                    sr,
                    Some(DlSrcRect {
                        x: 1,
                        y: 2,
                        width: 3,
                        height: 4,
                    }),
                    "BlitImage src_rect 内容不一致",
                )?;
                seen_mask |= 1 << 6;
            }
            DecodedCommand::BlitStream {
                src_rect_offset_or_0,
                ..
            } => {
                ensure_eq(src_rect_offset_or_0, 0, "BlitStream src_rect offset が非 0")?;
                ensure_eq(
                    dl.try_src_rect(0).map_err(|_| "src_rect(0) 失敗")?,
                    None,
                    "src_rect(0) は None 必須",
                )?;
                seen_mask |= 1 << 7;
            }
        }
    }
    ensure_eq(seen_mask, 0xFF, "全 8 オペコードが揃っていません")
}

fn dl_03_color_bgra8_premul_math() -> TestResult {
    let semi = ColorBgra8::from_rgba_straight(255, 128, 0, 128);
    ensure_eq(semi.a, 128, "alpha 不一致")?;
    ensure_eq(semi.r, 128, "事前乗算 R 不一致")?;
    ensure_eq(semi.g, 64, "事前乗算 G 不一致")?;
    ensure_eq(semi.b, 0, "事前乗算 B 不一致")?;

    let over_opaque = ColorBgra8::blend_over_premul(ColorBgra8::from_rgb(10, 20, 30), semi);
    ensure_eq(
        over_opaque,
        ColorBgra8::from_rgb(10, 20, 30),
        "不透明上書き不一致",
    )?;
    let over_trans = ColorBgra8::blend_over_premul(ColorBgra8::TRANSPARENT, semi);
    ensure_eq(over_trans, semi, "透明合成不一致")?;
    let scaled = ColorBgra8::WHITE.scale_coverage(128);
    ensure_eq(scaled.r, 128, "scale_coverage 不一致")?;
    let mod_c =
        ColorBgra8::from_rgb(200, 100, 50).modulate_premul(ColorBgra8::from_rgb(255, 128, 0));
    ensure_eq(mod_c.r, 200, "modulate R 不一致")?;
    ensure_eq(mod_c.g, 50, "modulate G 不一致")?;
    ensure_eq(mod_c.b, 0, "modulate B 不一致")
}

fn dl_04_reject_bad_magic_version_pixfmt() -> TestResult {
    let quota = DisplayListQuota::new();
    let base = DisplayListBuilder::new(64, 64, 256, ColorBgra8::BLACK)
        .try_finish_raw()
        .map_err(|_| "base 生成失敗")?;

    let mut bad_magic = base.clone();
    if let Some(b0) = bad_magic.get_mut(0) {
        *b0 = b'X';
    }
    ensure_eq(
        DisplayList::try_decode(&bad_magic, &quota)
            .err()
            .map(|e| e.kind()),
        Some(GuiErrorKind::InvalidMagic),
        "InvalidMagic 期待",
    )?;

    let mut bad_ver = base.clone();
    if let Some(v) = bad_ver.get_mut(6) {
        *v = 99;
    }
    ensure_eq(
        DisplayList::try_decode(&bad_ver, &quota)
            .err()
            .map(|e| e.kind()),
        Some(GuiErrorKind::UnsupportedVersion),
        "UnsupportedVersion 期待",
    )?;

    let mut bad_fmt = base;
    if let Some(pf) = bad_fmt.get_mut(18..20) {
        pf.copy_from_slice(&999u16.to_le_bytes());
    }
    ensure_eq(
        DisplayList::try_decode(&bad_fmt, &quota)
            .err()
            .map(|e| e.kind()),
        Some(GuiErrorKind::UnsupportedPixelFormat),
        "UnsupportedPixelFormat 期待",
    )
}

fn dl_05_reject_corrupted_xxhash64() -> TestResult {
    let mut raw = DisplayListBuilder::new(64, 64, 256, ColorBgra8::BLACK)
        .try_finish_raw()
        .map_err(|_| "raw 生成失敗")?;
    if let Some(byte) = raw.get_mut(DISPLAY_LIST_HEADER_SIZE) {
        *byte ^= 0x01;
    }
    ensure_eq(
        DisplayList::try_decode(&raw, &DisplayListQuota::new())
            .err()
            .map(|e| e.kind()),
        Some(GuiErrorKind::ChecksumMismatch),
        "ChecksumMismatch 期待",
    )
}

fn resign_header_hash(buf: &mut [u8]) -> TestResult {
    let body = buf
        .get(DISPLAY_LIST_HEADER_SIZE..)
        .ok_or("ボディ取得失敗")?;
    let hash = XxHash64::hash_to_u64(body);
    let hslot = buf.get_mut(40..48).ok_or("hash スロット取得失敗")?;
    hslot.copy_from_slice(&hash.to_le_bytes());
    Ok(())
}

fn dl_06_reject_quota_and_zero_dimension() -> TestResult {
    let quota = DisplayListQuota::new();
    let mut raw = DisplayListBuilder::new(64, 64, 256, ColorBgra8::BLACK)
        .try_finish_raw()
        .map_err(|_| "raw 生成失敗")?;

    let mut zero_w = raw.clone();
    write_u32_le(&mut zero_w, 8, 0)?;
    ensure_eq(
        DisplayList::try_decode(&zero_w, &quota)
            .err()
            .map(|e| e.kind()),
        Some(GuiErrorKind::InvalidDimension),
        "0x100 は InvalidDimension 期待",
    )?;

    let mut over_w = raw.clone();
    write_u32_le(&mut over_w, 8, 16_385)?;
    ensure_eq(
        DisplayList::try_decode(&over_w, &quota)
            .err()
            .map(|e| e.kind()),
        Some(GuiErrorKind::QuotaExceeded),
        "16385 解像度は QuotaExceeded 期待",
    )?;

    let tight_clips = DisplayListQuota {
        max_clips: 1,
        ..quota
    };
    let mut b2 = DisplayListBuilder::new(64, 64, 256, ColorBgra8::BLACK);
    let _ = b2.try_push_clip(RectPx::new(0, 0, 32, 32));
    let raw_c2 = b2.try_finish_raw().map_err(|_| "raw_c2 失敗")?;
    ensure_eq(
        DisplayList::try_decode(&raw_c2, &tight_clips)
            .err()
            .map(|e| e.kind()),
        Some(GuiErrorKind::QuotaExceeded),
        "clips 上限超過期待",
    )?;

    let tight_cmds = DisplayListQuota {
        max_commands: 0,
        ..quota
    };
    let mut b3 = DisplayListBuilder::new(64, 64, 256, ColorBgra8::BLACK);
    let _ = b3.try_fill_rect(0, RectPx::new(0, 0, 8, 8), ColorBgra8::WHITE);
    let raw_cmd = b3.try_finish_raw().map_err(|_| "raw_cmd 失敗")?;
    ensure_eq(
        DisplayList::try_decode(&raw_cmd, &tight_cmds)
            .err()
            .map(|e| e.kind()),
        Some(GuiErrorKind::QuotaExceeded),
        "commands 上限超過期待",
    )?;

    let tight_body = DisplayListQuota {
        max_body_bytes: 8,
        ..quota
    };
    resign_header_hash(&mut raw)?;
    ensure_eq(
        DisplayList::try_decode(&raw, &tight_body)
            .err()
            .map(|e| e.kind()),
        Some(GuiErrorKind::QuotaExceeded),
        "body bytes 上限超過期待",
    )
}

fn dl_07_reject_invalid_clip_opcode_payload() -> TestResult {
    let quota = DisplayListQuota::new();
    let mut b = DisplayListBuilder::new(64, 64, 256, ColorBgra8::BLACK);
    b.try_fill_rect(0, RectPx::new(0, 0, 10, 10), ColorBgra8::WHITE)
        .map_err(|_| "fill 失敗")?;
    let base = b.try_finish_raw().map_err(|_| "base 失敗")?;
    let cmd_off = DISPLAY_LIST_HEADER_SIZE + 16;

    // 範囲外 clip_index
    let mut bad_clip = base.clone();
    write_u32_le(&mut bad_clip, cmd_off, 0x01 | (5u32 << 16))?;
    resign_header_hash(&mut bad_clip)?;
    ensure_eq(
        DisplayList::try_decode(&bad_clip, &quota)
            .err()
            .map(|e| e.kind()),
        Some(GuiErrorKind::InvalidClipIndex),
        "InvalidClipIndex 期待",
    )?;

    // 未知オペコード 0x09
    let mut bad_op = base.clone();
    write_u32_le(&mut bad_op, cmd_off, 0x09)?;
    resign_header_hash(&mut bad_op)?;
    ensure_eq(
        DisplayList::try_decode(&bad_op, &quota)
            .err()
            .map(|e| e.kind()),
        Some(GuiErrorKind::InvalidOpcode),
        "InvalidOpcode 期待",
    )?;

    // 非 16B 整列 payload offset
    let mut bad_align = base.clone();
    write_u32_le(&mut bad_align, cmd_off, 0x06)?;
    write_u32_le(&mut bad_align, cmd_off + 24, 4)?;
    write_u32_le(&mut bad_align, cmd_off + 28, 1)?;
    resign_header_hash(&mut bad_align)?;
    ensure_eq(
        DisplayList::try_decode(&bad_align, &quota)
            .err()
            .map(|e| e.kind()),
        Some(GuiErrorKind::InvalidAlignment),
        "InvalidAlignment 期待",
    )?;

    // 範囲外 payload offset
    let mut bad_oob = base;
    write_u32_le(&mut bad_oob, cmd_off, 0x06)?;
    write_u32_le(&mut bad_oob, cmd_off + 24, 16)?;
    write_u32_le(&mut bad_oob, cmd_off + 28, 1)?;
    resign_header_hash(&mut bad_oob)?;
    ensure_eq(
        DisplayList::try_decode(&bad_oob, &quota)
            .err()
            .map(|e| e.kind()),
        Some(GuiErrorKind::PayloadOutOfBounds),
        "PayloadOutOfBounds 期待",
    )
}

fn dl_08_zstd_roundtrip_and_bomb_guard() -> TestResult {
    let b = build_all_8_builder()?;
    #[cfg(feature = "compression")]
    {
        let raw = b.try_finish_raw().map_err(|_| "raw 失敗")?;
        let zstd = b.try_finish_zstd().map_err(|_| "zstd 圧縮失敗")?;
        let dl_raw = DisplayList::try_decode(&raw, &DisplayListQuota::new())
            .map_err(|_| "raw decode 失敗")?;
        let dl_zstd = DisplayList::try_decode(&zstd, &DisplayListQuota::new())
            .map_err(|_| "zstd decode 失敗")?;
        ensure_eq(
            dl_raw.commands(),
            dl_zstd.commands(),
            "zstd 往復コマンド不一致",
        )?;
        ensure_eq(
            dl_raw.payload(),
            dl_zstd.payload(),
            "zstd 往復ペイロード不一致",
        )?;

        let tight = DisplayListQuota {
            max_body_bytes: 32,
            ..DisplayListQuota::new()
        };
        ensure_eq(
            DisplayList::try_decode(&zstd, &tight)
                .err()
                .map(|e| e.kind()),
            Some(GuiErrorKind::QuotaExceeded),
            "zstd 展開上限遮断期待",
        )?;
        Ok(())
    }
    #[cfg(not(feature = "compression"))]
    {
        ensure_eq(
            b.try_finish_zstd().err().map(|e| e.kind()),
            Some(GuiErrorKind::CompressionUnsupported),
            "compression 無効時エラー期待",
        )
    }
}

fn dl_09_occlusion_adjacent_merge() -> TestResult {
    let mut culler = OcclusionCuller::new();
    culler.register_opaque_rect(RectPx::new(0, 0, 100, 80));
    culler.register_opaque_rect(RectPx::new(100, 0, 100, 80));
    ensure_eq(culler.occluder_count(), 1, "隣接矩形マージ失敗")?;
    ensure(
        culler.is_occluded(RectPx::new(40, 10, 120, 40)),
        "境界またぎ背面矩形が遮蔽判定されません",
    )?;
    ensure(
        !culler.is_occluded(RectPx::new(40, 10, 170, 40)),
        "はみ出し矩形が誤遮蔽されました",
    )
}

fn dl_10_occlusion_rounded_rect_core() -> TestResult {
    let mut culler = OcclusionCuller::new();
    culler.register_rounded_rect(RectPx::new(10, 10, 100, 80), 16);
    ensure(
        culler.is_occluded(RectPx::new(30, 30, 40, 40)),
        "角丸内接コアが遮蔽判定されません",
    )?;
    ensure(
        !culler.is_occluded(RectPx::new(10, 10, 20, 20)),
        "角丸四隅の AA 領域が誤遮蔽されました",
    )
}

fn dl_11_occlusion_64_limit_safety() -> TestResult {
    let mut culler = OcclusionCuller::new();
    for i in 0..80i32 {
        let x = i.saturating_mul(10);
        culler.register_opaque_rect(RectPx::new(x, 0, 4, 4));
    }
    ensure(
        culler.occluder_count() <= MAX_OCCLUDERS,
        "MAX_OCCLUDERS 超過",
    )?;
    let big = RectPx::new(0, 100, 500, 500);
    culler.register_opaque_rect(big);
    ensure(
        culler.occluder_count() <= MAX_OCCLUDERS,
        "大矩形登録後の上限超過",
    )?;
    ensure(
        culler.is_occluded(RectPx::new(50, 150, 100, 100)),
        "大矩形が保持されていません",
    )
}

fn dl_12_deterministic_serialization() -> TestResult {
    let b1 = build_all_8_builder()?;
    let b2 = build_all_8_builder()?;
    let raw1 = b1.try_finish_raw().map_err(|_| "raw1 失敗")?;
    let raw2 = b2.try_finish_raw().map_err(|_| "raw2 失敗")?;
    ensure_eq(raw1, raw2, "直列化結果が決定論的ではありません")
}
