//! `GpuBackend` の非同期 3 面リング Readback 実行および外部ターゲット描画実装。

use dotrs_gpu::{
    AcquireOutcome, BindGroupId, BufferId, BufferTextureCopyRegion, ColorAttachment,
    CommandEncoder, DepthStencilAttachment, Device, PresentOutcome, QueueRole, RenderArea,
    RenderPassDescriptor, RenderPipelineId, ScissorRect, ShaderStage, SubmissionTicket,
    SwapchainFrame, TextureBarrier, TextureFormat, TextureId, TextureLayout, TextureViewId,
    TransferBatch, Viewport,
};
use dotrs_gui_pal::{GuiPal, PalWindowId};

use crate::app::frame_tap::FrameCaptureInfo;
use crate::capture::CaptureTriggerKind;
use crate::color::ColorBgra8;
use crate::dl_codec::DisplayList;
use crate::error::{GuiError, GuiErrorKind, GuiResult};
use crate::resources::ResourceStore;

use super::backend::{GpuBackend, GpuFrameStats, INITIAL_RECORD_BUF_BYTES, RecordStorage};
use super::batcher::{BatchCursor, BatchSegmentResult, Pass2PsoKind};
use super::frame_export::{GpuFrameExportRing, GpuFrameTap, ReservedExportSlot};
use super::readback_ring::{GpuReadbackRing, TargetRefs, aligned_stride_bytes, dim_err, gpu_err};
use super::shader_abi::{GpuPushConstants, bgra8_to_clear_rgba_f32, f32_from_u32, window_id_eq};
use super::swapchain_target::{WindowPresentOutcome, WindowSwapchainTarget};
use super::texture_table::GpuTextureBindingMode;

const GPU_WAIT_NS: u64 = 5_000_000_000;
const CLEAR_DEPTH_BITS: u32 = 0x3F80_0000;

