use alloc::vec::Vec;

use dotrs::System::IO::Hashing::XxHash64;
use dotrs_font::{RasterBuffer, RasterScratch, Tier0Font, WidthProfile};
use dotrs_gui_pal::{DirtyRectPx, GuiPal, PalWindowId};

use crate::color::{ColorBgra8, RectPx};
use crate::cpu_prim::{
    FramebufView, draw_blit, draw_border_rect, draw_fill_rect, draw_fill_triangle, draw_glyph_run,
    draw_line, draw_rounded_rect,
};
use crate::dl_codec::DisplayList;
use crate::dl_types::{CMD_FLAG_LINEAR_FILTER, DecodedCommand};
use crate::error::{GuiError, GuiErrorKind, GuiResult};
use crate::resources::{FontSlotId, ImageId, ResourceStore, StreamSlotId};

/// CPU Dirty Tile の一辺サイズ（px）。
pub const CPU_TILE_SIZE_PX: u32 = 64;

const TILE_HASH_SEED: u64 = 0xD601_0100_0000_0001;
const INVALID_TILE_HASH_SENTINEL: u64 = 0;

/// 1 フレーム分の `CpuBackend` 描画統計。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct CpuRenderStats {
    pub total_tiles: u32,
    pub dirty_tiles: u32,
    pub dirty_rect_count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TileRun {
    tx_start: u32,
    tx_end: u32,
    ty_start: u32,
    ty_end: u32,
}

/// 64×64 Dirty Tile 差分ラスタライズ対応の FPU ゼロ CPU バックエンド。
pub struct CpuBackend {
    width: u32,
    height: u32,
    stride_bytes: u32,
    tiles_x: u32,
    tiles_y: u32,
    framebuffer: Vec<u8>,
    prev_tile_hashes: Vec<u64>,
    prev_tile_valid: Vec<u8>,
    curr_tile_hashes: Vec<u64>,
    tile_buckets: Vec<Vec<u32>>,
    dirty_tile_flags: Vec<u8>,
    dirty_rects: Vec<DirtyRectPx>,
    force_full: bool,
    tier0: Tier0Font,
    raster_scratch: RasterScratch,
    raster_buf: RasterBuffer,
}

impl Default for CpuBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl CpuBackend {
    /// 空の `CpuBackend` を生成します。
    pub fn new() -> Self {
        Self {
            width: 0,
            height: 0,
            stride_bytes: 0,
            tiles_x: 0,
            tiles_y: 0,
            framebuffer: Vec::new(),
            prev_tile_hashes: Vec::new(),
            prev_tile_valid: Vec::new(),
            curr_tile_hashes: Vec::new(),
            tile_buckets: Vec::new(),
            dirty_tile_flags: Vec::new(),
            dirty_rects: Vec::new(),
            force_full: true,
            tier0: Tier0Font::with_width_profile(WidthProfile::MsGothicStrict),
            raster_scratch: RasterScratch::new(),
            raster_buf: RasterBuffer::new(),
        }
    }

    /// 次フレームで全タイルを強制再描画させます。
    pub fn force_full_invalidate(&mut self) {
        self.force_full = true;
    }

    /// 現在のターゲット幅（px）を返します。
    pub const fn width_px(&self) -> u32 {
        self.width
    }

    /// 現在のターゲット高さ（px）を返します。
    pub const fn height_px(&self) -> u32 {
        self.height
    }

    /// 現在のフレームバッファ行ストライド（バイト）を返します。
    pub const fn stride_bytes(&self) -> u32 {
        self.stride_bytes
    }

    /// 内部 Premultiplied BGRA8 フレームバッファへの参照を返します。
    pub fn framebuffer_bgra8(&self) -> &[u8] {
        &self.framebuffer
    }

    /// 直近フレームで結合された Dirty 矩形一覧を返します。
    pub fn dirty_rects(&self) -> &[DirtyRectPx] {
        &self.dirty_rects
    }

    /// `DisplayList` を差分ラスタライズし、統計情報を返します。
    pub fn try_render(
        &mut self,
        list: &DisplayList,
        resources: &ResourceStore,
    ) -> GuiResult<CpuRenderStats> {
        let header = list.header();
        let w = header.target_width_px;
        let h = header.target_height_px;
        if w == 0 || h == 0 {
            return Err(GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "CpuBackend のターゲット解像度は 1 以上である必要があります。",
            ));
        }

