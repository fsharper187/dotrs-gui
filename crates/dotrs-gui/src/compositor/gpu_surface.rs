//! `dotrs_gpu::ExternalMemoryHandle` を用いたゼロコピー GPU サーフェス連携層です。

use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use dotrs_gpu::{
    BufferDescriptor, BufferId, BufferTextureCopyRegion, BufferUsage, CommandEncoder, Device,
    ExternalMemoryHandle, ExternalMemoryHandleKind, MemoryLocation, QueueRole, SubmissionTicket,
    TextureBarrier, TextureDescriptor, TextureFormat, TextureId, TextureLayout, TextureUsage,
    TextureViewDescriptor, TextureViewId, TransferBatch,
};

use crate::app::frame_tap::FrameCaptureInfo;
use crate::capture::{CaptureTriggerKind, CapturedFrame};
use crate::color::ColorBgra8;
use crate::dl_codec::DisplayList;
use crate::error::{GuiError, GuiErrorKind, GuiResult};
use crate::gpu::aligned_stride_bytes;
use crate::renderer::GuiRenderer;
use crate::resources::ResourceStore;

/// OS 条件分岐なしで動的試行する外部メモリハンドル種別の優先順位です。
pub const AUTO_EXTERNAL_HANDLE_KINDS: [ExternalMemoryHandleKind; 4] = [
    ExternalMemoryHandleKind::OpaqueWin32,
    ExternalMemoryHandleKind::OpaqueFd,
    ExternalMemoryHandleKind::DmaBuf,
    ExternalMemoryHandleKind::BareMetalShared,
];

const MAX_SURFACE_DIM_PX: u32 = 16_384;
const GPU_PRESENT_WAIT_NS: u64 = 5_000_000_000;
const GPU_READBACK_WAIT_NS: u64 = 1_000_000_000;

/// クライアント側でエクスポートした外部共有 GPU サーフェス記述子です。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompositorSurfaceExport {
    pub width_px: u32,
    pub height_px: u32,
    pub format: TextureFormat,
    pub usage: TextureUsage,
    pub handle_kind: ExternalMemoryHandleKind,
    pub external_handle: ExternalMemoryHandle,
    pub frame_seq: u64,
    pub pts_micros: u64,
}

/// クライアント側のエクスポート可能オフスクリーン描画ターゲットです。
pub struct CompositorGpuSurface {
    texture_id: TextureId,
    view_id: TextureViewId,
    depth_texture_id: TextureId,
    depth_view_id: TextureViewId,
    width_px: u32,
    height_px: u32,
    format: TextureFormat,
    usage: TextureUsage,
    handle_kind: ExternalMemoryHandleKind,
    layout_initialized: bool,
    frame_seq: u64,
}

impl CompositorGpuSurface {
    /// 指定した外部メモリハンドル種別でエクスポート可能サーフェスを作成します。
    pub fn try_create(
        device: &Device,
        width_px: u32,
        height_px: u32,
        handle_kind: ExternalMemoryHandleKind,
    ) -> GuiResult<Self> {
        validate_dims(width_px, height_px)?;
        let format = TextureFormat::Bgra8Unorm;
        let usage = TextureUsage::RENDER_ATTACHMENT
            .union(TextureUsage::COPY_SRC)
            .union(TextureUsage::COPY_DST)
            .union(TextureUsage::TEXTURE_BINDING);
        let color_desc =
            TextureDescriptor::new_2d(width_px, height_px, format, usage).with_dedicated(true);
        let texture_id = device.try_create_exportable_texture(&color_desc, handle_kind)?;
        let view_id = match device.try_create_texture_view(&TextureViewDescriptor::new(texture_id))
        {
            Ok(v) => v,
            Err(e) => {
                let _ = device.try_destroy_texture(texture_id);
                return Err(e.into());
            }
        };
        let depth_desc = TextureDescriptor::new_2d(
            width_px,
            height_px,
            TextureFormat::Depth32Float,
            TextureUsage::RENDER_ATTACHMENT,
        );
        let (depth_texture_id, depth_view_id) =
            match device.try_create_texture_with_view(&depth_desc) {
                Ok(pair) => pair,
                Err(e) => {
                    let _ = device.try_destroy_texture_view(view_id);
                    let _ = device.try_destroy_texture(texture_id);
                    return Err(e.into());
                }
            };
        Ok(Self {
            texture_id,
            view_id,
            depth_texture_id,
            depth_view_id,
            width_px,
            height_px,
            format,
            usage,
            handle_kind,
            layout_initialized: false,
            frame_seq: 0,
        })
    }

