//! ソケット非依存 `DGUIRP` 24B ヘッダ・`Crc32`・MTU 分割・選択再送送信キャッシュ。

use alloc::vec::Vec;
use dotrs::System::IO::Hashing::Crc32;

use crate::error::{GuiError, GuiErrorKind, GuiResult};
use crate::remote::reassembler::SelectiveNack;

/// `DGUIRP` 固定ヘッダ・MTU・フラグ定数群。
pub const REMOTE_PACKET_MAGIC: [u8; 6] = *b"DGUIRP";
pub const REMOTE_PROTOCOL_VERSION: u8 = 1;
pub const REMOTE_PACKET_HEADER_SIZE: usize = 24;
pub const REMOTE_MIN_MTU_BYTES: usize = 1_200;
pub const REMOTE_MAX_MTU_BYTES: usize = 1_400;
pub const REMOTE_DEFAULT_MTU_BYTES: usize = 1_200;
pub const REMOTE_FLAG_KEYFRAME: u16 = 1 << 0;
pub const REMOTE_FLAG_PARTIAL_RECT: u16 = 1 << 1;
pub const REMOTE_FLAG_ZSTD_PAYLOAD: u16 = 1 << 2;
pub const REMOTE_FLAG_RETRANSMIT: u16 = 1 << 3;

const REMOTE_KNOWN_FLAGS: u16 = REMOTE_FLAG_KEYFRAME
    | REMOTE_FLAG_PARTIAL_RECT
    | REMOTE_FLAG_ZSTD_PAYLOAD
    | REMOTE_FLAG_RETRANSMIT;
pub(crate) const STREAM_CHUNK_DESC_SIZE: usize = 20;

/// リモート UI プロトコルの 4 チャネル種別。
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RemoteChannelKind {
    UiDisplayList = 1,
    StreamFrame = 2,
    SelectiveNack = 3,
    InputEvent = 4,
}

impl RemoteChannelKind {
    /// バイト値からチャネル種別へ変換します。
    pub const fn from_u8(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::UiDisplayList),
            2 => Some(Self::StreamFrame),
            3 => Some(Self::SelectiveNack),
            4 => Some(Self::InputEvent),
            _ => None,
        }
    }
}

/// 検証済みの MTU 設定（`1,200..=1,400` バイト固定範囲）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemoteMtuConfig {
    mtu_bytes: usize,
}

impl Default for RemoteMtuConfig {
    fn default() -> Self {
        Self::default_mtu()
    }
}

impl RemoteMtuConfig {
    pub const fn default_mtu() -> Self {
        Self {
            mtu_bytes: REMOTE_DEFAULT_MTU_BYTES,
        }
    }
    pub fn try_new(mtu_bytes: usize) -> GuiResult<Self> {
        Self::try_with_mtu(mtu_bytes)
    }
    pub fn try_with_mtu(mtu_bytes: usize) -> GuiResult<Self> {
        if !(REMOTE_MIN_MTU_BYTES..=REMOTE_MAX_MTU_BYTES).contains(&mtu_bytes) {
            return Err(err(GuiErrorKind::InvalidHeader, "MTU は 1200..=1400 必須"));
        }
        Ok(Self { mtu_bytes })
    }
    pub const fn mtu_bytes(self) -> usize {
        self.mtu_bytes
    }
    pub const fn max_chunk_payload_bytes(self) -> usize {
        self.mtu_bytes.saturating_sub(REMOTE_PACKET_HEADER_SIZE)
    }
}

/// 24 バイト固定のリモート UI パケットヘッダ（Little-Endian）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemotePacketHeader {
    pub version: u8,
    pub channel_kind: RemoteChannelKind,
    pub frame_seq: u32,
    pub chunk_index: u16,
    pub chunk_count: u16,
    pub payload_len: u16,
    pub packet_flags: u16,
    pub crc32: u32,
}

impl RemotePacketHeader {
    pub fn to_le_bytes(&self) -> [u8; REMOTE_PACKET_HEADER_SIZE] {
        let mut o = [0u8; REMOTE_PACKET_HEADER_SIZE];
        copy_into(&mut o, 0, &REMOTE_PACKET_MAGIC);
        copy_into(&mut o, 6, &[self.version, self.channel_kind as u8]);
        copy_into(&mut o, 8, &self.frame_seq.to_le_bytes());
        copy_into(&mut o, 12, &self.chunk_index.to_le_bytes());
        copy_into(&mut o, 14, &self.chunk_count.to_le_bytes());
        copy_into(&mut o, 16, &self.payload_len.to_le_bytes());
        copy_into(&mut o, 18, &self.packet_flags.to_le_bytes());
        copy_into(&mut o, 20, &self.crc32.to_le_bytes());
        o
    }