        self.ensure_buffers(w, h)?;
        let total_tiles = self.tiles_x.saturating_mul(self.tiles_y);
        let screen_rect = RectPx::new(0, 0, w, h);

        for bucket in &mut self.tile_buckets {
            bucket.clear();
        }
        self.dirty_tile_flags.fill(0);
        self.dirty_rects.clear();

        // コマンドを交差するタイルバケットへ登録
        let clips = list.clips();
        let commands = list.commands();
        for (cmd_idx, cmd) in commands.iter().enumerate() {
            let clip = match clips.get(cmd.clip_index() as usize) {
                Some(c) => c.to_rect_px(),
                None => {
                    return Err(GuiError::from_static(
                        GuiErrorKind::InvalidClipIndex,
                        "コマンドの clip_index が範囲外です。",
                    ));
                }
            };
            let unclipped = cmd.try_unclipped_bounds()?;
            let Some(eff_clip) = clip.intersect(&screen_rect) else {
                continue;
            };
            let Some(eff_bounds) = unclipped.intersect(&eff_clip) else {
                continue;
            };
            let tx0 = (eff_bounds.x as u32) / CPU_TILE_SIZE_PX;
            let ty0 = (eff_bounds.y as u32) / CPU_TILE_SIZE_PX;
            let tx1 = (eff_bounds.right().saturating_sub(1) as u32) / CPU_TILE_SIZE_PX;
            let ty1 = (eff_bounds.bottom().saturating_sub(1) as u32) / CPU_TILE_SIZE_PX;
            let tx1_c = tx1.min(self.tiles_x.saturating_sub(1));
            let ty1_c = ty1.min(self.tiles_y.saturating_sub(1));
            let Ok(idx_u32) = u32::try_from(cmd_idx) else {
                return Err(GuiError::from_static(
                    GuiErrorKind::QuotaExceeded,
                    "コマンド数が u32 上限を超過しました。",
                ));
            };
            for ty in ty0..=ty1_c {
                for tx in tx0..=tx1_c {
                    let tile_idx = (ty as usize)
                        .saturating_mul(self.tiles_x as usize)
                        .saturating_add(tx as usize);
                    if let Some(bucket) = self.tile_buckets.get_mut(tile_idx) {
                        bucket.push(idx_u32);
                    }
                }
            }
        }

        let clear_color = ColorBgra8::from_bytes(header.clear_bgra8);
        let mut dirty_tiles = 0u32;
        let force_all = self.force_full;
        self.force_full = false;

        for tile_idx in 0..(total_tiles as usize) {
            let bucket = match self.tile_buckets.get(tile_idx) {
                Some(b) => b.as_slice(),
                None => &[],
            };
            let digest = compute_tile_digest(list, resources, header.clear_bgra8, bucket)?;
            if let Some(curr) = self.curr_tile_hashes.get_mut(tile_idx) {
                *curr = digest;
            }
            let valid = self.prev_tile_valid.get(tile_idx).copied().unwrap_or(0) != 0;
            let prev = self
                .prev_tile_hashes
                .get(tile_idx)
                .copied()
                .unwrap_or(INVALID_TILE_HASH_SENTINEL);
            if !force_all && valid && prev == digest {
                continue;
            }

            dirty_tiles = dirty_tiles.saturating_add(1);
            if let Some(flag) = self.dirty_tile_flags.get_mut(tile_idx) {
                *flag = 1;
            }

            let tx = (tile_idx as u32) % self.tiles_x;
            let ty = (tile_idx as u32) / self.tiles_x;
            let tile_x = tx.saturating_mul(CPU_TILE_SIZE_PX);
            let tile_y = ty.saturating_mul(CPU_TILE_SIZE_PX);
            let tile_w = CPU_TILE_SIZE_PX.min(w.saturating_sub(tile_x));
            let tile_h = CPU_TILE_SIZE_PX.min(h.saturating_sub(tile_y));
            let tile_rect = RectPx::new(tile_x as i32, tile_y as i32, tile_w, tile_h);

            clear_tile_pixels(
                &mut self.framebuffer,
                self.stride_bytes,
                tile_x,
                tile_y,
                tile_w,
                tile_h,
                clear_color,
            );

            for &cmd_idx_u32 in bucket {
                let Some(cmd) = commands.get(cmd_idx_u32 as usize) else {
                    continue;
                };
                let Some(clip_entry) = clips.get(cmd.clip_index() as usize) else {
                    continue;
                };
                let Some(active_clip) = tile_rect.intersect(&clip_entry.to_rect_px()) else {
                    continue;
                };
                let mut fb = FramebufView {
                    pixels: &mut self.framebuffer,
                    width: self.width,
                    height: self.height,
                    stride_bytes: self.stride_bytes,
                };
                dispatch_command(
                    &mut fb,
                    active_clip,
                    cmd.try_decode()?,
                    list,
                    resources,
                    &self.tier0,
                    &mut self.raster_scratch,
                    &mut self.raster_buf,
                )?;
            }

            if let Some(prev_slot) = self.prev_tile_hashes.get_mut(tile_idx) {
                *prev_slot = digest;
            }
            if let Some(valid_slot) = self.prev_tile_valid.get_mut(tile_idx) {
                *valid_slot = 1;
            }
        }

