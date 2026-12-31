use alloc::vec::Vec;

use dotrs_gpu::spirv::{BuiltIn, Decoration, ExecutionModel, SpirvBuilder, SpirvId, StorageClass};

use super::shader_abi::{
    F32_HALF_BITS, F32_INV_255_BITS, F32_INV_65536_BITS, F32_NEG_ONE_BITS, F32_ONE_BITS,
    F32_SQRT_MAGIC, F32_TWO_BITS, F32_ZERO_BITS, GpuPrimKind,
};
use crate::error::GuiResult;

/// 共通 Vertex Pull 頂点シェーダの SPIR-V ワード列を構築します。
pub fn build_gui_vertex_spirv() -> GuiResult<Vec<u32>> {
    let mut b = SpirvBuilder::new();
    let void_ty = b.type_void();
    let u32_ty = b.type_u32();
    let i32_ty = b.type_i32();
    let f32_ty = b.type_f32();
    let vec4_ty = b.type_vec4();
    let uvec4_ty = b.type_uvec4();

    // Set 0, Binding 0: StorageBuffer { records: uvec4[] }
    let arr_ty = b.type_runtime_array(uvec4_ty);
    b.decorate(arr_ty, Decoration::ArrayStride, &[16]);
    let buf_struct = b.type_struct(&[arr_ty]);
    b.decorate(buf_struct, Decoration::Block, &[]);
    b.member_decorate(buf_struct, 0, Decoration::Offset, &[0]);
    b.member_decorate(buf_struct, 0, Decoration::NonWritable, &[]);
    let buf_ptr_ty = b.type_pointer(StorageClass::StorageBuffer, buf_struct);
    let buf_var = b.global_var(buf_ptr_ty, StorageClass::StorageBuffer);
    b.decorate(buf_var, Decoration::DescriptorSet, &[0]);
    b.decorate(buf_var, Decoration::Binding, &[0]);

    // PushConstant { target_w, target_h, record_base, flags }
    let pc_struct = b.type_struct(&[u32_ty, u32_ty, u32_ty, u32_ty]);
    b.decorate(pc_struct, Decoration::Block, &[]);
    b.member_decorate(pc_struct, 0, Decoration::Offset, &[0]);
    b.member_decorate(pc_struct, 1, Decoration::Offset, &[4]);
    b.member_decorate(pc_struct, 2, Decoration::Offset, &[8]);
    b.member_decorate(pc_struct, 3, Decoration::Offset, &[12]);
    let pc_ptr_ty = b.type_pointer(StorageClass::PushConstant, pc_struct);
    let pc_var = b.global_var(pc_ptr_ty, StorageClass::PushConstant);

    let p_in_u32 = b.type_pointer(StorageClass::Input, u32_ty);
    let v_idx_var = b.global_var(p_in_u32, StorageClass::Input);
    b.decorate(
        v_idx_var,
        Decoration::BuiltIn,
        &[BuiltIn::VertexIndex as u32],
    );
    let i_idx_var = b.global_var(p_in_u32, StorageClass::Input);
    b.decorate(
        i_idx_var,
        Decoration::BuiltIn,
        &[BuiltIn::InstanceIndex as u32],
    );

    let p_out_vec4 = b.type_pointer(StorageClass::Output, vec4_ty);
    let pos_var = b.global_var(p_out_vec4, StorageClass::Output);
    b.decorate(pos_var, Decoration::BuiltIn, &[BuiltIn::Position as u32]);

    let p_out_uvec4 = b.type_pointer(StorageClass::Output, uvec4_ty);
    let out_v1 = b.global_var(p_out_uvec4, StorageClass::Output);
    b.decorate(out_v1, Decoration::Location, &[0]);
    let out_v2 = b.global_var(p_out_uvec4, StorageClass::Output);
    b.decorate(out_v2, Decoration::Location, &[1]);
    let out_v3 = b.global_var(p_out_uvec4, StorageClass::Output);
    b.decorate(out_v3, Decoration::Location, &[2]);

    let fn_ty = b.type_function(void_ty, &[]);
    let (fn_id, _) = b.begin_function(void_ty, fn_ty);
    b.set_entry_point_stage(ExecutionModel::Vertex, "main", fn_id);

    let c0 = b.const_u32(0);
    let c1 = b.const_u32(1);
    let c2 = b.const_u32(2);
    let c3 = b.const_u32(3);
    let c4 = b.const_u32(4);
    let c_mask_order = b.const_u32(0xFFFF);
    let c_x1_mask = b.const_u32(0x32);
    let c_y1_mask = b.const_u32(0x2C);
    let f_one = const_f32_bits(&mut b, F32_ONE_BITS);
    let f_neg_one = const_f32_bits(&mut b, F32_NEG_ONE_BITS);
    let f_two = const_f32_bits(&mut b, F32_TWO_BITS);
    let f_inv_65536 = const_f32_bits(&mut b, F32_INV_65536_BITS);

    let p_pc_u32 = b.type_pointer(StorageClass::PushConstant, u32_ty);
    let tw_ptr = b.access_chain(p_pc_u32, pc_var, &[c0]);
    let th_ptr = b.access_chain(p_pc_u32, pc_var, &[c1]);
    let base_ptr = b.access_chain(p_pc_u32, pc_var, &[c2]);
    let tw_u = b.load(u32_ty, tw_ptr);
    let th_u = b.load(u32_ty, th_ptr);
    let rec_base = b.load(u32_ty, base_ptr);

    let vid = b.load(u32_ty, v_idx_var);
    let iid = b.load(u32_ty, i_idx_var);
    let rec_idx = b.iadd(u32_ty, rec_base, iid);
    let vec_base = b.imul(u32_ty, rec_idx, c4);

    let p_sb_uvec4 = b.type_pointer(StorageClass::StorageBuffer, uvec4_ty);
    let idx1 = b.iadd(u32_ty, vec_base, c1);
    let idx2 = b.iadd(u32_ty, vec_base, c2);
    let idx3 = b.iadd(u32_ty, vec_base, c3);
    let p0 = b.access_chain(p_sb_uvec4, buf_var, &[c0, vec_base]);
    let p1 = b.access_chain(p_sb_uvec4, buf_var, &[c0, idx1]);
    let p2 = b.access_chain(p_sb_uvec4, buf_var, &[c0, idx2]);
    let p3 = b.access_chain(p_sb_uvec4, buf_var, &[c0, idx3]);
    let v0 = b.load(uvec4_ty, p0);
    let v1 = b.load(uvec4_ty, p1);
    let v2 = b.load(uvec4_ty, p2);
    let v3 = b.load(uvec4_ty, p3);

    let qx0 = b.composite_extract(u32_ty, v0, &[0]);
    let qy0 = b.composite_extract(u32_ty, v0, &[1]);
    let qx1 = b.composite_extract(u32_ty, v0, &[2]);
    let qy1 = b.composite_extract(u32_ty, v0, &[3]);
    let qx0_i = b.bitcast(i32_ty, qx0);
    let qy0_i = b.bitcast(i32_ty, qy0);
    let qx1_i = b.bitcast(i32_ty, qx1);
    let qy1_i = b.bitcast(i32_ty, qy1);

    let x_sh = b.shift_right_logical(u32_ty, c_x1_mask, vid);
    let x_bit = b.bitwise_and(u32_ty, x_sh, c1);
    let use_x1 = b.inot_equal(x_bit, c0);
    let y_sh = b.shift_right_logical(u32_ty, c_y1_mask, vid);
    let y_bit = b.bitwise_and(u32_ty, y_sh, c1);
    let use_y1 = b.inot_equal(y_bit, c0);

    let vx_i = b.select(i32_ty, use_x1, qx1_i, qx0_i);
    let vy_i = b.select(i32_ty, use_y1, qy1_i, qy0_i);
    let vx_f = b.convert_s_to_f(f32_ty, vx_i);
    let vy_f = b.convert_s_to_f(f32_ty, vy_i);
    let tw_f = b.convert_u_to_f(f32_ty, tw_u);
    let th_f = b.convert_u_to_f(f32_ty, th_u);

    let two_vx = b.fmul(f32_ty, vx_f, f_two);
    let two_vy = b.fmul(f32_ty, vy_f, f_two);
    let ndc_x_raw = b.fdiv(f32_ty, two_vx, tw_f);
    let ndc_y_raw = b.fdiv(f32_ty, two_vy, th_f);
    let ndc_x = b.fadd(f32_ty, ndc_x_raw, f_neg_one);
    let ndc_y = b.fadd(f32_ty, ndc_y_raw, f_neg_one);

    // Early-Z 深度: z = 1.0 - float(order + 1) / 65536.0
    let meta = b.composite_extract(u32_ty, v1, &[0]);
    let order = b.bitwise_and(u32_ty, meta, c_mask_order);
    let order_p1 = b.iadd(u32_ty, order, c1);
    let order_f = b.convert_u_to_f(f32_ty, order_p1);
    let z_sub = b.fmul(f32_ty, order_f, f_inv_65536);
    let z = b.fsub(f32_ty, f_one, z_sub);

    let pos = b.vector_compose(vec4_ty, &[ndc_x, ndc_y, z, f_one]);
    b.store(pos_var, pos);
    b.store(out_v1, v1);
    b.store(out_v2, v2);
    b.store(out_v3, v3);
    b.ret();
    b.end_function();

    Ok(b.finish_vertex()?)
}

