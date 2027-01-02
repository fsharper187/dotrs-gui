//! CPU 待機ゼロ・3 面 GPU テクスチャリングによる非ブロッキングフレーム輸出 (`GpuFrameTap`)。

use dotrs_gpu::{
    CommandEncoder, Device, ExternalMemoryHandle, SubmissionTicket, TextureAspect, TextureBarrier,
    TextureCopyRegion, TextureDescriptor, TextureFormat, TextureId, TextureLayout, TextureUsage,
    TextureViewDescriptor, TextureViewId,
};

use crate::app::frame_tap::FrameCaptureInfo;
use crate::compositor::gpu_surface::AUTO_EXTERNAL_HANDLE_KINDS;
use crate::error::GuiResult;

/// 非ブロッキング GPU フレーム輸出リングのスロット数（トリプルバッファ）。
pub const GPU_FRAME_EXPORT_RING_SLOTS: usize = 3;

/// GPU 上に書き出し完了（または投入済み）となった 1 フレーム分のハンドル情報です。
#[derive(Clone, Debug)]
pub struct ExportedGpuFrame {
    pub info: FrameCaptureInfo,
    pub slot_index: u32,
    pub texture_id: TextureId,
    pub texture_view_id: TextureViewId,
    pub format: TextureFormat,
    pub ticket: SubmissionTicket,
    pub external_handle: Option<ExternalMemoryHandle>,
}

/// Swapchain Present 直前の GPU テクスチャコピー投入直後に通知されるタップです。
pub trait GpuFrameTap: Send {
    fn on_gpu_frame_submitted(&mut self, device: &Device, frame: &ExportedGpuFrame);
}

struct ExportSlot {
    texture_id: Option<TextureId>,
    view_id: Option<TextureViewId>,
    external_handle: Option<ExternalMemoryHandle>,
    last_ticket: Option<SubmissionTicket>,
    layout_initialized: bool,
    width_px: u32,
    height_px: u32,
    format: TextureFormat,
}

impl ExportSlot {
    const fn empty() -> Self {
        Self {
            texture_id: None,
            view_id: None,
            external_handle: None,
            last_ticket: None,
            layout_initialized: false,
            width_px: 0,
            height_px: 0,
            format: TextureFormat::Bgra8Unorm,
        }
    }

    fn is_free(&self, device: &Device) -> bool {
        let Some(ticket) = self.last_ticket else {
            return true;
        };
        device.try_wait(ticket, 0).unwrap_or(false)
    }

    fn destroy(&mut self, device: &Device) {
        self.last_ticket = None;
        self.layout_initialized = false;
        if let Some(handle) = self.external_handle.take() {
            let _ = device.try_release_exported_external_handle(handle);
        }
        if let Some(view) = self.view_id.take() {
            let _ = device.try_destroy_texture_view(view);
        }
        if let Some(tex) = self.texture_id.take() {
            let _ = device.try_destroy_texture(tex);
        }
        self.width_px = 0;
        self.height_px = 0;
    }

