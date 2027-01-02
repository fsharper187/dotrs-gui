//! 3 面リングによる GPU 非同期 Readback（`COPY_SRC` 直接コピー＆オフスクリーン自動フォールバック）。

use alloc::vec::Vec;
use dotrs_gpu::{
    BufferDescriptor, BufferId, BufferUsage, Device, MemoryLocation, SubmissionTicket,
    TextureFormat, TextureId, TextureViewId,
};

use crate::app::frame_tap::{FrameCaptureInfo, FrameCaptureTap};
use crate::capture::{CaptureTriggerKind, CapturedFrame};
use crate::error::{GuiError, GuiErrorKind, GuiResult};

use super::swapchain_target::{OffscreenTarget, is_rgba_swapchain_format};

/// GPU 非同期 Readback リングのスロット数（トリプルバッファ）。
pub const GPU_READBACK_RING_SLOTS: usize = 3;
/// GPU テクスチャ→バッファコピーの行ストライド整列単位（バイト）。
pub const GPU_COPY_ROW_PITCH_ALIGN: u32 = 256;

/// BGRA8 幅（px）から 256 バイト境界へ切り上げた行ストライド（バイト）を返します。
pub fn aligned_stride_bytes(width_px: u32) -> Option<u32> {
    let raw = width_px.checked_mul(4)?;
    if raw == 0 {
        return None;
    }
    let mask = GPU_COPY_ROW_PITCH_ALIGN.saturating_sub(1);
    raw.checked_add(mask).map(|v| v & !mask)
}

struct InFlightCapture {
    ticket: SubmissionTicket,
    info: FrameCaptureInfo,
    stride_bytes: u32,
    format: TextureFormat,
    trigger_kind: CaptureTriggerKind,
}

struct ReadbackSlot {
    buffer_id: Option<BufferId>,
    capacity_bytes: u64,
    in_flight: Option<InFlightCapture>,
}

impl ReadbackSlot {
    const fn empty() -> Self {
        Self {
            buffer_id: None,
            capacity_bytes: 0,
            in_flight: None,
        }
    }
    fn ensure_buf(&mut self, dev: &Device, req: u64) -> GuiResult<BufferId> {
        let need = req.max(GPU_COPY_ROW_PITCH_ALIGN as u64);
        if let Some(id) = self.buffer_id
            && self.capacity_bytes >= need
        {
            return Ok(id);
        }
        if let Some(old) = self.buffer_id.take() {
            let _ = dev.try_destroy_buffer(old);
            self.capacity_bytes = 0;
        }
        let cap = need.next_power_of_two();
        let desc = BufferDescriptor::new(cap, BufferUsage::COPY_DST, MemoryLocation::GpuToCpu);
        let id = dev.try_create_buffer(&desc)?;
        self.buffer_id = Some(id);
        self.capacity_bytes = cap;
        Ok(id)
    }
    fn destroy(&mut self, dev: &Device) {
        self.in_flight = None;
        if let Some(id) = self.buffer_id.take() {
            let _ = dev.try_destroy_buffer(id);
        }
        self.capacity_bytes = 0;
    }
}

/// 60fps 描画をストールさせない 3 面リング非同期 Readback 管理体です。
pub struct GpuReadbackRing {
    slots: [ReadbackSlot; GPU_READBACK_RING_SLOTS],
    head_slot: usize,
    write_slot: usize,
    in_flight_count: usize,
    offscreen: Option<OffscreenTarget>,
}

