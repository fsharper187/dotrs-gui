use alloc::vec::Vec;

use dotrs_gpu::{
    BindGroupDescriptor, BindGroupEntry, BindGroupId, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindGroupLayoutId, BindingFlags, BindlessTableDescriptor,
    BindlessTableId, BufferTextureCopyRegion, DescriptorType, Device, SamplerDescriptor, SamplerId,
    ShaderStage, TextureDescriptor, TextureFormat, TextureId, TextureLayout, TextureUsage,
    TextureViewId, TransferBatch,
};

use crate::error::{GuiError, GuiErrorKind, GuiResult};
use crate::resources::{ImageData, ImageId, ResourceStore, StreamSlotId};

/// `GpuTextureTable` 初期化構成。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuTextureTableConfig {
    pub force_bind_group_fallback: bool,
    pub max_bindless_textures: u32,
}

impl Default for GpuTextureTableConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuTextureTableConfig {
    /// 既定構成（`Bindless` 自動利用・最大 1024 テクスチャ）を生成します。
    pub const fn new() -> Self {
        Self {
            force_bind_group_fallback: false,
            max_bindless_textures: 1024,
        }
    }

    /// 標準 `BindGroup` フォールバックモードを強制指定します（テスト用）。
    pub const fn with_force_bind_group_fallback(mut self, force: bool) -> Self {
        self.force_bind_group_fallback = force;
        self
    }

    /// Bindless 配列の最大テクスチャ数を指定します。
    pub const fn with_max_bindless_textures(mut self, max_textures: u32) -> Self {
        self.max_bindless_textures = max_textures;
        self
    }
}

/// テクスチャバインディングモード。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuTextureBindingMode {
    Bindless(BindlessTableId),
    BindGroups,
}

/// テクスチャ同期結果（バインディング参照情報と寸法）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedGpuTexture {
    pub tex_w: u32,
    pub tex_h: u32,
    /// `Bindless` モード時の配列スロット番号（`BindGroups` 時は `0`）。
    pub bindless_slot: u32,
    /// `BindGroups` モード時の `BindGroupId`（`Bindless` 時は `None`）。
    pub bind_group: Option<BindGroupId>,
}

struct ManagedTexture {
    texture: TextureId,
    view: TextureViewId,
    width: u32,
    height: u32,
    revision: u64,
    layout: TextureLayout,
    bindless_slot: Option<u32>,
    bg_nearest: Option<BindGroupId>,
    bg_linear: Option<BindGroupId>,
    shadow_pixels: Vec<u8>,
}

/// 静的画像・動的 `StreamSlot`・グリフアトラスのバインディングと部分転送を管理します。
pub struct GpuTextureTable {
    mode: GpuTextureBindingMode,
    media_bgl: BindGroupLayoutId,
    max_bindless_textures: u32,
    nearest_sampler: SamplerId,
    linear_sampler: SamplerId,
    atlas_slot: Option<u32>,
    atlas_bind_group: Option<BindGroupId>,
    images: Vec<(ImageId, ManagedTexture)>,
    streams: Vec<(StreamSlotId, ManagedTexture)>,
    stream_upload_regions: u32,
    stream_upload_bytes: usize,
}

