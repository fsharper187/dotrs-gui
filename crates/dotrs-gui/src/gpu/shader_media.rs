use alloc::vec::Vec;

use dotrs_gpu::spirv::{
    BuiltIn, Decoration, Dim, ExecutionModel, ImageFormat, SpirvBuilder, SpirvId, StorageClass,
};

use super::shader_abi::{F32_HALF_BITS, F32_INV_3_BITS, F32_ZERO_BITS, GPU_PRIM_FLAG_LINEAR};
use super::shader_prim::{const_f32_bits, emit_fclamp, emit_unpack_bgra8};
use crate::error::GuiResult;

enum MediaBindings {
    Bindless { tex_arr: SpirvId, samp_arr: SpirvId },
    Single { img_var: SpirvId, samp_var: SpirvId },
}

/// `TexturedQuad`（`BlitImage` / `BlitStream`）Fragment Shader を構築します。
pub fn build_textured_quad_frag_spirv(
    use_bindless: bool,
    max_bindless_textures: u32,
) -> GuiResult<Vec<u32>> {
    let mut b = SpirvBuilder::new();
    let (img_ty, media) = declare_media_bindings(&mut b, use_bindless, max_bindless_textures);
    let (fc_var, in_v1, in_v2, in_v3, out_col) = declare_media_io(&mut b);

    let void_ty = b.type_void();
    let u32_ty = b.type_u32();
    let i32_ty = b.type_i32();
    let f32_ty = b.type_f32();
    let vec2_ty = b.type_vec2();
    let vec4_ty = b.type_vec4();
    let uvec4_ty = b.type_uvec4();

    let fn_ty = b.type_function(void_ty, &[]);
    let (fn_id, _) = b.begin_function(void_ty, fn_ty);
    b.set_entry_point_stage(ExecutionModel::Fragment, "main", fn_id);

    let c0 = b.const_u32(0);
    let c1 = b.const_u32(1);
    let c16 = b.const_u32(16);
    let c24 = b.const_u32(24);
    let c_ffff = b.const_u32(0xFFFF);
    let c_lin_flag = b.const_u32(GPU_PRIM_FLAG_LINEAR as u32);
    let f_zero = const_f32_bits(&mut b, F32_ZERO_BITS);
    let f_half = const_f32_bits(&mut b, F32_HALF_BITS);

    let (px_i, py_i) = load_frag_pixel_i32(&mut b, fc_var);
    let v1 = b.load(uvec4_ty, in_v1);
    let v2 = b.load(uvec4_ty, in_v2);
    let v3 = b.load(uvec4_ty, in_v3);

    let meta = b.composite_extract(u32_ty, v1, &[0]);
    let flags = b.shift_right_logical(u32_ty, meta, c24);
    let lin_bit = b.bitwise_and(u32_ty, flags, c_lin_flag);
    let is_linear = b.inot_equal(lin_bit, c0);

    let tint_word = b.composite_extract(u32_ty, v1, &[1]);
    let tint = emit_unpack_bgra8(&mut b, tint_word);
    let tex_slot = b.composite_extract(u32_ty, v1, &[3]);

    let ox_u = b.composite_extract(u32_ty, v2, &[0]);
    let oy_u = b.composite_extract(u32_ty, v2, &[1]);
    let orig_x = b.bitcast(i32_ty, ox_u);
    let orig_y = b.bitcast(i32_ty, oy_u);
    let ow_raw = b.composite_extract(u32_ty, v2, &[2]);
    let oh_raw = b.composite_extract(u32_ty, v2, &[3]);
    let orig_w = emit_umax_u32(&mut b, ow_raw, c1);
    let orig_h = emit_umax_u32(&mut b, oh_raw, c1);

    let w12 = b.composite_extract(u32_ty, v3, &[0]);
    let w13 = b.composite_extract(u32_ty, v3, &[1]);
    let src_x = b.bitwise_and(u32_ty, w12, c_ffff);
    let src_y = b.shift_right_logical(u32_ty, w12, c16);
    let sw_raw = b.bitwise_and(u32_ty, w13, c_ffff);
    let sh_raw = b.shift_right_logical(u32_ty, w13, c16);
    let src_w = emit_umax_u32(&mut b, sw_raw, c1);
    let src_h = emit_umax_u32(&mut b, sh_raw, c1);
    let tw_raw = b.composite_extract(u32_ty, v3, &[2]);
    let th_raw = b.composite_extract(u32_ty, v3, &[3]);
    let tex_w = emit_umax_u32(&mut b, tw_raw, c1);
    let tex_h = emit_umax_u32(&mut b, th_raw, c1);

    let rel_x_i = b.isub(i32_ty, px_i, orig_x);
    let rel_y_i = b.isub(i32_ty, py_i, orig_y);
    let rel_x = emit_clamp_nonneg_u32(&mut b, rel_x_i);
    let rel_y = emit_clamp_nonneg_u32(&mut b, rel_y_i);

    let tex_w_f = b.convert_u_to_f(f32_ty, tex_w);
    let tex_h_f = b.convert_u_to_f(f32_ty, tex_h);
    let tex_max_x = b.isub(u32_ty, tex_w, c1);
    let tex_max_y = b.isub(u32_ty, tex_h, c1);

    // Nearest モード: CpuBackend と完全一致の整数除算テクセル選択
    let rx_sw = b.imul(u32_ty, rel_x, src_w);
    let ry_sh = b.imul(u32_ty, rel_y, src_h);
    let sx_off = b.udiv(u32_ty, rx_sw, orig_w);
    let sy_off = b.udiv(u32_ty, ry_sh, orig_h);
    let sx_raw = b.iadd(u32_ty, src_x, sx_off);
    let sy_raw = b.iadd(u32_ty, src_y, sy_off);
    let sx = emit_umin_u32(&mut b, sx_raw, tex_max_x);
    let sy = emit_umin_u32(&mut b, sy_raw, tex_max_y);
    let sx_f = b.convert_u_to_f(f32_ty, sx);
    let sy_f = b.convert_u_to_f(f32_ty, sy);
    let u_near_num = b.fadd(f32_ty, sx_f, f_half);
    let v_near_num = b.fadd(f32_ty, sy_f, f_half);
    let u_near = b.fdiv(f32_ty, u_near_num, tex_w_f);
    let v_near = b.fdiv(f32_ty, v_near_num, tex_h_f);

    // Linear モード: DlSrcRect 境界内 [src + 0.5, src + size - 0.5] クランプ
    let src_x_f = b.convert_u_to_f(f32_ty, src_x);
    let src_y_f = b.convert_u_to_f(f32_ty, src_y);
    let src_w_f = b.convert_u_to_f(f32_ty, src_w);
    let src_h_f = b.convert_u_to_f(f32_ty, src_h);
    let orig_w_f = b.convert_u_to_f(f32_ty, orig_w);
    let orig_h_f = b.convert_u_to_f(f32_ty, orig_h);
    let rx_f = b.convert_u_to_f(f32_ty, rel_x);
    let ry_f = b.convert_u_to_f(f32_ty, rel_y);
    let rx_c = b.fadd(f32_ty, rx_f, f_half);
    let ry_c = b.fadd(f32_ty, ry_f, f_half);
    let fx_num = b.fmul(f32_ty, rx_c, src_w_f);
    let fy_num = b.fmul(f32_ty, ry_c, src_h_f);
    let fx_div = b.fdiv(f32_ty, fx_num, orig_w_f);
    let fy_div = b.fdiv(f32_ty, fy_num, orig_h_f);
    let fx = b.fadd(f32_ty, src_x_f, fx_div);
    let fy = b.fadd(f32_ty, src_y_f, fy_div);
    let fx_lo = b.fadd(f32_ty, src_x_f, f_half);
    let fx_end = b.fadd(f32_ty, src_x_f, src_w_f);
    let fx_hi = b.fsub(f32_ty, fx_end, f_half);
    let fy_lo = b.fadd(f32_ty, src_y_f, f_half);
    let fy_end = b.fadd(f32_ty, src_y_f, src_h_f);
    let fy_hi = b.fsub(f32_ty, fy_end, f_half);
    let fx_c = emit_fclamp(&mut b, fx, fx_lo, fx_hi);
    let fy_c = emit_fclamp(&mut b, fy, fy_lo, fy_hi);
    let u_lin = b.fdiv(f32_ty, fx_c, tex_w_f);
    let v_lin = b.fdiv(f32_ty, fy_c, tex_h_f);

    let u = b.select(f32_ty, is_linear, u_lin, u_near);
    let v = b.select(f32_ty, is_linear, v_lin, v_near);
    let uv = b.vector_compose(vec2_ty, &[u, v]);
    let samp_slot = b.select(u32_ty, is_linear, c1, c0);

    let sampled = sample_media(&mut b, img_ty, &media, tex_slot, samp_slot, uv, f_zero);
    let out = b.fmul(vec4_ty, sampled, tint);
    b.store(out_col, out);
    b.ret();
    b.end_function();

    Ok(b.finish_fragment()?)
}