/// 第 1 パス不透明単色 Fragment Shader を構築します（ハードウェア Early-Z 維持のため discard ゼロ）。
pub fn build_opaque_solid_frag_spirv() -> GuiResult<Vec<u32>> {
    let mut b = SpirvBuilder::new();
    let void_ty = b.type_void();
    let u32_ty = b.type_u32();
    let f32_ty = b.type_f32();
    let vec4_ty = b.type_vec4();
    let uvec4_ty = b.type_uvec4();

    let p_in = b.type_pointer(StorageClass::Input, uvec4_ty);
    let in_v1 = b.global_var(p_in, StorageClass::Input);
    b.decorate(in_v1, Decoration::Location, &[0]);
    b.decorate(in_v1, Decoration::Flat, &[]);
    let in_v2 = b.global_var(p_in, StorageClass::Input);
    b.decorate(in_v2, Decoration::Location, &[1]);
    b.decorate(in_v2, Decoration::Flat, &[]);
    let in_v3 = b.global_var(p_in, StorageClass::Input);
    b.decorate(in_v3, Decoration::Location, &[2]);
    b.decorate(in_v3, Decoration::Flat, &[]);

    let p_out = b.type_pointer(StorageClass::Output, vec4_ty);
    let out_col = b.global_var(p_out, StorageClass::Output);
    b.decorate(out_col, Decoration::Location, &[0]);

    let fn_ty = b.type_function(void_ty, &[]);
    let (fn_id, _) = b.begin_function(void_ty, fn_ty);
    b.set_entry_point_stage(ExecutionModel::Fragment, "main", fn_id);

    let v1 = b.load(uvec4_ty, in_v1);
    let _ = b.load(uvec4_ty, in_v2);
    let _ = b.load(uvec4_ty, in_v3);
    let packed = b.composite_extract(u32_ty, v1, &[1]);
    let col = emit_unpack_bgra8(&mut b, packed);
    let r = b.composite_extract(f32_ty, col, &[0]);
    let g = b.composite_extract(f32_ty, col, &[1]);
    let bl = b.composite_extract(f32_ty, col, &[2]);
    let f_one = const_f32_bits(&mut b, F32_ONE_BITS);
    let out = b.vector_compose(vec4_ty, &[r, g, bl, f_one]);
    b.store(out_col, out);
    b.ret();
    b.end_function();

    Ok(b.finish_fragment()?)
}