impl GpuTextureTable {
    /// デバイス機能に応じて `BindlessTable` または標準 `BindGroup` モードで初期化します。
    pub fn try_create(
        device: &Device,
        config: GpuTextureTableConfig,
        atlas_view: TextureViewId,
    ) -> GuiResult<Self> {
        let caps = device.capabilities();
        let bindless_ok = !config.force_bind_group_fallback
            && caps.descriptor_indexing
            && caps.bindless.sampled_image_non_uniform_indexing
            && caps.bindless.max_sampled_images >= 2
            && caps.bindless.max_samplers >= 2;

        let nearest_sampler = device.try_create_sampler(&SamplerDescriptor::new_nearest())?;
        let linear_sampler = match device.try_create_sampler(&SamplerDescriptor::new_linear()) {
            Ok(s) => s,
            Err(e) => {
                let _ = device.try_destroy_sampler(nearest_sampler);
                return Err(e.into());
            }
        };

        let (mode, media_bgl, max_bindless_textures, atlas_slot, atlas_bind_group) = if bindless_ok
        {
            let max_tex = config
                .max_bindless_textures
                .min(caps.bindless.max_sampled_images)
                .max(2);
            let table_desc =
                BindlessTableDescriptor::new(max_tex, 2, 0, 0).with_stages(ShaderStage::FRAGMENT);
            let table_id = match device.try_create_bindless_table(&table_desc) {
                Ok(id) => id,
                Err(e) => {
                    let _ = device.try_destroy_sampler(linear_sampler);
                    let _ = device.try_destroy_sampler(nearest_sampler);
                    return Err(e.into());
                }
            };
            let layout = device.try_bindless_table_layout(table_id)?;
            device.try_update_bindless_sampler(table_id, 0, nearest_sampler)?;
            device.try_update_bindless_sampler(table_id, 1, linear_sampler)?;
            let slot = device.try_allocate_bindless_sampled_texture(
                table_id,
                atlas_view,
                TextureLayout::ShaderReadOnly,
            )?;
            (
                GpuTextureBindingMode::Bindless(table_id),
                layout,
                max_tex,
                Some(slot),
                None,
            )
        } else {
            let entries = [
                BindGroupLayoutEntry {
                    binding: 0,
                    descriptor_type: DescriptorType::SampledImage,
                    count: 1,
                    visibility: ShaderStage::FRAGMENT,
                    flags: BindingFlags::NONE,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    descriptor_type: DescriptorType::Sampler,
                    count: 1,
                    visibility: ShaderStage::FRAGMENT,
                    flags: BindingFlags::NONE,
                },
            ];
            let layout = match device
                .try_create_bind_group_layout(&BindGroupLayoutDescriptor { entries: &entries })
            {
                Ok(id) => id,
                Err(e) => {
                    let _ = device.try_destroy_sampler(linear_sampler);
                    let _ = device.try_destroy_sampler(nearest_sampler);
                    return Err(e.into());
                }
            };
            let atlas_bg = create_media_bind_group(device, layout, atlas_view, nearest_sampler)?;
            (
                GpuTextureBindingMode::BindGroups,
                layout,
                0,
                None,
                Some(atlas_bg),
            )
        };

        Ok(Self {
            mode,
            media_bgl,
            max_bindless_textures,
            nearest_sampler,
            linear_sampler,
            atlas_slot,
            atlas_bind_group,
            images: Vec::new(),
            streams: Vec::new(),
            stream_upload_regions: 0,
            stream_upload_bytes: 0,
        })
    }

    /// 現在のバインディングモードを返します。
    pub const fn binding_mode(&self) -> GpuTextureBindingMode {
        self.mode
    }

    /// `Bindless` モード稼働中かどうかを返します。
    pub const fn use_bindless(&self) -> bool {
        matches!(self.mode, GpuTextureBindingMode::Bindless(_))
    }

    /// Bindless 配列の確保済み上限テクスチャ数を返します。
    pub const fn max_bindless_textures(&self) -> u32 {
        self.max_bindless_textures
    }

    /// Set 1（メディア/グリフ用）の `BindGroupLayoutId` を返します。
    pub const fn media_bind_group_layout(&self) -> BindGroupLayoutId {
        self.media_bgl
    }

    /// グリフアトラスの Bindless スロット番号を返します（`BindGroups` 時は `0`）。
    pub const fn atlas_texture_slot(&self) -> u32 {
        match self.atlas_slot {
            Some(s) => s,
            None => 0,
        }
    }

    /// グリフアトラスの `BindGroupId` を返します（`Bindless` 時は `None`）。
    pub const fn atlas_bind_group(&self) -> Option<BindGroupId> {
        self.atlas_bind_group
    }

    /// フレーム開始時に `StreamSlot` 転送統計をリセットします。
    pub fn begin_frame_stats(&mut self) {
        self.stream_upload_regions = 0;
        self.stream_upload_bytes = 0;
    }

    /// 今フレームに積んだ `StreamSlot` 転送矩形件数を返します。
    pub const fn stream_upload_regions(&self) -> u32 {
        self.stream_upload_regions
    }

    /// 今フレームに積んだ `StreamSlot` 転送バイト総数を返します。
    pub const fn stream_upload_bytes(&self) -> usize {
        self.stream_upload_bytes
    }

