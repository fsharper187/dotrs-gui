//! `DGUIRC` 録画コンテナの 48B ヘッダ・アセットメタ表・クォータ・Zstd 変換ヘルパ。

use alloc::vec::Vec;
use dotrs::System::IO::Hashing::XxHash64;

use crate::dl_codec::DisplayList;
use crate::dl_types::{
    DISPLAY_LIST_HEADER_SIZE, DL_FLAG_BODY_ZSTD, DL_FLAG_KEYFRAME, DisplayListHeader,
    DisplayListQuota,
};
use crate::error::{GuiError, GuiErrorKind, GuiResult};

/// 録画コンテナヘッダマジック（6 バイト）。
pub const RECORDING_MAGIC: [u8; 6] = *b"DGUIRC";
/// 録画コンテナフォーマットバージョン。
pub const RECORDING_VERSION: u8 = 1;
/// 録画コンテナ固定ヘッダ長（バイト）。
pub const RECORDING_HEADER_SIZE: usize = 48;
/// 登録アセットメタデータ 1 件の固定長（バイト、8B 整列）。
pub const RECORDED_ASSET_ENTRY_SIZE: usize = 32;
/// フレームレコード先頭プレフィックス固定長（バイト）。
pub const RECORDED_FRAME_PREFIX_SIZE: usize = 24;
/// コンテナフラグ：1 件以上のフレームボディが Zstandard 圧縮済み。
pub const REC_FLAG_ZSTD_FRAMES: u8 = 1 << 0;

pub(crate) const REC_KNOWN_FLAGS: u8 = REC_FLAG_ZSTD_FRAMES;
pub(crate) const FRAME_FLAG_KEYFRAME: u32 = 1 << 0;
pub(crate) const FRAME_FLAG_BODY_ZSTD: u32 = 1 << 1;
pub(crate) const FRAME_KNOWN_FLAGS: u32 = FRAME_FLAG_KEYFRAME | FRAME_FLAG_BODY_ZSTD;

#[cfg(feature = "compression")]
const DEFAULT_USE_ZSTD: bool = true;
#[cfg(not(feature = "compression"))]
const DEFAULT_USE_ZSTD: bool = false;

/// 48 バイト自己検証録画コンテナヘッダ（Little-Endian）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordingHeader {
    pub version: u8,
    pub flags: u8,
    pub initial_width_px: u32,
    pub initial_height_px: u32,
    pub initial_dpi_scale_q8_8: u16,
    pub asset_count: u16,
    pub frame_count: u32,
    pub total_duration_micros: u64,
    pub manifest_byte_len: u32,
    pub frames_byte_len: u32,
    pub stream_xxhash64: u64,
}

impl RecordingHeader {
    /// 48 バイトの Little-Endian 配列へ直列化します。
    pub fn to_le_bytes(&self) -> [u8; RECORDING_HEADER_SIZE] {
        let mut out = [0u8; RECORDING_HEADER_SIZE];
        put(&mut out, 0, &RECORDING_MAGIC);
        put(&mut out, 6, &[self.version, self.flags]);
        put(&mut out, 8, &self.initial_width_px.to_le_bytes());
        put(&mut out, 12, &self.initial_height_px.to_le_bytes());
        put(&mut out, 16, &self.initial_dpi_scale_q8_8.to_le_bytes());
        put(&mut out, 18, &self.asset_count.to_le_bytes());
        put(&mut out, 20, &self.frame_count.to_le_bytes());
        put(&mut out, 24, &self.total_duration_micros.to_le_bytes());
        put(&mut out, 32, &self.manifest_byte_len.to_le_bytes());
        put(&mut out, 36, &self.frames_byte_len.to_le_bytes());
        put(&mut out, 40, &self.stream_xxhash64.to_le_bytes());
        out
    }