/// 第 2 パス統合幾何 Fragment Shader（`SolidRect` / `RoundedRect` / `ThickLine` / `Triangle`）。
pub fn build_translucent_prim_frag_spirv() -> GuiResult<Vec<u32>> {
    let mut b = SpirvBuilder::new();
    let void_ty = b.type_void();
    let u32_ty = b.type_u32();
    let i32_ty = b.type_i32();
    let f32_ty = b.type_f32();
    let vec4_ty = b.type_vec4();
    let uvec4_ty = b.type_uvec4();

    let p_fc = b.type_pointer(StorageClass::Input, vec4_ty);
    let fc_var = b.global_var(p_fc, StorageClass::Input);
    b.decorate(fc_var, Decoration::BuiltIn, &[BuiltIn::FragCoord as u32]);

    let p_in = b.type_pointer(StorageClass::Input, uvec4_ty);
    let in_v1 = b.global_var(p_in, StorageClass::Input);
    b.decorate(in_v1, Decoration::Location, &[0]);
    b.decorate(in_v1, Decoration::Flat, &[]);
    let in_v2 = b.global_var(p_in, StorageClass::Input);
    b.decorate(in_v2, Decoration::Location, &[1]);
    b.decorate(in_v2, Decoration::Flat, &[]);
    let in_v3 = b.global_var(p_in, StorageClass::Input);
    b.decorate(in_v3, Decoration::Location, &[2]);
    b.decorate(in_v3, Decoration::Flat, &[]);

    let p_out = b.type_pointer(StorageClass::Output, vec4_ty);
    let out_col = b.global_var(p_out, StorageClass::Output);
    b.decorate(out_col, Decoration::Location, &[0]);

    let fn_ty = b.type_function(void_ty, &[]);
    let (fn_id, _) = b.begin_function(void_ty, fn_ty);
    b.set_entry_point_stage(ExecutionModel::Fragment, "main", fn_id);

    let f_zero = const_f32_bits(&mut b, F32_ZERO_BITS);
    let f_half = const_f32_bits(&mut b, F32_HALF_BITS);
    let zero_v4 = b.vector_compose(vec4_ty, &[f_zero, f_zero, f_zero, f_zero]);

    let fc = b.load(vec4_ty, fc_var);
    let fc_x = b.composite_extract(f32_ty, fc, &[0]);
    let fc_y = b.composite_extract(f32_ty, fc, &[1]);
    let px_i = b.convert_f_to_s(i32_ty, fc_x);
    let py_i = b.convert_f_to_s(i32_ty, fc_y);
    let px_f = b.convert_s_to_f(f32_ty, px_i);
    let py_f = b.convert_s_to_f(f32_ty, py_i);
    let cx = b.fadd(f32_ty, px_f, f_half);
    let cy = b.fadd(f32_ty, py_f, f_half);

    let v1 = b.load(uvec4_ty, in_v1);
    let v2 = b.load(uvec4_ty, in_v2);
    let v3 = b.load(uvec4_ty, in_v3);

    let meta = b.composite_extract(u32_ty, v1, &[0]);
    let c16 = b.const_u32(16);
    let c_ff = b.const_u32(0xFF);
    let kind_sh = b.shift_right_logical(u32_ty, meta, c16);
    let kind = b.bitwise_and(u32_ty, kind_sh, c_ff);

    let p_packed = b.composite_extract(u32_ty, v1, &[1]);
    let s_packed = b.composite_extract(u32_ty, v1, &[2]);
    let fill = emit_unpack_bgra8(&mut b, p_packed);

    let res_rounded = emit_rounded_rect(&mut b, px_i, py_i, v2, v3, p_packed, s_packed);
    let res_line = emit_thick_line(&mut b, px_i, py_i, v2, v3, fill);
    let res_tri = emit_triangle(&mut b, cx, cy, v2, v3, fill, zero_v4);

    let k_solid = b.const_u32(GpuPrimKind::SolidRect as u32);
    let k_round = b.const_u32(GpuPrimKind::RoundedRect as u32);
    let k_line = b.const_u32(GpuPrimKind::ThickLine as u32);
    let k_tri = b.const_u32(GpuPrimKind::Triangle as u32);

    let is_solid = b.iequal(kind, k_solid);
    let is_round = b.iequal(kind, k_round);
    let is_line = b.iequal(kind, k_line);
    let is_tri = b.iequal(kind, k_tri);

    let mut out = zero_v4;
    out = b.select(vec4_ty, is_tri, res_tri, out);
    out = b.select(vec4_ty, is_line, res_line, out);
    out = b.select(vec4_ty, is_round, res_rounded, out);
    out = b.select(vec4_ty, is_solid, fill, out);

    b.store(out_col, out);
    b.ret();
    b.end_function();

    Ok(b.finish_fragment()?)
}