/// 単一チャネル（`R8Unorm`）グリフマスク Fragment Shader を構築します。
pub fn build_glyph_r8_frag_spirv(
    use_bindless: bool,
    max_bindless_textures: u32,
) -> GuiResult<Vec<u32>> {
    let mut b = SpirvBuilder::new();
    let (img_ty, media) = declare_media_bindings(&mut b, use_bindless, max_bindless_textures);
    let (fc_var, in_v1, in_v2, in_v3, out_col) = declare_media_io(&mut b);

    let void_ty = b.type_void();
    let u32_ty = b.type_u32();
    let f32_ty = b.type_f32();
    let vec4_ty = b.type_vec4();
    let uvec4_ty = b.type_uvec4();

    let fn_ty = b.type_function(void_ty, &[]);
    let (fn_id, _) = b.begin_function(void_ty, fn_ty);
    b.set_entry_point_stage(ExecutionModel::Fragment, "main", fn_id);

    let c0 = b.const_u32(0);
    let f_zero = const_f32_bits(&mut b, F32_ZERO_BITS);
    let v1 = b.load(uvec4_ty, in_v1);
    let v2 = b.load(uvec4_ty, in_v2);
    let v3 = b.load(uvec4_ty, in_v3);
    let fg_word = b.composite_extract(u32_ty, v1, &[1]);
    let fg = emit_unpack_bgra8(&mut b, fg_word);
    let tex_slot = b.composite_extract(u32_ty, v1, &[3]);
    let uv = emit_glyph_uv(&mut b, fc_var, v2, v3);

    let sampled = sample_media(&mut b, img_ty, &media, tex_slot, c0, uv, f_zero);
    let cov = b.composite_extract(f32_ty, sampled, &[0]);
    let out = b.vector_times_scalar(vec4_ty, fg, cov);
    b.store(out_col, out);
    b.ret();
    b.end_function();

    Ok(b.finish_fragment()?)
}

