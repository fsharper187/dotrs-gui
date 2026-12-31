//! `DisplayList` を Early-Z 2 パス描画レコード列・連長圧縮ランへ変換するバッチャ。

use alloc::vec::Vec;

use dotrs_gpu::{BindGroupId, Device, TransferBatch};

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::dl_codec::DisplayList;
use crate::dl_types::{DecodedCommand, DlClipRect};
use crate::error::{GuiError, GuiErrorKind, GuiResult};
use crate::resources::ResourceStore;

use super::batcher_media::{
    GlyphRunOutcome, axis_aligned_line_rect, emit_border_rect_parts, emit_opaque_for_command,
    inset_rect, line_aa_bounds, triangle_bounds,
};
use super::glyph_atlas::GpuGlyphAtlas;
use super::shader_abi::{GpuDrawRecord, MAX_EARLY_Z_ORDER};
use super::texture_table::GpuTextureTable;

/// 第 2 パス（半透明・AA・メディア・グリフ）で使用する PSO 種別。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pass2PsoKind {
    TranslucentPrim,
    TexturedQuad,
    GlyphR8,
    GlyphSubpixel,
}

/// 第 2 パスの同一 PSO・同一バインディングで結合された連続描画ラン。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pass2DrawRun {
    pub pso_kind: Pass2PsoKind,
    pub bind_group: Option<BindGroupId>,
    pub record_offset: u32,
    pub instance_count: u32,
}

/// 第 2 パスセグメント分割時の再開カーソル。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct BatchCursor {
    pub cmd_idx: usize,
    pub glyph_sub_idx: usize,
}

/// 第 2 パス 1 セグメント分のコンパイル結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchSegmentResult {
    Complete,
    PartialFlushNeeded { resume_cursor: BatchCursor },
}

/// フレーム全体の第 1 パス（手前→奥逆順）および再利用バッファ群。
#[derive(Clone, Debug, Default)]
pub struct FrameBatchState {
    /// 第 1 パス：完全不透明要素（構築後に `.reverse()` して手前→奥の順で格納）。
    pub opaque_records: Vec<GpuDrawRecord>,
    /// 第 2 パス：現在セグメント分のレコード（奥→手前の順）。
    pub translucent_records: Vec<GpuDrawRecord>,
    /// 第 2 パス：連長圧縮された描画ラン。
    pub pass2_runs: Vec<Pass2DrawRun>,
    /// 各コマンドに割り当てられた論理 `order`（未割当・不可視コマンドは `u32::MAX`）。
    cmd_orders: Vec<u32>,
    /// 現在セグメントで消費された `Subpixel` グリフ有無。
    pub used_subpixel_glyph: bool,
    /// `StorageBuffer` 転送用の再利用バイトバッファ。
    pub upload_bytes: Vec<u8>,
}

const INVALID_ORDER: u32 = u32::MAX;

impl FrameBatchState {
    /// 空の再利用バッチ状態を構築します。
    pub const fn new() -> Self {
        Self {
            opaque_records: Vec::new(),
            translucent_records: Vec::new(),
            pass2_runs: Vec::new(),
            cmd_orders: Vec::new(),
            used_subpixel_glyph: false,
            upload_bytes: Vec::new(),
        }
    }

    /// フレーム全体の第 1 パス（完全不透明要素）を構築し、手前→奥へ逆順整列します。
    pub fn try_build_opaque_pass(
        &mut self,
        dl: &DisplayList,
        target_width: u32,
        target_height: u32,
    ) -> GuiResult<()> {
        self.opaque_records.clear();
        self.translucent_records.clear();
        self.pass2_runs.clear();
        self.cmd_orders.clear();
        self.used_subpixel_glyph = false;

        let commands = dl.commands();
        let clips = dl.clips();
        let screen_rect = RectPx::new(0, 0, target_width, target_height);
        self.cmd_orders.reserve(commands.len());

        let mut next_order = 0u32;
        for cmd in commands {
            let decoded = cmd.try_decode()?;
            let Some(eff_clip) = resolve_effective_clip(clips, cmd.clip_index(), screen_rect)?
            else {
                self.cmd_orders.push(INVALID_ORDER);
                continue;
            };
            let order = next_order.min(MAX_EARLY_Z_ORDER);
            self.cmd_orders.push(order);
            if next_order < MAX_EARLY_Z_ORDER {
                next_order = next_order.saturating_add(1);
            }
            emit_opaque_for_command(&mut self.opaque_records, decoded, eff_clip, order);
        }

        // Early-Z 効果最大化のため、完全不透明矩形群を手前→奥の逆順へ並べ替える。
        self.opaque_records.reverse();
        Ok(())
    }