fn emit_rounded_rect(
    b: &mut SpirvBuilder,
    px_i: SpirvId,
    py_i: SpirvId,
    v2: SpirvId,
    v3: SpirvId,
    fill_packed: SpirvId,
    border_packed: SpirvId,
) -> SpirvId {
    let u32_ty = b.type_u32();
    let i32_ty = b.type_i32();
    let f32_ty = b.type_f32();
    let vec4_ty = b.type_vec4();
    let c0 = b.const_u32(0);
    let c1 = b.const_u32(1);
    let c2 = b.const_u32(2);
    let c127 = b.const_u32(127);
    let c128 = b.const_u32(128);
    let c255 = b.const_u32(255);
    let c256 = b.const_u32(256);
    let c_ffff = b.const_u32(0xFFFF);
    let c_max_q = b.const_u32(1_000_000);
    let c_46340 = b.const_u32(46_340);
    let c_65535 = b.const_u32(65_535);
    let i0 = b.bitcast(i32_ty, c0);
    let i1 = b.bitcast(i32_ty, c1);
    let i2 = b.bitcast(i32_ty, c2);
    let i128 = b.bitcast(i32_ty, c128);
    let i255 = b.bitcast(i32_ty, c255);
    let inv255 = const_f32_bits(b, F32_INV_255_BITS);

    let ox_u = b.composite_extract(u32_ty, v2, &[0]);
    let oy_u = b.composite_extract(u32_ty, v2, &[1]);
    let w_u = b.composite_extract(u32_ty, v2, &[2]);
    let h_u = b.composite_extract(u32_ty, v2, &[3]);
    let ox_i = b.bitcast(i32_ty, ox_u);
    let oy_i = b.bitcast(i32_ty, oy_u);
    let w_i = b.bitcast(i32_ty, w_u);
    let h_i = b.bitcast(i32_ty, h_u);

    let hw_u = b.shift_right_logical(u32_ty, w_u, c1);
    let hh_u = b.shift_right_logical(u32_ty, h_u, c1);
    let hw_lt = b.uless_than(hw_u, hh_u);
    let min_half = b.select(u32_ty, hw_lt, hw_u, hh_u);

    let rad_w = b.composite_extract(u32_ty, v3, &[0]);
    let rad_raw = b.bitwise_and(u32_ty, rad_w, c_ffff);
    let rad_lt = b.uless_than(rad_raw, min_half);
    let r_u = b.select(u32_ty, rad_lt, rad_raw, min_half);
    let bw_w = b.composite_extract(u32_ty, v3, &[1]);
    let bw_raw = b.bitwise_and(u32_ty, bw_w, c_ffff);
    let bw_lt = b.uless_than(bw_raw, min_half);
    let bw_u = b.select(u32_ty, bw_lt, bw_raw, min_half);

    let ox2 = b.imul(i32_ty, ox_i, i2);
    let oy2 = b.imul(i32_ty, oy_i, i2);
    let mx = b.iadd(i32_ty, ox2, w_i);
    let my = b.iadd(i32_ty, oy2, h_i);
    let r2_u = b.imul(u32_ty, r_u, c2);
    let ihx_u = b.isub(u32_ty, w_u, r2_u);
    let ihy_u = b.isub(u32_ty, h_u, r2_u);
    let ihx = b.bitcast(i32_ty, ihx_u);
    let ihy = b.bitcast(i32_ty, ihy_u);

    let px2 = b.imul(i32_ty, px_i, i2);
    let py2 = b.imul(i32_ty, py_i, i2);
    let px2_1 = b.iadd(i32_ty, px2, i1);
    let py2_1 = b.iadd(i32_ty, py2, i1);
    let dx2 = b.isub(i32_ty, px2_1, mx);
    let dy2 = b.isub(i32_ty, py2_1, my);
    let dx_neg = b.sless_than(dx2, i0);
    let dx_n = b.snegate(i32_ty, dx2);
    let dx_abs = b.select(i32_ty, dx_neg, dx_n, dx2);
    let dy_neg = b.sless_than(dy2, i0);
    let dy_n = b.snegate(i32_ty, dy2);
    let dy_abs = b.select(i32_ty, dy_neg, dy_n, dy2);
    let qx = b.isub(i32_ty, dx_abs, ihx);
    let qy = b.isub(i32_ty, dy_abs, ihy);
    let r_q8_u = b.imul(u32_ty, r_u, c256);
    let bw_q8_u = b.imul(u32_ty, bw_u, c256);
    let r_q8 = b.bitcast(i32_ty, r_q8_u);
    let bw_q8 = b.bitcast(i32_ty, bw_q8_u);

    let qx_pos = b.sgreater_than(qx, i0);
    let qy_pos = b.sgreater_than(qy, i0);
    let in_corner = emit_bool_and(b, qx_pos, qy_pos);
    let qx_cl = b.select(i32_ty, qx_pos, qx, i0);
    let qy_cl = b.select(i32_ty, qy_pos, qy, i0);
    let qx_u = b.bitcast(u32_ty, qx_cl);
    let qy_u = b.bitcast(u32_ty, qy_cl);
    let qx_in = b.uless_than(qx_u, c_max_q);
    let qy_in = b.uless_than(qy_u, c_max_q);
    let qx_cap = b.select(u32_ty, qx_in, qx_u, c_max_q);
    let qy_cap = b.select(u32_ty, qy_in, qy_u, c_max_q);
    let sx_u = b.imul(u32_ty, qx_cap, c128);
    let sy_u = b.imul(u32_ty, qy_cap, c128);

    // cpu_prim.rs::rounded_box_sdf_q8 と完全一致する整数切り捨て isqrt
    let sx_sm = b.uless_than_equal(sx_u, c_46340);
    let sy_sm = b.uless_than_equal(sy_u, c_46340);
    let both_sm = emit_bool_and(b, sx_sm, sy_sm);
    let sx_sq = b.imul(u32_ty, sx_u, sx_u);
    let sy_sq = b.imul(u32_ty, sy_u, sy_u);
    let sq_u = b.iadd(u32_ty, sx_sq, sy_sq);
    let sq_f = b.convert_u_to_f(f32_ty, sq_u);
    let sq_rt = emit_fsqrt(b, sq_f);
    let g0_u = b.convert_f_to_u(u32_ty, sq_rt);
    let g0_in = b.uless_than(g0_u, c_65535);
    let g0 = b.select(u32_ty, g0_in, g0_u, c_65535);
    let g0_sq = b.imul(u32_ty, g0, g0);
    let g0_gt0 = b.ugreater_than(g0, c0);
    let g0_over = b.ugreater_than(g0_sq, sq_u);
    let g0_hi = emit_bool_and(b, g0_gt0, g0_over);
    let g0_m1 = b.isub(u32_ty, g0, c1);
    let g1 = b.select(u32_ty, g0_hi, g0_m1, g0);
    let g1p1 = b.iadd(u32_ty, g1, c1);
    let g1p1_in = b.uless_than(g1p1, c_65535);
    let g1_next = b.select(u32_ty, g1p1_in, g1p1, c_65535);
    let g1n_sq = b.imul(u32_ty, g1_next, g1_next);
    let g1_lt = b.uless_than(g1, c_65535);
    let g1n_le = b.uless_than_equal(g1n_sq, sq_u);
    let g1_lo = emit_bool_and(b, g1_lt, g1n_le);
    let g2 = b.select(u32_ty, g1_lo, g1_next, g1);
    let len_small = b.bitcast(i32_ty, g2);

    let sx_f = b.convert_u_to_f(f32_ty, sx_u);
    let sy_f = b.convert_u_to_f(f32_ty, sy_u);
    let sxf_sq = b.fmul(f32_ty, sx_f, sx_f);
    let syf_sq = b.fmul(f32_ty, sy_f, sy_f);
    let sq_f_lg = b.fadd(f32_ty, sxf_sq, syf_sq);
    let rt_lg = emit_fsqrt(b, sq_f_lg);
    let len_large = b.convert_f_to_s(i32_ty, rt_lg);
    let corner_len = b.select(i32_ty, both_sm, len_small, len_large);
    let sd_corner_q8 = b.isub(i32_ty, corner_len, r_q8);

    let qx_gt_qy = b.sgreater_than(qx, qy);
    let q_max = b.select(i32_ty, qx_gt_qy, qx, qy);
    let qm_128 = b.imul(i32_ty, q_max, i128);
    let sd_edge_q8 = b.isub(i32_ty, qm_128, r_q8);
    let sd_outer_q8 = b.select(i32_ty, in_corner, sd_corner_q8, sd_edge_q8);

    let cov_o_raw = b.isub(i32_ty, i128, sd_outer_q8);
    let cov_o_pos = b.sgreater_than(cov_o_raw, i0);
    let cov_o_lo = b.select(i32_ty, cov_o_pos, cov_o_raw, i0);
    let cov_o_lt = b.sless_than(cov_o_lo, i255);
    let cov_o_cl = b.select(i32_ty, cov_o_lt, cov_o_lo, i255);
    let cov_outer = b.bitcast(u32_ty, cov_o_cl);

    let sd_inner_q8 = b.iadd(i32_ty, sd_outer_q8, bw_q8);
    let cov_f_raw = b.isub(i32_ty, i128, sd_inner_q8);
    let cov_f_pos = b.sgreater_than(cov_f_raw, i0);
    let cov_f_lo = b.select(i32_ty, cov_f_pos, cov_f_raw, i0);
    let cov_f_lt = b.sless_than(cov_f_lo, i255);
    let cov_f_cl = b.select(i32_ty, cov_f_lt, cov_f_lo, i255);
    let cov_fill = b.bitcast(u32_ty, cov_f_cl);
    let cov_border = b.isub(u32_ty, cov_outer, cov_fill);

    let has_border = b.ugreater_than(bw_u, c0);
    let b_a_raw = extract_bgra_u8(b, border_packed, 24);
    let b_a_u = scale_u8_spirv(b, b_a_raw, cov_border, c127, c255);
    let inv_ba = b.isub(u32_ty, c255, b_a_u);
    let mut chans = [c0; 4];
    let shifts = [16u32, 8, 0, 24];
    for (idx, &sh) in shifts.iter().enumerate() {
        let fc = extract_bgra_u8(b, fill_packed, sh);
        let bc = extract_bgra_u8(b, border_packed, sh);
        let fo = scale_u8_spirv(b, fc, cov_outer, c127, c255);
        let bs = scale_u8_spirv(b, bc, cov_border, c127, c255);
        let fs = scale_u8_spirv(b, fc, cov_fill, c127, c255);
        let fs_inv = scale_u8_spirv(b, fs, inv_ba, c127, c255);
        let sum = b.iadd(u32_ty, bs, fs_inv);
        let sum_lt = b.uless_than(sum, c255);
        let clamped = b.select(u32_ty, sum_lt, sum, c255);
        let out_u = b.select(u32_ty, has_border, clamped, fo);
        let out_f = b.convert_u_to_f(f32_ty, out_u);
        let out_n = b.fmul(f32_ty, out_f, inv255);
        if let Some(slot) = chans.get_mut(idx) {
            *slot = out_n;
        }
    }
    b.vector_compose(vec4_ty, &chans)
}

