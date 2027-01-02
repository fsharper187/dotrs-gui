//! 共有メモリ上の Lock-Free SPSC コマンドリングの固定バイナリ ABI と操作関数です。

use dotrs::System::IO::Hashing::XxHash64;

use crate::dl_types::{
    DISPLAY_LIST_HEADER_SIZE, DL_FLAG_BODY_ZSTD, DL_FLAG_KEYFRAME, DisplayListHeader,
    DisplayListQuota,
};
use crate::error::{GuiError, GuiErrorKind, GuiResult};

/// 共有メモリリングの定数群は `COMPOSITOR_*` / `COMP_RING_*` / `SHARED_*` を参照。
pub const COMPOSITOR_RING_MAGIC: [u8; 6] = *b"DGUICM";
pub const COMPOSITOR_RING_VERSION: u8 = 1;
pub const COMPOSITOR_RING_HEADER_SIZE: usize = 64;
pub const SHARED_FRAME_SLOT_SIZE: usize = 48;
pub const COMPOSITOR_MAX_SLOTS: u32 = 64;
pub const COMPOSITOR_MAX_SLOT_CAPACITY_BYTES: u32 = 32 * 1024 * 1024;
pub const COMP_RING_FLAG_ACTIVE: u8 = 1 << 0;
pub const COMP_RING_FLAG_CLOSING: u8 = 1 << 1;
pub const SHARED_SLOT_FLAG_KEYFRAME: u16 = 1 << 0;
pub const SHARED_SLOT_FLAG_ZSTD_BODY: u16 = 1 << 1;

const COMP_RING_KNOWN_FLAGS: u8 = COMP_RING_FLAG_ACTIVE | COMP_RING_FLAG_CLOSING;
const MAX_DIM_PX: u32 = 16_384;

/// 共有メモリリングの初期化構成です。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompositorRingConfig {
    pub window_id: u32,
    pub slot_count: u32,
    pub slot_capacity_bytes: u32,
    pub surface_width_px: u32,
    pub surface_height_px: u32,
    pub dpi_scale_q8_8: u16,
}

impl CompositorRingConfig {
    /// 構成を検証し、スロット容量を 16 バイト境界へ切り上げて生成します。
    pub fn try_new(
        window_id: u32,
        slot_count: u32,
        slot_capacity_bytes: u32,
        width_px: u32,
        height_px: u32,
        dpi_scale_q8_8: u16,
    ) -> GuiResult<Self> {
        if slot_count == 0 || slot_count > COMPOSITOR_MAX_SLOTS {
            return Err(err(GuiErrorKind::InvalidHeader, "スロット数範囲外"));
        }
        let aligned = slot_capacity_bytes
            .checked_add(15)
            .ok_or(err(GuiErrorKind::QuotaExceeded, "16B 整列桁あふれ"))?
            & !15;
        if aligned < (DISPLAY_LIST_HEADER_SIZE as u32)
            || aligned > COMPOSITOR_MAX_SLOT_CAPACITY_BYTES
        {
            return Err(err(GuiErrorKind::InvalidHeader, "スロット容量範囲外"));
        }
        validate_dims(width_px, height_px)?;
        if dpi_scale_q8_8 == 0 {
            return Err(err(GuiErrorKind::InvalidHeader, "DPI が 0 です"));
        }
        Ok(Self {
            window_id,
            slot_count,
            slot_capacity_bytes: aligned,
            surface_width_px: width_px,
            surface_height_px: height_px,
            dpi_scale_q8_8,
        })
    }

    /// 共有メモリに必要な総バイト数を計算します。
    pub fn try_required_bytes(&self) -> GuiResult<usize> {
        calc_total_shm_bytes(self.slot_count, self.slot_capacity_bytes)
    }