    /// カーソル位置から第 2 パス 1 セグメントを構築します。
    #[allow(clippy::too_many_arguments)]
    pub fn try_build_pass2_segment(
        &mut self,
        device: &Device,
        dl: &DisplayList,
        resources: &ResourceStore,
        target_width: u32,
        target_height: u32,
        start_cursor: BatchCursor,
        glyph_atlas: &mut GpuGlyphAtlas,
        texture_table: &mut GpuTextureTable,
        transfers: &mut TransferBatch,
        subpixel_pso_available: bool,
    ) -> GuiResult<BatchSegmentResult> {
        self.translucent_records.clear();
        self.pass2_runs.clear();

        let commands = dl.commands();
        let clips = dl.clips();
        let screen_rect = RectPx::new(0, 0, target_width, target_height);
        let atlas_w = glyph_atlas.width();
        let atlas_h = glyph_atlas.height();
        let atlas_slot = texture_table.atlas_texture_slot();
        let atlas_bg = texture_table.atlas_bind_group();
        let mut emitted = 0u32;

        let mut cmd_idx = start_cursor.cmd_idx;
        let mut glyph_sub_idx = start_cursor.glyph_sub_idx;

        while let Some(cmd) = commands.get(cmd_idx) {
            let order = self
                .cmd_orders
                .get(cmd_idx)
                .copied()
                .unwrap_or(INVALID_ORDER);
            if order == INVALID_ORDER {
                cmd_idx = cmd_idx.saturating_add(1);
                glyph_sub_idx = 0;
                continue;
            }
            let Some(eff_clip) = resolve_effective_clip(clips, cmd.clip_index(), screen_rect)?
            else {
                cmd_idx = cmd_idx.saturating_add(1);
                glyph_sub_idx = 0;
                continue;
            };
            match cmd.try_decode()? {
                DecodedCommand::FillRect { fill, rect, .. } => {
                    if !fill.is_transparent()
                        && !fill.is_opaque()
                        && let Some(quad) = rect.intersect(&eff_clip)
                    {
                        self.push_pass2_record(
                            Pass2PsoKind::TranslucentPrim,
                            None,
                            GpuDrawRecord::solid_rect(quad, order, fill),
                        );
                        emitted = emitted.saturating_add(1);
                    }
                }
                DecodedCommand::BorderRect {
                    color,
                    rect,
                    thickness_px,
                    ..
                } => {
                    if !color.is_transparent() && !color.is_opaque() && thickness_px > 0 {
                        let count = emit_border_rect_parts(
                            rect,
                            thickness_px,
                            eff_clip,
                            order,
                            color,
                            |rec| {
                                self.push_pass2_record(Pass2PsoKind::TranslucentPrim, None, rec);
                            },
                        );
                        emitted = emitted.saturating_add(count);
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
                    emitted = emitted.saturating_add(self.emit_pass2_rounded_rect(
                        rect,
                        radius_px,
                        border_width_px,
                        fill,
                        border,
                        eff_clip,
                        order,
                    ));
                }
                DecodedCommand::DrawLine {
                    color,
                    p0,
                    p1,
                    thickness_px,
                    ..
                } => {
                    emitted = emitted.saturating_add(self.emit_pass2_line(
                        p0,
                        p1,
                        thickness_px,
                        color,
                        eff_clip,
                        order,
                    ));
                }
                DecodedCommand::FillTriangle {
                    fill, p0, p1, p2, ..
                } => {
                    if !fill.is_transparent()
                        && let Some(quad) = triangle_bounds(p0, p1, p2).intersect(&eff_clip)
                    {
                        self.push_pass2_record(
                            Pass2PsoKind::TranslucentPrim,
                            None,
                            GpuDrawRecord::triangle(quad, order, p0, p1, p2, fill),
                        );
                        emitted = emitted.saturating_add(1);
                    }
                }
                DecodedCommand::BlitImage {
                    flags,
                    tint,
                    dst,
                    image_id,
                    src_rect_offset_or_0,
                    ..
                } => {
                    emitted = emitted.saturating_add(self.emit_blit_image(
                        device,
                        dl,
                        resources,
                        texture_table,
                        transfers,
                        flags,
                        tint,
                        dst,
                        image_id,
                        src_rect_offset_or_0,
                        eff_clip,
                        order,
                    )?);
                }
                DecodedCommand::BlitStream {
                    flags,
                    tint,
                    dst,
                    stream_slot_id,
                    src_rect_offset_or_0,
                    ..
                } => {
                    emitted = emitted.saturating_add(self.emit_blit_stream(
                        device,
                        dl,
                        resources,
                        texture_table,
                        transfers,
                        flags,
                        tint,
                        dst,
                        stream_slot_id,
                        src_rect_offset_or_0,
                        eff_clip,
                        order,
                    )?);
                }
                DecodedCommand::DrawGlyphRun {
                    flags,
                    font_slot,
                    ppem_px,
                    payload_offset,
                    glyph_count,
                    ..
                } => match self.emit_glyph_run(
                    dl,
                    resources,
                    glyph_atlas,
                    atlas_w,
                    atlas_h,
                    atlas_slot,
                    atlas_bg,
                    subpixel_pso_available,
                    flags,
                    font_slot,
                    ppem_px,
                    payload_offset,
                    glyph_count,
                    eff_clip,
                    order,
                    cmd_idx,
                    glyph_sub_idx,
                    emitted,
                )? {
                    GlyphRunOutcome::Done(n) => emitted = emitted.saturating_add(n),
                    GlyphRunOutcome::FlushNeeded { resume_cursor } => {
                        return Ok(BatchSegmentResult::PartialFlushNeeded { resume_cursor });
                    }
                },
            }

            cmd_idx = cmd_idx.saturating_add(1);
            glyph_sub_idx = 0;
        }

        Ok(BatchSegmentResult::Complete)
    }

    /// 第 1 パス（`include_opaque == true` 時）と第 2 パスのレコード列を `upload_bytes` へパックします。
    pub fn pack_upload_bytes(&mut self, include_opaque: bool) -> (u32, u32) {
        self.upload_bytes.clear();
        let opaque_count = if include_opaque {
            self.opaque_records.len()
        } else {
            0
        };
        let total = opaque_count.saturating_add(self.translucent_records.len());
        self.upload_bytes.reserve(total.saturating_mul(64));
        if include_opaque {
            for rec in &self.opaque_records {
                rec.push_le_bytes(&mut self.upload_bytes);
            }
        }
        for rec in &self.translucent_records {
            rec.push_le_bytes(&mut self.upload_bytes);
        }
        (
            u32::try_from(opaque_count).unwrap_or(u32::MAX),
            u32::try_from(self.translucent_records.len()).unwrap_or(u32::MAX),
        )
    }

    pub(super) fn push_pass2_record(
        &mut self,
        pso_kind: Pass2PsoKind,
        bind_group: Option<BindGroupId>,
        record: GpuDrawRecord,
    ) {
        let idx = u32::try_from(self.translucent_records.len()).unwrap_or(u32::MAX);
        self.translucent_records.push(record);
        if let Some(last) = self.pass2_runs.last_mut()
            && last.pso_kind == pso_kind
            && last.bind_group == bind_group
        {
            last.instance_count = last.instance_count.saturating_add(1);
            return;
        }
        self.pass2_runs.push(Pass2DrawRun {
            pso_kind,
            bind_group,
            record_offset: idx,
            instance_count: 1,
        });
    }

    fn emit_pass2_line(
        &mut self,
        p0: PointPx,
        p1: PointPx,
        thickness_px: u32,
        color: ColorBgra8,
        eff_clip: RectPx,
        order: u32,
    ) -> u32 {
        if color.is_transparent() || thickness_px == 0 {
            return 0;
        }
        if let Some(axis_rect) = axis_aligned_line_rect(p0, p1, thickness_px) {
            if !color.is_opaque()
                && let Some(quad) = axis_rect.intersect(&eff_clip)
            {
                self.push_pass2_record(
                    Pass2PsoKind::TranslucentPrim,
                    None,
                    GpuDrawRecord::solid_rect(quad, order, color),
                );
                return 1;
            }
            return 0;
        }
        if let Some(quad) = line_aa_bounds(p0, p1, thickness_px).intersect(&eff_clip) {
            self.push_pass2_record(
                Pass2PsoKind::TranslucentPrim,
                None,
                GpuDrawRecord::thick_line(quad, order, p0, p1, thickness_px, color),
            );
            1
        } else {
            0
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_pass2_rounded_rect(
        &mut self,
        rect: RectPx,
        radius_px: u16,
        border_width_px: u16,
        fill: ColorBgra8,
        border: ColorBgra8,
        eff_clip: RectPx,
        order: u32,
    ) -> u32 {
        if rect.is_empty() {
            return 0;
        }
        let bw = (border_width_px as u32)
            .min(rect.width / 2)
            .min(rect.height / 2);
        if fill.is_transparent() && (bw == 0 || border.is_transparent()) {
            return 0;
        }
        let r = (radius_px as u32).min(rect.width / 2).min(rect.height / 2);
        if r == 0 {
            if fill.is_opaque() && (bw == 0 || border.is_opaque()) {
                return 0;
            }
            let mut count = 0u32;
            if bw == 0 {
                if !fill.is_transparent()
                    && let Some(quad) = rect.intersect(&eff_clip)
                {
                    self.push_pass2_record(
                        Pass2PsoKind::TranslucentPrim,
                        None,
                        GpuDrawRecord::solid_rect(quad, order, fill),
                    );
                    count = count.saturating_add(1);
                }
            } else {
                if !border.is_transparent() {
                    count = count.saturating_add(emit_border_rect_parts(
                        rect,
                        bw,
                        eff_clip,
                        order,
                        border,
                        |rec| {
                            self.push_pass2_record(Pass2PsoKind::TranslucentPrim, None, rec);
                        },
                    ));
                }
                if !fill.is_transparent()
                    && let Some(inner) = inset_rect(rect, bw)
                    && let Some(quad) = inner.intersect(&eff_clip)
                {
                    self.push_pass2_record(
                        Pass2PsoKind::TranslucentPrim,
                        None,
                        GpuDrawRecord::solid_rect(quad, order, fill),
                    );
                    count = count.saturating_add(1);
                }
            }
            return count;
        }
        if let Some(quad) = rect.intersect(&eff_clip) {
            self.push_pass2_record(
                Pass2PsoKind::TranslucentPrim,
                None,
                GpuDrawRecord::rounded_rect(quad, rect, order, fill, border, r as u16, bw as u16),
            );
            1
        } else {
            0
        }
    }
}

fn resolve_effective_clip(
    clips: &[DlClipRect],
    clip_index: u16,
    screen_rect: RectPx,
) -> GuiResult<Option<RectPx>> {
    let clip = clips.get(clip_index as usize).ok_or_else(|| {
        GuiError::from_static(
            GuiErrorKind::InvalidClipIndex,
            "コマンドの clip_index が範囲外です。",
        )
    })?;
    Ok(clip.to_rect_px().intersect(&screen_rect))
}