    /// バイトスライス先頭 24 バイトからヘッダを検証・復元します。
    pub fn try_from_le_bytes(bytes: &[u8]) -> GuiResult<Self> {
        let h = slice_exact(bytes, 0, REMOTE_PACKET_HEADER_SIZE)?;
        if h.get(..6) != Some(&REMOTE_PACKET_MAGIC) {
            return Err(err(GuiErrorKind::InvalidMagic, "マジック不一致"));
        }
        let version = read_u8(h, 6)?;
        if version != REMOTE_PROTOCOL_VERSION {
            return Err(err(GuiErrorKind::UnsupportedVersion, "未対応版"));
        }
        let channel_kind = RemoteChannelKind::from_u8(read_u8(h, 7)?)
            .ok_or(err(GuiErrorKind::InvalidHeader, "未知チャネル種別"))?;
        let (chunk_index, chunk_count) = (read_u16_le(h, 12)?, read_u16_le(h, 14)?);
        if chunk_count == 0 || chunk_index >= chunk_count {
            return Err(err(GuiErrorKind::InvalidHeader, "チャンク番号不正"));
        }
        let packet_flags = read_u16_le(h, 18)?;
        if (packet_flags & !REMOTE_KNOWN_FLAGS) != 0 {
            return Err(err(GuiErrorKind::InvalidHeader, "未知パケットフラグ"));
        }
        Ok(Self {
            version,
            channel_kind,
            frame_seq: read_u32_le(h, 8)?,
            chunk_index,
            chunk_count,
            payload_len: read_u16_le(h, 16)?,
            packet_flags,
            crc32: read_u32_le(h, 20)?,
        })
    }
}

/// 検証済みのゼロコピー受信パケットビュー。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemotePacketView<'a> {
    pub header: RemotePacketHeader,
    pub payload: &'a [u8],
}

impl<'a> RemotePacketView<'a> {
    /// 受信データグラム全体の長さ・ヘッダ・`Crc32` を厳密検証して解析します。
    pub fn try_parse(datagram: &'a [u8]) -> GuiResult<Self> {
        if !(REMOTE_PACKET_HEADER_SIZE..=REMOTE_MAX_MTU_BYTES).contains(&datagram.len()) {
            return Err(err(GuiErrorKind::InvalidHeader, "データグラム長範囲外"));
        }
        let header = RemotePacketHeader::try_from_le_bytes(datagram)?;
        if Some(datagram.len())
            != REMOTE_PACKET_HEADER_SIZE.checked_add(header.payload_len as usize)
        {
            return Err(err(GuiErrorKind::InvalidHeader, "payload_len 不一致"));
        }
        let prefix20 = slice_exact(datagram, 0, 20)?;
        let payload = slice_exact(
            datagram,
            REMOTE_PACKET_HEADER_SIZE,
            header.payload_len as usize,
        )?;
        if compute_packet_crc32(prefix20, payload) != header.crc32 {
            return Err(err(GuiErrorKind::ChecksumMismatch, "CRC-32 不一致"));
        }
        Ok(Self { header, payload })
    }
}

/// `StreamFrame` ペイロード先頭の 20 バイトサブヘッダ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamChunkDesc {
    pub slot_id: u32,
    pub full_width_px: u16,
    pub full_height_px: u16,
    pub rect_x_px: u16,
    pub rect_y_px: u16,
    pub rect_w_px: u16,
    pub rect_h_px: u16,
    pub stride_bytes: u32,
}

impl StreamChunkDesc {
    /// サブヘッダ固定長（20 バイト）。
    pub const BYTE_LEN: usize = STREAM_CHUNK_DESC_SIZE;

    /// 20 バイト Little-Endian 配列へ直列化します。
    pub fn to_le_bytes(&self) -> [u8; STREAM_CHUNK_DESC_SIZE] {
        let mut out = [0u8; STREAM_CHUNK_DESC_SIZE];
        copy_into(&mut out, 0, &self.slot_id.to_le_bytes());
        copy_into(&mut out, 4, &self.full_width_px.to_le_bytes());
        copy_into(&mut out, 6, &self.full_height_px.to_le_bytes());
        copy_into(&mut out, 8, &self.rect_x_px.to_le_bytes());
        copy_into(&mut out, 10, &self.rect_y_px.to_le_bytes());
        copy_into(&mut out, 12, &self.rect_w_px.to_le_bytes());
        copy_into(&mut out, 14, &self.rect_h_px.to_le_bytes());
        copy_into(&mut out, 16, &self.stride_bytes.to_le_bytes());
        out
    }

