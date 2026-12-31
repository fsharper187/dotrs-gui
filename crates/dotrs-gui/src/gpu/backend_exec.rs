//! `GpuBackend` 内部のフレーム実行・Early-Z 2 パス記録・リードバック補助。

use alloc::vec::Vec;

use dotrs_gpu::{
    AcquireOutcome, BufferId, BufferTextureCopyRegion, ColorAttachment, CommandEncoder,
    DepthStencilAttachment, PresentOutcome, QueueRole, RenderArea, RenderPassDescriptor,
    ScissorRect, ShaderStage, SubmissionTicket, SwapchainFrame, TextureBarrier, TextureFormat,
    TextureId, TextureLayout, TextureViewId, TransferBatch, Viewport,
};

use crate::color::ColorBgra8;
use crate::dl_codec::DisplayList;
use crate::error::{GuiError, GuiErrorKind, GuiResult};
use crate::resources::ResourceStore;

use super::backend::{GpuBackend, GpuFrameStats, INITIAL_RECORD_BUF_BYTES, RecordStorage};
use super::batcher::{BatchCursor, BatchSegmentResult, Pass2PsoKind};
use super::pipeline_set::FormatPipelines;
use super::shader_abi::{GpuPushConstants, bgra8_to_clear_rgba_f32, f32_from_u32};
use super::swapchain_target::{
    OffscreenTarget, ReadbackBuffer, WindowPresentOutcome, WindowSwapchainTarget, frame_byte_len,
    read_buffer_as_bgra8,
};
use super::texture_table::GpuTextureBindingMode;

const GPU_WAIT_TIMEOUT_NS: u64 = 5_000_000_000;
const CLEAR_DEPTH_BITS: u32 = 0x3F80_0000; // 1.0f32

