//! 2 チャネル欠損耐性分離再構成エンジンと `SelectiveNack` ビットマスク。

use alloc::vec::Vec;
use dotrs::System::IO::Hashing::XxHash64;

use crate::dl_types::{
    DISPLAY_LIST_HEADER_SIZE, DL_FLAG_BODY_ZSTD, DisplayListHeader, DisplayListQuota,
};
use crate::error::{GuiError, GuiErrorKind, GuiResult};
use crate::remote::input_pacer::{RemoteInputEvent, try_decode_input_payload};
use crate::remote::packet::{
    REMOTE_DEFAULT_MTU_BYTES, REMOTE_FLAG_KEYFRAME, REMOTE_FLAG_PARTIAL_RECT, REMOTE_MAX_MTU_BYTES,
    REMOTE_PACKET_HEADER_SIZE, RemoteChannelKind, RemotePacketView, STREAM_CHUNK_DESC_SIZE,
    StreamChunkDesc, encode_single_datagram, read_u16_le, read_u32_le, read_u64_le,
};

const SELECTIVE_NACK_PAYLOAD_SIZE: usize = 40;
const MIN_CHUNK_PAYLOAD: usize = REMOTE_DEFAULT_MTU_BYTES - REMOTE_PACKET_HEADER_SIZE;
const MAX_CHUNK_PAYLOAD: usize = REMOTE_MAX_MTU_BYTES - REMOTE_PACKET_HEADER_SIZE;

/// 最大 256 チャンクの欠損位置をビット単位で表す選択再送要求。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectiveNack {
    pub target_frame_seq: u32,
    pub base_chunk_index: u16,
    pub total_chunk_count: u16,
    pub missing_bitmask: [u64; 4],
}

impl SelectiveNack {
    pub fn is_chunk_missing(&self, chunk_index: u16) -> bool {
        if chunk_index < self.base_chunk_index || chunk_index >= self.total_chunk_count {
            return false;
        }
        let rel = (chunk_index - self.base_chunk_index) as usize;
        if rel >= 256 {
            return false;
        }
        matches!(self.missing_bitmask.get(rel / 64), Some(&w) if ((w >> (rel % 64)) & 1) != 0)
    }

    pub fn missing_chunk_indices(&self) -> Vec<u16> {
        let mut out = Vec::new();
        for (wi, &word) in self.missing_bitmask.iter().enumerate() {
            if word == 0 {
                continue;
            }
            for bit in 0..64usize {
                let rel = wi.saturating_mul(64).saturating_add(bit);
                if ((word >> bit) & 1) == 0 || rel > (u16::MAX as usize) {
                    continue;
                }
                if let Some(idx) = self.base_chunk_index.checked_add(rel as u16)
                    && idx < self.total_chunk_count
                {
                    out.push(idx);
                }
            }
        }
        out
    }

    pub fn try_encode_datagram(&self, nack_seq: u32) -> GuiResult<Vec<u8>> {
        if self.total_chunk_count == 0 || self.base_chunk_index >= self.total_chunk_count {
            return Err(hdr_err("NACK チャンク範囲不正"));
        }
        let mut bytes = Vec::with_capacity(SELECTIVE_NACK_PAYLOAD_SIZE);
        bytes.extend_from_slice(&self.target_frame_seq.to_le_bytes());
        bytes.extend_from_slice(&self.base_chunk_index.to_le_bytes());
        bytes.extend_from_slice(&self.total_chunk_count.to_le_bytes());
        for w in self.missing_bitmask {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
        encode_single_datagram(RemoteChannelKind::SelectiveNack, nack_seq, 0, 1, 0, &bytes)
    }

    pub fn try_decode_payload(payload: &[u8]) -> GuiResult<Self> {
        if payload.len() != SELECTIVE_NACK_PAYLOAD_SIZE {
            return Err(hdr_err("NACK 長が 40B 以外"));
        }
        let (base_chunk_index, total_chunk_count) =
            (read_u16_le(payload, 4)?, read_u16_le(payload, 6)?);
        if total_chunk_count == 0 || base_chunk_index >= total_chunk_count {
            return Err(hdr_err("NACK チャンク範囲不正"));
        }
        let (m0, m1) = (read_u64_le(payload, 8)?, read_u64_le(payload, 16)?);
        let (m2, m3) = (read_u64_le(payload, 24)?, read_u64_le(payload, 32)?);
        Ok(Self {
            target_frame_seq: read_u32_le(payload, 0)?,
            base_chunk_index,
            total_chunk_count,
            missing_bitmask: [m0, m1, m2, m3],
        })
    }
}

/// 再構成エンジンのメモリ安全クォータ上限。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemoteReassemblerQuota {
    pub max_ui_frame_bytes: usize,
    pub max_stream_frame_bytes: usize,
    pub max_concurrent_ui_frames: usize,
}