    /// 静的画像 `ImageId` を VRAM と同期し、バインディング情報を返します。
    pub fn try_sync_image(
        &mut self,
        device: &Device,
        resources: &ResourceStore,
        id: ImageId,
        linear_filter: bool,
        transfers: &mut TransferBatch,
    ) -> GuiResult<Option<ResolvedGpuTexture>> {
        let Some(src) = resources.image(id) else {
            return Ok(None);
        };
        if let Some(idx) = self.images.iter().position(|(k, _)| *k == id) {
            let need_recreate = self
                .images
                .get(idx)
                .map(|(_, m)| m.width != src.width || m.height != src.height)
                .unwrap_or(false);
            if need_recreate {
                let (_, mut old) = self.images.swap_remove(idx);
                destroy_managed(device, self.mode, &mut old);
            } else {
                let mut entry = self.images.swap_remove(idx);
                let res = sync_existing_texture(
                    self.mode,
                    &mut entry.1,
                    src,
                    false,
                    linear_filter,
                    transfers,
                    &mut self.stream_upload_regions,
                    &mut self.stream_upload_bytes,
                );
                self.images.push(entry);
                return Ok(Some(res?));
            }
        }

        let managed = create_and_upload_texture(
            device,
            self.mode,
            self.media_bgl,
            self.nearest_sampler,
            self.linear_sampler,
            src,
            false,
            transfers,
        )?;
        let resolved = resolve_managed(&managed, linear_filter);
        self.images.push((id, managed));
        Ok(Some(resolved))
    }

    /// 動的 `StreamSlotId` を VRAM と同期（変更時は最小 Dirty 矩形のみ部分転送）します。
    pub fn try_sync_stream(
        &mut self,
        device: &Device,
        resources: &ResourceStore,
        id: StreamSlotId,
        linear_filter: bool,
        transfers: &mut TransferBatch,
    ) -> GuiResult<Option<ResolvedGpuTexture>> {
        let Some(src) = resources.stream(id) else {
            return Ok(None);
        };
        if let Some(idx) = self.streams.iter().position(|(k, _)| *k == id) {
            let need_recreate = self
                .streams
                .get(idx)
                .map(|(_, m)| m.width != src.width || m.height != src.height)
                .unwrap_or(false);
            if need_recreate {
                let (_, mut old) = self.streams.swap_remove(idx);
                destroy_managed(device, self.mode, &mut old);
            } else {
                let mut entry = self.streams.swap_remove(idx);
                let res = sync_existing_texture(
                    self.mode,
                    &mut entry.1,
                    src,
                    true,
                    linear_filter,
                    transfers,
                    &mut self.stream_upload_regions,
                    &mut self.stream_upload_bytes,
                );
                self.streams.push(entry);
                return Ok(Some(res?));
            }
        }

        let managed = create_and_upload_texture(
            device,
            self.mode,
            self.media_bgl,
            self.nearest_sampler,
            self.linear_sampler,
            src,
            true,
            transfers,
        )?;
        let full_bytes = src.pixels_bgra8_premul.len();
        self.stream_upload_regions = self.stream_upload_regions.saturating_add(1);
        self.stream_upload_bytes = self.stream_upload_bytes.saturating_add(full_bytes);
        let resolved = resolve_managed(&managed, linear_filter);
        self.streams.push((id, managed));
        Ok(Some(resolved))
    }

    /// 所有する全テクスチャ・ビュー・サンプラ・`BindlessTable` / `BindGroup` を破棄します。
    pub fn destroy(&mut self, device: &Device) {
        for (_, mut m) in self.images.drain(..) {
            destroy_managed(device, self.mode, &mut m);
        }
        for (_, mut m) in self.streams.drain(..) {
            destroy_managed(device, self.mode, &mut m);
        }
        if let Some(bg) = self.atlas_bind_group.take() {
            let _ = device.try_destroy_bind_group(bg);
        }
        match self.mode {
            GpuTextureBindingMode::Bindless(table_id) => {
                // try_destroy_bindless_table が内部 layout も遅延回収するため二重破棄しない。
                let _ = device.try_destroy_bindless_table(table_id);
            }
            GpuTextureBindingMode::BindGroups => {
                let _ = device.try_destroy_bind_group_layout(self.media_bgl);
            }
        }
        let _ = device.try_destroy_sampler(self.nearest_sampler);
        let _ = device.try_destroy_sampler(self.linear_sampler);
    }
}