    /// バイトスライス先頭 48 バイトからヘッダを検証・復元します。
    pub fn try_from_le_bytes(bytes: &[u8]) -> GuiResult<Self> {
        let h = slice_exact(bytes, 0, RECORDING_HEADER_SIZE)?;
        if h.get(..6) != Some(&RECORDING_MAGIC) {
            return Err(err(GuiErrorKind::InvalidMagic, "録画マジック不一致"));
        }
        let version = read_u8(h, 6)?;
        if version != RECORDING_VERSION {
            return Err(err(GuiErrorKind::UnsupportedVersion, "未対応録画版"));
        }
        let flags = read_u8(h, 7)?;
        if (flags & !REC_KNOWN_FLAGS) != 0 {
            return Err(err(GuiErrorKind::InvalidHeader, "未知録画フラグ"));
        }
        let (initial_width_px, initial_height_px, initial_dpi_scale_q8_8) =
            (read_u32_le(h, 8)?, read_u32_le(h, 12)?, read_u16_le(h, 16)?);
        if initial_width_px == 0 || initial_height_px == 0 || initial_dpi_scale_q8_8 == 0 {
            let k = if initial_dpi_scale_q8_8 == 0 {
                GuiErrorKind::InvalidHeader
            } else {
                GuiErrorKind::InvalidDimension
            };
            return Err(err(k, "初期解像度または DPI が 0"));
        }
        let (asset_count, manifest_byte_len) = (read_u16_le(h, 18)?, read_u32_le(h, 32)?);
        let expected_m = (asset_count as u32).checked_mul(RECORDED_ASSET_ENTRY_SIZE as u32);
        if Some(manifest_byte_len) != expected_m {
            return Err(err(GuiErrorKind::InvalidHeader, "アセット長不一致"));
        }
        Ok(Self {
            version,
            flags,
            initial_width_px,
            initial_height_px,
            initial_dpi_scale_q8_8,
            asset_count,
            frame_count: read_u32_le(h, 20)?,
            total_duration_micros: read_u64_le(h, 24)?,
            manifest_byte_len,
            frames_byte_len: read_u32_le(h, 36)?,
            stream_xxhash64: read_u64_le(h, 40)?,
        })
    }
}

/// 録画マニフェストに登録するアセット種別。
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RecordedAssetKind {
    FontDfnt = 1,
    StaticImage = 2,
}

impl RecordedAssetKind {
    /// 生バイト値からアセット種別へ変換します。
    pub const fn from_u8(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::FontDfnt),
            2 => Some(Self::StaticImage),
            _ => None,
        }
    }
}

/// 32 バイト固定の登録アセットメタデータ（`XxHash64` 整合検証用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordedAssetMeta {
    pub kind: RecordedAssetKind,
    pub slot_id: u32,
    pub width_or_ppem: u32,
    pub height_px: u32,
    pub byte_len: u32,
    pub content_xxhash64: u64,
}

impl RecordedAssetMeta {
    /// `.dfnt` フォントバイト列からアセットメタデータを構築します。
    pub fn from_font_bytes(slot_id: u32, ppem_px: u16, dfnt_bytes: &[u8]) -> Self {
        Self {
            kind: RecordedAssetKind::FontDfnt,
            slot_id,
            width_or_ppem: ppem_px as u32,
            height_px: 0,
            byte_len: dfnt_bytes.len().min(u32::MAX as usize) as u32,
            content_xxhash64: XxHash64::hash_to_u64(dfnt_bytes),
        }
    }

    /// 静的画像ピクセルバイト列からアセットメタデータを構築します。
    pub fn from_image_bytes(slot_id: u32, width_px: u32, height_px: u32, px: &[u8]) -> Self {
        Self {
            kind: RecordedAssetKind::StaticImage,
            slot_id,
            width_or_ppem: width_px,
            height_px,
            byte_len: px.len().min(u32::MAX as usize) as u32,
            content_xxhash64: XxHash64::hash_to_u64(px),
        }
    }