        self.merge_dirty_rects();
        let dirty_rect_count = u32::try_from(self.dirty_rects.len()).unwrap_or(u32::MAX);
        Ok(CpuRenderStats {
            total_tiles,
            dirty_tiles,
            dirty_rect_count,
        })
    }

    /// 差分ラスタライズ後、Dirty 矩形が存在する場合のみ PAL へ Write-Only 転送します。
    pub fn try_present_to_pal(
        &mut self,
        pal: &mut GuiPal,
        window: PalWindowId,
        list: &DisplayList,
        resources: &ResourceStore,
    ) -> GuiResult<CpuRenderStats> {
        let stats = self.try_render(list, resources)?;
        if !self.dirty_rects.is_empty() {
            pal.try_present_dirty_rects(
                window,
                &self.framebuffer,
                self.width,
                self.height,
                self.stride_bytes,
                &self.dirty_rects,
            )?;
        }
        Ok(stats)
    }

    fn ensure_buffers(&mut self, width: u32, height: u32) -> GuiResult<()> {
        if self.width == width && self.height == height {
            return Ok(());
        }
        let stride = width.checked_mul(4).ok_or_else(|| {
            GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "フレームバッファ行ストライド計算がオーバーフローしました。",
            )
        })?;
        let fb_len = (stride as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| {
                GuiError::from_static(
                    GuiErrorKind::InvalidDimension,
                    "フレームバッファサイズ計算がオーバーフローしました。",
                )
            })?;
        let tiles_x = width.div_ceil(CPU_TILE_SIZE_PX);
        let tiles_y = height.div_ceil(CPU_TILE_SIZE_PX);
        let total_tiles = (tiles_x as usize)
            .checked_mul(tiles_y as usize)
            .ok_or_else(|| {
                GuiError::from_static(
                    GuiErrorKind::InvalidDimension,
                    "タイル総数計算がオーバーフローしました。",
                )
            })?;

        self.width = width;
        self.height = height;
        self.stride_bytes = stride;
        self.tiles_x = tiles_x;
        self.tiles_y = tiles_y;
        self.framebuffer.clear();
        self.framebuffer.resize(fb_len, 0);
        self.prev_tile_hashes.clear();
        self.prev_tile_hashes
            .resize(total_tiles, INVALID_TILE_HASH_SENTINEL);
        self.prev_tile_valid.clear();
        self.prev_tile_valid.resize(total_tiles, 0);
        self.curr_tile_hashes.clear();
        self.curr_tile_hashes
            .resize(total_tiles, INVALID_TILE_HASH_SENTINEL);
        self.dirty_tile_flags.clear();
        self.dirty_tile_flags.resize(total_tiles, 0);
        self.tile_buckets.clear();
        self.tile_buckets.resize_with(total_tiles, Vec::new);
        self.force_full = true;
        Ok(())
    }

    fn merge_dirty_rects(&mut self) {
        self.dirty_rects.clear();
        let mut active_runs: Vec<TileRun> = Vec::new();
        let mut next_runs: Vec<TileRun> = Vec::new();
        let mut finished_runs: Vec<TileRun> = Vec::new();

        for ty in 0..self.tiles_y {
            next_runs.clear();
            let mut tx = 0u32;
            while tx < self.tiles_x {
                let idx = (ty as usize)
                    .saturating_mul(self.tiles_x as usize)
                    .saturating_add(tx as usize);
                if self.dirty_tile_flags.get(idx).copied().unwrap_or(0) == 0 {
                    tx = tx.saturating_add(1);
                    continue;
                }
                let start = tx;
                while tx < self.tiles_x {
                    let i2 = (ty as usize)
                        .saturating_mul(self.tiles_x as usize)
                        .saturating_add(tx as usize);
                    if self.dirty_tile_flags.get(i2).copied().unwrap_or(0) == 0 {
                        break;
                    }
                    tx = tx.saturating_add(1);
                }
                let end = tx;

                // 前行で同一 X 範囲のランがあれば垂直方向へマージする
                let mut merged = false;
                for run in &mut active_runs {
                    if run.tx_start == start && run.tx_end == end && run.ty_end == ty {
                        run.ty_end = ty.saturating_add(1);
                        next_runs.push(*run);
                        run.ty_end = u32::MAX;
                        merged = true;
                        break;
                    }
                }
                if !merged {
                    next_runs.push(TileRun {
                        tx_start: start,
                        tx_end: end,
                        ty_start: ty,
                        ty_end: ty.saturating_add(1),
                    });
                }
            }

            for run in active_runs.drain(..) {
                if run.ty_end != u32::MAX {
                    finished_runs.push(run);
                }
            }
            core::mem::swap(&mut active_runs, &mut next_runs);
        }
        finished_runs.extend(active_runs);

        for run in finished_runs {
            let x = run.tx_start.saturating_mul(CPU_TILE_SIZE_PX);
            let y = run.ty_start.saturating_mul(CPU_TILE_SIZE_PX);
            let x1 = run.tx_end.saturating_mul(CPU_TILE_SIZE_PX).min(self.width);
            let y1 = run.ty_end.saturating_mul(CPU_TILE_SIZE_PX).min(self.height);
            if x1 > x && y1 > y {
                self.dirty_rects
                    .push(DirtyRectPx::new(x, y, x1 - x, y1 - y));
            }
        }
    }
}