impl Default for RemoteReassemblerQuota {
    fn default() -> Self {
        Self::new()
    }
}

impl RemoteReassemblerQuota {
    /// 既定クォータ（UI 8 MiB、ストリーム 16 MiB、同時保持 UI 4 フレーム）を返します。
    pub const fn new() -> Self {
        Self {
            max_ui_frame_bytes: 8 * 1024 * 1024,
            max_stream_frame_bytes: 16 * 1024 * 1024,
            max_concurrent_ui_frames: 4,
        }
    }
}

/// データグラム投入時の再構成結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteReassembleOutcome {
    Incomplete {
        channel: RemoteChannelKind,
        frame_seq: u32,
        received_chunks: u16,
        total_chunks: u16,
    },
    DroppedStaleOrDuplicate,
    UiDisplayListReady {
        frame_seq: u32,
        is_keyframe: bool,
        display_list_bytes: Vec<u8>,
    },
    StreamFrameReady {
        frame_seq: u32,
        is_partial_rect: bool,
        desc: StreamChunkDesc,
        pixels_bgra8: Vec<u8>,
    },
    SelectiveNackReceived(SelectiveNack),
    InputEventsReceived {
        frame_seq: u32,
        events: Vec<RemoteInputEvent>,
    },
}

struct ChunkAssembly {
    frame_seq: u32,
    flags: u16,
    chunk_count: u16,
    received_count: u16,
    total_bytes: usize,
    chunks: Vec<Option<Vec<u8>>>,
}

impl ChunkAssembly {
    fn try_new(frame_seq: u32, chunk_count: u16, flags: u16, max_bytes: usize) -> GuiResult<Self> {
        check_chunk_count_quota(chunk_count, max_bytes)?;
        let mut chunks = Vec::with_capacity(chunk_count as usize);
        for _ in 0..(chunk_count as usize) {
            chunks.push(None);
        }
        Ok(Self {
            frame_seq,
            flags,
            chunk_count,
            received_count: 0,
            total_bytes: 0,
            chunks,
        })
    }

    fn try_insert(
        &mut self,
        chunk_index: u16,
        payload: &[u8],
        flags: u16,
        max_bytes: usize,
    ) -> GuiResult<(bool, bool)> {
        if chunk_index >= self.chunk_count {
            return Err(hdr_err("チャンク番号範囲外"));
        }
        let Some(slot) = self.chunks.get_mut(chunk_index as usize) else {
            return Err(hdr_err("スロットなし"));
        };
        if slot.is_some() {
            return Ok((false, self.received_count == self.chunk_count));
        }
        let Some(next) = self.total_bytes.checked_add(payload.len()) else {
            return Err(err(GuiErrorKind::QuotaExceeded, "受信長桁あふれ"));
        };
        if next > max_bytes {
            return Err(err(GuiErrorKind::QuotaExceeded, "フレーム上限超過"));
        }
        *slot = Some(payload.to_vec());
        self.total_bytes = next;
        self.received_count = self.received_count.saturating_add(1);
        self.flags |= flags & (REMOTE_FLAG_KEYFRAME | REMOTE_FLAG_PARTIAL_RECT);
        Ok((true, self.received_count == self.chunk_count))
    }

    fn assemble(self) -> GuiResult<Vec<u8>> {
        let mut out = Vec::with_capacity(self.total_bytes);
        for chunk in self.chunks {
            let bytes = chunk.ok_or(err(GuiErrorKind::TruncatedData, "欠損チャンク残存"))?;
            out.extend_from_slice(&bytes);
        }
        Ok(out)
    }