fn extract_bgra_u8(b: &mut SpirvBuilder, packed: SpirvId, shift: u32) -> SpirvId {
    let u32_ty = b.type_u32();
    let c_ff = b.const_u32(0xFF);
    if shift == 0 {
        b.bitwise_and(u32_ty, packed, c_ff)
    } else {
        let c_sh = b.const_u32(shift);
        let sh = b.shift_right_logical(u32_ty, packed, c_sh);
        b.bitwise_and(u32_ty, sh, c_ff)
    }
}

fn scale_u8_spirv(
    b: &mut SpirvBuilder,
    val: SpirvId,
    cov: SpirvId,
    c127: SpirvId,
    c255: SpirvId,
) -> SpirvId {
    let u32_ty = b.type_u32();
    let prod = b.imul(u32_ty, val, cov);
    let rounded = b.iadd(u32_ty, prod, c127);
    b.udiv(u32_ty, rounded, c255)
}

fn emit_thick_line(
    b: &mut SpirvBuilder,
    px_i: SpirvId,
    py_i: SpirvId,
    v2: SpirvId,
    v3: SpirvId,
    color: SpirvId,
) -> SpirvId {
    let u32_ty = b.type_u32();
    let i32_ty = b.type_i32();
    let f32_ty = b.type_f32();
    let vec4_ty = b.type_vec4();
    let f0 = const_f32_bits(b, F32_ZERO_BITS);
    let f_half = const_f32_bits(b, F32_HALF_BITS);
    let f1 = const_f32_bits(b, F32_ONE_BITS);

    let x0_u = b.composite_extract(u32_ty, v2, &[0]);
    let y0_u = b.composite_extract(u32_ty, v2, &[1]);
    let x1_u = b.composite_extract(u32_ty, v2, &[2]);
    let y1_u = b.composite_extract(u32_ty, v2, &[3]);
    let x0_i = b.bitcast(i32_ty, x0_u);
    let y0_i = b.bitcast(i32_ty, y0_u);
    let x1_i = b.bitcast(i32_ty, x1_u);
    let y1_i = b.bitcast(i32_ty, y1_u);
    let thick_u = b.composite_extract(u32_ty, v3, &[0]);

    let dx_i = b.isub(i32_ty, x1_i, x0_i);
    let dy_i = b.isub(i32_ty, y1_i, y0_i);
    let vx_i = b.isub(i32_ty, px_i, x0_i);
    let vy_i = b.isub(i32_ty, py_i, y0_i);
    let dx = b.convert_s_to_f(f32_ty, dx_i);
    let dy = b.convert_s_to_f(f32_ty, dy_i);
    let vx = b.convert_s_to_f(f32_ty, vx_i);
    let vy = b.convert_s_to_f(f32_ty, vy_i);

    let dx_sq = b.fmul(f32_ty, dx, dx);
    let dy_sq = b.fmul(f32_ty, dy, dy);
    let len_sq = b.fadd(f32_ty, dx_sq, dy_sq);
    let vx_dx = b.fmul(f32_ty, vx, dx);
    let vy_dy = b.fmul(f32_ty, vy, dy);
    let dot = b.fadd(f32_ty, vx_dx, vy_dy);
    let len_pos = b.ford_greater_than(len_sq, f0);
    let len_safe = b.select(f32_ty, len_pos, len_sq, f1);
    let t_div = b.fdiv(f32_ty, dot, len_safe);
    let t_raw = b.select(f32_ty, len_pos, t_div, f0);
    let t = emit_fclamp(b, t_raw, f0, f1);

    let dx_t = b.fmul(f32_ty, dx, t);
    let dy_t = b.fmul(f32_ty, dy, t);
    let nx = b.fsub(f32_ty, vx, dx_t);
    let ny = b.fsub(f32_ty, vy, dy_t);
    let nx_sq = b.fmul(f32_ty, nx, nx);
    let ny_sq = b.fmul(f32_ty, ny, ny);
    let n_sq = b.fadd(f32_ty, nx_sq, ny_sq);
    let dist = emit_fsqrt(b, n_sq);

    let thick_f = b.convert_u_to_f(f32_ty, thick_u);
    let half_w = b.fmul(f32_ty, thick_f, f_half);
    let edge = b.fadd(f32_ty, half_w, f_half);
    let cov_raw = b.fsub(f32_ty, edge, dist);
    let cov = emit_fclamp(b, cov_raw, f0, f1);
    b.vector_times_scalar(vec4_ty, color, cov)
}