/// サブピクセル Dual-Source（`Rgba8Unorm` + `BlendState::DUAL_SOURCE_OVER`）Fragment Shader を構築します。
pub fn build_glyph_subpixel_frag_spirv(
    use_bindless: bool,
    max_bindless_textures: u32,
) -> GuiResult<Vec<u32>> {
    let mut b = SpirvBuilder::new();
    let (img_ty, media) = declare_media_bindings(&mut b, use_bindless, max_bindless_textures);
    let (fc_var, in_v1, in_v2, in_v3, out_src0) = declare_media_io(&mut b);

    let void_ty = b.type_void();
    let u32_ty = b.type_u32();
    let f32_ty = b.type_f32();
    let vec4_ty = b.type_vec4();
    let uvec4_ty = b.type_uvec4();

    b.decorate(out_src0, Decoration::Index, &[0]);
    let p_out_vec4 = b.type_pointer(StorageClass::Output, vec4_ty);
    let out_src1 = b.global_var(p_out_vec4, StorageClass::Output);
    b.decorate(out_src1, Decoration::Location, &[0]);
    b.decorate(out_src1, Decoration::Index, &[1]);

    let fn_ty = b.type_function(void_ty, &[]);
    let (fn_id, _) = b.begin_function(void_ty, fn_ty);
    b.set_entry_point_stage(ExecutionModel::Fragment, "main", fn_id);

    let c0 = b.const_u32(0);
    let f_zero = const_f32_bits(&mut b, F32_ZERO_BITS);
    let f_inv3 = const_f32_bits(&mut b, F32_INV_3_BITS);

    let v1 = b.load(uvec4_ty, in_v1);
    let v2 = b.load(uvec4_ty, in_v2);
    let v3 = b.load(uvec4_ty, in_v3);
    let fg_word = b.composite_extract(u32_ty, v1, &[1]);
    let fg = emit_unpack_bgra8(&mut b, fg_word);
    let tex_slot = b.composite_extract(u32_ty, v1, &[3]);
    let uv = emit_glyph_uv(&mut b, fc_var, v2, v3);

    let mask = sample_media(&mut b, img_ty, &media, tex_slot, c0, uv, f_zero);
    let mr = b.composite_extract(f32_ty, mask, &[0]);
    let mg = b.composite_extract(f32_ty, mask, &[1]);
    let mb = b.composite_extract(f32_ty, mask, &[2]);
    let m_rg = b.fadd(f32_ty, mr, mg);
    let m_sum = b.fadd(f32_ty, m_rg, mb);
    let avg_m = b.fmul(f32_ty, m_sum, f_inv3);

    let fg_r = b.composite_extract(f32_ty, fg, &[0]);
    let fg_g = b.composite_extract(f32_ty, fg, &[1]);
    let fg_b = b.composite_extract(f32_ty, fg, &[2]);
    let fg_a = b.composite_extract(f32_ty, fg, &[3]);

    let s0_r = b.fmul(f32_ty, fg_r, mr);
    let s0_g = b.fmul(f32_ty, fg_g, mg);
    let s0_b = b.fmul(f32_ty, fg_b, mb);
    let s0_a = b.fmul(f32_ty, fg_a, avg_m);
    let src0 = b.vector_compose(vec4_ty, &[s0_r, s0_g, s0_b, s0_a]);

    let s1_r = b.fmul(f32_ty, fg_a, mr);
    let s1_g = b.fmul(f32_ty, fg_a, mg);
    let s1_b = b.fmul(f32_ty, fg_a, mb);
    let src1 = b.vector_compose(vec4_ty, &[s1_r, s1_g, s1_b, s0_a]);

    b.store(out_src0, src0);
    b.store(out_src1, src1);
    b.ret();
    b.end_function();

    Ok(b.finish_fragment()?)
}

