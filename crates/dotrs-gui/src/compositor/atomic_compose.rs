//! Lock-Free `AtomicU64` SPSC 共有リングおよび複数クライアント窓デスクトップ合成器です。

use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use dotrs::System::IO::Hashing::XxHash64;

use crate::app::frame_tap::FrameCaptureInfo;
use crate::capture::{CaptureTriggerKind, CapturedFrame};
use crate::color::ColorBgra8;
use crate::cpu_backend::CpuBackend;
use crate::dl_codec::DisplayList;
use crate::dl_types::{DISPLAY_LIST_HEADER_SIZE, DisplayListQuota};
use crate::error::{GuiErrorKind, GuiResult};
use crate::resources::ResourceStore;

use super::shm_ring::{
    CompositorRingConfig, CompositorRingHeader, SHARED_FRAME_SLOT_SIZE, SharedFrameSlot,
    build_slot, copy_into, err, oob, slot_payload_offset, try_shm_peek_frame, validate_dims,
    validate_dl,
};

const SLOT_WORDS: usize = SHARED_FRAME_SLOT_SIZE / 8;

/// `AtomicU64` 配列によるロックフリー（ミューテックス非使用）SPSC 共有リングです。
pub struct AtomicSpscCompositorRing {
    config: CompositorRingConfig,
    config_hash: u64,
    slot_stride_words: usize,
    write_seq: AtomicU64,
    read_seq: AtomicU64,
    dropped_frames: AtomicU64,
    storage_words: Vec<AtomicU64>,
}

impl AtomicSpscCompositorRing {
    /// 指定構成で `AtomicSpscCompositorRing` を生成します。
    pub fn try_new(config: CompositorRingConfig) -> GuiResult<Self> {
        let slot_stride_words = SLOT_WORDS
            .checked_add((config.slot_capacity_bytes as usize) / 8)
            .ok_or(err(GuiErrorKind::QuotaExceeded, "ワード数桁あふれ"))?;
        let total = (config.slot_count as usize)
            .checked_mul(slot_stride_words)
            .ok_or(err(GuiErrorKind::QuotaExceeded, "総ワード桁あふれ"))?;
        let mut storage_words = Vec::with_capacity(total);
        for _ in 0..total {
            storage_words.push(AtomicU64::new(0));
        }
        let config_hash = config.header_with_seqs(0, 0, 0, 0).config_xxhash64;
        Ok(Self {
            config,
            config_hash,
            slot_stride_words,
            write_seq: AtomicU64::new(0),
            read_seq: AtomicU64::new(0),
            dropped_frames: AtomicU64::new(0),
            storage_words,
        })
    }

    /// Producer 側：満杯時はドロップ計上して `Ok(false)` を返します。
    pub fn try_publish(
        &self,
        frame_seq: u64,
        pts_micros: u64,
        dirty_tile_count: u32,
        dl_bytes: &[u8],
    ) -> GuiResult<bool> {
        let (read, write) = (
            self.read_seq.load(Ordering::Acquire),
            self.write_seq.load(Ordering::Relaxed),
        );
        if write.saturating_sub(read) >= (self.config.slot_count as u64) {
            self.dropped_frames.fetch_add(1, Ordering::Relaxed);
            return Ok(false);
        }
        let dl_h = validate_dl(dl_bytes, self.config.slot_capacity_bytes, None)?;
        let idx = (write % (self.config.slot_count as u64)) as usize;
        let p_off =
            slot_payload_offset(self.config.slot_count, self.config.slot_capacity_bytes, idx)?;
        let slot = build_slot(
            frame_seq,
            pts_micros,
            dirty_tile_count,
            &dl_h,
            dl_bytes,
            p_off,
        )?;
        let base = idx.saturating_mul(self.slot_stride_words);
        store_words(&self.storage_words, base, &slot.to_le_bytes());
        store_words(
            &self.storage_words,
            base.saturating_add(SLOT_WORDS),
            dl_bytes,
        );
        let next = write
            .checked_add(1)
            .ok_or(err(GuiErrorKind::QuotaExceeded, "write_seq 超過"))?;
        self.write_seq.store(next, Ordering::Release);
        Ok(true)
    }