#[allow(clippy::too_many_arguments)]
fn create_and_upload_texture(
    device: &Device,
    mode: GpuTextureBindingMode,
    media_bgl: BindGroupLayoutId,
    nearest_sampler: SamplerId,
    linear_sampler: SamplerId,
    src: &ImageData,
    keep_shadow: bool,
    transfers: &mut TransferBatch,
) -> GuiResult<ManagedTexture> {
    let desc = TextureDescriptor::new_2d(
        src.width,
        src.height,
        TextureFormat::Bgra8Unorm,
        TextureUsage::TEXTURE_BINDING.union(TextureUsage::COPY_DST),
    );
    let (texture, view) = device.try_create_texture_with_view(&desc)?;
    let region = BufferTextureCopyRegion::new_2d(src.width, src.height);
    if let Err(e) = transfers.try_write_texture(
        texture,
        region,
        TextureLayout::Undefined,
        TextureLayout::ShaderReadOnly,
        &src.pixels_bgra8_premul,
    ) {
        let _ = device.try_destroy_texture_view(view);
        let _ = device.try_destroy_texture(texture);
        return Err(e.into());
    }

    let (bindless_slot, bg_nearest, bg_linear) = match mode {
        GpuTextureBindingMode::Bindless(table_id) => {
            let slot = match device.try_allocate_bindless_sampled_texture(
                table_id,
                view,
                TextureLayout::ShaderReadOnly,
            ) {
                Ok(s) => s,
                Err(e) => {
                    let _ = device.try_destroy_texture_view(view);
                    let _ = device.try_destroy_texture(texture);
                    return Err(e.into());
                }
            };
            (Some(slot), None, None)
        }
        GpuTextureBindingMode::BindGroups => {
            let bg_n = create_media_bind_group(device, media_bgl, view, nearest_sampler)?;
            let bg_l = match create_media_bind_group(device, media_bgl, view, linear_sampler) {
                Ok(id) => id,
                Err(e) => {
                    let _ = device.try_destroy_bind_group(bg_n);
                    let _ = device.try_destroy_texture_view(view);
                    let _ = device.try_destroy_texture(texture);
                    return Err(e);
                }
            };
            (None, Some(bg_n), Some(bg_l))
        }
    };

    Ok(ManagedTexture {
        texture,
        view,
        width: src.width,
        height: src.height,
        revision: src.revision,
        layout: TextureLayout::ShaderReadOnly,
        bindless_slot,
        bg_nearest,
        bg_linear,
        shadow_pixels: if keep_shadow {
            src.pixels_bgra8_premul.clone()
        } else {
            Vec::new()
        },
    })
}

#[allow(clippy::too_many_arguments)]
fn sync_existing_texture(
    _mode: GpuTextureBindingMode,
    managed: &mut ManagedTexture,
    src: &ImageData,
    is_stream: bool,
    linear_filter: bool,
    transfers: &mut TransferBatch,
    stream_regions: &mut u32,
    stream_bytes: &mut usize,
) -> GuiResult<ResolvedGpuTexture> {
    if managed.revision != src.revision {
        if is_stream && managed.shadow_pixels.len() == src.pixels_bgra8_premul.len() {
            if let Some((dx, dy, dw, dh)) = compute_dirty_bounds_bgra8(
                &managed.shadow_pixels,
                &src.pixels_bgra8_premul,
                src.width,
                src.height,
            ) {
                let packed =
                    pack_subrect_bgra8(&src.pixels_bgra8_premul, src.width, dx, dy, dw, dh)?;
                let region = BufferTextureCopyRegion::new_2d(dw, dh).with_texture_offset(dx, dy, 0);
                transfers.try_write_texture(
                    managed.texture,
                    region,
                    managed.layout,
                    TextureLayout::ShaderReadOnly,
                    &packed,
                )?;
                *stream_regions = stream_regions.saturating_add(1);
                *stream_bytes = stream_bytes.saturating_add(packed.len());
                managed
                    .shadow_pixels
                    .copy_from_slice(&src.pixels_bgra8_premul);
            }
        } else {
            let region = BufferTextureCopyRegion::new_2d(src.width, src.height);
            transfers.try_write_texture(
                managed.texture,
                region,
                managed.layout,
                TextureLayout::ShaderReadOnly,
                &src.pixels_bgra8_premul,
            )?;
            if is_stream {
                *stream_regions = stream_regions.saturating_add(1);
                *stream_bytes = stream_bytes.saturating_add(src.pixels_bgra8_premul.len());
                managed
                    .shadow_pixels
                    .resize(src.pixels_bgra8_premul.len(), 0);
                managed
                    .shadow_pixels
                    .copy_from_slice(&src.pixels_bgra8_premul);
            }
        }
        managed.revision = src.revision;
    }
    Ok(resolve_managed(managed, linear_filter))
}

fn resolve_managed(managed: &ManagedTexture, linear_filter: bool) -> ResolvedGpuTexture {
    let bind_group = if linear_filter {
        managed.bg_linear
    } else {
        managed.bg_nearest
    };
    ResolvedGpuTexture {
        tex_w: managed.width,
        tex_h: managed.height,
        bindless_slot: match managed.bindless_slot {
            Some(s) => s,
            None => 0,
        },
        bind_group,
    }
}