fn emit_triangle(
    b: &mut SpirvBuilder,
    cx: SpirvId,
    cy: SpirvId,
    v2: SpirvId,
    v3: SpirvId,
    fill: SpirvId,
    zero_vec4: SpirvId,
) -> SpirvId {
    let vec4_ty = b.type_vec4();
    let f0 = const_f32_bits(b, F32_ZERO_BITS);

    let ax = extract_i32_to_f32(b, v2, 0);
    let ay = extract_i32_to_f32(b, v2, 1);
    let bx = extract_i32_to_f32(b, v2, 2);
    let by = extract_i32_to_f32(b, v2, 3);
    let vx2 = extract_i32_to_f32(b, v3, 0);
    let vy2 = extract_i32_to_f32(b, v3, 1);

    let area = emit_edge_fn(b, ax, ay, bx, by, vx2, vy2);
    let area_nz = b.ford_not_equal(area, f0);
    let e0 = emit_edge_fn(b, ax, ay, bx, by, cx, cy);
    let e1 = emit_edge_fn(b, bx, by, vx2, vy2, cx, cy);
    let e2 = emit_edge_fn(b, vx2, vy2, ax, ay, cx, cy);

    let g0 = b.ford_greater_than_equal(e0, f0);
    let g1 = b.ford_greater_than_equal(e1, f0);
    let g2 = b.ford_greater_than_equal(e2, f0);
    let ge_12 = emit_bool_and(b, g1, g2);
    let ge_all = emit_bool_and(b, g0, ge_12);

    let l0 = b.ford_less_than_equal(e0, f0);
    let l1 = b.ford_less_than_equal(e1, f0);
    let l2 = b.ford_less_than_equal(e2, f0);
    let le_12 = emit_bool_and(b, l1, l2);
    let le_all = emit_bool_and(b, l0, le_12);

    let same_sign = emit_bool_or(b, ge_all, le_all);
    let inside = emit_bool_and(b, area_nz, same_sign);
    b.select(vec4_ty, inside, fill, zero_vec4)
}