    /// 20 バイトスライスからサブヘッダを復元します。
    pub fn try_from_le_bytes(bytes: &[u8]) -> GuiResult<Self> {
        let s = slice_exact(bytes, 0, STREAM_CHUNK_DESC_SIZE)?;
        Ok(Self {
            slot_id: read_u32_le(s, 0)?,
            full_width_px: read_u16_le(s, 4)?,
            full_height_px: read_u16_le(s, 6)?,
            rect_x_px: read_u16_le(s, 8)?,
            rect_y_px: read_u16_le(s, 10)?,
            rect_w_px: read_u16_le(s, 12)?,
            rect_h_px: read_u16_le(s, 14)?,
            stride_bytes: read_u32_le(s, 16)?,
        })
    }

    /// 矩形・ストライドの妥当性を検査し、必要な最小ピクセルバイト長を返します。
    pub fn validate_bounds(&self) -> GuiResult<usize> {
        if self.full_width_px == 0
            || self.full_height_px == 0
            || self.rect_w_px == 0
            || self.rect_h_px == 0
        {
            return Err(err(GuiErrorKind::InvalidDimension, "解像度または矩形が 0"));
        }
        match self.rect_x_px.checked_add(self.rect_w_px) {
            Some(x) if x <= self.full_width_px => {}
            _ => return Err(err(GuiErrorKind::InvalidDimension, "更新矩形 X 範囲外")),
        }
        match self.rect_y_px.checked_add(self.rect_h_px) {
            Some(y) if y <= self.full_height_px => {}
            _ => return Err(err(GuiErrorKind::InvalidDimension, "更新矩形 Y 範囲外")),
        }
        let row_bytes = (self.rect_w_px as usize)
            .checked_mul(4)
            .ok_or(err(GuiErrorKind::InvalidDimension, "行バイト長桁あふれ"))?;
        let stride = self.stride_bytes as usize;
        if stride < row_bytes {
            return Err(err(GuiErrorKind::InvalidDimension, "stride が不足"));
        }
        let tail = (self.rect_h_px as usize)
            .saturating_sub(1)
            .checked_mul(stride)
            .ok_or(err(GuiErrorKind::InvalidDimension, "ピクセル長桁あふれ"))?;
        tail.checked_add(row_bytes)
            .ok_or(err(GuiErrorKind::InvalidDimension, "ピクセル長桁あふれ"))
    }

    /// 全体解像度に対する部分更新矩形かを返します。
    pub const fn is_partial_rect(&self) -> bool {
        self.rect_x_px != 0
            || self.rect_y_px != 0
            || self.rect_w_px != self.full_width_px
            || self.rect_h_px != self.full_height_px
    }
}

/// 任意バイト列を指定 MTU 内に収まる `DGUIRP` データグラム群へ分割します。
pub fn packetize_payload(
    channel: RemoteChannelKind,
    frame_seq: u32,
    flags: u16,
    payload: &[u8],
    mtu: RemoteMtuConfig,
    out_datagrams: &mut Vec<Vec<u8>>,
) -> GuiResult<u16> {
    if (flags & !REMOTE_KNOWN_FLAGS) != 0 {
        return Err(err(GuiErrorKind::InvalidHeader, "未知パケットフラグ"));
    }
    let max_chunk = mtu.max_chunk_payload_bytes();
    if max_chunk == 0 {
        return Err(err(GuiErrorKind::InvalidHeader, "MTU が小さすぎます"));
    }
    if payload.is_empty() {
        out_datagrams.push(encode_single_datagram(
            channel,
            frame_seq,
            0,
            1,
            flags,
            &[],
        )?);
        return Ok(1);
    }
    let count_usize = payload.len().div_ceil(max_chunk);
    if count_usize > (u16::MAX as usize) {
        return Err(err(GuiErrorKind::QuotaExceeded, "チャンク数 u16 超過"));
    }
    let chunk_count = count_usize as u16;
    out_datagrams.reserve(count_usize);
    let mut idx = 0usize;
    for chunk in payload.chunks(max_chunk) {
        out_datagrams.push(encode_single_datagram(
            channel,
            frame_seq,
            idx as u16,
            chunk_count,
            flags,
            chunk,
        )?);
        idx = idx.saturating_add(1);
    }
    Ok(chunk_count)
}