    fn build_nacks(&self) -> Vec<SelectiveNack> {
        let mut nacks = Vec::new();
        let total = self.chunk_count as u32;
        let mut base = 0u32;
        while base < total {
            let mut mask = [0u64; 4];
            let mut any = false;
            let limit = 256u32.min(total - base);
            for rel in 0..limit {
                if matches!(self.chunks.get((base + rel) as usize), Some(None)) {
                    if let Some(w) = mask.get_mut((rel as usize) / 64) {
                        *w |= 1u64 << ((rel as usize) % 64);
                    }
                    any = true;
                }
            }
            if any {
                nacks.push(SelectiveNack {
                    target_frame_seq: self.frame_seq,
                    base_chunk_index: base as u16,
                    total_chunk_count: self.chunk_count,
                    missing_bitmask: mask,
                });
            }
            base += 256;
        }
        nacks
    }
}

/// 2 チャネル（UI 選択再送回復 ／ Stream 最新優先上書き）分離再構成エンジン。
pub struct RemoteReassembler {
    quota: RemoteReassemblerQuota,
    ui_slots: Vec<ChunkAssembly>,
    last_completed_ui_seq: Option<u32>,
    active_stream: Option<ChunkAssembly>,
    last_completed_stream_seq: Option<u32>,
}

impl Default for RemoteReassembler {
    fn default() -> Self {
        Self::new()
    }
}

impl RemoteReassembler {
    pub fn new() -> Self {
        Self::with_quota(RemoteReassemblerQuota::new())
    }
    pub fn with_quota(quota: RemoteReassemblerQuota) -> Self {
        Self {
            quota,
            ui_slots: Vec::new(),
            last_completed_ui_seq: None,
            active_stream: None,
            last_completed_stream_seq: None,
        }
    }
    pub fn try_ingest_datagram(&mut self, datagram: &[u8]) -> GuiResult<RemoteReassembleOutcome> {
        let view = RemotePacketView::try_parse(datagram)?;
        match view.header.channel_kind {
            RemoteChannelKind::UiDisplayList => self.ingest_ui_chunk(&view),
            RemoteChannelKind::StreamFrame => self.ingest_stream_chunk(&view),
            RemoteChannelKind::SelectiveNack => Ok(RemoteReassembleOutcome::SelectiveNackReceived(
                SelectiveNack::try_decode_payload(view.payload)?,
            )),
            RemoteChannelKind::InputEvent => Ok(RemoteReassembleOutcome::InputEventsReceived {
                frame_seq: view.header.frame_seq,
                events: try_decode_input_payload(view.payload)?,
            }),
        }
    }
    pub fn build_selective_nacks(&self, target_frame_seq: u32) -> Vec<SelectiveNack> {
        for s in &self.ui_slots {
            if s.frame_seq == target_frame_seq {
                return s.build_nacks();
            }
        }
        Vec::new()
    }