impl GpuBackend {
    pub(super) fn render_offscreen_inner(
        &mut self,
        width: u32,
        height: u32,
        dl: &DisplayList,
        resources: &ResourceStore,
        clear_bgra8: ColorBgra8,
        out_bgra8: &mut Vec<u8>,
    ) -> GuiResult<GpuFrameStats> {
        if width == 0 || height == 0 {
            return Err(GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "オフスクリーン描画の幅・高さは 1 以上である必要があります。",
            ));
        }
        let need_new = match self.offscreen.as_ref() {
            Some(t) => t.width != width || t.height != height,
            None => true,
        };
        if need_new {
            if let Some(old) = self.offscreen.take() {
                old.destroy(&self.device);
            }
            self.offscreen = Some(OffscreenTarget::try_create(&self.device, width, height)?);
        }
        let (color_tex, color_view, depth_tex, depth_view, format) = match self.offscreen.as_ref() {
            Some(t) => (
                t.color_texture,
                t.color_view,
                t.depth.texture,
                t.depth.view,
                t.format,
            ),
            None => {
                return Err(GuiError::from_static(
                    GuiErrorKind::GpuError,
                    "オフスクリーンターゲットの確保に失敗しました。",
                ));
            }
        };
        let byte_len = checked_bgra8_bytes(width, height)?;
        let rb_buf =
            ReadbackBuffer::ensure_capacity(&mut self.offscreen_readback, &self.device, byte_len)?;
        let mut stats = self.execute_frame_passes(
            width,
            height,
            format,
            color_tex,
            color_view,
            depth_tex,
            depth_view,
            dl,
            resources,
            clear_bgra8,
            None,
            Some(rb_buf),
            false,
        )?;
        stats.outcome = WindowPresentOutcome::OffscreenOnly;
        stats.swapchain_has_copy_src = true;
        read_buffer_as_bgra8(&self.device, rb_buf, width, height, format, out_bgra8)?;
        Ok(stats)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_with_target(
        &mut self,
        target: &mut WindowSwapchainTarget,
        win_w: u32,
        win_h: u32,
        dl: &DisplayList,
        resources: &ResourceStore,
        clear_bgra8: ColorBgra8,
        readback_out: Option<&mut Vec<u8>>,
    ) -> GuiResult<GpuFrameStats> {
        let dl_w = dl.header().target_width_px;
        let dl_h = dl.header().target_height_px;
        let direct_copy_src = target.supports_direct_copy_src();
        let acq = target.try_acquire_frame(&self.device, win_w, win_h, GPU_WAIT_TIMEOUT_NS)?;
        let frame = match acq {
            AcquireOutcome::Minimized => {
                return Ok(GpuFrameStats {
                    outcome: WindowPresentOutcome::SkippedMinimized,
                    used_bindless: self.texture_table.use_bindless(),
                    swapchain_has_copy_src: direct_copy_src,
                    ..GpuFrameStats::default()
                });
            }
            AcquireOutcome::OutOfDate | AcquireOutcome::Timeout => {
                return Ok(GpuFrameStats {
                    outcome: WindowPresentOutcome::SkippedOutOfDate,
                    used_bindless: self.texture_table.use_bindless(),
                    swapchain_has_copy_src: direct_copy_src,
                    ..GpuFrameStats::default()
                });
            }
            AcquireOutcome::Acquired(f) => f,
        };

        let Some((depth_tex, depth_view)) = target.depth_attachment_refs() else {
            return Err(GuiError::from_static(
                GuiErrorKind::GpuError,
                "Depth32Float アタッチメントが未確保です。",
            ));
        };

        if let Some(out_bgra8) = readback_out {
            let can_direct = direct_copy_src && dl_w == frame.width && dl_h == frame.height;
            if can_direct {
                let bytes = frame_byte_len(&frame)?;
                let rb_buf = target.ensure_readback_buffer(&self.device, bytes)?;
                let stats = self.execute_frame_passes(
                    frame.width,
                    frame.height,
                    frame.format,
                    frame.texture,
                    frame.view,
                    depth_tex,
                    depth_view,
                    dl,
                    resources,
                    clear_bgra8,
                    Some(&frame),
                    Some(rb_buf),
                    direct_copy_src,
                )?;
                if matches!(
                    stats.outcome,
                    WindowPresentOutcome::SkippedOutOfDate
                        | WindowPresentOutcome::PresentedSuboptimal
                ) {
                    target.mark_needs_reconfigure();
                }
                target.try_read_bgra8_from_buffer(
                    &self.device,
                    rb_buf,
                    frame.width,
                    frame.height,
                    frame.format,
                    out_bgra8,
                )?;
                return Ok(stats);
            }

            // サイズ不一致または COPY_SRC 非対応アダプタでは同サイズ (dl_w, dl_h) オフスクリーンへ描画する。
            let os = target.ensure_offscreen_for_readback(&self.device, dl_w, dl_h)?;
            let (os_ct, os_cv, os_dt, os_dv, os_fmt) = (
                os.color_texture,
                os.color_view,
                os.depth.texture,
                os.depth.view,
                os.format,
            );
            let bytes = checked_bgra8_bytes(dl_w, dl_h)?;
            let rb_buf = target.ensure_readback_buffer(&self.device, bytes)?;
            let mut stats = self.execute_frame_passes(
                dl_w,
                dl_h,
                os_fmt,
                os_ct,
                os_cv,
                os_dt,
                os_dv,
                dl,
                resources,
                clear_bgra8,
                None,
                Some(rb_buf),
                direct_copy_src,
            )?;
            read_buffer_as_bgra8(&self.device, rb_buf, dl_w, dl_h, os_fmt, out_bgra8)?;
            // 取得済み Swapchain フレームはクリーンにクリア・Present して未提出状態を回避する。
            let clear_stats =
                self.present_clear_frame(&frame, depth_tex, depth_view, clear_bgra8)?;
            stats.outcome = clear_stats;
            if matches!(
                clear_stats,
                WindowPresentOutcome::PresentedSuboptimal | WindowPresentOutcome::SkippedOutOfDate
            ) {
                target.mark_needs_reconfigure();
            }
            return Ok(stats);
        }

        let stats = self.execute_frame_passes(
            frame.width,
            frame.height,
            frame.format,
            frame.texture,
            frame.view,
            depth_tex,
            depth_view,
            dl,
            resources,
            clear_bgra8,
            Some(&frame),
            None,
            direct_copy_src,
        )?;
        if matches!(
            stats.outcome,
            WindowPresentOutcome::PresentedSuboptimal | WindowPresentOutcome::SkippedOutOfDate
        ) {
            target.mark_needs_reconfigure();
        }
        Ok(stats)
    }