    /// `AUTO_EXTERNAL_HANDLE_KINDS` を先頭から順に動的試行してサーフェスを作成します。
    pub fn try_create_auto(device: &Device, width_px: u32, height_px: u32) -> GuiResult<Self> {
        let mut last_err = err_gpu("利用可能な外部メモリハンドル種別がありません。");
        for kind in AUTO_EXTERNAL_HANDLE_KINDS {
            match Self::try_create(device, width_px, height_px, kind) {
                Ok(surface) => return Ok(surface),
                Err(err) => last_err = err,
            }
        }
        Err(last_err)
    }

    pub const fn texture_id(&self) -> TextureId {
        self.texture_id
    }

    pub const fn view_id(&self) -> TextureViewId {
        self.view_id
    }

    pub const fn depth_view_id(&self) -> TextureViewId {
        self.depth_view_id
    }

    pub const fn dimensions_px(&self) -> (u32, u32) {
        (self.width_px, self.height_px)
    }

    pub const fn handle_kind(&self) -> ExternalMemoryHandleKind {
        self.handle_kind
    }

    pub const fn frame_seq(&self) -> u64 {
        self.frame_seq
    }

    /// BGRA8 ピクセル列を `TransferBatch` 経由でエクスポート可能テクスチャへ転送します。
    pub fn try_upload_bgra8_pixels(
        &mut self,
        device: &Device,
        stride_bytes: u32,
        pixels_bgra8: &[u8],
        pts_micros: u64,
    ) -> GuiResult<SubmissionTicket> {
        let _ = pts_micros;
        validate_upload_slice(self.width_px, self.height_px, stride_bytes, pixels_bgra8)?;
        let initial_layout = if self.layout_initialized {
            TextureLayout::ShaderReadOnly
        } else {
            TextureLayout::Undefined
        };
        let region = BufferTextureCopyRegion::new_2d(self.width_px, self.height_px)
            .with_bytes_per_row(stride_bytes);
        let mut batch = TransferBatch::new();
        batch.try_write_texture(
            self.texture_id,
            region,
            initial_layout,
            TextureLayout::ShaderReadOnly,
            pixels_bgra8,
        )?;
        let ticket = device.try_submit_transfer_batch(&batch, QueueRole::Unified, &[])?;
        self.layout_initialized = true;
        self.frame_seq = self.frame_seq.saturating_add(1);
        Ok(ticket)
    }

    /// `GuiRenderer` の GPU バックエンドを用いて非ブロッキングで `DisplayList` 描画を投入します。
    pub fn try_submit_display_list(
        &mut self,
        renderer: &mut GuiRenderer,
        resources: &ResourceStore,
        dl: &DisplayList,
        pts_micros: u64,
    ) -> GuiResult<SubmissionTicket> {
        let _ = pts_micros;
        let Some(gpu) = renderer.gpu.as_mut() else {
            return Err(err_gpu("GPU 無効または CPU 縮退中は外部サーフェス描画不可"));
        };
        let clear = ColorBgra8::from_bytes(dl.header().clear_bgra8);
        let ticket = gpu.try_render_to_external_target(
            self.width_px,
            self.height_px,
            self.format,
            self.texture_id,
            self.view_id,
            self.depth_texture_id,
            self.depth_view_id,
            TextureLayout::ShaderReadOnly,
            dl,
            resources,
            clear,
        )?;
        self.layout_initialized = true;
        self.frame_seq = self.frame_seq.saturating_add(1);
        Ok(ticket)
    }

    /// `GuiRenderer` の GPU バックエンドを用いて `DisplayList` をこのサーフェスへ描画します。
    pub fn try_present_display_list(
        &mut self,
        renderer: &mut GuiRenderer,
        resources: &ResourceStore,
        dl: &DisplayList,
        pts_micros: u64,
    ) -> GuiResult<()> {
        let ticket = self.try_submit_display_list(renderer, resources, dl, pts_micros)?;
        let Some(gpu) = renderer.gpu.as_ref() else {
            return Err(err_gpu("GPU 無効または CPU 縮退中は外部サーフェス描画不可"));
        };
        if !gpu.device().try_wait(ticket, GPU_PRESENT_WAIT_NS)? {
            return Err(err_gpu("外部サーフェス描画待機がタイムアウトしました。"));
        }
        Ok(())
    }