    fn ensure_texture(
        &mut self,
        device: &Device,
        width_px: u32,
        height_px: u32,
        format: TextureFormat,
        want_external: bool,
    ) -> GuiResult<(TextureId, TextureViewId)> {
        if let (Some(tid), Some(vid)) = (self.texture_id, self.view_id)
            && self.width_px == width_px
            && self.height_px == height_px
            && self.format == format
        {
            return Ok((tid, vid));
        }
        self.destroy(device);
        let usage_with_storage = TextureUsage::COPY_DST
            .union(TextureUsage::COPY_SRC)
            .union(TextureUsage::TEXTURE_BINDING)
            .union(TextureUsage::STORAGE_BINDING);
        let usage_plain = TextureUsage::COPY_DST
            .union(TextureUsage::COPY_SRC)
            .union(TextureUsage::TEXTURE_BINDING);

        let mut ext_handle = None;
        let tex_id = if want_external {
            let mut created = None;
            for kind in AUTO_EXTERNAL_HANDLE_KINDS {
                let desc =
                    TextureDescriptor::new_2d(width_px, height_px, format, usage_with_storage)
                        .with_dedicated(true);
                if let Ok(tid) = device.try_create_exportable_texture(&desc, kind) {
                    if let Ok(h) = device.try_export_texture_memory(tid, kind) {
                        ext_handle = Some(h);
                        created = Some(tid);
                        break;
                    }
                    let _ = device.try_destroy_texture(tid);
                }
            }
            match created {
                Some(tid) => tid,
                None => create_export_tex_with_fallback(
                    device,
                    width_px,
                    height_px,
                    format,
                    usage_with_storage,
                    usage_plain,
                )?,
            }
        } else {
            create_export_tex_with_fallback(
                device,
                width_px,
                height_px,
                format,
                usage_with_storage,
                usage_plain,
            )?
        };

        let view_id = match device.try_create_texture_view(&TextureViewDescriptor::new(tex_id)) {
            Ok(vid) => vid,
            Err(err) => {
                if let Some(h) = ext_handle.take() {
                    let _ = device.try_release_exported_external_handle(h);
                }
                let _ = device.try_destroy_texture(tex_id);
                return Err(err.into());
            }
        };
        self.texture_id = Some(tex_id);
        self.view_id = Some(view_id);
        self.external_handle = ext_handle;
        self.width_px = width_px;
        self.height_px = height_px;
        self.format = format;
        self.layout_initialized = false;
        Ok((tex_id, view_id))
    }
}

fn create_export_tex_with_fallback(
    device: &Device,
    width_px: u32,
    height_px: u32,
    format: TextureFormat,
    preferred: TextureUsage,
    fallback: TextureUsage,
) -> GuiResult<TextureId> {
    let desc_pref = TextureDescriptor::new_2d(width_px, height_px, format, preferred);
    match device.try_create_texture(&desc_pref) {
        Ok(id) => Ok(id),
        Err(_) => {
            let desc_fb = TextureDescriptor::new_2d(width_px, height_px, format, fallback);
            Ok(device.try_create_texture(&desc_fb)?)
        }
    }
}

/// 予約済みスロットのコピー元記録メタデータです。
#[derive(Clone, Copy, Debug)]
pub(crate) struct ReservedExportSlot {
    pub(crate) slot_index: usize,
    pub(crate) texture_id: TextureId,
    pub(crate) view_id: TextureViewId,
    pub(crate) format: TextureFormat,
    pub(crate) width_px: u32,
    pub(crate) height_px: u32,
    pub(crate) old_layout: TextureLayout,
    pub(crate) external_handle: Option<ExternalMemoryHandle>,
}

/// CPU 待機ゼロで `dotrs-video` 等へ GPU テクスチャを書き出す 3 面リングです。
pub struct GpuFrameExportRing {
    slots: [ExportSlot; GPU_FRAME_EXPORT_RING_SLOTS],
    next_slot: usize,
    dropped_frames_delta: u32,
    want_external_handles: bool,
}

impl Default for GpuFrameExportRing {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuFrameExportRing {
    /// 空の 3 面輸出リングを作成します（テクスチャは初回利用時に遅延確保）。
    pub const fn new() -> Self {
        Self {
            slots: [
                ExportSlot::empty(),
                ExportSlot::empty(),
                ExportSlot::empty(),
            ],
            next_slot: 0,
            dropped_frames_delta: 0,
            want_external_handles: false,
        }
    }

    /// 外部共有メモリハンドル（`ExternalMemoryHandle`）の自動エクスポートを試行するかを設定します。
    pub fn set_want_external_handles(&mut self, enable: bool) {
        self.want_external_handles = enable;
    }

    /// 未通知のドロップ枚数を取得し、内部カウンタを `0` へリセットします。
    pub fn take_dropped_frames_delta(&mut self) -> u32 {
        let d = self.dropped_frames_delta;
        self.dropped_frames_delta = 0;
        d
    }

