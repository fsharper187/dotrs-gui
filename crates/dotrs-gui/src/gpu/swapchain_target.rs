//! 1 `Device` / N `Swapchain` 構成向けのウィンドウ描画ターゲットと状態機械。

use alloc::vec::Vec;

use dotrs_gpu::{
    AcquireOutcome, BufferDescriptor, BufferId, BufferUsage, Device, Instance, MemoryLocation,
    PresentMode, ReconfigureOutcome, SurfaceFormatPreference, SurfaceId, SwapchainDescriptor,
    SwapchainFrame, SwapchainId, TextureDescriptor, TextureFormat, TextureId, TextureUsage,
    TextureViewId,
};
use dotrs_gui_pal::RawSurfaceToken;

use crate::error::{GuiError, GuiErrorKind, GuiResult};
use crate::gpu_bridge::try_surface_descriptor_from_token;

/// Swapchain 状態機械のライフサイクル。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SwapchainLifecycle {
    Active,
    Minimized,
    NeedsReconfigure,
}

/// 1 ウィンドウの描画・Present 結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WindowPresentOutcome {
    Presented,
    PresentedSuboptimal,
    SkippedMinimized,
    SkippedOutOfDate,
    OffscreenOnly,
}

/// Depth 添付バッファ（`Depth32Float`）の保持構造体。
pub(crate) struct DepthAttachmentBuffer {
    pub(crate) texture: TextureId,
    pub(crate) view: TextureViewId,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

impl DepthAttachmentBuffer {
    pub(crate) fn try_create(device: &Device, width: u32, height: u32) -> GuiResult<Self> {
        let desc = TextureDescriptor::new_2d(
            width,
            height,
            TextureFormat::Depth32Float,
            TextureUsage::RENDER_ATTACHMENT,
        );
        let (texture, view) = device.try_create_texture_with_view(&desc)?;
        Ok(Self {
            texture,
            view,
            width,
            height,
        })
    }

    pub(crate) fn destroy(self, device: &Device) {
        let _ = device.try_destroy_texture_view(self.view);
        let _ = device.try_destroy_texture(self.texture);
    }
}

/// オフスクリーンカラー＋Depth ターゲット（`COPY_SRC` 常に有効）。
pub(crate) struct OffscreenTarget {
    pub(crate) color_texture: TextureId,
    pub(crate) color_view: TextureViewId,
    pub(crate) depth: DepthAttachmentBuffer,
    pub(crate) format: TextureFormat,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

impl OffscreenTarget {
    pub(crate) fn try_create(device: &Device, width: u32, height: u32) -> GuiResult<Self> {
        let format = TextureFormat::Bgra8Unorm;
        let color_desc = TextureDescriptor::new_2d(
            width,
            height,
            format,
            TextureUsage::RENDER_ATTACHMENT.union(TextureUsage::COPY_SRC),
        );
        let (color_texture, color_view) = device.try_create_texture_with_view(&color_desc)?;
        let depth = match DepthAttachmentBuffer::try_create(device, width, height) {
            Ok(d) => d,
            Err(e) => {
                let _ = device.try_destroy_texture_view(color_view);
                let _ = device.try_destroy_texture(color_texture);
                return Err(e);
            }
        };
        Ok(Self {
            color_texture,
            color_view,
            depth,
            format,
            width,
            height,
        })
    }