impl GpuBackend {
    pub const fn device(&self) -> &Device {
        &self.device
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn try_render_window_async_capture(
        &mut self,
        ring: &mut GpuReadbackRing,
        export: Option<(&mut GpuFrameExportRing, &mut dyn GpuFrameTap)>,
        force_os: bool,
        pal: &GuiPal,
        wid: PalWindowId,
        dl: &DisplayList,
        res: &ResourceStore,
        clear: ColorBgra8,
        mut info: FrameCaptureInfo,
        trigger: Option<CaptureTriggerKind>,
    ) -> GuiResult<(GpuFrameStats, FrameCaptureInfo, bool)> {
        let sz = pal.try_window_size(wid)?;
        let idx = self.ensure_win_target(pal, wid, sz.width_px, sz.height_px)?;
        if idx >= self.windows.len() {
            return Err(GuiError::from_static(
                GuiErrorKind::InvalidResourceId,
                "Swapchain 不在。",
            ));
        }
        let (_, mut tgt) = self.windows.swap_remove(idx);
        let r = self.render_target_async(
            ring,
            export,
            force_os,
            &mut tgt,
            sz.width_px,
            sz.height_px,
            dl,
            res,
            clear,
            &mut info,
            trigger,
        );
        self.windows.push((wid, tgt));
        let (st, scheduled) = r?;
        Ok((st, info, scheduled))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn try_render_to_external_target(
        &mut self,
        w: u32,
        h: u32,
        fmt: TextureFormat,
        ct: TextureId,
        cv: TextureViewId,
        dt: TextureId,
        dv: TextureViewId,
        final_layout: TextureLayout,
        dl: &DisplayList,
        res: &ResourceStore,
        clear: ColorBgra8,
    ) -> GuiResult<SubmissionTicket> {
        if w == 0 || h == 0 {
            return Err(dim_err("外部ターゲット寸法は 1 以上が必要です。"));
        }
        let tr = TargetRefs::new(w, h, fmt, ct, cv, dt, dv);
        let (_, tk) = self.exec_async(
            &tr,
            dl,
            res,
            clear,
            None,
            None,
            None,
            Some(final_layout),
            false,
        )?;
        tk.ok_or(gpu_err("外部ターゲット描画チケット取得失敗。"))
    }

    fn ensure_win_target(
        &mut self,
        pal: &GuiPal,
        wid: PalWindowId,
        w: u32,
        h: u32,
    ) -> GuiResult<usize> {
        for (i, (id, _)) in self.windows.iter().enumerate() {
            if window_id_eq(*id, wid) {
                return Ok(i);
            }
        }
        let mut stale: Option<usize> = None;
        for (i, (id, _)) in self.windows.iter().enumerate() {
            if id.index == wid.index {
                stale = Some(i);
                break;
            }
        }
        if let Some(s_idx) = stale {
            let _ = self.device.try_wait_idle();
            let (_, t) = self.windows.swap_remove(s_idx);
            t.destroy(&self.instance, &self.device);
            let _ = self.device.try_collect_garbage();
        }
        let tok = pal.try_raw_surface_token(wid)?;
        let tgt = WindowSwapchainTarget::try_create(&self.instance, &self.device, tok, w, h)?;
        let idx = self.windows.len();
        self.windows.push((wid, tgt));
        Ok(idx)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_target_async(
        &mut self,
        ring: &mut GpuReadbackRing,
        export: Option<(&mut GpuFrameExportRing, &mut dyn GpuFrameTap)>,
        force_os: bool,
        tgt: &mut WindowSwapchainTarget,
        win_w: u32,
        win_h: u32,
        dl: &DisplayList,
        res: &ResourceStore,
        clear: ColorBgra8,
        info: &mut FrameCaptureInfo,
        trigger: Option<CaptureTriggerKind>,
    ) -> GuiResult<(GpuFrameStats, bool)> {
        if trigger.is_none() && export.is_none() {
            let st = self.render_with_target(tgt, win_w, win_h, dl, res, clear, None)?;
            return Ok((st, false));
        }
        let do_readback = trigger.is_some() && ring.has_free_slot();
        if !do_readback && export.is_none() {
            let st = self.render_with_target(tgt, win_w, win_h, dl, res, clear, None)?;
            return Ok((st, false));
        }
        let (dl_w, dl_h) = (dl.header().target_width_px, dl.header().target_height_px);
        let direct_ok = tgt.supports_direct_copy_src();
        let frame = match tgt.try_acquire_frame(&self.device, win_w, win_h, GPU_WAIT_NS)? {
            AcquireOutcome::Acquired(f) => f,
            AcquireOutcome::Minimized => {
                let outcome = WindowPresentOutcome::SkippedMinimized;
                return Ok((
                    GpuFrameStats {
                        outcome,
                        used_bindless: self.texture_table.use_bindless(),
                        swapchain_has_copy_src: direct_ok,
                        ..GpuFrameStats::default()
                    },
                    false,
                ));
            }
            _ => {
                let outcome = WindowPresentOutcome::SkippedOutOfDate;
                return Ok((
                    GpuFrameStats {
                        outcome,
                        used_bindless: self.texture_table.use_bindless(),
                        swapchain_has_copy_src: direct_ok,
                        ..GpuFrameStats::default()
                    },
                    false,
                ));
            }
        };
        let Some((dt, dv)) = tgt.depth_attachment_refs() else {
            return Err(gpu_err("Depth32Float が未確保です。"));
        };
        let swp = TargetRefs::new(
            frame.width,
            frame.height,
            frame.format,
            frame.texture,
            frame.view,
            dt,
            dv,
        );
        let use_direct = !force_os && direct_ok && dl_w == frame.width && dl_h == frame.height;
        let cap_tr = if use_direct {
            swp
        } else {
            ring.ensure_offscreen(&self.device, dl_w, dl_h)?
        };
        let (copy_arg, stride) = if do_readback {
            let s = aligned_stride_bytes(cap_tr.w).ok_or(dim_err("ストライド不正。"))?;
            let req = (s as u64)
                .checked_mul(cap_tr.h as u64)
                .ok_or(dim_err("サイズ溢れ。"))?;
            (Some((ring.prepare_slot(&self.device, req)?, s)), s)
        } else {
            (None, 0)
        };
        let (mut export_ring_opt, export_tap_opt) = match export {
            Some((er, tap)) => (Some(er), Some(tap)),
            None => (None, None),
        };
        let reserved_export = if let Some(er) = export_ring_opt.as_deref_mut() {
            er.try_reserve_slot(&self.device, cap_tr.w, cap_tr.h, cap_tr.fmt)?
        } else {
            None
        };
        let pres = if use_direct { Some(&frame) } else { None };
        let (mut st, tk_opt) = self.exec_async(
            &cap_tr,
            dl,
            res,
            clear,
            pres,
            copy_arg,
            reserved_export,
            None,
            direct_ok,
        )?;
        if !use_direct {
            st.outcome = self.try_submit_clear_present(&frame, dt, dv, clear)?;
        }
        mark_reconf(tgt, st.outcome);
        let Some(tk) = tk_opt else {
            return Ok((st, false));
        };
        if let (Some(er), Some(tap), Some(reserved)) =
            (export_ring_opt, export_tap_opt, reserved_export)
        {
            er.finish_and_notify(&self.device, reserved, tk, *info, tap);
        }
        if do_readback && let Some(kind) = trigger {
            ring.commit(tk, info, &cap_tr, stride, kind);
            return Ok((st, true));
        }
        Ok((st, false))
    }

    pub(crate) fn try_submit_clear_present(
        &self,
        f: &SwapchainFrame,
        dt: TextureId,
        dv: TextureViewId,
        clear: ColorBgra8,
    ) -> GuiResult<WindowPresentOutcome> {
        let mut enc = CommandEncoder::new();
        let tr = TargetRefs::new(f.width, f.height, f.format, f.texture, f.view, dt, dv);
        record_pass1(&mut enc, &tr, bgra8_to_clear_rgba_f32(clear), None)?;
        let bar = TextureBarrier::new(
            f.texture,
            TextureLayout::ColorAttachment,
            TextureLayout::PresentSrc,
        );
        enc.try_texture_barrier(&[bar])?;
        let (_tk, out) = self.device.try_submit_and_present(enc, f)?;
        Ok(map_outcome(out, f.suboptimal))
    }

    #[allow(clippy::too_many_arguments)]
    fn exec_async(
        &mut self,
        tr: &TargetRefs,
        dl: &DisplayList,
        res: &ResourceStore,
        clear: ColorBgra8,
        present: Option<&SwapchainFrame>,
        copy: Option<(BufferId, u32)>,
        export_slot: Option<ReservedExportSlot>,
        final_layout: Option<TextureLayout>,
        swp_copy_src: bool,
    ) -> GuiResult<(GpuFrameStats, Option<SubmissionTicket>)> {
        let fpso = *self
            .pipelines
            .try_pipelines_for_format(&self.device, tr.fmt)?;
        self.texture_table.begin_frame_stats();
        let gen0 = self.glyph_atlas.generation_resets();
        self.batch.try_build_opaque_pass(dl, tr.w, tr.h)?;
        let total_op = u32::try_from(self.batch.opaque_records.len()).unwrap_or(u32::MAX);
        let (mut total_tr, mut total_draws, mut mid_flushes) = (0u32, 0u32, 0u32);
        let (mut cursor, mut first) = (BatchCursor::default(), true);
        let (mut out, mut out_tk) = (WindowPresentOutcome::OffscreenOnly, None);
        let media = match self.texture_table.binding_mode() {
            GpuTextureBindingMode::Bindless(id) => Some(id),
            GpuTextureBindingMode::BindGroups => None,
        };
        let pc_st = ShaderStage::VERTEX.union(ShaderStage::FRAGMENT);
        let clear_rgba = bgra8_to_clear_rgba_f32(clear);
        let vp = Viewport::new(
            f32::from_bits(0),
            f32::from_bits(0),
            f32_from_u32(tr.w),
            f32_from_u32(tr.h),
        );
        let sc = ScissorRect::new(tr.w, tr.h);
        loop {
            let mut tx = TransferBatch::new();
            let sub_ok = fpso.glyph_subpixel_pso.is_some();
            let seg = self.batch.try_build_pass2_segment(
                &self.device,
                dl,
                res,
                tr.w,
                tr.h,
                cursor,
                &mut self.glyph_atlas,
                &mut self.texture_table,
                &mut tx,
                sub_ok,
            )?;
            let (seg_op, seg_tr) = self.batch.pack_upload_bytes(first);
            total_tr = total_tr.saturating_add(seg_tr);
            if !self.batch.upload_bytes.is_empty() {
                let need = self.batch.upload_bytes.len() as u64;
                if self.record_storage.capacity_bytes < need {
                    let cap = need.max(INITIAL_RECORD_BUF_BYTES).next_power_of_two();
                    let next = RecordStorage::try_create(
                        &self.device,
                        self.pipelines.record_bind_group_layout(),
                        cap,
                    )?;
                    core::mem::replace(&mut self.record_storage, next).destroy(&self.device);
                }
                tx.try_write_buffer(self.record_storage.buffer, 0, &self.batch.upload_bytes)?;
            }
            let _ = self.glyph_atlas.try_flush_uploads(&self.device, &mut tx)?;
            let tx_tk = if tx.is_empty() {
                None
            } else {
                Some(
                    self.device
                        .try_submit_transfer_batch(&tx, QueueRole::Unified, &[])?,
                )
            };
            let is_final = matches!(seg, BatchSegmentResult::Complete);
            let mut enc = CommandEncoder::new();
            if first {
                let op = if seg_op > 0 {
                    Some((
                        fpso.opaque_solid_pso,
                        self.record_storage.bind_group,
                        seg_op,
                        vp,
                        sc,
                        pc_st,
                    ))
                } else {
                    None
                };
                record_pass1(&mut enc, tr, clear_rgba, op)?;
                enc.try_texture_barrier(&[TextureBarrier::new(
                    tr.dt,
                    TextureLayout::DepthStencilAttachment,
                    TextureLayout::DepthStencilAttachment,
                )])?;
            }
            if !self.batch.pass2_runs.is_empty() {
                let colors = [ColorAttachment::load(tr.cv)];
                enc.try_begin_render_pass(&RenderPassDescriptor {
                    color_attachments: &colors,
                    depth_stencil_attachment: Some(DepthStencilAttachment::load_depth(
                        tr.dv, false,
                    )),
                    render_area: RenderArea::new(tr.w, tr.h),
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
                        if let Some(tid) = media {
                            enc.try_set_bindless_table(1, tid)?;
                        } else if let Some(bg) = run.bind_group {
                            enc.try_set_bind_group(1, bg)?;
                        }
                    }
                    let pc = GpuPushConstants::new(
                        tr.w,
                        tr.h,
                        seg_op.saturating_add(run.record_offset),
                        0,
                    )
                    .to_le_bytes();
                    enc.try_set_push_constants(pc_st, 0, &pc)?;
                    enc.try_draw(6, run.instance_count, 0, 0)?;
                    total_draws = total_draws.saturating_add(1);
                }
                enc.try_end_render_pass()?;
            }
            if is_final {
                record_final_barriers(
                    &mut enc,
                    tr.ct,
                    tr.w,
                    tr.h,
                    copy,
                    export_slot,
                    present.is_some(),
                    final_layout,
                )?;
            }
            if is_final && let Some(frame) = present {
                if let Some(tk) = tx_tk {
                    let _ = self.device.try_wait(tk, GPU_WAIT_NS)?;
                }
                let (ptk, po) = self.device.try_submit_and_present(enc, frame)?;
                (out_tk, out) = (Some(ptk), map_outcome(po, frame.suboptimal));
            } else {
                let waits: &[SubmissionTicket] = match tx_tk.as_ref() {
                    Some(t) => core::slice::from_ref(t),
                    None => &[],
                };
                let tk = self
                    .device
                    .try_submit_on_queue(QueueRole::Unified, enc, waits)?;
                if !is_final {
                    let _ = self.device.try_wait(tk, GPU_WAIT_NS)?;
                } else {
                    out_tk = Some(tk);
                }
            }
            match seg {
                BatchSegmentResult::Complete => break,
                BatchSegmentResult::PartialFlushNeeded { resume_cursor } => {
                    mid_flushes = mid_flushes.saturating_add(1);
                    let _ = self.glyph_atlas.reset_next_generation();
                    (cursor, first) = (resume_cursor, false);
                }
            }
        }
        let stats = GpuFrameStats {
            outcome: out,
            opaque_instances: total_op,
            translucent_instances: total_tr,
            pass2_draw_calls: total_draws,
            atlas_mid_frame_flushes: mid_flushes,
            atlas_generation_resets: self.glyph_atlas.generation_resets().saturating_sub(gen0),
            stream_upload_regions: self.texture_table.stream_upload_regions(),
            stream_upload_bytes: self.texture_table.stream_upload_bytes(),
            used_bindless: self.texture_table.use_bindless(),
            used_dual_source_subpixel: self.batch.used_subpixel_glyph,
            swapchain_has_copy_src: swp_copy_src,
        };
        Ok((stats, out_tk))
    }
}

type OpaquePassArgs = (
    RenderPipelineId,
    BindGroupId,
    u32,
    Viewport,
    ScissorRect,
    ShaderStage,
);

fn record_pass1(
    enc: &mut CommandEncoder,
    tr: &TargetRefs,
    clear: [f32; 4],
    op: Option<OpaquePassArgs>,
) -> GuiResult<()> {
    enc.try_texture_barrier(&[
        TextureBarrier::new(
            tr.ct,
            TextureLayout::Undefined,
            TextureLayout::ColorAttachment,
        ),
        TextureBarrier::new(
            tr.dt,
            TextureLayout::Undefined,
            TextureLayout::DepthStencilAttachment,
        ),
    ])?;
    let colors = [ColorAttachment::clear(tr.cv, clear)];
    let depth = DepthStencilAttachment::clear_depth(tr.dv, f32::from_bits(CLEAR_DEPTH_BITS));
    enc.try_begin_render_pass(&RenderPassDescriptor {
        color_attachments: &colors,
        depth_stencil_attachment: Some(depth),
        render_area: RenderArea::new(tr.w, tr.h),
    })?;
    if let Some((pso, bg, count, vp, sc, pc_st)) = op {
        enc.try_set_viewport(vp)?;
        enc.try_set_scissor(sc)?;
        enc.try_set_render_pipeline(pso)?;
        enc.try_set_bind_group(0, bg)?;
        enc.try_set_push_constants(
            pc_st,
            0,
            &GpuPushConstants::new(tr.w, tr.h, 0, 0).to_le_bytes(),
        )?;
        enc.try_draw(6, count, 0, 0)?;
    }
    enc.try_end_render_pass()?;
    Ok(())
}

fn record_final_barriers(
    enc: &mut CommandEncoder,
    ct: TextureId,
    w: u32,
    h: u32,
    copy: Option<(BufferId, u32)>,
    export_slot: Option<ReservedExportSlot>,
    is_present: bool,
    final_layout: Option<TextureLayout>,
) -> GuiResult<()> {
    let next = if is_present {
        Some(TextureLayout::PresentSrc)
    } else {
        final_layout
    };
    let cur = if copy.is_some() || export_slot.is_some() {
        enc.try_texture_barrier(&[TextureBarrier::new(
            ct,
            TextureLayout::ColorAttachment,
            TextureLayout::TransferSrc,
        )])?;
        if let Some((buf, stride)) = copy {
            enc.try_copy_texture_to_buffer(
                ct,
                buf,
                &[BufferTextureCopyRegion::new_2d(w, h).with_bytes_per_row(stride)],
            )?;
        }
        if let Some(reserved) = export_slot {
            GpuFrameExportRing::record_copy_from_transfer_src(enc, ct, reserved)?;
        }
        TextureLayout::TransferSrc
    } else {
        TextureLayout::ColorAttachment
    };
    if let Some(dst) = next
        && dst != cur
    {
        enc.try_texture_barrier(&[TextureBarrier::new(ct, cur, dst)])?;
    }
    Ok(())
}

fn mark_reconf(t: &mut WindowSwapchainTarget, out: WindowPresentOutcome) {
    if matches!(
        out,
        WindowPresentOutcome::PresentedSuboptimal | WindowPresentOutcome::SkippedOutOfDate
    ) {
        t.mark_needs_reconfigure();
    }
}

const fn map_outcome(out: PresentOutcome, suboptimal_acq: bool) -> WindowPresentOutcome {
    match out {
        PresentOutcome::OutOfDate => WindowPresentOutcome::SkippedOutOfDate,
        PresentOutcome::Suboptimal => WindowPresentOutcome::PresentedSuboptimal,
        PresentOutcome::Presented if suboptimal_acq => WindowPresentOutcome::PresentedSuboptimal,
        PresentOutcome::Presented => WindowPresentOutcome::Presented,
    }
}