    fn ingest_ui_chunk(
        &mut self,
        view: &RemotePacketView<'_>,
    ) -> GuiResult<RemoteReassembleOutcome> {
        let h = view.header;
        if let Some(s) = self.last_completed_ui_seq
            && h.frame_seq <= s
        {
            return Ok(RemoteReassembleOutcome::DroppedStaleOrDuplicate);
        }
        if h.chunk_count == 1 && view.payload.len() > self.quota.max_ui_frame_bytes {
            return Err(err(GuiErrorKind::QuotaExceeded, "UI 上限超過"));
        }
        let slot_idx = match find_ui_slot_pos(&self.ui_slots, h.frame_seq) {
            Some(idx) => {
                if let Some(s) = self.ui_slots.get(idx)
                    && s.chunk_count != h.chunk_count
                {
                    return Err(hdr_err("chunk_count 不一致"));
                }
                idx
            }
            None => {
                if self.quota.max_concurrent_ui_frames == 0 {
                    return Err(err(GuiErrorKind::QuotaExceeded, "UI 保持上限 0"));
                }
                let asm = ChunkAssembly::try_new(
                    h.frame_seq,
                    h.chunk_count,
                    h.packet_flags,
                    self.quota.max_ui_frame_bytes,
                )?;
                if self.ui_slots.len() >= self.quota.max_concurrent_ui_frames
                    && let Some(old_idx) = find_oldest_slot_pos(&self.ui_slots)
                {
                    let old_seq = match self.ui_slots.get(old_idx) {
                        Some(s) => s.frame_seq,
                        None => u32::MAX,
                    };
                    if h.frame_seq <= old_seq {
                        return Ok(RemoteReassembleOutcome::DroppedStaleOrDuplicate);
                    }
                    let _ = self.ui_slots.remove(old_idx);
                }
                self.ui_slots.push(asm);
                self.ui_slots.len().saturating_sub(1)
            }
        };

        let Some(slot) = self.ui_slots.get_mut(slot_idx) else {
            return Err(hdr_err("UI スロット取得失敗"));
        };
        let (inserted, done) = slot.try_insert(
            h.chunk_index,
            view.payload,
            h.packet_flags,
            self.quota.max_ui_frame_bytes,
        )?;
        if !inserted {
            return Ok(RemoteReassembleOutcome::DroppedStaleOrDuplicate);
        }
        if !done {
            return Ok(RemoteReassembleOutcome::Incomplete {
                channel: RemoteChannelKind::UiDisplayList,
                frame_seq: h.frame_seq,
                received_chunks: slot.received_count,
                total_chunks: h.chunk_count,
            });
        }
        let asm = self.ui_slots.remove(slot_idx);
        let is_keyframe = (asm.flags & REMOTE_FLAG_KEYFRAME) != 0;
        let display_list_bytes = asm.assemble()?;
        validate_completed_ui_dl(&display_list_bytes, self.quota.max_ui_frame_bytes)?;
        if is_keyframe {
            drop_ui_slots_up_to(&mut self.ui_slots, h.frame_seq);
            self.last_completed_ui_seq = Some(h.frame_seq);
        } else if self.last_completed_ui_seq.is_none()
            || matches!(self.last_completed_ui_seq, Some(p) if h.frame_seq > p)
        {
            self.last_completed_ui_seq = Some(h.frame_seq);
        }
        Ok(RemoteReassembleOutcome::UiDisplayListReady {
            frame_seq: h.frame_seq,
            is_keyframe,
            display_list_bytes,
        })
    }

    fn ingest_stream_chunk(
        &mut self,
        view: &RemotePacketView<'_>,
    ) -> GuiResult<RemoteReassembleOutcome> {
        let h = view.header;
        if let Some(s) = self.last_completed_stream_seq
            && h.frame_seq <= s
        {
            return Ok(RemoteReassembleOutcome::DroppedStaleOrDuplicate);
        }
        if h.chunk_count == 1 && view.payload.len() > self.quota.max_stream_frame_bytes {
            return Err(err(GuiErrorKind::QuotaExceeded, "ストリーム上限超過"));
        }
        let need_new = match self.active_stream.as_ref() {
            Some(a) if h.frame_seq < a.frame_seq => {
                return Ok(RemoteReassembleOutcome::DroppedStaleOrDuplicate);
            }
            Some(a) if h.frame_seq == a.frame_seq => {
                if a.chunk_count != h.chunk_count {
                    return Err(err(GuiErrorKind::InvalidHeader, "chunk_count 不一致"));
                }
                false
            }
            _ => true,
        };
        if need_new {
            self.active_stream = Some(ChunkAssembly::try_new(
                h.frame_seq,
                h.chunk_count,
                h.packet_flags,
                self.quota.max_stream_frame_bytes,
            )?);
        }
        let Some(active) = self.active_stream.as_mut() else {
            return Err(hdr_err("ストリーム状態不正"));
        };
        let (inserted, done) = active.try_insert(
            h.chunk_index,
            view.payload,
            h.packet_flags,
            self.quota.max_stream_frame_bytes,
        )?;
        if !inserted {
            return Ok(RemoteReassembleOutcome::DroppedStaleOrDuplicate);
        }
        if !done {
            return Ok(RemoteReassembleOutcome::Incomplete {
                channel: RemoteChannelKind::StreamFrame,
                frame_seq: h.frame_seq,
                received_chunks: active.received_count,
                total_chunks: h.chunk_count,
            });
        }
        let Some(asm) = self.active_stream.take() else {
            return Err(hdr_err("ストリーム取得失敗"));
        };
        let partial_flag = (asm.flags & REMOTE_FLAG_PARTIAL_RECT) != 0;
        let payload = asm.assemble()?;
        let desc = StreamChunkDesc::try_from_le_bytes(&payload)?;
        let min_px = desc.validate_bounds()?;
        let px = payload
            .get(STREAM_CHUNK_DESC_SIZE..)
            .ok_or(err(GuiErrorKind::TruncatedData, "ピクセル領域不足"))?;
        if px.len() < min_px {
            return Err(err(GuiErrorKind::TruncatedData, "ピクセル長不足"));
        }
        self.last_completed_stream_seq = Some(h.frame_seq);
        Ok(RemoteReassembleOutcome::StreamFrameReady {
            frame_seq: h.frame_seq,
            is_partial_rect: partial_flag || desc.is_partial_rect(),
            desc,
            pixels_bgra8: px.to_vec(),
        })
    }
}