    pub(crate) fn destroy(self, device: &Device) {
        self.depth.destroy(device);
        let _ = device.try_destroy_texture_view(self.color_view);
        let _ = device.try_destroy_texture(self.color_texture);
    }
}

/// `GpuToCpu` Readback バッファ（容量不足時のみ拡張）。
pub(crate) struct ReadbackBuffer {
    pub(crate) buffer: BufferId,
    pub(crate) capacity_bytes: u64,
}

impl ReadbackBuffer {
    pub(crate) fn ensure_capacity(
        slot: &mut Option<Self>,
        device: &Device,
        needed_bytes: u64,
    ) -> GuiResult<BufferId> {
        let need = needed_bytes.max(16);
        if let Some(existing) = slot.as_ref()
            && existing.capacity_bytes >= need
        {
            return Ok(existing.buffer);
        }
        if let Some(old) = slot.take() {
            let _ = device.try_destroy_buffer(old.buffer);
        }
        let cap = need.next_power_of_two();
        let desc = BufferDescriptor::new(cap, BufferUsage::COPY_DST, MemoryLocation::GpuToCpu);
        let buffer = device.try_create_buffer(&desc)?;
        *slot = Some(Self {
            buffer,
            capacity_bytes: cap,
        });
        Ok(buffer)
    }

    pub(crate) fn destroy(self, device: &Device) {
        let _ = device.try_destroy_buffer(self.buffer);
    }
}

/// 1 つの `PalWindowId` に対応する Swapchain・Depth・状態機械。
pub(crate) struct WindowSwapchainTarget {
    surface_id: SurfaceId,
    swapchain_id: SwapchainId,
    lifecycle: SwapchainLifecycle,
    width: u32,
    height: u32,
    format: TextureFormat,
    supports_direct_copy_src: bool,
    depth: Option<DepthAttachmentBuffer>,
    offscreen: Option<OffscreenTarget>,
    readback: Option<ReadbackBuffer>,
}

impl WindowSwapchainTarget {
    /// `RawSurfaceToken` からサーフェス・Swapchain・`Depth32Float` を生成します。
    pub(crate) fn try_create(
        instance: &Instance,
        device: &Device,
        token: RawSurfaceToken,
        width: u32,
        height: u32,
    ) -> GuiResult<Self> {
        if matches!(token, RawSurfaceToken::BareMetal { .. }) {
            return Err(GuiError::from_static(
                GuiErrorKind::GpuError,
                "BareMetal トークンは Vulkan Swapchain 非対応です。",
            ));
        }
        let surf_desc = try_surface_descriptor_from_token(token)?;
        let surface_id = instance.try_create_surface(&surf_desc)?;
        let caps = match device.try_surface_capabilities(surface_id) {
            Ok(c) => c,
            Err(e) => {
                let _ = instance.try_destroy_surface(surface_id);
                return Err(e.into());
            }
        };
        let supports_direct_copy_src = caps.supported_usage.contains(TextureUsage::COPY_SRC);

        let mut swp_desc = SwapchainDescriptor::new(surface_id, width, height)
            .with_format_preference(SurfaceFormatPreference::LinearPreferred)
            .with_present_mode(PresentMode::Fifo);
        if supports_direct_copy_src {
            swp_desc = swp_desc.with_extra_usage(TextureUsage::COPY_SRC);
        }
        let swapchain_id = match device.try_create_swapchain(&swp_desc) {
            Ok(id) => id,
            Err(e) => {
                let _ = instance.try_destroy_surface(surface_id);
                return Err(e.into());
            }
        };
        let (eff_w, eff_h) = device.try_swapchain_extent(swapchain_id).unwrap_or((0, 0));
        let format = device
            .try_swapchain_format(swapchain_id)
            .unwrap_or(TextureFormat::Bgra8Unorm);

        let (lifecycle, depth) = if eff_w == 0 || eff_h == 0 || width == 0 || height == 0 {
            (SwapchainLifecycle::Minimized, None)
        } else {
            let d = match DepthAttachmentBuffer::try_create(device, eff_w, eff_h) {
                Ok(d) => d,
                Err(e) => {
                    let _ = device.try_destroy_swapchain(swapchain_id);
                    let _ = instance.try_destroy_surface(surface_id);
                    return Err(e);
                }
            };
            (SwapchainLifecycle::Active, Some(d))
        };

        Ok(Self {
            surface_id,
            swapchain_id,
            lifecycle,
            width: eff_w,
            height: eff_h,
            format,
            supports_direct_copy_src,
            depth,
            offscreen: None,
            readback: None,
        })
    }