    /// Consumer 側：先頭フレームを `out_dl_bytes` へ読み出し検証します。
    pub fn try_consume_into(
        &self,
        out_dl_bytes: &mut Vec<u8>,
        quota: &DisplayListQuota,
    ) -> GuiResult<Option<SharedFrameSlot>> {
        let (write, read) = (
            self.write_seq.load(Ordering::Acquire),
            self.read_seq.load(Ordering::Relaxed),
        );
        if write <= read {
            return Ok(None);
        }
        let base = ((read % (self.config.slot_count as u64)) as usize)
            .saturating_mul(self.slot_stride_words);
        let mut s_buf = [0u8; SHARED_FRAME_SLOT_SIZE];
        for i in 0..SLOT_WORDS {
            let w = self
                .storage_words
                .get(base.saturating_add(i))
                .ok_or(oob())?
                .load(Ordering::Relaxed);
            copy_into(&mut s_buf, i.saturating_mul(8), &w.to_le_bytes());
        }
        let slot = SharedFrameSlot::try_from_le_bytes(&s_buf)?;
        let dl_len = slot.display_list_len as usize;
        let ok_len = dl_len >= DISPLAY_LIST_HEADER_SIZE
            && dl_len <= (self.config.slot_capacity_bytes as usize);
        if ok_len {
            let wc = dl_len.div_ceil(8);
            let p_base = base.saturating_add(SLOT_WORDS);
            out_dl_bytes.clear();
            out_dl_bytes.reserve(wc.saturating_mul(8));
            for i in 0..wc {
                let w = self
                    .storage_words
                    .get(p_base.saturating_add(i))
                    .ok_or(oob())?
                    .load(Ordering::Relaxed);
                out_dl_bytes.extend_from_slice(&w.to_le_bytes());
            }
            out_dl_bytes.truncate(dl_len);
        }
        self.read_seq
            .store(read.saturating_add(1), Ordering::Release);
        let res = if !ok_len {
            Err(err(GuiErrorKind::InvalidHeader, "DisplayList 長不正"))
        } else if XxHash64::hash_to_u64(out_dl_bytes.as_slice()) != slot.display_list_xxhash64 {
            Err(err(GuiErrorKind::ChecksumMismatch, "XxHash64 不一致"))
        } else {
            validate_dl(
                out_dl_bytes.as_slice(),
                self.config.slot_capacity_bytes,
                Some(quota),
            )
            .map(|_| Some(slot))
        };
        if res.is_err() {
            out_dl_bytes.clear();
        }
        res
    }

    /// 現在のリング状態を `CompositorRingHeader` スナップショットとして返します。
    pub fn snapshot_header(&self) -> CompositorRingHeader {
        self.config.header_with_seqs(
            self.write_seq.load(Ordering::Acquire),
            self.read_seq.load(Ordering::Acquire),
            self.dropped_frames.load(Ordering::Relaxed),
            self.config_hash,
        )
    }
}

/// デスクトップ合成時の各クライアント窓配置情報です。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompositorWindowPlacement {
    pub window_id: u32,
    pub x_px: i32,
    pub y_px: i32,
    pub z_order: i32,
    pub visible: bool,
}