fn create_media_bind_group(
    device: &Device,
    layout: BindGroupLayoutId,
    view: TextureViewId,
    sampler: SamplerId,
) -> GuiResult<BindGroupId> {
    let entries = [
        BindGroupEntry::SampledTexture {
            binding: 0,
            view,
            layout: TextureLayout::ShaderReadOnly,
        },
        BindGroupEntry::Sampler {
            binding: 1,
            sampler,
        },
    ];
    Ok(device.try_create_bind_group(&BindGroupDescriptor {
        layout,
        entries: &entries,
    })?)
}

fn destroy_managed(device: &Device, mode: GpuTextureBindingMode, m: &mut ManagedTexture) {
    if let (GpuTextureBindingMode::Bindless(table_id), Some(slot)) = (mode, m.bindless_slot.take())
    {
        let _ = device.try_clear_bindless_sampled_texture_slot(table_id, slot);
    }
    if let Some(bg) = m.bg_nearest.take() {
        let _ = device.try_destroy_bind_group(bg);
    }
    if let Some(bg) = m.bg_linear.take() {
        let _ = device.try_destroy_bind_group(bg);
    }
    let _ = device.try_destroy_texture_view(m.view);
    let _ = device.try_destroy_texture(m.texture);
    m.shadow_pixels.clear();
}

fn compute_dirty_bounds_bgra8(
    old_px: &[u8],
    new_px: &[u8],
    width: u32,
    height: u32,
) -> Option<(u32, u32, u32, u32)> {
    if width == 0 || height == 0 {
        return None;
    }
    let row_bytes = (width as usize).checked_mul(4)?;
    let mut min_x = width;
    let mut min_y = height;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut found = false;

    for (y, (old_row, new_row)) in old_px
        .chunks_exact(row_bytes)
        .zip(new_px.chunks_exact(row_bytes))
        .enumerate()
    {
        if old_row == new_row {
            continue;
        }
        let yu = y as u32;
        if yu < min_y {
            min_y = yu;
        }
        if yu > max_y {
            max_y = yu;
        }
        found = true;
        for (x, (op, np)) in old_row
            .chunks_exact(4)
            .zip(new_row.chunks_exact(4))
            .enumerate()
        {
            if op != np {
                let xu = x as u32;
                if xu < min_x {
                    min_x = xu;
                }
                if xu > max_x {
                    max_x = xu;
                }
            }
        }
    }
    if !found {
        return None;
    }
    Some((
        min_x,
        min_y,
        max_x.saturating_sub(min_x).saturating_add(1),
        max_y.saturating_sub(min_y).saturating_add(1),
    ))
}

fn pack_subrect_bgra8(
    src: &[u8],
    src_w: u32,
    dx: u32,
    dy: u32,
    dw: u32,
    dh: u32,
) -> GuiResult<Vec<u8>> {
    let src_stride = (src_w as usize).checked_mul(4).ok_or_else(|| {
        GuiError::from_static(
            GuiErrorKind::InvalidDimension,
            "StreamSlot 行ストライド計算がオーバーフローしました。",
        )
    })?;
    let copy_row = (dw as usize).checked_mul(4).ok_or_else(|| {
        GuiError::from_static(
            GuiErrorKind::InvalidDimension,
            "StreamSlot 部分矩形行長計算がオーバーフローしました。",
        )
    })?;
    let total = copy_row.checked_mul(dh as usize).ok_or_else(|| {
        GuiError::from_static(
            GuiErrorKind::InvalidDimension,
            "StreamSlot 部分矩形サイズ計算がオーバーフローしました。",
        )
    })?;
    let x_off = (dx as usize).checked_mul(4).ok_or_else(|| {
        GuiError::from_static(
            GuiErrorKind::InvalidDimension,
            "StreamSlot X オフセット計算がオーバーフローしました。",
        )
    })?;

    let mut out = Vec::with_capacity(total);
    for r in 0..(dh as usize) {
        let start = (dy as usize)
            .saturating_add(r)
            .saturating_mul(src_stride)
            .saturating_add(x_off);
        let end = start.saturating_add(copy_row);
        let row = src.get(start..end).ok_or_else(|| {
            GuiError::from_static(
                GuiErrorKind::TruncatedData,
                "StreamSlot 部分矩形コピーでバッファ境界外を検出しました。",
            )
        })?;
        out.extend_from_slice(row);
    }
    Ok(out)
}