    pub(super) fn header_with_seqs(
        &self,
        write_seq: u64,
        read_seq: u64,
        dropped: u64,
        hash: u64,
    ) -> CompositorRingHeader {
        let mut h = CompositorRingHeader {
            magic: COMPOSITOR_RING_MAGIC,
            version: COMPOSITOR_RING_VERSION,
            flags: COMP_RING_FLAG_ACTIVE,
            slot_count: self.slot_count,
            slot_capacity_bytes: self.slot_capacity_bytes,
            window_id: self.window_id,
            surface_width_px: self.surface_width_px,
            surface_height_px: self.surface_height_px,
            dpi_scale_q8_8: self.dpi_scale_q8_8,
            reserved0: 0,
            write_seq,
            read_seq,
            dropped_frames: dropped,
            config_xxhash64: hash,
        };
        if hash == 0 {
            h.config_xxhash64 = XxHash64::hash_to_u64(&h.encode_config_prefix());
        }
        h
    }
}

/// 64 バイト固定長（Little-Endian）の共有メモリリングヘッダです。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompositorRingHeader {
    pub magic: [u8; 6],
    pub version: u8,
    pub flags: u8,
    pub slot_count: u32,
    pub slot_capacity_bytes: u32,
    pub window_id: u32,
    pub surface_width_px: u32,
    pub surface_height_px: u32,
    pub dpi_scale_q8_8: u16,
    pub reserved0: u16,
    pub write_seq: u64,
    pub read_seq: u64,
    pub dropped_frames: u64,
    pub config_xxhash64: u64,
}

impl CompositorRingHeader {
    /// 共有メモリ先頭 64 バイトからヘッダを読み取り検証します。
    pub fn try_read_from_shm(shm: &[u8]) -> GuiResult<Self> {
        let h = shm.get(..COMPOSITOR_RING_HEADER_SIZE).ok_or(trunc())?;
        if h.get(..6) != Some(&COMPOSITOR_RING_MAGIC) {
            return Err(err(GuiErrorKind::InvalidMagic, "マジック不一致"));
        }
        let (version, flags) = (read_u8(h, 6)?, read_u8(h, 7)?);
        if version != COMPOSITOR_RING_VERSION {
            return Err(err(GuiErrorKind::UnsupportedVersion, "未対応バージョン"));
        }
        if (flags & !COMP_RING_KNOWN_FLAGS) != 0 {
            return Err(err(GuiErrorKind::InvalidHeader, "未知フラグ"));
        }
        let (slot_count, cap) = (read_u32_le(h, 8)?, read_u32_le(h, 12)?);
        if slot_count == 0 || slot_count > COMPOSITOR_MAX_SLOTS {
            return Err(err(GuiErrorKind::InvalidHeader, "スロット数範囲外"));
        }
        if (cap & 15) != 0
            || cap < (DISPLAY_LIST_HEADER_SIZE as u32)
            || cap > COMPOSITOR_MAX_SLOT_CAPACITY_BYTES
        {
            return Err(err(GuiErrorKind::InvalidAlignment, "容量・整列不正"));
        }
        let (surface_width_px, surface_height_px) = (read_u32_le(h, 20)?, read_u32_le(h, 24)?);
        validate_dims(surface_width_px, surface_height_px)?;
        let (dpi_scale_q8_8, reserved0) = (read_u16_le(h, 28)?, read_u16_le(h, 30)?);
        if dpi_scale_q8_8 == 0 || reserved0 != 0 {
            return Err(err(GuiErrorKind::InvalidHeader, "DPI/予約値不正"));
        }
        let cfg_hash = read_u64_le(h, 56)?;
        let cfg_slice = h.get(..32).ok_or(trunc())?;
        if XxHash64::hash_to_u64(cfg_slice) != cfg_hash {
            return Err(err(GuiErrorKind::ChecksumMismatch, "構成ハッシュ不一致"));
        }
        let (write_seq, read_seq) = (read_u64_le(h, 32)?, read_u64_le(h, 40)?);
        let dropped_frames = read_u64_le(h, 48)?;
        if read_seq > write_seq || write_seq.saturating_sub(read_seq) > (slot_count as u64) {
            return Err(err(GuiErrorKind::InvalidHeader, "シーケンス不変違反"));
        }
        Ok(Self {
            magic: COMPOSITOR_RING_MAGIC,
            version,
            flags,
            slot_count,
            slot_capacity_bytes: cap,
            window_id: read_u32_le(h, 16)?,
            surface_width_px,
            surface_height_px,
            dpi_scale_q8_8,
            reserved0,
            write_seq,
            read_seq,
            dropped_frames,
            config_xxhash64: cfg_hash,
        })
    }