pub(crate) fn const_f32_bits(b: &mut SpirvBuilder, bits: u32) -> SpirvId {
    b.const_f32(f32::from_bits(bits))
}

/// Premultiplied `ColorBgra8` (`[B, G, R, A]` LE) を `vec4(r, g, b, a)` に展開します。
pub(crate) fn emit_unpack_bgra8(b: &mut SpirvBuilder, packed: SpirvId) -> SpirvId {
    let u32_ty = b.type_u32();
    let f32_ty = b.type_f32();
    let vec4_ty = b.type_vec4();
    let c_ff = b.const_u32(0xFF);
    let c8 = b.const_u32(8);
    let c16 = b.const_u32(16);
    let c24 = b.const_u32(24);
    let inv255 = const_f32_bits(b, F32_INV_255_BITS);

    let bu = b.bitwise_and(u32_ty, packed, c_ff);
    let g_sh = b.shift_right_logical(u32_ty, packed, c8);
    let gu = b.bitwise_and(u32_ty, g_sh, c_ff);
    let r_sh = b.shift_right_logical(u32_ty, packed, c16);
    let ru = b.bitwise_and(u32_ty, r_sh, c_ff);
    let a_sh = b.shift_right_logical(u32_ty, packed, c24);
    let au = b.bitwise_and(u32_ty, a_sh, c_ff);

    let rf_u = b.convert_u_to_f(f32_ty, ru);
    let gf_u = b.convert_u_to_f(f32_ty, gu);
    let bf_u = b.convert_u_to_f(f32_ty, bu);
    let af_u = b.convert_u_to_f(f32_ty, au);
    let rf = b.fmul(f32_ty, rf_u, inv255);
    let gf = b.fmul(f32_ty, gf_u, inv255);
    let bf = b.fmul(f32_ty, bf_u, inv255);
    let af = b.fmul(f32_ty, af_u, inv255);
    b.vector_compose(vec4_ty, &[rf, gf, bf, af])
}