fn compute_tile_digest(
    list: &DisplayList,
    resources: &ResourceStore,
    clear_bgra8: [u8; 4],
    bucket: &[u32],
) -> GuiResult<u64> {
    let mut hasher = XxHash64::with_seed(TILE_HASH_SEED);
    hasher.update(&clear_bgra8);
    let commands = list.commands();
    let clips = list.clips();

    for &cmd_idx_u32 in bucket {
        let Some(cmd) = commands.get(cmd_idx_u32 as usize) else {
            continue;
        };
        hasher.update(&cmd.to_le_bytes());
        if let Some(clip) = clips.get(cmd.clip_index() as usize) {
            hasher.update(&clip.to_le_bytes());
        }
        match cmd.try_decode()? {
            DecodedCommand::DrawGlyphRun {
                font_slot,
                payload_offset,
                glyph_count,
                ..
            } => {
                let glyphs = list.try_glyph_run_slice(payload_offset, glyph_count)?;
                for inst in glyphs {
                    hasher.update(&inst.to_le_bytes());
                }
                let font_rev = if font_slot == FontSlotId::TIER0.0 {
                    1u64
                } else {
                    match resources.font_entry(FontSlotId(font_slot)) {
                        Some((_, rev)) => rev,
                        None => 0u64,
                    }
                };
                hasher.update(&font_rev.to_le_bytes());
            }
            DecodedCommand::BlitImage {
                image_id,
                src_rect_offset_or_0,
                ..
            } => {
                if let Some(sr) = list.try_src_rect(src_rect_offset_or_0)? {
                    hasher.update(&sr.to_le_bytes());
                }
                let rev = match resources.image(ImageId(image_id)) {
                    Some(img) => img.revision,
                    None => 0u64,
                };
                hasher.update(&rev.to_le_bytes());
            }
            DecodedCommand::BlitStream {
                stream_slot_id,
                src_rect_offset_or_0,
                ..
            } => {
                if let Some(sr) = list.try_src_rect(src_rect_offset_or_0)? {
                    hasher.update(&sr.to_le_bytes());
                }
                let rev = match resources.stream(StreamSlotId(stream_slot_id)) {
                    Some(img) => img.revision,
                    None => 0u64,
                };
                hasher.update(&rev.to_le_bytes());
            }
            _ => {}
        }
    }
    Ok(hasher.finalize())
}