fn declare_media_bindings(
    b: &mut SpirvBuilder,
    use_bindless: bool,
    max_bindless_textures: u32,
) -> (SpirvId, MediaBindings) {
    let f32_ty = b.type_f32();
    let img_ty = b.type_image(f32_ty, Dim::D2, 0, 0, 0, 1, ImageFormat::Unknown);
    if use_bindless {
        let count = max_bindless_textures.max(2);
        let tex_arr = b.bindless_texture_array(img_ty, count, false, 1, 0);
        let samp_arr = b.bindless_sampler_array(2, false, 1, 1);
        (img_ty, MediaBindings::Bindless { tex_arr, samp_arr })
    } else {
        let p_img = b.type_pointer(StorageClass::UniformConstant, img_ty);
        let img_var = b.global_var(p_img, StorageClass::UniformConstant);
        b.decorate(img_var, Decoration::DescriptorSet, &[1]);
        b.decorate(img_var, Decoration::Binding, &[0]);

        let samp_ty = b.type_sampler();
        let p_samp = b.type_pointer(StorageClass::UniformConstant, samp_ty);
        let samp_var = b.global_var(p_samp, StorageClass::UniformConstant);
        b.decorate(samp_var, Decoration::DescriptorSet, &[1]);
        b.decorate(samp_var, Decoration::Binding, &[1]);
        (img_ty, MediaBindings::Single { img_var, samp_var })
    }
}

fn declare_media_io(b: &mut SpirvBuilder) -> (SpirvId, SpirvId, SpirvId, SpirvId, SpirvId) {
    let vec4_ty = b.type_vec4();
    let uvec4_ty = b.type_uvec4();
    let p_in_vec4 = b.type_pointer(StorageClass::Input, vec4_ty);
    let fc_var = b.global_var(p_in_vec4, StorageClass::Input);
    b.decorate(fc_var, Decoration::BuiltIn, &[BuiltIn::FragCoord as u32]);

    let p_in_uvec4 = b.type_pointer(StorageClass::Input, uvec4_ty);
    let in_v1 = b.global_var(p_in_uvec4, StorageClass::Input);
    b.decorate(in_v1, Decoration::Location, &[0]);
    b.decorate(in_v1, Decoration::Flat, &[]);
    let in_v2 = b.global_var(p_in_uvec4, StorageClass::Input);
    b.decorate(in_v2, Decoration::Location, &[1]);
    b.decorate(in_v2, Decoration::Flat, &[]);
    let in_v3 = b.global_var(p_in_uvec4, StorageClass::Input);
    b.decorate(in_v3, Decoration::Location, &[2]);
    b.decorate(in_v3, Decoration::Flat, &[]);

    let p_out_vec4 = b.type_pointer(StorageClass::Output, vec4_ty);
    let out_col = b.global_var(p_out_vec4, StorageClass::Output);
    b.decorate(out_col, Decoration::Location, &[0]);
    (fc_var, in_v1, in_v2, in_v3, out_col)
}

fn load_frag_pixel_i32(b: &mut SpirvBuilder, fc_var: SpirvId) -> (SpirvId, SpirvId) {
    let f32_ty = b.type_f32();
    let i32_ty = b.type_i32();
    let vec4_ty = b.type_vec4();
    let fc = b.load(vec4_ty, fc_var);
    let fx = b.composite_extract(f32_ty, fc, &[0]);
    let fy = b.composite_extract(f32_ty, fc, &[1]);
    let px = b.convert_f_to_s(i32_ty, fx);
    let py = b.convert_f_to_s(i32_ty, fy);
    (px, py)
}