    /// 32 バイトの Little-Endian 配列へ直列化します。
    pub fn to_le_bytes(&self) -> [u8; RECORDED_ASSET_ENTRY_SIZE] {
        let mut out = [0u8; RECORDED_ASSET_ENTRY_SIZE];
        put(&mut out, 0, &[self.kind as u8]);
        put(&mut out, 4, &self.slot_id.to_le_bytes());
        put(&mut out, 8, &self.width_or_ppem.to_le_bytes());
        put(&mut out, 12, &self.height_px.to_le_bytes());
        put(&mut out, 16, &self.byte_len.to_le_bytes());
        put(&mut out, 24, &self.content_xxhash64.to_le_bytes());
        out
    }

    /// 32 バイトスライスからメタデータを検証・復元します。
    pub fn try_from_le_bytes(bytes: &[u8]) -> GuiResult<Self> {
        let s = slice_exact(bytes, 0, RECORDED_ASSET_ENTRY_SIZE)?;
        let kind = RecordedAssetKind::from_u8(read_u8(s, 0)?)
            .ok_or(err(GuiErrorKind::InvalidHeader, "未知アセット種別"))?;
        if !all_zero(s.get(1..4)) || !all_zero(s.get(20..24)) {
            return Err(err(GuiErrorKind::InvalidHeader, "予約領域が非ゼロ"));
        }
        Ok(Self {
            kind,
            slot_id: read_u32_le(s, 4)?,
            width_or_ppem: read_u32_le(s, 8)?,
            height_px: read_u32_le(s, 12)?,
            byte_len: read_u32_le(s, 16)?,
            content_xxhash64: read_u64_le(s, 24)?,
        })
    }
}

/// 録画・再生時の安全クォータ上限。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordingQuota {
    pub max_stream_bytes: usize,
    pub max_frame_count: u32,
    pub max_assets: u16,
    pub display_list_quota: DisplayListQuota,
}

impl Default for RecordingQuota {
    fn default() -> Self {
        Self::new()
    }
}

impl RecordingQuota {
    /// 既定クォータ（64 MiB、216,000 フレーム、1,024 アセット）を返します。
    pub const fn new() -> Self {
        Self {
            max_stream_bytes: 64 * 1024 * 1024,
            max_frame_count: 216_000,
            max_assets: 1_024,
            display_list_quota: DisplayListQuota::new(),
        }
    }
}

/// `DisplayListRecorder` の録画設定。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecorderConfig {
    pub initial_width_px: u32,
    pub initial_height_px: u32,
    pub initial_dpi_scale_q8_8: u16,
    pub use_zstd: bool,
    pub force_zstd_body: bool,
    pub keyframe_interval: u32,
    pub quota: RecordingQuota,
}

impl RecorderConfig {
    pub const fn new(w: u32, h: u32, dpi_q8_8: u16) -> Self {
        Self {
            initial_width_px: w,
            initial_height_px: h,
            initial_dpi_scale_q8_8: dpi_q8_8,
            use_zstd: DEFAULT_USE_ZSTD,
            force_zstd_body: false,
            keyframe_interval: 60,
            quota: RecordingQuota::new(),
        }
    }
    pub const fn with_zstd(mut self, enabled: bool) -> Self {
        self.use_zstd = enabled;
        self
    }
    pub const fn with_force_zstd_body(mut self, on: bool) -> Self {
        self.force_zstd_body = on;
        self
    }
    pub const fn with_keyframe_interval(mut self, n: u32) -> Self {
        self.keyframe_interval = n;
        self
    }
    pub const fn with_quota(mut self, quota: RecordingQuota) -> Self {
        self.quota = quota;
        self
    }
}

/// デコード済みの録画フレーム情報。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedRecordedFrame {
    pub frame_index: u32,
    pub frame_seq: u64,
    pub pts_micros: u64,
    pub is_keyframe: bool,
    pub was_zstd_compressed: bool,
    pub raw_display_list_bytes: Vec<u8>,
    pub display_list: DisplayList,
}