fn clear_tile_pixels(
    framebuffer: &mut [u8],
    stride_bytes: u32,
    tile_x: u32,
    tile_y: u32,
    tile_w: u32,
    tile_h: u32,
    color: ColorBgra8,
) {
    let encoded = color.to_bytes();
    let stride = stride_bytes as usize;
    let x0_off = (tile_x as usize).saturating_mul(4);
    let x1_off = (tile_x.saturating_add(tile_w) as usize).saturating_mul(4);
    for dy in 0..tile_h {
        let y = (tile_y.saturating_add(dy)) as usize;
        let row_off = y.saturating_mul(stride);
        if let Some(row) =
            framebuffer.get_mut(row_off.saturating_add(x0_off)..row_off.saturating_add(x1_off))
        {
            for slot in row.chunks_exact_mut(4) {
                slot.copy_from_slice(&encoded);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch_command(
    fb: &mut FramebufView<'_>,
    active_clip: RectPx,
    decoded: DecodedCommand,
    list: &DisplayList,
    resources: &ResourceStore,
    tier0: &Tier0Font,
    scratch: &mut RasterScratch,
    raster_buf: &mut RasterBuffer,
) -> GuiResult<()> {
    match decoded {
        DecodedCommand::FillRect { fill, rect, .. } => {
            draw_fill_rect(fb, active_clip, rect, fill);
        }
        DecodedCommand::BorderRect {
            color,
            rect,
            thickness_px,
            ..
        } => {
            draw_border_rect(fb, active_clip, rect, thickness_px, color);
        }
        DecodedCommand::RoundedRect {
            fill,
            rect,
            border,
            radius_px,
            border_width_px,
            ..
        } => {
            draw_rounded_rect(
                fb,
                active_clip,
                rect,
                radius_px,
                border_width_px,
                fill,
                border,
            );
        }
        DecodedCommand::DrawLine {
            color,
            p0,
            p1,
            thickness_px,
            ..
        } => {
            draw_line(fb, active_clip, p0, p1, thickness_px, color);
        }
        DecodedCommand::FillTriangle {
            fill, p0, p1, p2, ..
        } => {
            draw_fill_triangle(fb, active_clip, p0, p1, p2, fill);
        }
        DecodedCommand::DrawGlyphRun {
            font_slot,
            ppem_px,
            payload_offset,
            glyph_count,
            ..
        } => {
            let glyphs = list.try_glyph_run_slice(payload_offset, glyph_count)?;
            draw_glyph_run(
                fb,
                active_clip,
                font_slot,
                ppem_px,
                glyphs,
                resources,
                tier0,
                scratch,
                raster_buf,
            )?;
        }
        DecodedCommand::BlitImage {
            flags,
            tint,
            dst,
            image_id,
            src_rect_offset_or_0,
            ..
        } => {
            if let Some(img) = resources.image(ImageId(image_id)) {
                let src_rect = list.try_src_rect(src_rect_offset_or_0)?;
                let linear = (flags & CMD_FLAG_LINEAR_FILTER) != 0;
                draw_blit(
                    fb,
                    active_clip,
                    dst,
                    img.width,
                    img.height,
                    &img.pixels_bgra8_premul,
                    src_rect,
                    tint,
                    linear,
                );
            }
        }
        DecodedCommand::BlitStream {
            flags,
            tint,
            dst,
            stream_slot_id,
            src_rect_offset_or_0,
            ..
        } => {
            if let Some(img) = resources.stream(StreamSlotId(stream_slot_id)) {
                let src_rect = list.try_src_rect(src_rect_offset_or_0)?;
                let linear = (flags & CMD_FLAG_LINEAR_FILTER) != 0;
                draw_blit(
                    fb,
                    active_clip,
                    dst,
                    img.width,
                    img.height,
                    &img.pixels_bgra8_premul,
                    src_rect,
                    tint,
                    linear,
                );
            }
        }
    }
    Ok(())
}