fn emit_glyph_uv(b: &mut SpirvBuilder, fc_var: SpirvId, v2: SpirvId, v3: SpirvId) -> SpirvId {
    let u32_ty = b.type_u32();
    let i32_ty = b.type_i32();
    let f32_ty = b.type_f32();
    let vec2_ty = b.type_vec2();
    let c1 = b.const_u32(1);
    let c16 = b.const_u32(16);
    let c_ffff = b.const_u32(0xFFFF);
    let f_half = const_f32_bits(b, F32_HALF_BITS);

    let (px_i, py_i) = load_frag_pixel_i32(b, fc_var);
    let ox_u = b.composite_extract(u32_ty, v2, &[0]);
    let oy_u = b.composite_extract(u32_ty, v2, &[1]);
    let orig_x = b.bitcast(i32_ty, ox_u);
    let orig_y = b.bitcast(i32_ty, oy_u);
    let rx_i = b.isub(i32_ty, px_i, orig_x);
    let ry_i = b.isub(i32_ty, py_i, orig_y);
    let rel_x = emit_clamp_nonneg_u32(b, rx_i);
    let rel_y = emit_clamp_nonneg_u32(b, ry_i);

    let w12 = b.composite_extract(u32_ty, v3, &[0]);
    let src_x = b.bitwise_and(u32_ty, w12, c_ffff);
    let src_y = b.shift_right_logical(u32_ty, w12, c16);
    let tw_raw = b.composite_extract(u32_ty, v3, &[2]);
    let th_raw = b.composite_extract(u32_ty, v3, &[3]);
    let tex_w = emit_umax_u32(b, tw_raw, c1);
    let tex_h = emit_umax_u32(b, th_raw, c1);
    let tex_max_x = b.isub(u32_ty, tex_w, c1);
    let tex_max_y = b.isub(u32_ty, tex_h, c1);

    let sx_raw = b.iadd(u32_ty, src_x, rel_x);
    let sy_raw = b.iadd(u32_ty, src_y, rel_y);
    let sx = emit_umin_u32(b, sx_raw, tex_max_x);
    let sy = emit_umin_u32(b, sy_raw, tex_max_y);
    let sx_f = b.convert_u_to_f(f32_ty, sx);
    let sy_f = b.convert_u_to_f(f32_ty, sy);
    let tw_f = b.convert_u_to_f(f32_ty, tex_w);
    let th_f = b.convert_u_to_f(f32_ty, tex_h);
    let u_num = b.fadd(f32_ty, sx_f, f_half);
    let v_num = b.fadd(f32_ty, sy_f, f_half);
    let u = b.fdiv(f32_ty, u_num, tw_f);
    let v = b.fdiv(f32_ty, v_num, th_f);
    b.vector_compose(vec2_ty, &[u, v])
}

fn sample_media(
    b: &mut SpirvBuilder,
    img_ty: SpirvId,
    media: &MediaBindings,
    tex_slot: SpirvId,
    samp_slot: SpirvId,
    uv: SpirvId,
    lod_zero: SpirvId,
) -> SpirvId {
    let vec4_ty = b.type_vec4();
    match *media {
        MediaBindings::Bindless { tex_arr, samp_arr } => b.sample_bindless_texture_lod(
            vec4_ty, img_ty, tex_arr, tex_slot, samp_arr, samp_slot, uv, lod_zero, true,
        ),
        MediaBindings::Single { img_var, samp_var } => {
            b.sample_texture_lod(vec4_ty, img_ty, img_var, samp_var, uv, lod_zero)
        }
    }
}

fn emit_clamp_nonneg_u32(b: &mut SpirvBuilder, val_i32: SpirvId) -> SpirvId {
    let i32_ty = b.type_i32();
    let u32_ty = b.type_u32();
    let zero_i = b.const_i32(0);
    let pos = b.sgreater_than(val_i32, zero_i);
    let clamped = b.select(i32_ty, pos, val_i32, zero_i);
    b.bitcast(u32_ty, clamped)
}

fn emit_umax_u32(b: &mut SpirvBuilder, a: SpirvId, c: SpirvId) -> SpirvId {
    let u32_ty = b.type_u32();
    let gt = b.ugreater_than(a, c);
    b.select(u32_ty, gt, a, c)
}

fn emit_umin_u32(b: &mut SpirvBuilder, a: SpirvId, c: SpirvId) -> SpirvId {
    let u32_ty = b.type_u32();
    let lt = b.uless_than(a, c);
    b.select(u32_ty, lt, a, c)
}