/// `DisplayList` を非圧縮 48B `DGUIDL` バイト列へ直列化します。
pub(crate) fn try_encode_display_list_raw(dl: &DisplayList) -> GuiResult<Vec<u8>> {
    let (clips, cmds, payload) = (dl.clips(), dl.commands(), dl.payload());
    if (payload.len() & 15) != 0 {
        return Err(err(GuiErrorKind::InvalidAlignment, "非 16B 整列"));
    }
    let body_len = checked_dl_body_len(clips.len(), cmds.len(), payload.len())?;
    let mut body = Vec::with_capacity(body_len);
    for c in clips {
        body.extend_from_slice(&c.to_le_bytes());
    }
    for cmd in cmds {
        body.extend_from_slice(&cmd.to_le_bytes());
    }
    body.extend_from_slice(payload);

    let mut hdr = *dl.header();
    hdr.flags &= !DL_FLAG_BODY_ZSTD;
    hdr.clip_count = to_u32(clips.len(), "クリップ数超過")?;
    hdr.command_count = to_u32(cmds.len(), "コマンド数超過")?;
    hdr.payload_byte_len = to_u32(payload.len(), "ペイロード超過")?;
    hdr.stored_body_byte_len = to_u32(body.len(), "ボディ長超過")?;
    hdr.body_xxhash64 = XxHash64::hash_to_u64(&body);
    Ok(pack_dl(hdr, &body))
}

/// Raw `DGUIDL` バイト列を検証し、設定に応じて Zstd 圧縮フレームを組み立てます。
pub(crate) fn try_encode_dl_for_record(
    raw_dl: &[u8],
    is_kf: bool,
    use_zstd: bool,
    force_zstd: bool,
    quota: &DisplayListQuota,
) -> GuiResult<(Vec<u8>, u32)> {
    let (mut hdr, body, expected) = split_and_verify_dl(raw_dl, quota)?;
    if (hdr.flags & DL_FLAG_BODY_ZSTD) != 0 || body.len() != expected {
        return Err(err(GuiErrorKind::InvalidHeader, "入力は Raw 必須"));
    }
    let kf_dl = if is_kf { DL_FLAG_KEYFRAME } else { 0 };
    let kf_rec = if is_kf { FRAME_FLAG_KEYFRAME } else { 0 };
    if (use_zstd || force_zstd)
        && let Some(comp) = try_compress_zstd_body(body, force_zstd)?
    {
        hdr.flags = kf_dl | DL_FLAG_BODY_ZSTD;
        hdr.stored_body_byte_len = to_u32(comp.len(), "圧縮長超過")?;
        hdr.body_xxhash64 = XxHash64::hash_to_u64(&comp);
        return Ok((pack_dl(hdr, &comp), kf_rec | FRAME_FLAG_BODY_ZSTD));
    }
    hdr.flags = kf_dl;
    Ok((pack_dl(hdr, body), kf_rec))
}

/// 格納済みフレームを事前クォータ検査・展開・デコードします。
pub(crate) fn try_decode_recorded_dl(
    frame_index: u32,
    frame_seq: u64,
    pts_micros: u64,
    record_flags: u32,
    encoded_dl: &[u8],
    quota: &DisplayListQuota,
) -> GuiResult<DecodedRecordedFrame> {
    if (record_flags & !FRAME_KNOWN_FLAGS) != 0 {
        return Err(err(GuiErrorKind::InvalidHeader, "未知フレームフラグ"));
    }
    let (hdr, body, expected) = split_and_verify_dl(encoded_dl, quota)?;
    let is_kf = (hdr.flags & DL_FLAG_KEYFRAME) != 0;
    let was_zstd = (hdr.flags & DL_FLAG_BODY_ZSTD) != 0;
    if is_kf != ((record_flags & FRAME_FLAG_KEYFRAME) != 0)
        || was_zstd != ((record_flags & FRAME_FLAG_BODY_ZSTD) != 0)
    {
        return Err(err(GuiErrorKind::InvalidHeader, "フレームフラグ矛盾"));
    }
    let raw_bytes = if was_zstd {
        let raw_body = decompress_zstd(body, expected, quota.max_body_bytes)?;
        let mut raw_hdr = hdr;
        raw_hdr.flags &= !DL_FLAG_BODY_ZSTD;
        raw_hdr.stored_body_byte_len = to_u32(expected, "展開長超過")?;
        raw_hdr.body_xxhash64 = XxHash64::hash_to_u64(&raw_body);
        pack_dl(raw_hdr, &raw_body)
    } else if body.len() == expected {
        encoded_dl.to_vec()
    } else {
        return Err(err(GuiErrorKind::InvalidHeader, "非圧縮長不一致"));
    };
    let display_list = DisplayList::try_decode(&raw_bytes, quota)?;
    Ok(DecodedRecordedFrame {
        frame_index,
        frame_seq,
        pts_micros,
        is_keyframe: is_kf,
        was_zstd_compressed: was_zstd,
        raw_display_list_bytes: raw_bytes,
        display_list,
    })
}

