use alloc::vec::Vec;

use dotrs_font::{
    AtlasAcquireOutcome, AtlasConfig, AtlasEntry, AtlasGlyphKey, AtlasPacker, AtlasPixelFormat,
    DfntFont, GlyphBitmapView, GlyphId, PixelFormat, RasterBuffer, RasterScratch, Tier0Font,
    WidthProfile, try_stage_padded_upload,
};
use dotrs_gpu::{
    BufferTextureCopyRegion, Device, TextureDescriptor, TextureFormat, TextureId, TextureLayout,
    TextureUsage, TextureViewId, TransferBatch,
};

use crate::error::GuiResult;
use crate::resources::{FontSlotId, ResourceStore};

/// `GpuGlyphAtlas` 初期化構成。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuGlyphAtlasConfig {
    pub width: u32,
    pub height: u32,
    pub allow_subpixel: bool,
}

impl Default for GpuGlyphAtlasConfig {
    fn default() -> Self {
        Self::new(1024, 1024)
    }
}

impl GpuGlyphAtlasConfig {
    /// 指定サイズの既定設定（`allow_subpixel = true`）を生成します。
    pub const fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            allow_subpixel: true,
        }
    }

    /// Dual-Source サブピクセルモード許可有無を設定します。
    pub const fn with_allow_subpixel(mut self, allow: bool) -> Self {
        self.allow_subpixel = allow;
        self
    }
}

/// アトラス上の配置結果（スクリーン描画オフセット含む）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlyphPlacement {
    pub content_x: u32,
    pub content_y: u32,
    pub content_w: u32,
    pub content_h: u32,
    pub bearing_x: i32,
    pub bearing_y: i32,
    pub is_subpixel: bool,
}

impl GlyphPlacement {
    /// 空白グリフ等、描画領域が空かどうかを返します。
    pub const fn is_empty(&self) -> bool {
        self.content_w == 0 || self.content_h == 0
    }
}

/// グリフ要求の結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlyphAcquireStatus {
    /// 配置確定（描画レコード発行可能）。
    Ready(GlyphPlacement),
    /// 現世代アトラス容量不足またはリビジョンキー枯渇（フラッシュ & `reset_next_generation` 後に再試行）。
    NeedFlushAndRetry,
}

struct PendingAtlasUpload {
    padded_x: u32,
    padded_y: u32,
    padded_w: u32,
    padded_h: u32,
    bytes: Vec<u8>,
}

struct FontKeyEntry {
    slot: FontSlotId,
    revision: u64,
    key_font_id: u16,
}

/// 1px ガター 0 クリア・Dual-Source/R8 自動切替・世代交代対応の GPU グリフアトラス。
pub struct GpuGlyphAtlas {
    packer: AtlasPacker,
    atlas_format: AtlasPixelFormat,
    gpu_format: TextureFormat,
    use_subpixel: bool,
    texture: TextureId,
    texture_view: TextureViewId,
    current_layout: TextureLayout,
    width: u32,
    height: u32,
    tier0: Tier0Font,
    scratch: RasterScratch,
    raster_buf: RasterBuffer,
    stage_scratch: Vec<u8>,
    pending_uploads: Vec<PendingAtlasUpload>,
    font_keys: Vec<FontKeyEntry>,
    next_font_key_id: u16,
    generation_resets: u32,
}

impl GpuGlyphAtlas {
    /// GPU テクスチャと `AtlasPacker` を初期化して `GpuGlyphAtlas` を構築します。
    pub fn try_create(device: &Device, config: GpuGlyphAtlasConfig) -> GuiResult<Self> {
        let packer =
            AtlasPacker::try_new(AtlasConfig::new(config.width, config.height).with_padding_px(1))?;
        let use_subpixel = config.allow_subpixel && device.capabilities().dual_source_blending;
        let (atlas_format, gpu_format) = if use_subpixel {
            (AtlasPixelFormat::Rgba8Unorm, TextureFormat::Rgba8Unorm)
        } else {
            (AtlasPixelFormat::R8Unorm, TextureFormat::R8Unorm)
        };
        let tex_desc = TextureDescriptor::new_2d(
            config.width,
            config.height,
            gpu_format,
            TextureUsage::TEXTURE_BINDING.union(TextureUsage::COPY_DST),
        );
        let (texture, texture_view) = device.try_create_texture_with_view(&tex_desc)?;

        Ok(Self {
            packer,
            atlas_format,
            gpu_format,
            use_subpixel,
            texture,
            texture_view,
            current_layout: TextureLayout::Undefined,
            width: config.width,
            height: config.height,
            tier0: Tier0Font::with_width_profile(WidthProfile::MsGothicStrict),
            scratch: RasterScratch::new(),
            raster_buf: RasterBuffer::new(),
            stage_scratch: Vec::new(),
            pending_uploads: Vec::new(),
            font_keys: Vec::new(),
            next_font_key_id: 1,
            generation_resets: 0,
        })
    }