    /// ヘッダを共有メモリ先頭 64 バイトへ Little-Endian で書き込みます。
    pub fn try_write_to_shm(&self, shm: &mut [u8]) -> GuiResult<()> {
        let dst = shm.get_mut(..COMPOSITOR_RING_HEADER_SIZE).ok_or(trunc())?;
        copy_into(dst, 0, &self.encode_config_prefix());
        copy_into(dst, 32, &self.write_seq.to_le_bytes());
        copy_into(dst, 40, &self.read_seq.to_le_bytes());
        copy_into(dst, 48, &self.dropped_frames.to_le_bytes());
        copy_into(dst, 56, &self.config_xxhash64.to_le_bytes());
        Ok(())
    }

    pub const fn in_flight_count(&self) -> u64 {
        self.write_seq.saturating_sub(self.read_seq)
    }
    pub const fn is_empty(&self) -> bool {
        self.in_flight_count() == 0
    }
    pub const fn is_full(&self) -> bool {
        self.in_flight_count() >= (self.slot_count as u64)
    }
    pub fn try_total_shm_bytes(&self) -> GuiResult<usize> {
        calc_total_shm_bytes(self.slot_count, self.slot_capacity_bytes)
    }

    fn encode_config_prefix(&self) -> [u8; 32] {
        let mut c = [0u8; 32];
        copy_into(&mut c, 0, &self.magic);
        if let Some(b) = c.get_mut(6) {
            *b = self.version;
        }
        if let Some(b) = c.get_mut(7) {
            *b = self.flags;
        }
        copy_into(&mut c, 8, &self.slot_count.to_le_bytes());
        copy_into(&mut c, 12, &self.slot_capacity_bytes.to_le_bytes());
        copy_into(&mut c, 16, &self.window_id.to_le_bytes());
        copy_into(&mut c, 20, &self.surface_width_px.to_le_bytes());
        copy_into(&mut c, 24, &self.surface_height_px.to_le_bytes());
        copy_into(&mut c, 28, &self.dpi_scale_q8_8.to_le_bytes());
        copy_into(&mut c, 30, &self.reserved0.to_le_bytes());
        c
    }
}

/// 48 バイト固定長（Little-Endian）の共有フレームスロット記述子です。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SharedFrameSlot {
    pub frame_seq: u64,
    pub pts_micros: u64,
    pub width_px: u32,
    pub height_px: u32,
    pub dpi_scale_q8_8: u16,
    pub slot_flags: u16,
    pub display_list_len: u32,
    pub payload_offset: u32,
    pub dirty_tile_count: u32,
    pub display_list_xxhash64: u64,
}

impl SharedFrameSlot {
    pub fn to_le_bytes(&self) -> [u8; SHARED_FRAME_SLOT_SIZE] {
        let mut o = [0u8; SHARED_FRAME_SLOT_SIZE];
        copy_into(&mut o, 0, &self.frame_seq.to_le_bytes());
        copy_into(&mut o, 8, &self.pts_micros.to_le_bytes());
        copy_into(&mut o, 16, &self.width_px.to_le_bytes());
        copy_into(&mut o, 20, &self.height_px.to_le_bytes());
        copy_into(&mut o, 24, &self.dpi_scale_q8_8.to_le_bytes());
        copy_into(&mut o, 26, &self.slot_flags.to_le_bytes());
        copy_into(&mut o, 28, &self.display_list_len.to_le_bytes());
        copy_into(&mut o, 32, &self.payload_offset.to_le_bytes());
        copy_into(&mut o, 36, &self.dirty_tile_count.to_le_bytes());
        copy_into(&mut o, 40, &self.display_list_xxhash64.to_le_bytes());
        o
    }