impl Default for GpuReadbackRing {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuReadbackRing {
    /// 空の 3 面リングを作成します（GPU バッファは遅延確保）。
    pub const fn new() -> Self {
        Self {
            slots: [
                ReadbackSlot::empty(),
                ReadbackSlot::empty(),
                ReadbackSlot::empty(),
            ],
            head_slot: 0,
            write_slot: 0,
            in_flight_count: 0,
            offscreen: None,
        }
    }
    /// 未回収の GPU Readback チケットが存在するかを返します。
    pub const fn has_in_flight(&self) -> bool {
        self.in_flight_count > 0
    }
    /// 空きスロットが存在するかを返します（3 面ビジー時は `false`）。
    pub const fn has_free_slot(&self) -> bool {
        self.in_flight_count < GPU_READBACK_RING_SLOTS
    }
    /// 最古スロットから厳密 FIFO 順で完了済みフレームを回収し `tap` へ通知します。
    pub fn try_poll_completed(
        &mut self,
        dev: &Device,
        timeout_nanos: u64,
        tap: &mut dyn FrameCaptureTap,
    ) -> GuiResult<usize> {
        let mut drained = 0usize;
        while self.in_flight_count > 0 {
            let idx = self.head_slot % GPU_READBACK_RING_SLOTS;
            let Some(slot) = self.slots.get(idx) else {
                break;
            };
            let (Some(inf_ref), Some(bid)) = (slot.in_flight.as_ref(), slot.buffer_id) else {
                break;
            };
            if !dev.try_wait(inf_ref.ticket, timeout_nanos)? {
                break;
            }
            let Some(slot_mut) = self.slots.get_mut(idx) else {
                break;
            };
            let Some(inf) = slot_mut.in_flight.take() else {
                break;
            };
            self.head_slot = (idx + 1) % GPU_READBACK_RING_SLOTS;
            self.in_flight_count = self.in_flight_count.saturating_sub(1);
            let req = (inf.stride_bytes as usize)
                .checked_mul(inf.info.height_px as usize)
                .ok_or(dim_err("Readback バイト長が溢れました。"))?;
            let mut bytes = Vec::new();
            bytes.resize(req, 0);
            dev.try_read_buffer(bid, 0, &mut bytes)?;
            normalize_bgra8(
                &mut bytes,
                inf.info.width_px,
                inf.info.height_px,
                inf.stride_bytes,
                inf.format,
            );
            tap.on_captured_frame(CapturedFrame::try_from_owned_strided_bgra8(
                inf.info,
                inf.stride_bytes,
                inf.trigger_kind,
                bytes,
            )?);
            drained = drained.saturating_add(1);
        }
        Ok(drained)
    }
    /// 確保済みの全リングバッファおよびオフスクリーンリソースを破棄します。
    pub fn destroy_resources(&mut self, dev: &Device) {
        let _ = dev.try_wait_idle();
        for s in &mut self.slots {
            s.destroy(dev);
        }
        if let Some(os) = self.offscreen.take() {
            os.destroy(dev);
        }
        self.head_slot = 0;
        self.write_slot = 0;
        self.in_flight_count = 0;
    }
    pub(super) fn prepare_slot(&mut self, dev: &Device, req: u64) -> GuiResult<BufferId> {
        let idx = self.write_slot % GPU_READBACK_RING_SLOTS;
        self.slots
            .get_mut(idx)
            .ok_or(gpu_err("Readback スロット範囲外です。"))?
            .ensure_buf(dev, req)
    }
    pub(super) fn commit(
        &mut self,
        tk: SubmissionTicket,
        info: &mut FrameCaptureInfo,
        tr: &TargetRefs,
        stride: u32,
        kind: CaptureTriggerKind,
    ) {
        info.width_px = tr.w;
        info.height_px = tr.h;
        let idx = self.write_slot % GPU_READBACK_RING_SLOTS;
        if let Some(s) = self.slots.get_mut(idx) {
            s.in_flight = Some(InFlightCapture {
                ticket: tk,
                info: *info,
                stride_bytes: stride,
                format: tr.fmt,
                trigger_kind: kind,
            });
        }
        self.write_slot = (idx + 1) % GPU_READBACK_RING_SLOTS;
        self.in_flight_count = self.in_flight_count.saturating_add(1);
    }
    pub(super) fn ensure_offscreen(
        &mut self,
        dev: &Device,
        w: u32,
        h: u32,
    ) -> GuiResult<TargetRefs> {
        let mismatch = match self.offscreen.as_ref() {
            Some(t) => t.width != w || t.height != h,
            None => true,
        };
        if mismatch {
            if let Some(old) = self.offscreen.take() {
                if self.in_flight_count > 0 {
                    let _ = dev.try_wait_idle();
                }
                old.destroy(dev);
            }
            self.offscreen = Some(OffscreenTarget::try_create(dev, w, h)?);
        }
        let Some(t) = self.offscreen.as_ref() else {
            return Err(gpu_err("オフスクリーン確保に失敗しました。"));
        };
        Ok(TargetRefs {
            w,
            h,
            fmt: t.format,
            ct: t.color_texture,
            cv: t.color_view,
            dt: t.depth.texture,
            dv: t.depth.view,
        })
    }
}

pub(super) struct TargetRefs {
    pub(super) w: u32,
    pub(super) h: u32,
    pub(super) fmt: TextureFormat,
    pub(super) ct: TextureId,
    pub(super) cv: TextureViewId,
    pub(super) dt: TextureId,
    pub(super) dv: TextureViewId,
}

impl TargetRefs {
    pub(super) const fn new(
        w: u32,
        h: u32,
        fmt: TextureFormat,
        ct: TextureId,
        cv: TextureViewId,
        dt: TextureId,
        dv: TextureViewId,
    ) -> Self {
        Self {
            w,
            h,
            fmt,
            ct,
            cv,
            dt,
            dv,
        }
    }
}

fn normalize_bgra8(bytes: &mut [u8], w: u32, h: u32, stride: u32, fmt: TextureFormat) {
    if !is_rgba_swapchain_format(fmt) {
        return;
    }
    let tight = (w as usize).saturating_mul(4);
    for y in 0..h {
        let Some(start) = (y as usize).checked_mul(stride as usize) else {
            break;
        };
        let Some(end) = start.checked_add(tight) else {
            break;
        };
        let Some(row) = bytes.get_mut(start..end) else {
            break;
        };
        for px in row.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
    }
}

pub(super) const fn gpu_err(msg: &'static str) -> GuiError {
    GuiError::from_static(GuiErrorKind::GpuError, msg)
}

pub(super) const fn dim_err(msg: &'static str) -> GuiError {
    GuiError::from_static(GuiErrorKind::InvalidDimension, msg)
}