    fn present_clear_frame(
        &self,
        frame: &SwapchainFrame,
        depth_tex: TextureId,
        depth_view: TextureViewId,
        clear_bgra8: ColorBgra8,
    ) -> GuiResult<WindowPresentOutcome> {
        let mut enc = CommandEncoder::new();
        enc.try_texture_barrier(&[
            TextureBarrier::new(
                frame.texture,
                TextureLayout::Undefined,
                TextureLayout::ColorAttachment,
            ),
            TextureBarrier::new(
                depth_tex,
                TextureLayout::Undefined,
                TextureLayout::DepthStencilAttachment,
            ),
        ])?;
        let colors = [ColorAttachment::clear(
            frame.view,
            bgra8_to_clear_rgba_f32(clear_bgra8),
        )];
        enc.try_begin_render_pass(&RenderPassDescriptor {
            color_attachments: &colors,
            depth_stencil_attachment: Some(DepthStencilAttachment::clear_depth(
                depth_view,
                f32::from_bits(CLEAR_DEPTH_BITS),
            )),
            render_area: RenderArea::new(frame.width, frame.height),
        })?;
        enc.try_end_render_pass()?;
        enc.try_texture_barrier(&[TextureBarrier::new(
            frame.texture,
            TextureLayout::ColorAttachment,
            TextureLayout::PresentSrc,
        )])?;
        let (ticket, outcome) = self.device.try_submit_and_present(enc, frame)?;
        let _ = self.device.try_wait(ticket, GPU_WAIT_TIMEOUT_NS)?;
        Ok(map_present_outcome(outcome, frame.suboptimal))
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_frame_passes(
        &mut self,
        target_w: u32,
        target_h: u32,
        format: TextureFormat,
        color_tex: TextureId,
        color_view: TextureViewId,
        depth_tex: TextureId,
        depth_view: TextureViewId,
        dl: &DisplayList,
        resources: &ResourceStore,
        clear_bgra8: ColorBgra8,
        present_frame: Option<&SwapchainFrame>,
        readback_buf: Option<BufferId>,
        swapchain_has_copy_src: bool,
    ) -> GuiResult<GpuFrameStats> {
        let fpso: FormatPipelines = *self
            .pipelines
            .try_pipelines_for_format(&self.device, format)?;
        self.texture_table.begin_frame_stats();
        let gen_resets_before = self.glyph_atlas.generation_resets();
        self.batch.try_build_opaque_pass(dl, target_w, target_h)?;
        let total_opaque = u32::try_from(self.batch.opaque_records.len()).unwrap_or(u32::MAX);

        let mut total_translucent = 0u32;
        let mut total_pass2_draws = 0u32;
        let mut mid_frame_flushes = 0u32;
        let mut cursor = BatchCursor::default();
        let mut is_first_seg = true;
        let mut final_outcome = WindowPresentOutcome::OffscreenOnly;
        let media_table = match self.texture_table.binding_mode() {
            GpuTextureBindingMode::Bindless(id) => Some(id),
            GpuTextureBindingMode::BindGroups => None,
        };
        let subpixel_pso_avail = fpso.glyph_subpixel_pso.is_some();
        let pc_stages = ShaderStage::VERTEX.union(ShaderStage::FRAGMENT);
        let clear_rgba = bgra8_to_clear_rgba_f32(clear_bgra8);
        let vp = Viewport::new(
            f32::from_bits(0),
            f32::from_bits(0),
            f32_from_u32(target_w),
            f32_from_u32(target_h),
        );
        let sc = ScissorRect::new(target_w, target_h);

        loop {
            let mut transfers = TransferBatch::new();
            let seg_res = self.batch.try_build_pass2_segment(
                &self.device,
                dl,
                resources,
                target_w,
                target_h,
                cursor,
                &mut self.glyph_atlas,
                &mut self.texture_table,
                &mut transfers,
                subpixel_pso_avail,
            )?;
            let (seg_opaque, seg_translucent) = self.batch.pack_upload_bytes(is_first_seg);
            total_translucent = total_translucent.saturating_add(seg_translucent);

            if !self.batch.upload_bytes.is_empty() {
                let need = self.batch.upload_bytes.len() as u64;
                self.ensure_record_capacity(need)?;
                transfers.try_write_buffer(
                    self.record_storage.buffer,
                    0,
                    &self.batch.upload_bytes,
                )?;
            }
            let _ = self
                .glyph_atlas
                .try_flush_uploads(&self.device, &mut transfers)?;
            let tx_ticket: Option<SubmissionTicket> = if !transfers.is_empty() {
                Some(
                    self.device
                        .try_submit_transfer_batch(&transfers, QueueRole::Unified, &[])?,
                )
            } else {
                None
            };

            let is_final = matches!(seg_res, BatchSegmentResult::Complete);
            let mut enc = CommandEncoder::new();
            if is_first_seg {
                record_pass1_and_barrier(
                    &mut enc,
                    color_tex,
                    color_view,
                    depth_tex,
                    depth_view,
                    target_w,
                    target_h,
                    clear_rgba,
                    vp,
                    sc,
                    fpso.opaque_solid_pso,
                    self.record_storage.bind_group,
                    seg_opaque,
                    pc_stages,
                )?;
            }

            if !self.batch.pass2_runs.is_empty() {
                let colors = [ColorAttachment::load(color_view)];
                enc.try_begin_render_pass(&RenderPassDescriptor {
                    color_attachments: &colors,
                    depth_stencil_attachment: Some(DepthStencilAttachment::load_depth(
                        depth_view, false,
                    )),
                    render_area: RenderArea::new(target_w, target_h),
                })?;
                enc.try_set_viewport(vp)?;
                enc.try_set_scissor(sc)?;
                for run in &self.batch.pass2_runs {
                    let pso = match run.pso_kind {
                        Pass2PsoKind::TranslucentPrim => fpso.translucent_prim_pso,
                        Pass2PsoKind::TexturedQuad => fpso.textured_quad_pso,
                        Pass2PsoKind::GlyphR8 => fpso.glyph_r8_pso,
                        Pass2PsoKind::GlyphSubpixel => {
                            fpso.glyph_subpixel_pso.unwrap_or(fpso.glyph_r8_pso)
                        }
                    };
                    enc.try_set_render_pipeline(pso)?;
                    enc.try_set_bind_group(0, self.record_storage.bind_group)?;
                    if !matches!(run.pso_kind, Pass2PsoKind::TranslucentPrim) {
                        if let Some(table_id) = media_table {
                            enc.try_set_bindless_table(1, table_id)?;
                        } else if let Some(bg) = run.bind_group {
                            enc.try_set_bind_group(1, bg)?;
                        }
                    }
                    let base = seg_opaque.saturating_add(run.record_offset);
                    let pc = GpuPushConstants::new(target_w, target_h, base, 0).to_le_bytes();
                    enc.try_set_push_constants(pc_stages, 0, &pc)?;
                    enc.try_draw(6, run.instance_count, 0, 0)?;
                    total_pass2_draws = total_pass2_draws.saturating_add(1);
                }
                enc.try_end_render_pass()?;
            }

            if is_final {
                record_final_transitions(
                    &mut enc,
                    color_tex,
                    target_w,
                    target_h,
                    readback_buf,
                    present_frame.is_some(),
                )?;
            }

            if is_final && let Some(frame) = present_frame {
                if let Some(tk) = tx_ticket {
                    let _ = self.device.try_wait(tk, GPU_WAIT_TIMEOUT_NS)?;
                }
                let (present_tk, po) = self.device.try_submit_and_present(enc, frame)?;
                if readback_buf.is_some() {
                    let _ = self.device.try_wait(present_tk, GPU_WAIT_TIMEOUT_NS)?;
                }
                final_outcome = map_present_outcome(po, frame.suboptimal);
            } else {
                let waits: &[SubmissionTicket] = match tx_ticket.as_ref() {
                    Some(tk) => core::slice::from_ref(tk),
                    None => &[],
                };
                let tk = self
                    .device
                    .try_submit_on_queue(QueueRole::Unified, enc, waits)?;
                if !is_final || readback_buf.is_some() {
                    let _ = self.device.try_wait(tk, GPU_WAIT_TIMEOUT_NS)?;
                }
            }

            match seg_res {
                BatchSegmentResult::Complete => break,
                BatchSegmentResult::PartialFlushNeeded { resume_cursor } => {
                    mid_frame_flushes = mid_frame_flushes.saturating_add(1);
                    let _ = self.glyph_atlas.reset_next_generation();
                    cursor = resume_cursor;
                    is_first_seg = false;
                }
            }
        }

        Ok(GpuFrameStats {
            outcome: final_outcome,
            opaque_instances: total_opaque,
            translucent_instances: total_translucent,
            pass2_draw_calls: total_pass2_draws,
            atlas_mid_frame_flushes: mid_frame_flushes,
            atlas_generation_resets: self
                .glyph_atlas
                .generation_resets()
                .saturating_sub(gen_resets_before),
            stream_upload_regions: self.texture_table.stream_upload_regions(),
            stream_upload_bytes: self.texture_table.stream_upload_bytes(),
            used_bindless: self.texture_table.use_bindless(),
            used_dual_source_subpixel: self.batch.used_subpixel_glyph,
            swapchain_has_copy_src,
        })
    }

    fn ensure_record_capacity(&mut self, needed_bytes: u64) -> GuiResult<()> {
        if self.record_storage.capacity_bytes >= needed_bytes {
            return Ok(());
        }
        let next_cap = needed_bytes
            .max(INITIAL_RECORD_BUF_BYTES)
            .next_power_of_two();
        let new_store = RecordStorage::try_create(
            &self.device,
            self.pipelines.record_bind_group_layout(),
            next_cap,
        )?;
        let old = core::mem::replace(&mut self.record_storage, new_store);
        old.destroy(&self.device);
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn record_pass1_and_barrier(
    enc: &mut CommandEncoder,
    color_tex: TextureId,
    color_view: TextureViewId,
    depth_tex: TextureId,
    depth_view: TextureViewId,
    target_w: u32,
    target_h: u32,
    clear_rgba: [f32; 4],
    vp: Viewport,
    sc: ScissorRect,
    opaque_pso: dotrs_gpu::RenderPipelineId,
    record_bg: dotrs_gpu::BindGroupId,
    seg_opaque: u32,
    pc_stages: ShaderStage,
) -> GuiResult<()> {
    enc.try_texture_barrier(&[
        TextureBarrier::new(
            color_tex,
            TextureLayout::Undefined,
            TextureLayout::ColorAttachment,
        ),
        TextureBarrier::new(
            depth_tex,
            TextureLayout::Undefined,
            TextureLayout::DepthStencilAttachment,
        ),
    ])?;
    let colors = [ColorAttachment::clear(color_view, clear_rgba)];
    enc.try_begin_render_pass(&RenderPassDescriptor {
        color_attachments: &colors,
        depth_stencil_attachment: Some(DepthStencilAttachment::clear_depth(
            depth_view,
            f32::from_bits(CLEAR_DEPTH_BITS),
        )),
        render_area: RenderArea::new(target_w, target_h),
    })?;
    enc.try_set_viewport(vp)?;
    enc.try_set_scissor(sc)?;
    if seg_opaque > 0 {
        enc.try_set_render_pipeline(opaque_pso)?;
        enc.try_set_bind_group(0, record_bg)?;
        let pc = GpuPushConstants::new(target_w, target_h, 0, 0).to_le_bytes();
        enc.try_set_push_constants(pc_stages, 0, &pc)?;
        enc.try_draw(6, seg_opaque, 0, 0)?;
    }
    enc.try_end_render_pass()?;
    enc.try_texture_barrier(&[TextureBarrier::new(
        depth_tex,
        TextureLayout::DepthStencilAttachment,
        TextureLayout::DepthStencilAttachment,
    )])?;
    Ok(())
}

fn record_final_transitions(
    enc: &mut CommandEncoder,
    color_tex: TextureId,
    target_w: u32,
    target_h: u32,
    readback_buf: Option<BufferId>,
    is_present: bool,
) -> GuiResult<()> {
    if let Some(rb_buf) = readback_buf {
        enc.try_texture_barrier(&[TextureBarrier::new(
            color_tex,
            TextureLayout::ColorAttachment,
            TextureLayout::TransferSrc,
        )])?;
        enc.try_copy_texture_to_buffer(
            color_tex,
            rb_buf,
            &[BufferTextureCopyRegion::new_2d(target_w, target_h)],
        )?;
        if is_present {
            enc.try_texture_barrier(&[TextureBarrier::new(
                color_tex,
                TextureLayout::TransferSrc,
                TextureLayout::PresentSrc,
            )])?;
        }
    } else if is_present {
        enc.try_texture_barrier(&[TextureBarrier::new(
            color_tex,
            TextureLayout::ColorAttachment,
            TextureLayout::PresentSrc,
        )])?;
    }
    Ok(())
}

const fn map_present_outcome(
    outcome: PresentOutcome,
    suboptimal_acq: bool,
) -> WindowPresentOutcome {
    match outcome {
        PresentOutcome::OutOfDate => WindowPresentOutcome::SkippedOutOfDate,
        PresentOutcome::Suboptimal => WindowPresentOutcome::PresentedSuboptimal,
        PresentOutcome::Presented => {
            if suboptimal_acq {
                WindowPresentOutcome::PresentedSuboptimal
            } else {
                WindowPresentOutcome::Presented
            }
        }
    }
}

fn checked_bgra8_bytes(width: u32, height: u32) -> GuiResult<u64> {
    (width as u64)
        .checked_mul(height as u64)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| {
            GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "BGRA8 バッファサイズ計算がオーバーフローしました。",
            )
        })
}