    pub fn try_from_le_bytes(bytes: &[u8]) -> GuiResult<Self> {
        let s = bytes.get(..SHARED_FRAME_SLOT_SIZE).ok_or(trunc())?;
        Ok(Self {
            frame_seq: read_u64_le(s, 0)?,
            pts_micros: read_u64_le(s, 8)?,
            width_px: read_u32_le(s, 16)?,
            height_px: read_u32_le(s, 20)?,
            dpi_scale_q8_8: read_u16_le(s, 24)?,
            slot_flags: read_u16_le(s, 26)?,
            display_list_len: read_u32_le(s, 28)?,
            payload_offset: read_u32_le(s, 32)?,
            dirty_tile_count: read_u32_le(s, 36)?,
            display_list_xxhash64: read_u64_le(s, 40)?,
        })
    }
}

/// 共有メモリからヒープ確保ゼロで検証・参照されるフレームビューです。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SharedFrameView<'a> {
    pub window_id: u32,
    pub slot_index: u32,
    pub slot: SharedFrameSlot,
    pub display_list_bytes: &'a [u8],
}

/// 共有メモリバッファを指定構成でゼロ初期化し、ヘッダを書き込みます。
pub fn try_init_shm_ring(
    shm: &mut [u8],
    config: &CompositorRingConfig,
) -> GuiResult<CompositorRingHeader> {
    let required = config.try_required_bytes()?;
    let target = shm.get_mut(..required).ok_or(trunc())?;
    target.fill(0);
    let header = config.header_with_seqs(0, 0, 0, 0);
    header.try_write_to_shm(target)?;
    Ok(header)
}

/// Producer 側：満杯時はドロップ計上して `Ok(false)`、成功時は `Ok(true)` を返します。
pub fn try_shm_publish_frame(
    shm: &mut [u8],
    frame_seq: u64,
    pts_micros: u64,
    dirty_tile_count: u32,
    dl_bytes: &[u8],
) -> GuiResult<bool> {
    let mut header = read_verified_header(shm)?;
    if header.is_full() {
        header.dropped_frames = header.dropped_frames.saturating_add(1);
        header.try_write_to_shm(shm)?;
        return Ok(false);
    }
    let dl_h = validate_dl(dl_bytes, header.slot_capacity_bytes, None)?;
    let idx = (header.write_seq % (header.slot_count as u64)) as usize;
    let p_off = slot_payload_offset(header.slot_count, header.slot_capacity_bytes, idx)?;
    let p_end = p_off.checked_add(dl_bytes.len()).ok_or(oob())?;
    shm.get_mut(p_off..p_end)
        .ok_or(oob())?
        .copy_from_slice(dl_bytes);
    let slot = build_slot(
        frame_seq,
        pts_micros,
        dirty_tile_count,
        &dl_h,
        dl_bytes,
        p_off,
    )?;
    let s_off = slot_table_offset(idx)?;
    let s_end = s_off.checked_add(SHARED_FRAME_SLOT_SIZE).ok_or(oob())?;
    shm.get_mut(s_off..s_end)
        .ok_or(oob())?
        .copy_from_slice(&slot.to_le_bytes());
    header.write_seq = header
        .write_seq
        .checked_add(1)
        .ok_or(err(GuiErrorKind::QuotaExceeded, "write_seq 超過"))?;
    header.try_write_to_shm(shm)?;
    Ok(true)
}

/// Consumer 側：先頭未読スロットをゼロコピー参照し、`XxHash64` とクォータを検証します。
pub fn try_shm_peek_frame<'a>(
    shm: &'a [u8],
    quota: &DisplayListQuota,
) -> GuiResult<Option<SharedFrameView<'a>>> {
    let header = read_verified_header(shm)?;
    if header.is_empty() {
        return Ok(None);
    }
    let idx = (header.read_seq % (header.slot_count as u64)) as usize;
    let s_off = slot_table_offset(idx)?;
    let slot_bytes = shm
        .get(s_off..s_off.saturating_add(SHARED_FRAME_SLOT_SIZE))
        .ok_or(oob())?;
    let slot = SharedFrameSlot::try_from_le_bytes(slot_bytes)?;
    let exp_off = slot_payload_offset(header.slot_count, header.slot_capacity_bytes, idx)?;
    if (slot.payload_offset as usize) != exp_off || (slot.payload_offset & 15) != 0 {
        return Err(err(GuiErrorKind::InvalidAlignment, "オフセット不正"));
    }
    let dl_len = slot.display_list_len as usize;
    if dl_len < DISPLAY_LIST_HEADER_SIZE || dl_len > (header.slot_capacity_bytes as usize) {
        return Err(err(GuiErrorKind::InvalidHeader, "DisplayList 長範囲外"));
    }
    let dl_end = exp_off.checked_add(dl_len).ok_or(oob())?;
    let dl_bytes = shm.get(exp_off..dl_end).ok_or(oob())?;
    if XxHash64::hash_to_u64(dl_bytes) != slot.display_list_xxhash64 {
        return Err(err(GuiErrorKind::ChecksumMismatch, "XxHash64 不一致"));
    }
    let _ = validate_dl(dl_bytes, header.slot_capacity_bytes, Some(quota))?;
    Ok(Some(SharedFrameView {
        window_id: header.window_id,
        slot_index: idx as u32,
        slot,
        display_list_bytes: dl_bytes,
    }))
}