    pub(crate) const fn supports_direct_copy_src(&self) -> bool {
        self.supports_direct_copy_src
    }

    pub(crate) fn mark_needs_reconfigure(&mut self) {
        if self.lifecycle == SwapchainLifecycle::Active {
            self.lifecycle = SwapchainLifecycle::NeedsReconfigure;
        }
    }

    /// 要求寸法に合わせて Swapchain と `Depth32Float` を再構成します（`0x0` 最小化対応）。
    pub(crate) fn try_resize(
        &mut self,
        device: &Device,
        new_width: u32,
        new_height: u32,
    ) -> GuiResult<SwapchainLifecycle> {
        if new_width == 0 || new_height == 0 {
            match device.try_reconfigure_swapchain(self.swapchain_id, 0, 0)? {
                ReconfigureOutcome::Minimized => {
                    self.lifecycle = SwapchainLifecycle::Minimized;
                    self.width = 0;
                    self.height = 0;
                    if let Some(d) = self.depth.take() {
                        d.destroy(device);
                    }
                    return Ok(self.lifecycle);
                }
                ReconfigureOutcome::Ready {
                    width,
                    height,
                    format,
                } => {
                    self.width = width;
                    self.height = height;
                    self.format = format;
                    self.lifecycle = SwapchainLifecycle::Active;
                    self.ensure_depth(device, width, height)?;
                    return Ok(self.lifecycle);
                }
            }
        }

        let need_reconf = self.lifecycle != SwapchainLifecycle::Active
            || self.width != new_width
            || self.height != new_height;
        if !need_reconf {
            self.ensure_depth(device, self.width, self.height)?;
            return Ok(self.lifecycle);
        }

        match device.try_reconfigure_swapchain(self.swapchain_id, new_width, new_height)? {
            ReconfigureOutcome::Minimized => {
                self.lifecycle = SwapchainLifecycle::Minimized;
                self.width = 0;
                self.height = 0;
                if let Some(d) = self.depth.take() {
                    d.destroy(device);
                }
            }
            ReconfigureOutcome::Ready {
                width,
                height,
                format,
            } => {
                self.width = width;
                self.height = height;
                self.format = format;
                self.lifecycle = SwapchainLifecycle::Active;
                self.ensure_depth(device, width, height)?;
            }
        }
        Ok(self.lifecycle)
    }

    /// 必要なら再構成を 1 回だけ試行して次フレーム画像を取得します。
    pub(crate) fn try_acquire_frame(
        &mut self,
        device: &Device,
        req_width: u32,
        req_height: u32,
        timeout_ns: u64,
    ) -> GuiResult<AcquireOutcome> {
        let state = self.try_resize(device, req_width, req_height)?;
        if state == SwapchainLifecycle::Minimized {
            return Ok(AcquireOutcome::Minimized);
        }
        let first = device.try_acquire_next_frame(self.swapchain_id, timeout_ns)?;
        match first {
            AcquireOutcome::OutOfDate => {
                self.lifecycle = SwapchainLifecycle::NeedsReconfigure;
                let re = self.try_resize(device, req_width, req_height)?;
                if re == SwapchainLifecycle::Minimized {
                    return Ok(AcquireOutcome::Minimized);
                }
                Ok(device.try_acquire_next_frame(self.swapchain_id, timeout_ns)?)
            }
            AcquireOutcome::Acquired(frame) => {
                self.width = frame.width;
                self.height = frame.height;
                self.format = frame.format;
                self.ensure_depth(device, frame.width, frame.height)?;
                if frame.suboptimal {
                    self.lifecycle = SwapchainLifecycle::NeedsReconfigure;
                }
                Ok(AcquireOutcome::Acquired(frame))
            }
            other => Ok(other),
        }
    }

    pub(crate) fn depth_attachment_refs(&self) -> Option<(TextureId, TextureViewId)> {
        self.depth.as_ref().map(|d| (d.texture, d.view))
    }