/// 複数の共有メモリクライアント窓を `z_order` 昇順で 1 枚のデスクトップ画像へ合成します。
#[allow(clippy::too_many_arguments)]
pub fn try_composite_shared_windows(
    desktop_width_px: u32,
    desktop_height_px: u32,
    desktop_clear_bgra8: [u8; 4],
    pts_micros: u64,
    client_shms: &[&[u8]],
    placements: &[CompositorWindowPlacement],
    resources: &ResourceStore,
    quota: &DisplayListQuota,
) -> GuiResult<CapturedFrame> {
    validate_dims(desktop_width_px, desktop_height_px)?;
    let row = (desktop_width_px as usize)
        .checked_mul(4)
        .ok_or(err(GuiErrorKind::InvalidDimension, "画面サイズ桁あふれ"))?;
    let total = row
        .checked_mul(desktop_height_px as usize)
        .ok_or(err(GuiErrorKind::InvalidDimension, "画面サイズ桁あふれ"))?;
    let mut desktop = Vec::new();
    desktop.resize(total, 0);
    for px in desktop.chunks_exact_mut(4) {
        px.copy_from_slice(&desktop_clear_bgra8);
    }
    let mut shm_map: Vec<(u32, &[u8])> = Vec::with_capacity(client_shms.len());
    for &shm in client_shms {
        shm_map.push((CompositorRingHeader::try_read_from_shm(shm)?.window_id, shm));
    }
    let mut ordered: Vec<CompositorWindowPlacement> = Vec::with_capacity(placements.len());
    for &p in placements {
        if !p.visible {
            continue;
        }
        let mut pos = ordered.len();
        while pos > 0 {
            match ordered.get(pos - 1) {
                Some(prev) if prev.z_order > p.z_order => pos -= 1,
                _ => break,
            }
        }
        ordered.insert(pos, p);
    }

    let mut backend = CpuBackend::new();
    let (mut max_seq, mut total_dirty) = (0u64, 0u32);
    for p in ordered {
        let mut found: Option<&[u8]> = None;
        for &(id, shm) in &shm_map {
            if id == p.window_id {
                found = Some(shm);
                break;
            }
        }
        let Some(shm) = found else {
            continue;
        };
        let Some(view) = try_shm_peek_frame(shm, quota)? else {
            continue;
        };
        let dl = DisplayList::try_decode(view.display_list_bytes, quota)?;
        backend.force_full_invalidate();
        let _ = backend.try_render(&dl, resources)?;
        blit_premul(
            &mut desktop,
            desktop_width_px,
            desktop_height_px,
            backend.framebuffer_bgra8(),
            backend.width_px(),
            backend.height_px(),
            backend.stride_bytes(),
            p.x_px,
            p.y_px,
        );
        max_seq = max_seq.max(view.slot.frame_seq);
        total_dirty = total_dirty.saturating_add(view.slot.dirty_tile_count);
    }
    let info = FrameCaptureInfo {
        window_id: dotrs_gui_pal::PalWindowId::from_parts(0, 0),
        frame_seq: max_seq.max(1),
        pts_micros,
        width_px: desktop_width_px,
        height_px: desktop_height_px,
        dirty_tile_count: total_dirty,
        dropped_frames_delta: 0,
    };
    CapturedFrame::try_from_tight_bgra8(info, CaptureTriggerKind::Continuous, desktop)
}

#[allow(clippy::too_many_arguments)]
fn blit_premul(
    dst: &mut [u8],
    dw: u32,
    dh: u32,
    src: &[u8],
    sw: u32,
    sh: u32,
    ss: u32,
    ox: i32,
    oy: i32,
) {
    let (x0, y0) = ((ox as i64).max(0), (oy as i64).max(0));
    let (x1, y1) = (
        (ox as i64).saturating_add(sw as i64).min(dw as i64),
        (oy as i64).saturating_add(sh as i64).min(dh as i64),
    );
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let (ds, copy_b, sx0) = (
        (dw as usize).saturating_mul(4),
        ((x1 - x0) as usize).saturating_mul(4),
        (x0 - ox as i64) as usize,
    );
    for dy in y0..y1 {
        let s0 = ((dy - oy as i64) as usize)
            .saturating_mul(ss as usize)
            .saturating_add(sx0.saturating_mul(4));
        let d0 = (dy as usize)
            .saturating_mul(ds)
            .saturating_add((x0 as usize).saturating_mul(4));
        let (Some(sr), Some(dr)) = (
            src.get(s0..s0.saturating_add(copy_b)),
            dst.get_mut(d0..d0.saturating_add(copy_b)),
        ) else {
            break;
        };
        for (sp, dp) in sr.chunks_exact(4).zip(dr.chunks_exact_mut(4)) {
            let &[sb, sg, s_r, sa] = sp else {
                continue;
            };
            if sa == 255 {
                dp.copy_from_slice(&[sb, sg, s_r, sa]);
            } else if sa > 0 {
                let &[db, dg, d_r, da] = &*dp else {
                    continue;
                };
                dp.copy_from_slice(
                    &ColorBgra8::blend_over_premul(
                        ColorBgra8::from_premul(sb, sg, s_r, sa),
                        ColorBgra8::from_premul(db, dg, d_r, da),
                    )
                    .to_bytes(),
                );
            }
        }
    }
}

fn store_words(words: &[AtomicU64], base: usize, bytes: &[u8]) {
    let mut it = bytes.chunks_exact(8);
    let mut wi = 0usize;
    for chunk in &mut it {
        if let &[a, b, c, d, e, f, g, h] = chunk
            && let Some(cell) = words.get(base.saturating_add(wi))
        {
            cell.store(
                u64::from_le_bytes([a, b, c, d, e, f, g, h]),
                Ordering::Relaxed,
            );
        }
        wi = wi.saturating_add(1);
    }
    let rem = it.remainder();
    if !rem.is_empty()
        && let Some(cell) = words.get(base.saturating_add(wi))
    {
        let mut tail = [0u8; 8];
        copy_into(&mut tail, 0, rem);
        cell.store(u64::from_le_bytes(tail), Ordering::Relaxed);
    }
}