    /// ノンブロッキングで空きスロットを予約します（全 3 面ビジー時は `None`＋ドロップ加算）。
    pub(crate) fn try_reserve_slot(
        &mut self,
        device: &Device,
        width_px: u32,
        height_px: u32,
        format: TextureFormat,
    ) -> GuiResult<Option<ReservedExportSlot>> {
        if width_px == 0 || height_px == 0 {
            return Ok(None);
        }
        let mut chosen = None;
        for step in 0..GPU_FRAME_EXPORT_RING_SLOTS {
            let idx = (self.next_slot.saturating_add(step)) % GPU_FRAME_EXPORT_RING_SLOTS;
            if self.slots.get(idx).is_some_and(|s| s.is_free(device)) {
                chosen = Some(idx);
                break;
            }
        }
        let Some(idx) = chosen else {
            self.dropped_frames_delta = self.dropped_frames_delta.saturating_add(1);
            return Ok(None);
        };
        let Some(slot) = self.slots.get_mut(idx) else {
            return Ok(None);
        };
        let (texture_id, view_id) = slot.ensure_texture(
            device,
            width_px,
            height_px,
            format,
            self.want_external_handles,
        )?;
        let old_layout = if slot.layout_initialized {
            TextureLayout::ShaderReadOnly
        } else {
            TextureLayout::Undefined
        };
        let external_handle = slot.external_handle;
        self.next_slot = (idx.saturating_add(1)) % GPU_FRAME_EXPORT_RING_SLOTS;
        Ok(Some(ReservedExportSlot {
            slot_index: idx,
            texture_id,
            view_id,
            format,
            width_px,
            height_px,
            old_layout,
            external_handle,
        }))
    }

    /// 同一 `CommandEncoder` 内に `TransferSrc` → 出力スロットへのコピーと `ShaderReadOnly` 遷移を記録します。
    pub(crate) fn record_copy_from_transfer_src(
        enc: &mut CommandEncoder,
        src_tex: TextureId,
        reserved: ReservedExportSlot,
    ) -> GuiResult<()> {
        enc.try_texture_barrier(&[TextureBarrier::new(
            reserved.texture_id,
            reserved.old_layout,
            TextureLayout::TransferDst,
        )])?;
        let region = TextureCopyRegion {
            src_mip_level: 0,
            src_base_array_layer: 0,
            src_offset: (0, 0, 0),
            dst_mip_level: 0,
            dst_base_array_layer: 0,
            dst_offset: (0, 0, 0),
            layer_count: 1,
            extent: (reserved.width_px, reserved.height_px, 1),
            aspect: TextureAspect::Auto,
        };
        enc.try_copy_texture_to_texture(src_tex, reserved.texture_id, &[region])?;
        enc.try_texture_barrier(&[TextureBarrier::new(
            reserved.texture_id,
            TextureLayout::TransferDst,
            TextureLayout::ShaderReadOnly,
        )])?;
        Ok(())
    }

    /// 提出完了直後の `SubmissionTicket` を記録し、`GpuFrameTap` へ即時通知します。
    pub(crate) fn finish_and_notify(
        &mut self,
        device: &Device,
        reserved: ReservedExportSlot,
        ticket: SubmissionTicket,
        mut info: FrameCaptureInfo,
        tap: &mut dyn GpuFrameTap,
    ) {
        if let Some(slot) = self.slots.get_mut(reserved.slot_index) {
            slot.last_ticket = Some(ticket);
            slot.layout_initialized = true;
        }
        info.dropped_frames_delta = info
            .dropped_frames_delta
            .saturating_add(self.take_dropped_frames_delta());
        let frame = ExportedGpuFrame {
            info,
            slot_index: reserved.slot_index as u32,
            texture_id: reserved.texture_id,
            texture_view_id: reserved.view_id,
            format: reserved.format,
            ticket,
            external_handle: reserved.external_handle,
        };
        tap.on_gpu_frame_submitted(device, &frame);
    }

    /// 確保済みの全スロット資源を安全に解放します。
    pub fn destroy_all(&mut self, device: &Device) {
        for slot in &mut self.slots {
            slot.destroy(device);
        }
        self.next_slot = 0;
        self.dropped_frames_delta = 0;
    }
}
