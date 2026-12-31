//! `FrameBatchState` 内部の幾何・不透明分解・メディア系（`BlitImage` / `BlitStream` / `DrawGlyphRun`）補助。

use alloc::vec::Vec;

use dotrs_gpu::{BindGroupId, Device, TransferBatch};

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::dl_codec::DisplayList;
use crate::dl_types::{CMD_FLAG_LINEAR_FILTER, CMD_FLAG_SUBPIXEL_AA, DecodedCommand, DlSrcRect};
use crate::error::GuiResult;
use crate::resources::{FontSlotId, ImageId, ResourceStore, StreamSlotId};

use super::batcher::{BatchCursor, FrameBatchState, Pass2PsoKind};
use super::glyph_atlas::{GlyphAcquireStatus, GpuGlyphAtlas};
use super::shader_abi::{GpuDrawRecord, GpuSrcRegion};
use super::texture_table::GpuTextureTable;

pub(super) enum GlyphRunOutcome {
    Done(u32),
    FlushNeeded { resume_cursor: BatchCursor },
}

impl FrameBatchState {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_blit_image(
        &mut self,
        device: &Device,
        dl: &DisplayList,
        resources: &ResourceStore,
        texture_table: &mut GpuTextureTable,
        transfers: &mut TransferBatch,
        flags: u8,
        tint: ColorBgra8,
        dst: RectPx,
        image_id: u32,
        src_rect_offset_or_0: u32,
        eff_clip: RectPx,
        order: u32,
    ) -> GuiResult<u32> {
        if tint.is_transparent() {
            return Ok(0);
        }
        let Some(quad) = dst.intersect(&eff_clip) else {
            return Ok(0);
        };
        let linear = (flags & CMD_FLAG_LINEAR_FILTER) != 0;
        let src_opt = dl.try_src_rect(src_rect_offset_or_0)?;
        let Some(resolved) = texture_table.try_sync_image(
            device,
            resources,
            ImageId(image_id),
            linear,
            transfers,
        )?
        else {
            return Ok(0);
        };
        let Some(src) = clamp_src_region(src_opt, resolved.tex_w, resolved.tex_h) else {
            return Ok(0);
        };
        self.push_pass2_record(
            Pass2PsoKind::TexturedQuad,
            resolved.bind_group,
            GpuDrawRecord::textured_quad(
                quad,
                dst,
                order,
                tint,
                resolved.bindless_slot,
                src,
                linear,
            ),
        );
        Ok(1)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_blit_stream(
        &mut self,
        device: &Device,
        dl: &DisplayList,
        resources: &ResourceStore,
        texture_table: &mut GpuTextureTable,
        transfers: &mut TransferBatch,
        flags: u8,
        tint: ColorBgra8,
        dst: RectPx,
        stream_slot_id: u32,
        src_rect_offset_or_0: u32,
        eff_clip: RectPx,
        order: u32,
    ) -> GuiResult<u32> {
        if tint.is_transparent() {
            return Ok(0);
        }
        let Some(quad) = dst.intersect(&eff_clip) else {
            return Ok(0);
        };
        let linear = (flags & CMD_FLAG_LINEAR_FILTER) != 0;
        let src_opt = dl.try_src_rect(src_rect_offset_or_0)?;
        let Some(resolved) = texture_table.try_sync_stream(
            device,
            resources,
            StreamSlotId(stream_slot_id),
            linear,
            transfers,
        )?
        else {
            return Ok(0);
        };
        let Some(src) = clamp_src_region(src_opt, resolved.tex_w, resolved.tex_h) else {
            return Ok(0);
        };
        self.push_pass2_record(
            Pass2PsoKind::TexturedQuad,
            resolved.bind_group,
            GpuDrawRecord::textured_quad(
                quad,
                dst,
                order,
                tint,
                resolved.bindless_slot,
                src,
                linear,
            ),
        );
        Ok(1)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_glyph_run(
        &mut self,
        dl: &DisplayList,
        resources: &ResourceStore,
        glyph_atlas: &mut GpuGlyphAtlas,
        atlas_w: u32,
        atlas_h: u32,
        atlas_slot: u32,
        atlas_bg: Option<BindGroupId>,
        subpixel_pso_available: bool,
        flags: u8,
        font_slot: u16,
        ppem_px: u16,
        payload_offset: u32,
        glyph_count: u32,
        eff_clip: RectPx,
        order: u32,
        cmd_idx: usize,
        mut glyph_sub_idx: usize,
        prior_emitted: u32,
    ) -> GuiResult<GlyphRunOutcome> {
        let glyphs = dl.try_glyph_run_slice(payload_offset, glyph_count)?;
        let subpixel_req = (flags & CMD_FLAG_SUBPIXEL_AA) != 0;
        let mut emitted = 0u32;

        while let Some(inst) = glyphs.get(glyph_sub_idx) {
            let fg = ColorBgra8::from_bytes(inst.fg_bgra8);
            if fg.is_transparent() {
                glyph_sub_idx = glyph_sub_idx.saturating_add(1);
                continue;
            }
            let status = glyph_atlas.try_acquire_glyph(
                resources,
                FontSlotId(font_slot),
                ppem_px,
                inst.glyph_id,
                subpixel_req,
            )?;
            match status {
                GlyphAcquireStatus::NeedFlushAndRetry => {
                    let progressed = prior_emitted.saturating_add(emitted) > 0
                        || glyph_atlas.pending_upload_count() > 0;
                    if progressed {
                        return Ok(GlyphRunOutcome::FlushNeeded {
                            resume_cursor: BatchCursor {
                                cmd_idx,
                                glyph_sub_idx,
                            },
                        });
                    }
                    // 空のアトラスへ 1 文字も入らない場合は無限ループ防止のためスキップする。
                    glyph_sub_idx = glyph_sub_idx.saturating_add(1);
                }
                GlyphAcquireStatus::Ready(placement) => {
                    if !placement.is_empty()
                        && let (Some(gx), Some(gy)) = (
                            inst.x_px.checked_add(placement.bearing_x),
                            inst.baseline_y_px.checked_sub(placement.bearing_y),
                        )
                    {
                        let orig = RectPx::new(gx, gy, placement.content_w, placement.content_h);
                        if let Some(quad) = orig.intersect(&eff_clip) {
                            let src = GpuSrcRegion::from_u32(
                                placement.content_x,
                                placement.content_y,
                                placement.content_w,
                                placement.content_h,
                                atlas_w,
                                atlas_h,
                            );
                            let pso_kind = if placement.is_subpixel && subpixel_pso_available {
                                self.used_subpixel_glyph = true;
                                Pass2PsoKind::GlyphSubpixel
                            } else {
                                Pass2PsoKind::GlyphR8
                            };
                            self.push_pass2_record(
                                pso_kind,
                                atlas_bg,
                                GpuDrawRecord::glyph_mask(quad, orig, order, fg, atlas_slot, src),
                            );
                            emitted = emitted.saturating_add(1);
                        }
                    }
                    glyph_sub_idx = glyph_sub_idx.saturating_add(1);
                }
            }
        }
        Ok(GlyphRunOutcome::Done(emitted))
    }
}

pub(super) fn emit_opaque_for_command(
    out: &mut Vec<GpuDrawRecord>,
    decoded: DecodedCommand,
    eff_clip: RectPx,
    order: u32,
) {
    match decoded {
        DecodedCommand::FillRect { fill, rect, .. } => {
            if fill.is_opaque()
                && let Some(quad) = rect.intersect(&eff_clip)
            {
                out.push(GpuDrawRecord::solid_rect(quad, order, fill));
            }
        }
        DecodedCommand::BorderRect {
            color,
            rect,
            thickness_px,
            ..
        } => {
            if color.is_opaque() && thickness_px > 0 {
                let _ = emit_border_rect_parts(rect, thickness_px, eff_clip, order, color, |rec| {
                    out.push(rec);
                });
            }
        }
        DecodedCommand::RoundedRect {
            fill,
            rect,
            border,
            radius_px,
            border_width_px,
            ..
        } => {
            if rect.is_empty() {
                return;
            }
            let bw = (border_width_px as u32)
                .min(rect.width / 2)
                .min(rect.height / 2);
            if !(fill.is_opaque() && (bw == 0 || border.is_opaque())) {
                return;
            }
            let r = (radius_px as u32).min(rect.width / 2).min(rect.height / 2);
            if r == 0 {
                if bw == 0 {
                    if let Some(quad) = rect.intersect(&eff_clip) {
                        out.push(GpuDrawRecord::solid_rect(quad, order, fill));
                    }
                } else {
                    let _ = emit_border_rect_parts(rect, bw, eff_clip, order, border, |rec| {
                        out.push(rec);
                    });
                    if let Some(inner) = inset_rect(rect, bw)
                        && let Some(quad) = inner.intersect(&eff_clip)
                    {
                        out.push(GpuDrawRecord::solid_rect(quad, order, fill));
                    }
                }
            } else {
                // 内接する完全不透明コアのみ第 1 パスで深度＋色書き込みし、外周 AA は第 2 パス同一 order へ委ねる。
                let inset = r.max(bw).saturating_add(1);
                if let Some(inner) = inset_rect(rect, inset)
                    && let Some(quad) = inner.intersect(&eff_clip)
                {
                    out.push(GpuDrawRecord::solid_rect(quad, order, fill));
                }
            }
        }
        DecodedCommand::DrawLine {
            color,
            p0,
            p1,
            thickness_px,
            ..
        } => {
            if color.is_opaque()
                && thickness_px > 0
                && let Some(axis_rect) = axis_aligned_line_rect(p0, p1, thickness_px)
                && let Some(quad) = axis_rect.intersect(&eff_clip)
            {
                out.push(GpuDrawRecord::solid_rect(quad, order, color));
            }
        }
        _ => {}
    }
}

pub(super) fn emit_border_rect_parts<F: FnMut(GpuDrawRecord)>(
    rect: RectPx,
    thickness_px: u32,
    eff_clip: RectPx,
    order: u32,
    color: ColorBgra8,
    mut emit: F,
) -> u32 {
    if thickness_px == 0 || rect.is_empty() {
        return 0;
    }
    let double_t = thickness_px.saturating_mul(2);
    if rect.width <= double_t || rect.height <= double_t {
        if let Some(quad) = rect.intersect(&eff_clip) {
            emit(GpuDrawRecord::solid_rect(quad, order, color));
            return 1;
        }
        return 0;
    }
    let mut emitted = 0u32;
    let top = RectPx::new(rect.x, rect.y, rect.width, thickness_px);
    if let Some(quad) = top.intersect(&eff_clip) {
        emit(GpuDrawRecord::solid_rect(quad, order, color));
        emitted = emitted.saturating_add(1);
    }
    let inner_h = rect.height.saturating_sub(double_t);
    if let Ok(bot_off) = i32::try_from(rect.height.saturating_sub(thickness_px))
        && let Some(by) = rect.y.checked_add(bot_off)
    {
        let bot = RectPx::new(rect.x, by, rect.width, thickness_px);
        if let Some(quad) = bot.intersect(&eff_clip) {
            emit(GpuDrawRecord::solid_rect(quad, order, color));
            emitted = emitted.saturating_add(1);
        }
    }
    if let Ok(t_i32) = i32::try_from(thickness_px)
        && let Some(mid_y) = rect.y.checked_add(t_i32)
    {
        let left = RectPx::new(rect.x, mid_y, thickness_px, inner_h);
        if let Some(quad) = left.intersect(&eff_clip) {
            emit(GpuDrawRecord::solid_rect(quad, order, color));
            emitted = emitted.saturating_add(1);
        }
        if let Ok(rx_off) = i32::try_from(rect.width.saturating_sub(thickness_px))
            && let Some(rx) = rect.x.checked_add(rx_off)
        {
            let right = RectPx::new(rx, mid_y, thickness_px, inner_h);
            if let Some(quad) = right.intersect(&eff_clip) {
                emit(GpuDrawRecord::solid_rect(quad, order, color));
                emitted = emitted.saturating_add(1);
            }
        }
    }
    emitted
}

pub(super) fn inset_rect(rect: RectPx, inset: u32) -> Option<RectPx> {
    let double_in = inset.checked_mul(2)?;
    if rect.width <= double_in || rect.height <= double_in {
        return None;
    }
    let in_i32 = i32::try_from(inset).ok()?;
    let ix = rect.x.checked_add(in_i32)?;
    let iy = rect.y.checked_add(in_i32)?;
    Some(RectPx::new(
        ix,
        iy,
        rect.width.saturating_sub(double_in),
        rect.height.saturating_sub(double_in),
    ))
}

/// 水平・垂直 `DrawLine` を `cpu_prim.rs` と完全同一の軸平行矩形へ変換します。
pub(super) fn axis_aligned_line_rect(
    p0: PointPx,
    p1: PointPx,
    thickness_px: u32,
) -> Option<RectPx> {
    let half_lo = (thickness_px / 2) as i64;
    if p0.y == p1.y {
        let x0 = (p0.x as i64).min(p1.x as i64);
        let x1 = (p0.x as i64).max(p1.x as i64).saturating_add(1);
        let y0 = (p0.y as i64).saturating_sub(half_lo);
        return Some(RectPx::new(
            i32::try_from(x0).ok()?,
            i32::try_from(y0).ok()?,
            u32::try_from(x1.saturating_sub(x0)).ok()?,
            thickness_px,
        ));
    }
    if p0.x == p1.x {
        let y0 = (p0.y as i64).min(p1.y as i64);
        let y1 = (p0.y as i64).max(p1.y as i64).saturating_add(1);
        let x0 = (p0.x as i64).saturating_sub(half_lo);
        return Some(RectPx::new(
            i32::try_from(x0).ok()?,
            i32::try_from(y0).ok()?,
            thickness_px,
            u32::try_from(y1.saturating_sub(y0)).ok()?,
        ));
    }
    None
}

pub(super) fn line_aa_bounds(p0: PointPx, p1: PointPx, thickness_px: u32) -> RectPx {
    let pad = (thickness_px as i64) / 2 + 1;
    span_to_rect(
        (p0.x as i64).min(p1.x as i64).saturating_sub(pad),
        (p0.y as i64).min(p1.y as i64).saturating_sub(pad),
        (p0.x as i64).max(p1.x as i64).saturating_add(pad + 1),
        (p0.y as i64).max(p1.y as i64).saturating_add(pad + 1),
    )
}

pub(super) fn triangle_bounds(p0: PointPx, p1: PointPx, p2: PointPx) -> RectPx {
    span_to_rect(
        (p0.x as i64).min(p1.x as i64).min(p2.x as i64),
        (p0.y as i64).min(p1.y as i64).min(p2.y as i64),
        (p0.x as i64)
            .max(p1.x as i64)
            .max(p2.x as i64)
            .saturating_add(1),
        (p0.y as i64)
            .max(p1.y as i64)
            .max(p2.y as i64)
            .saturating_add(1),
    )
}

fn span_to_rect(x0: i64, y0: i64, x1: i64, y1: i64) -> RectPx {
    let cx0 = x0.clamp(i32::MIN as i64, i32::MAX as i64);
    let cy0 = y0.clamp(i32::MIN as i64, i32::MAX as i64);
    let cx1 = x1.clamp(cx0, i32::MAX as i64 + 1);
    let cy1 = y1.clamp(cy0, i32::MAX as i64 + 1);
    RectPx::new(
        cx0 as i32,
        cy0 as i32,
        (cx1 - cx0).clamp(0, u32::MAX as i64) as u32,
        (cy1 - cy0).clamp(0, u32::MAX as i64) as u32,
    )
}

fn clamp_src_region(src_rect: Option<DlSrcRect>, tex_w: u32, tex_h: u32) -> Option<GpuSrcRegion> {
    if tex_w == 0 || tex_h == 0 {
        return None;
    }
    let (sx, sy, sw, sh) = match src_rect {
        Some(sr) => {
            if sr.x >= tex_w || sr.y >= tex_h || sr.width == 0 || sr.height == 0 {
                return None;
            }
            let cw = sr.width.min(tex_w.saturating_sub(sr.x));
            let ch = sr.height.min(tex_h.saturating_sub(sr.y));
            if cw == 0 || ch == 0 {
                return None;
            }
            (sr.x, sr.y, cw, ch)
        }
        None => (0, 0, tex_w, tex_h),
    };
    Some(GpuSrcRegion::from_u32(sx, sy, sw, sh, tex_w, tex_h))
}