    /// 現在のサーフェスから外部共有メモリハンドルをエクスポートします。
    pub fn try_export(
        &self,
        device: &Device,
        pts_micros: u64,
    ) -> GuiResult<CompositorSurfaceExport> {
        let external_handle =
            device.try_export_texture_memory(self.texture_id, self.handle_kind)?;
        Ok(CompositorSurfaceExport {
            width_px: self.width_px,
            height_px: self.height_px,
            format: self.format,
            usage: self.usage,
            handle_kind: self.handle_kind,
            external_handle,
            frame_seq: self.frame_seq,
            pts_micros,
        })
    }

    /// 確保済みカラー・深度テクスチャおよびビューを安全に破棄します。
    pub fn try_destroy(self, device: &Device) -> GuiResult<()> {
        let mut first_err = None;
        keep_err(
            &mut first_err,
            device.try_destroy_texture_view(self.depth_view_id),
        );
        keep_err(
            &mut first_err,
            device.try_destroy_texture(self.depth_texture_id),
        );
        keep_err(
            &mut first_err,
            device.try_destroy_texture_view(self.view_id),
        );
        keep_err(&mut first_err, device.try_destroy_texture(self.texture_id));
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

/// コンポジタ側 `Device` へゼロコピー取り込みされた共有 GPU サーフェスです。
pub struct CompositorImportedSurface {
    texture_id: TextureId,
    view_id: TextureViewId,
    width_px: u32,
    height_px: u32,
    format: TextureFormat,
    frame_seq: u64,
    pts_micros: u64,
    layout_initialized: AtomicBool,
}

impl CompositorImportedSurface {
    /// エクスポート記述子を別 `Device` へゼロコピーインポートします。
    pub fn try_import(
        compositor_device: &Device,
        export: &CompositorSurfaceExport,
    ) -> GuiResult<Self> {
        export.external_handle.validate()?;
        validate_dims(export.width_px, export.height_px)?;
        let desc = TextureDescriptor::new_2d(
            export.width_px,
            export.height_px,
            export.format,
            export.usage,
        )
        .with_dedicated(true);
        let texture_id =
            compositor_device.try_import_external_texture(&desc, export.external_handle)?;
        let view_id = match compositor_device
            .try_create_texture_view(&TextureViewDescriptor::new(texture_id))
        {
            Ok(v) => v,
            Err(e) => {
                let _ = compositor_device.try_destroy_texture(texture_id);
                return Err(e.into());
            }
        };
        Ok(Self {
            texture_id,
            view_id,
            width_px: export.width_px,
            height_px: export.height_px,
            format: export.format,
            frame_seq: export.frame_seq,
            pts_micros: export.pts_micros,
            layout_initialized: AtomicBool::new(false),
        })
    }

    pub const fn texture_id(&self) -> TextureId {
        self.texture_id
    }

    pub const fn view_id(&self) -> TextureViewId {
        self.view_id
    }

    pub const fn dimensions_px(&self) -> (u32, u32) {
        (self.width_px, self.height_px)
    }

    pub const fn format(&self) -> TextureFormat {
        self.format
    }

    pub const fn frame_seq(&self) -> u64 {
        self.frame_seq
    }

    pub const fn pts_micros(&self) -> u64 {
        self.pts_micros
    }

    /// コンポジタ側 `Device` 上で内容を 256B 整列一時バッファ経由で読み出します。
    pub fn try_readback_captured_frame(
        &self,
        compositor_device: &Device,
        current_layout: TextureLayout,
    ) -> GuiResult<CapturedFrame> {
        let stride_bytes = aligned_stride_bytes(self.width_px).ok_or(GuiError::from_static(
            GuiErrorKind::InvalidDimension,
            "整列失敗",
        ))?;
        let byte_len = (stride_bytes as usize)
            .checked_mul(self.height_px as usize)
            .ok_or(GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "容量溢れ",
            ))?;
        let rb_desc = BufferDescriptor::new(
            byte_len as u64,
            BufferUsage::COPY_DST,
            MemoryLocation::GpuToCpu,
        );
        let rb_buf = compositor_device.try_create_buffer(&rb_desc)?;
        let res = self.read_to_vec(
            compositor_device,
            rb_buf,
            current_layout,
            stride_bytes,
            byte_len,
        );
        let _ = compositor_device.try_destroy_buffer(rb_buf);
        let info = FrameCaptureInfo {
            window_id: dotrs_gui_pal::PalWindowId::from_parts(0, 0),
            frame_seq: self.frame_seq,
            pts_micros: self.pts_micros,
            width_px: self.width_px,
            height_px: self.height_px,
            dirty_tile_count: 0,
            dropped_frames_delta: 0,
        };
        CapturedFrame::try_from_owned_strided_bgra8(
            info,
            stride_bytes,
            CaptureTriggerKind::OneShot,
            res?,
        )
    }

    /// インポート済みテクスチャとビューを安全に破棄します。
    pub fn try_destroy(self, compositor_device: &Device) -> GuiResult<()> {
        let mut first_err = None;
        keep_err(
            &mut first_err,
            compositor_device.try_destroy_texture_view(self.view_id),
        );
        keep_err(
            &mut first_err,
            compositor_device.try_destroy_texture(self.texture_id),
        );
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn read_to_vec(
        &self,
        dev: &Device,
        rb_buf: BufferId,
        current_layout: TextureLayout,
        stride_bytes: u32,
        byte_len: usize,
    ) -> GuiResult<Vec<u8>> {
        // インポート直後はコンポジタ側トラッカーが Undefined のため初回遷移を自動補正する。
        let old_layout = if self.layout_initialized.load(Ordering::Acquire) {
            current_layout
        } else {
            TextureLayout::Undefined
        };
        let mut enc = CommandEncoder::new();
        if old_layout != TextureLayout::TransferSrc {
            enc.try_texture_barrier(&[TextureBarrier::new(
                self.texture_id,
                old_layout,
                TextureLayout::TransferSrc,
            )])?;
        }
        let region = BufferTextureCopyRegion::new_2d(self.width_px, self.height_px)
            .with_bytes_per_row(stride_bytes);
        enc.try_copy_texture_to_buffer(self.texture_id, rb_buf, &[region])?;
        if !matches!(
            current_layout,
            TextureLayout::Undefined | TextureLayout::TransferSrc
        ) {
            enc.try_texture_barrier(&[TextureBarrier::new(
                self.texture_id,
                TextureLayout::TransferSrc,
                current_layout,
            )])?;
        }
        let ticket = dev.try_submit_on_queue(QueueRole::Unified, enc, &[])?;
        if !dev.try_wait(ticket, GPU_READBACK_WAIT_NS)? {
            return Err(err_gpu("コンポジタ Readback 待機がタイムアウトしました。"));
        }
        self.layout_initialized.store(true, Ordering::Release);
        let mut bytes = Vec::new();
        bytes.resize(byte_len, 0);
        dev.try_read_buffer(rb_buf, 0, &mut bytes)?;
        Ok(bytes)
    }
}

/// エクスポート済み外部メモリハンドルをリーク・二重クローズなしで安全に解放します。
pub fn try_release_export_handle(
    exporter_device: &Device,
    handle: ExternalMemoryHandle,
    consumed_by_import: bool,
) -> GuiResult<()> {
    match handle {
        ExternalMemoryHandle::Fd { .. } if consumed_by_import => Ok(()),
        _ => Ok(exporter_device.try_release_exported_external_handle(handle)?),
    }
}

fn validate_dims(w: u32, h: u32) -> GuiResult<()> {
    if w == 0 || h == 0 || w > MAX_SURFACE_DIM_PX || h > MAX_SURFACE_DIM_PX {
        return Err(GuiError::from_static(
            GuiErrorKind::InvalidDimension,
            "寸法範囲外",
        ));
    }
    Ok(())
}

fn validate_upload_slice(w: u32, h: u32, stride_bytes: u32, px: &[u8]) -> GuiResult<()> {
    let tight = (w as u64).checked_mul(4).ok_or(GuiError::from_static(
        GuiErrorKind::InvalidDimension,
        "行長溢れ",
    ))?;
    let stride = if stride_bytes == 0 {
        tight
    } else if (stride_bytes as u64) < tight || (stride_bytes & 3) != 0 {
        return Err(GuiError::from_static(
            GuiErrorKind::InvalidAlignment,
            "ストライド不正",
        ));
    } else {
        stride_bytes as u64
    };
    let req = (h.saturating_sub(1) as u64)
        .checked_mul(stride)
        .ok_or(GuiError::from_static(
            GuiErrorKind::InvalidDimension,
            "必要長溢れ",
        ))?
        .checked_add(tight)
        .ok_or(GuiError::from_static(
            GuiErrorKind::InvalidDimension,
            "必要長溢れ",
        ))?;
    if (px.len() as u64) < req {
        return Err(GuiError::from_static(
            GuiErrorKind::TruncatedData,
            "画素長不足",
        ));
    }
    Ok(())
}

fn keep_err(slot: &mut Option<GuiError>, res: dotrs_gpu::GpuResult<()>) {
    if slot.is_none()
        && let Err(e) = res
    {
        *slot = Some(e.into());
    }
}

const fn err_gpu(msg: &'static str) -> GuiError {
    GuiError::from_static(GuiErrorKind::GpuError, msg)
}