    /// アトラスの GPU `TextureId` を返します。
    pub const fn texture(&self) -> TextureId {
        self.texture
    }

    /// アトラスの GPU `TextureViewId` を返します。
    pub const fn texture_view(&self) -> TextureViewId {
        self.texture_view
    }

    /// アトラス幅（ピクセル）を返します。
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// アトラス高さ（ピクセル）を返します。
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// GPU テクスチャフォーマットを返します。
    pub const fn gpu_format(&self) -> TextureFormat {
        self.gpu_format
    }

    /// Dual-Source サブピクセルモードが有効かを返します。
    pub const fn is_subpixel_enabled(&self) -> bool {
        self.use_subpixel
    }

    /// 現在のアトラス世代番号を返します。
    pub const fn generation(&self) -> u64 {
        self.packer.generation()
    }

    /// 累積の世代リセット回数を返します。
    pub const fn generation_resets(&self) -> u32 {
        self.generation_resets
    }

    /// 未フラッシュのステージング済みグリフアップロード件数を返します。
    pub fn pending_upload_count(&self) -> usize {
        self.pending_uploads.len()
    }

    /// 指定グリフを解決・アトラス確保し、必要なら 1px ガター 0 クリア転送をキューへ積みます。
    pub fn try_acquire_glyph(
        &mut self,
        resources: &ResourceStore,
        font_slot: FontSlotId,
        ppem_px: u16,
        glyph_id: u32,
        subpixel_requested: bool,
    ) -> GuiResult<GlyphAcquireStatus> {
        let want_subpixel =
            self.use_subpixel && subpixel_requested && font_slot != FontSlotId::TIER0;

        if font_slot == FontSlotId::TIER0 {
            let ch = char::from_u32(glyph_id).unwrap_or('\u{FFFD}');
            let view = self.tier0.resolve_char(ch);
            let key = AtlasGlyphKey::new(0, GlyphId(view.glyph_id.0), 16, self.atlas_format);
            return acquire_with_view(
                &mut self.packer,
                self.atlas_format,
                &mut self.stage_scratch,
                &mut self.pending_uploads,
                key,
                &view,
                false,
            );
        }

        let Some((dfnt_bytes, revision)) = resources.font_entry(font_slot) else {
            return Ok(GlyphAcquireStatus::Ready(empty_placement()));
        };
        let Some(key_font_id) = self.resolve_font_key_id(font_slot, revision) else {
            return Ok(GlyphAcquireStatus::NeedFlushAndRetry);
        };
        let pixel_fmt = if want_subpixel {
            PixelFormat::SubpixelRgb24
        } else {
            PixelFormat::Alpha8bpp
        };
        let dfnt = DfntFont::try_load(dfnt_bytes)?;
        let Some(resolved) = dfnt.try_resolve_glyph_bitmap(
            GlyphId(glyph_id),
            ppem_px,
            pixel_fmt,
            &mut self.scratch,
            &mut self.raster_buf,
        )?
        else {
            return Ok(GlyphAcquireStatus::Ready(empty_placement()));
        };
        let view = resolved.as_view();
        let phase = if want_subpixel { 1u8 } else { 0u8 };
        let key = AtlasGlyphKey::new(key_font_id, GlyphId(glyph_id), ppem_px, self.atlas_format)
            .with_subpixel_phase_q2(phase);
        acquire_with_view(
            &mut self.packer,
            self.atlas_format,
            &mut self.stage_scratch,
            &mut self.pending_uploads,
            key,
            view,
            want_subpixel,
        )
    }