fn extract_i32_to_f32(b: &mut SpirvBuilder, vec: SpirvId, idx: u32) -> SpirvId {
    let u32_ty = b.type_u32();
    let i32_ty = b.type_i32();
    let f32_ty = b.type_f32();
    let u = b.composite_extract(u32_ty, vec, &[idx]);
    let i = b.bitcast(i32_ty, u);
    b.convert_s_to_f(f32_ty, i)
}

pub(crate) fn emit_fmin(b: &mut SpirvBuilder, a: SpirvId, c: SpirvId) -> SpirvId {
    let f32_ty = b.type_f32();
    let lt = b.ford_less_than(a, c);
    b.select(f32_ty, lt, a, c)
}

pub(crate) fn emit_fmax(b: &mut SpirvBuilder, a: SpirvId, c: SpirvId) -> SpirvId {
    let f32_ty = b.type_f32();
    let gt = b.ford_greater_than(a, c);
    b.select(f32_ty, gt, a, c)
}

pub(crate) fn emit_fclamp(b: &mut SpirvBuilder, x: SpirvId, lo: SpirvId, hi: SpirvId) -> SpirvId {
    let m = emit_fmax(b, x, lo);
    emit_fmin(b, m, hi)
}

/// `GLSL.std.450` 非依存の高速・NaN 安全平方根（初期値ビットハック + Newton-Raphson 4 回）。
pub(crate) fn emit_fsqrt(b: &mut SpirvBuilder, x: SpirvId) -> SpirvId {
    let u32_ty = b.type_u32();
    let f32_ty = b.type_f32();
    let f_zero = const_f32_bits(b, F32_ZERO_BITS);
    let f_half = const_f32_bits(b, F32_HALF_BITS);
    let f_one = const_f32_bits(b, F32_ONE_BITS);
    let c1 = b.const_u32(1);
    let magic = b.const_u32(F32_SQRT_MAGIC);

    let pos = b.ford_greater_than(x, f_zero);
    let x_safe = b.select(f32_ty, pos, x, f_one);
    let bits = b.bitcast(u32_ty, x_safe);
    let half_bits = b.shift_right_logical(u32_ty, bits, c1);
    let guess_bits = b.iadd(u32_ty, half_bits, magic);
    let mut g = b.bitcast(f32_ty, guess_bits);
    for _ in 0..4 {
        let q = b.fdiv(f32_ty, x_safe, g);
        let sum = b.fadd(f32_ty, g, q);
        g = b.fmul(f32_ty, sum, f_half);
    }
    b.select(f32_ty, pos, g, f_zero)
}

fn emit_bool_and(b: &mut SpirvBuilder, a: SpirvId, c: SpirvId) -> SpirvId {
    let bool_ty = b.type_bool();
    let c_false = b.const_bool(false);
    b.select(bool_ty, a, c, c_false)
}

fn emit_bool_or(b: &mut SpirvBuilder, a: SpirvId, c: SpirvId) -> SpirvId {
    let bool_ty = b.type_bool();
    let c_true = b.const_bool(true);
    b.select(bool_ty, a, c_true, c)
}

fn emit_edge_fn(
    b: &mut SpirvBuilder,
    ax: SpirvId,
    ay: SpirvId,
    bx: SpirvId,
    by: SpirvId,
    px: SpirvId,
    py: SpirvId,
) -> SpirvId {
    let f32_ty = b.type_f32();
    let pax = b.fsub(f32_ty, px, ax);
    let bay = b.fsub(f32_ty, by, ay);
    let pay = b.fsub(f32_ty, py, ay);
    let bax = b.fsub(f32_ty, bx, ax);
    let t0 = b.fmul(f32_ty, pax, bay);
    let t1 = b.fmul(f32_ty, pay, bax);
    b.fsub(f32_ty, t0, t1)
}