fn check_chunk_count_quota(chunk_count: u16, max_bytes: usize) -> GuiResult<()> {
    let count = chunk_count as usize;
    if count.checked_mul(MAX_CHUNK_PAYLOAD).is_none() {
        return Err(err(GuiErrorKind::QuotaExceeded, "宣言総長桁あふれ"));
    }
    if count > 1 {
        let min_declared = count
            .saturating_sub(1)
            .checked_mul(MIN_CHUNK_PAYLOAD)
            .ok_or(err(GuiErrorKind::QuotaExceeded, "宣言総長桁あふれ"))?;
        if min_declared >= max_bytes {
            return Err(err(GuiErrorKind::QuotaExceeded, "宣言総長上限超過"));
        }
    }
    Ok(())
}

fn find_ui_slot_pos(slots: &[ChunkAssembly], seq: u32) -> Option<usize> {
    for (idx, s) in slots.iter().enumerate() {
        if s.frame_seq == seq {
            return Some(idx);
        }
    }
    None
}
fn drop_ui_slots_up_to(slots: &mut Vec<ChunkAssembly>, seq: u32) {
    let mut i = 0usize;
    while i < slots.len() {
        if matches!(slots.get(i), Some(s) if s.frame_seq <= seq) {
            let _ = slots.remove(i);
        } else {
            i = i.saturating_add(1);
        }
    }
}

fn find_oldest_slot_pos(slots: &[ChunkAssembly]) -> Option<usize> {
    let (mut best_idx, mut best_seq) = (None, u32::MAX);
    for (idx, s) in slots.iter().enumerate() {
        if best_idx.is_none() || s.frame_seq < best_seq {
            (best_idx, best_seq) = (Some(idx), s.frame_seq);
        }
    }
    best_idx
}

fn validate_completed_ui_dl(bytes: &[u8], max_ui_bytes: usize) -> GuiResult<()> {
    let h = DisplayListHeader::try_from_le_bytes(bytes)?;
    let q = DisplayListQuota::new();
    if h.target_width_px == 0
        || h.target_height_px == 0
        || h.target_width_px > q.max_width_px
        || h.target_height_px > q.max_height_px
        || h.clip_count > q.max_clips
        || h.command_count > q.max_commands
    {
        return Err(err(GuiErrorKind::QuotaExceeded, "DL クォータ超過"));
    }
    let raw_u64 =
        (h.clip_count as u64) * 16 + (h.command_count as u64) * 32 + (h.payload_byte_len as u64);
    if raw_u64 > (q.max_body_bytes as u64) || raw_u64 > (max_ui_bytes as u64) {
        return Err(err(GuiErrorKind::QuotaExceeded, "DL ボディ上限超過"));
    }
    let raw_len = raw_u64 as usize;
    let stored = h.stored_body_byte_len as usize;
    if Some(bytes.len()) != DISPLAY_LIST_HEADER_SIZE.checked_add(stored)
        || ((h.flags & DL_FLAG_BODY_ZSTD) == 0 && stored != raw_len)
    {
        return Err(err(GuiErrorKind::InvalidHeader, "DL 長不一致"));
    }
    let body = bytes
        .get(DISPLAY_LIST_HEADER_SIZE..)
        .ok_or(err(GuiErrorKind::TruncatedData, "DL ボディ不足"))?;
    if XxHash64::hash_to_u64(body) != h.body_xxhash64 {
        return Err(err(GuiErrorKind::ChecksumMismatch, "DL ハッシュ不一致"));
    }
    Ok(())
}

const fn hdr_err(msg: &'static str) -> GuiError {
    err(GuiErrorKind::InvalidHeader, msg)
}
const fn err(kind: GuiErrorKind, msg: &'static str) -> GuiError {
    GuiError::from_static(kind, msg)
}