/// `StreamFrame` 更新記述子と BGRA8 ピクセル列を分割データグラム化します。
pub fn packetize_stream_update(
    frame_seq: u32,
    desc: &StreamChunkDesc,
    pixels_bgra8: &[u8],
    extra_flags: u16,
    mtu: RemoteMtuConfig,
    out_datagrams: &mut Vec<Vec<u8>>,
) -> GuiResult<u16> {
    if pixels_bgra8.len() < desc.validate_bounds()? {
        return Err(err(GuiErrorKind::TruncatedData, "ピクセル列不足"));
    }
    let flags = extra_flags
        | if desc.is_partial_rect() {
            REMOTE_FLAG_PARTIAL_RECT
        } else {
            0
        };
    let total = STREAM_CHUNK_DESC_SIZE
        .checked_add(pixels_bgra8.len())
        .ok_or(err(GuiErrorKind::QuotaExceeded, "ストリーム長桁あふれ"))?;
    let mut combined = Vec::with_capacity(total);
    combined.extend_from_slice(&desc.to_le_bytes());
    combined.extend_from_slice(pixels_bgra8);
    packetize_payload(
        RemoteChannelKind::StreamFrame,
        frame_seq,
        flags,
        &combined,
        mtu,
        out_datagrams,
    )
}

struct CachedUiFrame {
    frame_seq: u32,
    datagrams: Vec<Vec<u8>>,
}

/// 定期 `KEYFRAME` 付与と `SelectiveNack` 再送リングキャッシュを持つ送信補助器。
pub struct RemoteUiSender {
    mtu: RemoteMtuConfig,
    keyframe_interval: u32,
    max_cached_frames: usize,
    sent_frame_count: u32,
    cache: Vec<CachedUiFrame>,
}

impl RemoteUiSender {
    pub fn new(mtu: RemoteMtuConfig) -> Self {
        Self {
            mtu,
            keyframe_interval: 30,
            max_cached_frames: 4,
            sent_frame_count: 0,
            cache: Vec::new(),
        }
    }
    pub const fn with_keyframe_interval(mut self, interval: u32) -> Self {
        self.keyframe_interval = interval;
        self
    }
    pub const fn with_max_cached_frames(mut self, max_frames: usize) -> Self {
        self.max_cached_frames = max_frames;
        self
    }

    /// UI `DisplayList` バイト列を分割して送信データグラム群を追加・キャッシュします。
    pub fn try_send_ui_frame(
        &mut self,
        frame_seq: u32,
        force_keyframe: bool,
        dl_bytes: &[u8],
        out_datagrams: &mut Vec<Vec<u8>>,
    ) -> GuiResult<u16> {
        let interval = self.keyframe_interval;
        let is_kf = force_keyframe
            || self.sent_frame_count == 0
            || (interval > 0 && self.sent_frame_count % interval == 0);
        let flags = if is_kf { REMOTE_FLAG_KEYFRAME } else { 0 };
        let mut generated = Vec::new();
        let chunk_count = packetize_payload(
            RemoteChannelKind::UiDisplayList,
            frame_seq,
            flags,
            dl_bytes,
            self.mtu,
            &mut generated,
        )?;
        out_datagrams.reserve(generated.len());
        for d in &generated {
            out_datagrams.push(d.clone());
        }
        if self.max_cached_frames > 0 {
            let mut i = 0usize;
            while i < self.cache.len() {
                if matches!(self.cache.get(i), Some(e) if e.frame_seq == frame_seq) {
                    let _ = self.cache.remove(i);
                } else {
                    i = i.saturating_add(1);
                }
            }
            while self.cache.len() >= self.max_cached_frames && !self.cache.is_empty() {
                let _ = self.cache.remove(0);
            }
            self.cache.push(CachedUiFrame {
                frame_seq,
                datagrams: generated,
            });
        }
        self.sent_frame_count = self.sent_frame_count.saturating_add(1);
        Ok(chunk_count)
    }