/// Consumer 側：先頭未読スロットを解放し、更新後の `read_seq` を返します。
pub fn try_shm_release_frame(shm: &mut [u8]) -> GuiResult<u64> {
    let mut header = CompositorRingHeader::try_read_from_shm(shm)?;
    if header.is_empty() {
        return Err(err(GuiErrorKind::InvalidHeader, "空リング解放不可"));
    }
    header.read_seq = header
        .read_seq
        .checked_add(1)
        .ok_or(err(GuiErrorKind::QuotaExceeded, "read_seq 超過"))?;
    header.try_write_to_shm(shm)?;
    Ok(header.read_seq)
}

fn read_verified_header(shm: &[u8]) -> GuiResult<CompositorRingHeader> {
    let header = CompositorRingHeader::try_read_from_shm(shm)?;
    if shm.len() < header.try_total_shm_bytes()? {
        return Err(err(GuiErrorKind::TruncatedData, "共有メモリ長不足"));
    }
    Ok(header)
}

pub(super) fn validate_dl(
    dl_bytes: &[u8],
    cap: u32,
    quota: Option<&DisplayListQuota>,
) -> GuiResult<DisplayListHeader> {
    if dl_bytes.len() > (cap as usize) {
        return Err(err(GuiErrorKind::QuotaExceeded, "スロット容量超過"));
    }
    let h = DisplayListHeader::try_from_le_bytes(dl_bytes)?;
    let exp = DISPLAY_LIST_HEADER_SIZE
        .checked_add(h.stored_body_byte_len as usize)
        .ok_or(oob())?;
    if dl_bytes.len() != exp {
        return Err(err(GuiErrorKind::TruncatedData, "DisplayList 長不一致"));
    }
    if let Some(q) = quota {
        if h.target_width_px == 0
            || h.target_height_px == 0
            || h.target_width_px > q.max_width_px
            || h.target_height_px > q.max_height_px
            || h.clip_count > q.max_clips
            || h.command_count > q.max_commands
        {
            return Err(err(GuiErrorKind::QuotaExceeded, "クォータ上限超過"));
        }
        let raw_u64 = (h.clip_count as u64) * 16
            + (h.command_count as u64) * 32
            + (h.payload_byte_len as u64);
        if raw_u64 > (q.max_body_bytes as u64) {
            return Err(err(GuiErrorKind::QuotaExceeded, "ボディ長クォータ超過"));
        }
    }
    Ok(h)
}

pub(super) fn build_slot(
    frame_seq: u64,
    pts_micros: u64,
    dirty_tile_count: u32,
    dl_h: &DisplayListHeader,
    dl: &[u8],
    off: usize,
) -> GuiResult<SharedFrameSlot> {
    let mut slot_flags = 0u16;
    if (dl_h.flags & DL_FLAG_KEYFRAME) != 0 {
        slot_flags |= SHARED_SLOT_FLAG_KEYFRAME;
    }
    if (dl_h.flags & DL_FLAG_BODY_ZSTD) != 0 {
        slot_flags |= SHARED_SLOT_FLAG_ZSTD_BODY;
    }
    if dl.len() > (u32::MAX as usize) || off > (u32::MAX as usize) {
        return Err(err(GuiErrorKind::QuotaExceeded, "長・オフセット超過"));
    }
    Ok(SharedFrameSlot {
        frame_seq,
        pts_micros,
        width_px: dl_h.target_width_px,
        height_px: dl_h.target_height_px,
        dpi_scale_q8_8: dl_h.dpi_scale_q8_8,
        slot_flags,
        display_list_len: dl.len() as u32,
        payload_offset: off as u32,
        dirty_tile_count,
        display_list_xxhash64: XxHash64::hash_to_u64(dl),
    })
}