    /// ステージング済みの全グリフアップロードを `TransferBatch` へ書き込みます。
    pub fn try_flush_uploads(
        &mut self,
        _device: &Device,
        transfers: &mut TransferBatch,
    ) -> GuiResult<u32> {
        let mut count = 0u32;
        for item in self.pending_uploads.drain(..) {
            if item.padded_w == 0 || item.padded_h == 0 || item.bytes.is_empty() {
                continue;
            }
            let region = BufferTextureCopyRegion::new_2d(item.padded_w, item.padded_h)
                .with_texture_offset(item.padded_x, item.padded_y, 0);
            transfers.try_write_texture(
                self.texture,
                region,
                self.current_layout,
                TextureLayout::ShaderReadOnly,
                &item.bytes,
            )?;
            self.current_layout = TextureLayout::ShaderReadOnly;
            count = count.saturating_add(1);
        }
        Ok(count)
    }

    /// アトラスを新規世代へリセットし、全領域を再利用可能にします。
    pub fn reset_next_generation(&mut self) -> u64 {
        let new_gen = self.packer.reset_next_generation();
        self.font_keys.clear();
        self.next_font_key_id = 1;
        self.pending_uploads.clear();
        self.generation_resets = self.generation_resets.saturating_add(1);
        new_gen
    }

    /// アトラス GPU テクスチャとビューを破棄します。
    pub fn destroy(&mut self, device: &Device) {
        self.pending_uploads.clear();
        let _ = device.try_destroy_texture_view(self.texture_view);
        let _ = device.try_destroy_texture(self.texture);
    }

    fn resolve_font_key_id(&mut self, slot: FontSlotId, revision: u64) -> Option<u16> {
        for entry in &self.font_keys {
            if entry.slot == slot && entry.revision == revision {
                return Some(entry.key_font_id);
            }
        }
        let id = self.next_font_key_id;
        if id == u16::MAX {
            return None;
        }
        self.next_font_key_id = self.next_font_key_id.saturating_add(1);
        self.font_keys.push(FontKeyEntry {
            slot,
            revision,
            key_font_id: id,
        });
        Some(id)
    }
}

fn acquire_with_view(
    packer: &mut AtlasPacker,
    atlas_format: AtlasPixelFormat,
    stage_scratch: &mut Vec<u8>,
    pending_uploads: &mut Vec<PendingAtlasUpload>,
    key: AtlasGlyphKey,
    view: &GlyphBitmapView<'_>,
    is_subpixel: bool,
) -> GuiResult<GlyphAcquireStatus> {
    let outcome = packer.try_acquire(key, view.width_px as u32, view.height_px as u32)?;
    match outcome {
        AtlasAcquireOutcome::Hit(entry) => Ok(GlyphAcquireStatus::Ready(placement_from_entry(
            &entry,
            view.bearing_x as i32,
            view.bearing_y as i32,
            is_subpixel,
        ))),
        AtlasAcquireOutcome::Allocated(entry) => {
            if !entry.is_empty_glyph() {
                let _bpr = try_stage_padded_upload(&entry, view, atlas_format, stage_scratch)?;
                if !stage_scratch.is_empty() {
                    pending_uploads.push(PendingAtlasUpload {
                        padded_x: entry.padded_rect.x,
                        padded_y: entry.padded_rect.y,
                        padded_w: entry.padded_rect.width,
                        padded_h: entry.padded_rect.height,
                        bytes: core::mem::take(stage_scratch),
                    });
                }
            }
            Ok(GlyphAcquireStatus::Ready(placement_from_entry(
                &entry,
                view.bearing_x as i32,
                view.bearing_y as i32,
                is_subpixel,
            )))
        }
        AtlasAcquireOutcome::Full { .. } => Ok(GlyphAcquireStatus::NeedFlushAndRetry),
    }
}

const fn placement_from_entry(
    entry: &AtlasEntry,
    bearing_x: i32,
    bearing_y: i32,
    is_subpixel: bool,
) -> GlyphPlacement {
    GlyphPlacement {
        content_x: entry.content_rect.x,
        content_y: entry.content_rect.y,
        content_w: entry.content_rect.width,
        content_h: entry.content_rect.height,
        bearing_x,
        bearing_y,
        is_subpixel,
    }
}

const fn empty_placement() -> GlyphPlacement {
    GlyphPlacement {
        content_x: 0,
        content_y: 0,
        content_w: 0,
        content_h: 0,
        bearing_x: 0,
        bearing_y: 0,
        is_subpixel: false,
    }
}