    /// `SelectiveNack` で要求された欠損チャンクのみ再送フラグと CRC を更新して出力します。
    pub fn try_collect_retransmits(
        &self,
        nack: &SelectiveNack,
        out_datagrams: &mut Vec<Vec<u8>>,
    ) -> GuiResult<usize> {
        let mut cached: Option<&CachedUiFrame> = None;
        for e in &self.cache {
            if e.frame_seq == nack.target_frame_seq {
                cached = Some(e);
                break;
            }
        }
        let Some(cached) = cached else {
            return Ok(0);
        };
        let mut sent = 0usize;
        for chunk_idx in nack.missing_chunk_indices() {
            let Some(orig) = cached.datagrams.get(chunk_idx as usize) else {
                continue;
            };
            let mut pkt = orig.clone();
            let flags = read_u16_le(&pkt, 18)? | REMOTE_FLAG_RETRANSMIT;
            copy_into(&mut pkt, 18, &flags.to_le_bytes());
            let prefix20 = slice_exact(&pkt, 0, 20)?;
            let payload = pkt
                .get(REMOTE_PACKET_HEADER_SIZE..)
                .ok_or(err(GuiErrorKind::TruncatedData, "再送ペイロード不足"))?;
            let crc = compute_packet_crc32(prefix20, payload);
            copy_into(&mut pkt, 20, &crc.to_le_bytes());
            out_datagrams.push(pkt);
            sent = sent.saturating_add(1);
        }
        Ok(sent)
    }
}

pub(crate) fn encode_single_datagram(
    channel: RemoteChannelKind,
    frame_seq: u32,
    chunk_index: u16,
    chunk_count: u16,
    flags: u16,
    payload: &[u8],
) -> GuiResult<Vec<u8>> {
    if payload.len() > (u16::MAX as usize) {
        return Err(err(GuiErrorKind::InvalidHeader, "チャンク長 u16 超過"));
    }
    let total = REMOTE_PACKET_HEADER_SIZE
        .checked_add(payload.len())
        .ok_or(err(GuiErrorKind::InvalidHeader, "パケット長桁あふれ"))?;
    if total > REMOTE_MAX_MTU_BYTES {
        return Err(err(GuiErrorKind::QuotaExceeded, "最大 MTU 1400B 超過"));
    }
    let mut header = RemotePacketHeader {
        version: REMOTE_PROTOCOL_VERSION,
        channel_kind: channel,
        frame_seq,
        chunk_index,
        chunk_count,
        payload_len: payload.len() as u16,
        packet_flags: flags,
        crc32: 0,
    };
    let mut out = Vec::with_capacity(total);
    let pre = header.to_le_bytes();
    header.crc32 = compute_packet_crc32(slice_exact(&pre, 0, 20)?, payload);
    out.extend_from_slice(&header.to_le_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

pub(crate) fn compute_packet_crc32(header_prefix_20: &[u8], payload: &[u8]) -> u32 {
    let mut crc = Crc32::new();
    crc.update(header_prefix_20);
    crc.update(payload);
    crc.finalize()
}

pub(crate) fn copy_into(dst: &mut [u8], off: usize, src: &[u8]) {
    if let Some(end) = off.checked_add(src.len())
        && let Some(s) = dst.get_mut(off..end)
    {
        s.copy_from_slice(src);
    }
}

fn slice_exact(src: &[u8], offset: usize, len: usize) -> GuiResult<&[u8]> {
    let end = offset.checked_add(len).ok_or(trunc_err())?;
    src.get(offset..end).ok_or(trunc_err())
}

pub(crate) fn read_u8(src: &[u8], off: usize) -> GuiResult<u8> {
    src.get(off).copied().ok_or(trunc_err())
}

pub(crate) fn read_u16_le(src: &[u8], off: usize) -> GuiResult<u16> {
    match slice_exact(src, off, 2)? {
        &[a, b] => Ok(u16::from_le_bytes([a, b])),
        _ => Err(trunc_err()),
    }
}
pub(crate) fn read_u32_le(src: &[u8], off: usize) -> GuiResult<u32> {
    match slice_exact(src, off, 4)? {
        &[a, b, c, d] => Ok(u32::from_le_bytes([a, b, c, d])),
        _ => Err(trunc_err()),
    }
}
pub(crate) fn read_u64_le(src: &[u8], off: usize) -> GuiResult<u64> {
    match slice_exact(src, off, 8)? {
        &[a, b, c, d, e, f, g, h] => Ok(u64::from_le_bytes([a, b, c, d, e, f, g, h])),
        _ => Err(trunc_err()),
    }
}

const fn trunc_err() -> GuiError {
    err(GuiErrorKind::TruncatedData, "読み取り範囲外")
}

const fn err(kind: GuiErrorKind, msg: &'static str) -> GuiError {
    GuiError::from_static(kind, msg)
}