fn split_and_verify_dl<'a>(
    bytes: &'a [u8],
    q: &DisplayListQuota,
) -> GuiResult<(DisplayListHeader, &'a [u8], usize)> {
    let h = DisplayListHeader::try_from_le_bytes(bytes)?;
    if h.target_width_px == 0 || h.target_height_px == 0 {
        return Err(err(GuiErrorKind::InvalidDimension, "解像度が 0"));
    }
    if h.target_width_px > q.max_width_px
        || h.target_height_px > q.max_height_px
        || h.clip_count > q.max_clips
        || h.command_count > q.max_commands
    {
        return Err(err(GuiErrorKind::QuotaExceeded, "DL ヘッダ上限超過"));
    }
    let expected = checked_dl_body_len(
        h.clip_count as usize,
        h.command_count as usize,
        h.payload_byte_len as usize,
    )?;
    if expected > q.max_body_bytes {
        return Err(err(GuiErrorKind::QuotaExceeded, "ボディ上限超過"));
    }
    let stored = h.stored_body_byte_len as usize;
    if Some(bytes.len()) != DISPLAY_LIST_HEADER_SIZE.checked_add(stored) {
        return Err(err(GuiErrorKind::TruncatedData, "DL 長不一致"));
    }
    let body = slice_exact(bytes, DISPLAY_LIST_HEADER_SIZE, stored)?;
    if XxHash64::hash_to_u64(body) != h.body_xxhash64 {
        return Err(err(GuiErrorKind::ChecksumMismatch, "DL ハッシュ不一致"));
    }
    Ok((h, body, expected))
}

fn pack_dl(header: DisplayListHeader, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(DISPLAY_LIST_HEADER_SIZE.saturating_add(body.len()));
    out.extend_from_slice(&header.to_le_bytes());
    out.extend_from_slice(body);
    out
}

fn checked_dl_body_len(clips: usize, cmds: usize, payload: usize) -> GuiResult<usize> {
    let raw = (clips as u128) * 16 + (cmds as u128) * 32 + (payload as u128);
    if raw > (usize::MAX as u128) {
        return Err(err(GuiErrorKind::QuotaExceeded, "ボディ長桁あふれ"));
    }
    Ok(raw as usize)
}

#[cfg(feature = "compression")]
fn try_compress_zstd_body(raw_body: &[u8], force: bool) -> GuiResult<Option<Vec<u8>>> {
    use dotrs::System::IO::Compression::{CompressionLevel, zstd_compress};
    let comp = zstd_compress(raw_body, CompressionLevel::Fastest)
        .map_err(|_| err(GuiErrorKind::CompressionFailed, "Zstd 圧縮失敗"))?;
    Ok(if force || comp.len() < raw_body.len() {
        Some(comp)
    } else {
        None
    })
}

#[cfg(not(feature = "compression"))]
fn try_compress_zstd_body(_raw_body: &[u8], _force: bool) -> GuiResult<Option<Vec<u8>>> {
    Err(err(
        GuiErrorKind::CompressionUnsupported,
        "compression 無効",
    ))
}