pub(super) fn validate_dims(w: u32, h: u32) -> GuiResult<()> {
    if w == 0 || h == 0 || w > MAX_DIM_PX || h > MAX_DIM_PX {
        return Err(err(GuiErrorKind::InvalidDimension, "寸法範囲外"));
    }
    Ok(())
}

fn payload_base_offset(slot_count: u32) -> GuiResult<usize> {
    let t = (slot_count as usize)
        .checked_mul(SHARED_FRAME_SLOT_SIZE)
        .ok_or(oob())?;
    let raw = COMPOSITOR_RING_HEADER_SIZE.checked_add(t).ok_or(oob())?;
    Ok(raw.checked_add(15).ok_or(oob())? & !15)
}
fn calc_total_shm_bytes(slot_count: u32, cap: u32) -> GuiResult<usize> {
    let base = payload_base_offset(slot_count)?;
    let pay = (slot_count as usize)
        .checked_mul(cap as usize)
        .ok_or(err(GuiErrorKind::QuotaExceeded, "総長桁あふれ"))?;
    base.checked_add(pay)
        .ok_or(err(GuiErrorKind::QuotaExceeded, "総長桁あふれ"))
}

fn slot_table_offset(idx: usize) -> GuiResult<usize> {
    let rel = idx.checked_mul(SHARED_FRAME_SLOT_SIZE).ok_or(oob())?;
    COMPOSITOR_RING_HEADER_SIZE.checked_add(rel).ok_or(oob())
}

pub(super) fn slot_payload_offset(slot_count: u32, cap: u32, idx: usize) -> GuiResult<usize> {
    let base = payload_base_offset(slot_count)?;
    let rel = idx.checked_mul(cap as usize).ok_or(oob())?;
    base.checked_add(rel).ok_or(oob())
}

pub(super) fn copy_into(dst: &mut [u8], off: usize, src: &[u8]) {
    if let Some(end) = off.checked_add(src.len())
        && let Some(s) = dst.get_mut(off..end)
    {
        s.copy_from_slice(src);
    }
}

fn read_u8(src: &[u8], off: usize) -> GuiResult<u8> {
    src.get(off).copied().ok_or(trunc())
}

fn read_u16_le(src: &[u8], off: usize) -> GuiResult<u16> {
    let end = off.checked_add(2).ok_or(oob())?;
    let Some(&[a, b]) = src.get(off..end) else {
        return Err(trunc());
    };
    Ok(u16::from_le_bytes([a, b]))
}

fn read_u32_le(src: &[u8], off: usize) -> GuiResult<u32> {
    let end = off.checked_add(4).ok_or(oob())?;
    let Some(&[a, b, c, d]) = src.get(off..end) else {
        return Err(trunc());
    };
    Ok(u32::from_le_bytes([a, b, c, d]))
}

fn read_u64_le(src: &[u8], off: usize) -> GuiResult<u64> {
    let end = off.checked_add(8).ok_or(oob())?;
    let Some(&[a, b, c, d, e, f, g, h]) = src.get(off..end) else {
        return Err(trunc());
    };
    Ok(u64::from_le_bytes([a, b, c, d, e, f, g, h]))
}

const fn trunc() -> GuiError {
    err(GuiErrorKind::TruncatedData, "読取超過")
}
pub(super) const fn oob() -> GuiError {
    err(GuiErrorKind::PayloadOutOfBounds, "範囲外アクセス")
}
pub(super) const fn err(kind: GuiErrorKind, msg: &'static str) -> GuiError {
    GuiError::from_static(kind, msg)
}