    pub(crate) fn ensure_offscreen_for_readback(
        &mut self,
        device: &Device,
        width: u32,
        height: u32,
    ) -> GuiResult<&OffscreenTarget> {
        let need_new = match self.offscreen.as_ref() {
            Some(t) => t.width != width || t.height != height,
            None => true,
        };
        if need_new {
            if let Some(old) = self.offscreen.take() {
                old.destroy(device);
            }
            self.offscreen = Some(OffscreenTarget::try_create(device, width, height)?);
        }
        self.offscreen.as_ref().ok_or_else(|| {
            GuiError::from_static(
                GuiErrorKind::GpuError,
                "オフスクリーンターゲットの生成に失敗しました。",
            )
        })
    }

    pub(crate) fn ensure_readback_buffer(
        &mut self,
        device: &Device,
        byte_len: u64,
    ) -> GuiResult<BufferId> {
        ReadbackBuffer::ensure_capacity(&mut self.readback, device, byte_len)
    }

    /// 取得済みフレームから `GpuToCpu` バッファを BGRA8 Premultiplied 形式で読み出します。
    pub(crate) fn try_read_bgra8_from_buffer(
        &self,
        device: &Device,
        buffer: BufferId,
        width: u32,
        height: u32,
        src_format: TextureFormat,
        out_bgra8: &mut Vec<u8>,
    ) -> GuiResult<()> {
        read_buffer_as_bgra8(device, buffer, width, height, src_format, out_bgra8)
    }

    /// 厳格順序（子リソース → Swapchain → Surface）で破棄します。
    pub(crate) fn destroy(mut self, instance: &Instance, device: &Device) {
        if let Some(rb) = self.readback.take() {
            rb.destroy(device);
        }
        if let Some(os) = self.offscreen.take() {
            os.destroy(device);
        }
        if let Some(d) = self.depth.take() {
            d.destroy(device);
        }
        let _ = device.try_destroy_swapchain(self.swapchain_id);
        let _ = instance.try_destroy_surface(self.surface_id);
    }

    fn ensure_depth(&mut self, device: &Device, width: u32, height: u32) -> GuiResult<()> {
        if width == 0 || height == 0 {
            if let Some(d) = self.depth.take() {
                d.destroy(device);
            }
            return Ok(());
        }
        let need_new = match self.depth.as_ref() {
            Some(d) => d.width != width || d.height != height,
            None => true,
        };
        if need_new {
            if let Some(old) = self.depth.take() {
                old.destroy(device);
            }
            self.depth = Some(DepthAttachmentBuffer::try_create(device, width, height)?);
        }
        Ok(())
    }
}

/// フォーマット差を吸収し、`GpuToCpu` バッファから常に Premultiplied BGRA8 として読み出します。
pub(crate) fn read_buffer_as_bgra8(
    device: &Device,
    buffer: BufferId,
    width: u32,
    height: u32,
    src_format: TextureFormat,
    out_bgra8: &mut Vec<u8>,
) -> GuiResult<()> {
    let byte_len = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| {
            GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "リードバックバッファサイズがオーバーフローしました。",
            )
        })?;
    out_bgra8.clear();
    out_bgra8.resize(byte_len, 0);
    device.try_read_buffer(buffer, 0, out_bgra8)?;
    if matches!(
        src_format,
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb
    ) {
        for px in out_bgra8.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
    }
    Ok(())
}

/// `SwapchainFrame` が `Rgba8` 系だった場合の明示判定ヘルパ（将来拡張・診断用）。
#[inline]
pub const fn is_rgba_swapchain_format(fmt: TextureFormat) -> bool {
    matches!(
        fmt,
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb
    )
}

/// `SwapchainFrame` 参照保持用の小さな補助型。
pub(crate) fn frame_byte_len(frame: &SwapchainFrame) -> GuiResult<u64> {
    (frame.width as u64)
        .checked_mul(frame.height as u64)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| {
            GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "フレームバイト数がオーバーフローしました。",
            )
        })
}