#[cfg(feature = "compression")]
fn decompress_zstd(comp: &[u8], expected: usize, max_body: usize) -> GuiResult<Vec<u8>> {
    use dotrs::System::IO::Compression::{CompressionErrorKind, ZstdDecoder, ZstdDecoderOptions};
    let opts = ZstdDecoderOptions::new()
        .with_max_window_size(max_body.max(64 * 1024))
        .with_max_output_size(Some(expected as u64));
    let mut dec = ZstdDecoder::with_options(opts);
    let mut out = Vec::with_capacity(expected.min(64 * 1024));
    let mut off = 0usize;
    loop {
        let rem = match comp.get(off..) {
            Some(s) => s,
            None => &[],
        };
        match dec.decode_step(rem, &mut out, true) {
            Ok((_, true)) => break,
            Ok((0, false)) => return Err(err(GuiErrorKind::CompressionFailed, "Zstd 途中終端")),
            Ok((n, false)) => off = off.saturating_add(n),
            Err(e) => {
                let k = match e.kind() {
                    CompressionErrorKind::WindowLimitExceeded
                    | CompressionErrorKind::QuotaExceeded => GuiErrorKind::QuotaExceeded,
                    _ => GuiErrorKind::CompressionFailed,
                };
                return Err(err(k, "Zstd 展開失敗"));
            }
        }
    }
    if out.len() != expected {
        return Err(err(GuiErrorKind::CompressionFailed, "Zstd 展開長不一致"));
    }
    Ok(out)
}

#[cfg(not(feature = "compression"))]
fn decompress_zstd(_comp: &[u8], _expected: usize, _max_body: usize) -> GuiResult<Vec<u8>> {
    Err(err(
        GuiErrorKind::CompressionUnsupported,
        "compression 無効",
    ))
}

const fn err(kind: GuiErrorKind, msg: &'static str) -> GuiError {
    GuiError::from_static(kind, msg)
}

fn to_u32(val: usize, msg: &'static str) -> GuiResult<u32> {
    if val > (u32::MAX as usize) {
        return Err(err(GuiErrorKind::QuotaExceeded, msg));
    }
    Ok(val as u32)
}

fn all_zero(slice: Option<&[u8]>) -> bool {
    let Some(bytes) = slice else { return false };
    bytes.iter().copied().all(|b| b == 0)
}

fn slice_exact(src: &[u8], offset: usize, len: usize) -> GuiResult<&[u8]> {
    let end = offset
        .checked_add(len)
        .ok_or(err(GuiErrorKind::TruncatedData, "オフセット桁あふれ"))?;
    src.get(offset..end)
        .ok_or(err(GuiErrorKind::TruncatedData, "読み取り範囲外"))
}

fn put(dst: &mut [u8], off: usize, src: &[u8]) {
    if let Some(e) = off.checked_add(src.len())
        && let Some(s) = dst.get_mut(off..e)
    {
        s.copy_from_slice(src);
    }
}

fn read_u8(src: &[u8], off: usize) -> GuiResult<u8> {
    src.get(off)
        .copied()
        .ok_or(err(GuiErrorKind::TruncatedData, "u8 範囲外"))
}

fn read_u16_le(src: &[u8], off: usize) -> GuiResult<u16> {
    match *slice_exact(src, off, 2)? {
        [a, b] => Ok(u16::from_le_bytes([a, b])),
        _ => Err(err(GuiErrorKind::TruncatedData, "u16 長不正")),
    }
}
pub(crate) fn read_u32_le(src: &[u8], off: usize) -> GuiResult<u32> {
    match *slice_exact(src, off, 4)? {
        [a, b, c, d] => Ok(u32::from_le_bytes([a, b, c, d])),
        _ => Err(err(GuiErrorKind::TruncatedData, "u32 長不正")),
    }
}
pub(crate) fn read_u64_le(src: &[u8], off: usize) -> GuiResult<u64> {
    match *slice_exact(src, off, 8)? {
        [a, b, c, d, e, f, g, h] => Ok(u64::from_le_bytes([a, b, c, d, e, f, g, h])),
        _ => Err(err(GuiErrorKind::TruncatedData, "u64 長不正")),
    }
}
