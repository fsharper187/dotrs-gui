use dotrs_gui_pal::PalWindowId;

use crate::color::{ColorBgra8, PointPx, RectPx};

/// 16 バイト Push Constants サイズ（バイト）。
pub const GPU_PUSH_CONSTANTS_SIZE: u32 = 16;
/// 1 セグメントあたりの Early-Z 最大順序番号（`z = 1.0 - (order + 1) / 65536.0 > 0.0`）。
pub const MAX_EARLY_Z_ORDER: u32 = 65_534;
/// `GpuDrawRecord` 1 件あたりのバイト数（`4 × uvec4` = 64 バイト）。
pub const GPU_DRAW_RECORD_SIZE: usize = 64;
/// `GpuDrawRecord` 1 件あたりの `u32` ワード数。
pub const GPU_DRAW_RECORD_WORDS: usize = 16;

/// プリミティブフラグ：双一次フィルタ補間（Linear）を有効化する。
pub const GPU_PRIM_FLAG_LINEAR: u8 = 1 << 0;
/// プリミティブフラグ：`RoundedRect` の枠線描画を有効化する。
pub const GPU_PRIM_FLAG_HAS_BORDER: u8 = 1 << 1;

/// IEEE-754 単精度ビット定数（CPU 浮動小数演算・キャスト完全ゼロ）。
pub const F32_ZERO_BITS: u32 = 0x0000_0000;
pub const F32_HALF_BITS: u32 = 0x3F00_0000;
pub const F32_ONE_BITS: u32 = 0x3F80_0000;
pub const F32_TWO_BITS: u32 = 0x4000_0000;
pub const F32_INV_3_BITS: u32 = 0x3EAA_AAAB;
pub const F32_255_BITS: u32 = 0x437F_0000;
pub const F32_INV_255_BITS: u32 = 0x3B80_8081;
pub const F32_INV_65536_BITS: u32 = 0x3780_0000;
pub const F32_NEG_ONE_BITS: u32 = 0xBF80_0000;
pub const F32_SQRT_MAGIC: u32 = 0x1FC0_0000;
pub const F32_ABS_MASK: u32 = 0x7FFF_FFFF;

/// `0..=255` の UNORM 整数を純整数演算で IEEE-754 単精度ビット列へ変換します。
pub const fn unorm8_to_f32_bits(v: u8) -> u32 {
    if v == 0 {
        return F32_ZERO_BITS;
    }
    if v == 255 {
        return F32_ONE_BITS;
    }
    // v / 255 ∈ (0, 1) を固定小数点 (v << 32) / 255 で計算し正規化する。
    let scaled = ((v as u64) << 32) / 255u64;
    let lead = scaled.leading_zeros();
    // scaled の MSB 位置は bit (63 - lead)。真の指数は (63 - lead) - 32 = 31 - lead。
    let exp = (127u32 + 31u32).wrapping_sub(lead);
    let shifted = scaled << lead;
    // MSB (bit 63) を隠しビットとして除去し、bit 62..40 の 23 ビットを丸め付きで取り出す。
    let raw_mant = ((shifted >> 40) & 0x007F_FFFF) as u32;
    let round_bit = (shifted >> 39) & 1;
    let sticky = (shifted & 0x0000_007F_FFFF_FFFFu64) != 0;
    let lsb = (raw_mant & 1) as u64;
    let round_up = round_bit != 0 && (sticky || lsb != 0);
    let mant = if round_up { raw_mant + 1 } else { raw_mant };
    if mant >= 0x0080_0000 {
        (exp + 1) << 23
    } else {
        (exp << 23) | mant
    }
}

/// `0..=255` の UNORM 整数を CPU 浮動小数演算ゼロで `f32` へ変換します。
pub const fn f32_from_unorm8(v: u8) -> f32 {
    f32::from_bits(unorm8_to_f32_bits(v))
}

/// `u32` 整数値（画面幅・高さ等）を IEEE-754 単精度ビット列へ変換します（Viewport 用）。
pub const fn u32_to_f32_bits(v: u32) -> u32 {
    if v == 0 {
        return F32_ZERO_BITS;
    }
    let lead = v.leading_zeros();
    let msb_pos = 31u32.saturating_sub(lead);
    let exp = 127u32.saturating_add(msb_pos);
    let norm = v << lead;
    // bit 31 が暗黙の 1、bit 30..8 が仮数部 23 ビット。
    let raw_mant = (norm >> 8) & 0x007F_FFFF;
    let round_bit = (norm >> 7) & 1;
    let sticky = (norm & 0x7F) != 0;
    let lsb = raw_mant & 1;
    let round_up = round_bit != 0 && (sticky || lsb != 0);
    let mant = if round_up { raw_mant + 1 } else { raw_mant };
    if mant >= 0x0080_0000 {
        (exp + 1) << 23
    } else {
        (exp << 23) | mant
    }
}

/// `u32` 整数を CPU 浮動小数演算ゼロで `f32` へ変換します。
pub const fn f32_from_u32(v: u32) -> f32 {
    f32::from_bits(u32_to_f32_bits(v))
}

/// `ColorBgra8` を Vulkan クリアカラー `[r, g, b, a]` へ変換します（FPU 演算ゼロ）。
pub const fn bgra8_to_clear_rgba_f32(color: ColorBgra8) -> [f32; 4] {
    [
        f32_from_unorm8(color.r),
        f32_from_unorm8(color.g),
        f32_from_unorm8(color.b),
        f32_from_unorm8(color.a),
    ]
}

/// `StorageBuffer` レコード内の GPU プリミティブ種別。
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GpuPrimKind {
    /// 単色塗りつぶし矩形（`FillRect` / `BorderRect` 分解矩形 / `RoundedRect` 内接コア）。
    SolidRect = 1,
    /// 角丸矩形 SDF アンチエイリアス（任意枠線対応）。
    RoundedRect = 2,
    /// 線分（1px 直交/斜め線および `thickness >= 2` 太線 AA）。
    ThickLine = 3,
    /// 塗りつぶし三角形（Half-Space エッジ関数）。
    Triangle = 4,
    /// テクスチャクワッド（`BlitImage` / `BlitStream`）。
    TexturedQuad = 5,
    /// グリフマスク（`R8Unorm` 単一チャネルまたは `Rgba8Unorm` Dual-Source）。
    GlyphMask = 6,
}

/// 16 バイト Push Constants（Set 0..1 共通、VERTEX | FRAGMENT 可視）。
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct GpuPushConstants {
    pub target_width_px: u32,
    pub target_height_px: u32,
    pub record_base_index: u32,
    pub flags: u32,
}

impl GpuPushConstants {
    /// Push Constants を構築します。
    pub const fn new(
        target_width_px: u32,
        target_height_px: u32,
        record_base_index: u32,
        flags: u32,
    ) -> Self {
        Self {
            target_width_px,
            target_height_px,
            record_base_index,
            flags,
        }
    }

    /// Little-Endian 16 バイト配列へ変換します。
    pub const fn to_le_bytes(&self) -> [u8; 16] {
        let [a0, a1, a2, a3] = self.target_width_px.to_le_bytes();
        let [b0, b1, b2, b3] = self.target_height_px.to_le_bytes();
        let [c0, c1, c2, c3] = self.record_base_index.to_le_bytes();
        let [d0, d1, d2, d3] = self.flags.to_le_bytes();
        [
            a0, a1, a2, a3, b0, b1, b2, b3, c0, c1, c2, c3, d0, d1, d2, d3,
        ]
    }
}

/// テクスチャ転送元矩形と全体寸法の 4 ワードパック（`w12..w15`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuSrcRegion {
    pub src_x: u16,
    pub src_y: u16,
    pub src_w: u16,
    pub src_h: u16,
    pub tex_total_w: u32,
    pub tex_total_h: u32,
}

impl GpuSrcRegion {
    /// `u32` 座標から 16-bit パック済み `GpuSrcRegion` を構築します。
    pub const fn from_u32(
        src_x: u32,
        src_y: u32,
        src_w: u32,
        src_h: u32,
        tex_total_w: u32,
        tex_total_h: u32,
    ) -> Self {
        Self {
            src_x: if src_x > 0xFFFF { 0xFFFF } else { src_x as u16 },
            src_y: if src_y > 0xFFFF { 0xFFFF } else { src_y as u16 },
            src_w: if src_w > 0xFFFF { 0xFFFF } else { src_w as u16 },
            src_h: if src_h > 0xFFFF { 0xFFFF } else { src_h as u16 },
            tex_total_w,
            tex_total_h,
        }
    }

    const fn pack_w12(self) -> u32 {
        (self.src_x as u32) | ((self.src_y as u32) << 16)
    }

    const fn pack_w13(self) -> u32 {
        (self.src_w as u32) | ((self.src_h as u32) << 16)
    }
}

/// `StorageBuffer` 格納用の 64 バイト（`4 × uvec4`）統一インスタンスレコード。
///
/// - `uvec4 #0 (w0..w3)`: 事前クリップ済みスクリーン発行クワッド `(qx0, qy0, qx1, qy1)`
/// - `uvec4 #1 (w4..w7)`: `w4 = (order & 0xFFFF) | (kind << 16) | (flags << 24)`, `w5 = primary_bgra8`, `w6 = secondary_bgra8`, `w7 = texture_slot`
/// - `uvec4 #2 (w8..w11)`: 元の幾何座標 A
/// - `uvec4 #3 (w12..w15)`: 元の幾何座標 B またはテクスチャ転送元・全体寸法
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct GpuDrawRecord {
    pub words: [u32; GPU_DRAW_RECORD_WORDS],
}

impl GpuDrawRecord {
    /// 単色矩形レコードを構築します。
    pub const fn solid_rect(quad: RectPx, order: u32, color: ColorBgra8) -> Self {
        let (qx0, qy0, qx1, qy1) = rect_to_span_u32(quad);
        let w4 = pack_meta(order, GpuPrimKind::SolidRect, 0);
        Self {
            words: [
                qx0,
                qy0,
                qx1,
                qy1,
                w4,
                color.to_u32_le(),
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        }
    }

    /// 角丸矩形（任意枠線幅対応）レコードを構築します。
    #[allow(clippy::too_many_arguments)]
    pub const fn rounded_rect(
        quad: RectPx,
        orig: RectPx,
        order: u32,
        fill: ColorBgra8,
        border: ColorBgra8,
        radius_px: u16,
        border_width_px: u16,
    ) -> Self {
        let (qx0, qy0, qx1, qy1) = rect_to_span_u32(quad);
        let flags = if border_width_px > 0 {
            GPU_PRIM_FLAG_HAS_BORDER
        } else {
            0
        };
        let w4 = pack_meta(order, GpuPrimKind::RoundedRect, flags);
        Self {
            words: [
                qx0,
                qy0,
                qx1,
                qy1,
                w4,
                fill.to_u32_le(),
                border.to_u32_le(),
                0,
                orig.x as u32,
                orig.y as u32,
                orig.width,
                orig.height,
                radius_px as u32,
                border_width_px as u32,
                0,
                0,
            ],
        }
    }

    /// 線分（`thickness_px >= 1`）レコードを構築します。
    pub const fn thick_line(
        quad: RectPx,
        order: u32,
        p0: PointPx,
        p1: PointPx,
        thickness_px: u32,
        color: ColorBgra8,
    ) -> Self {
        let (qx0, qy0, qx1, qy1) = rect_to_span_u32(quad);
        let w4 = pack_meta(order, GpuPrimKind::ThickLine, 0);
        Self {
            words: [
                qx0,
                qy0,
                qx1,
                qy1,
                w4,
                color.to_u32_le(),
                0,
                0,
                p0.x as u32,
                p0.y as u32,
                p1.x as u32,
                p1.y as u32,
                thickness_px,
                0,
                0,
                0,
            ],
        }
    }

    /// 塗りつぶし三角形レコードを構築します。
    pub const fn triangle(
        quad: RectPx,
        order: u32,
        p0: PointPx,
        p1: PointPx,
        p2: PointPx,
        fill: ColorBgra8,
    ) -> Self {
        let (qx0, qy0, qx1, qy1) = rect_to_span_u32(quad);
        let w4 = pack_meta(order, GpuPrimKind::Triangle, 0);
        Self {
            words: [
                qx0,
                qy0,
                qx1,
                qy1,
                w4,
                fill.to_u32_le(),
                0,
                0,
                p0.x as u32,
                p0.y as u32,
                p1.x as u32,
                p1.y as u32,
                p2.x as u32,
                p2.y as u32,
                0,
                0,
            ],
        }
    }

    /// テクスチャクワッド（`BlitImage` / `BlitStream`）レコードを構築します。
    #[allow(clippy::too_many_arguments)]
    pub const fn textured_quad(
        quad: RectPx,
        orig: RectPx,
        order: u32,
        tint: ColorBgra8,
        texture_slot: u32,
        src: GpuSrcRegion,
        linear_filter: bool,
    ) -> Self {
        let (qx0, qy0, qx1, qy1) = rect_to_span_u32(quad);
        let flags = if linear_filter {
            GPU_PRIM_FLAG_LINEAR
        } else {
            0
        };
        let w4 = pack_meta(order, GpuPrimKind::TexturedQuad, flags);
        Self {
            words: [
                qx0,
                qy0,
                qx1,
                qy1,
                w4,
                tint.to_u32_le(),
                0,
                texture_slot,
                orig.x as u32,
                orig.y as u32,
                orig.width,
                orig.height,
                src.pack_w12(),
                src.pack_w13(),
                src.tex_total_w,
                src.tex_total_h,
            ],
        }
    }

    /// グリフマスク（`R8Unorm` または `Rgba8Unorm` Dual-Source）レコードを構築します。
    pub const fn glyph_mask(
        quad: RectPx,
        orig: RectPx,
        order: u32,
        fg_premul: ColorBgra8,
        atlas_texture_slot: u32,
        src: GpuSrcRegion,
    ) -> Self {
        let (qx0, qy0, qx1, qy1) = rect_to_span_u32(quad);
        let w4 = pack_meta(order, GpuPrimKind::GlyphMask, 0);
        Self {
            words: [
                qx0,
                qy0,
                qx1,
                qy1,
                w4,
                fg_premul.to_u32_le(),
                0,
                atlas_texture_slot,
                orig.x as u32,
                orig.y as u32,
                orig.width,
                orig.height,
                src.pack_w12(),
                src.pack_w13(),
                src.tex_total_w,
                src.tex_total_h,
            ],
        }
    }

    /// レコードの Little-Endian 64 バイト表現を追記します。
    pub fn push_le_bytes(&self, out: &mut alloc::vec::Vec<u8>) {
        for &w in &self.words {
            out.extend_from_slice(&w.to_le_bytes());
        }
    }

    /// Little-Endian 64 バイト配列へ変換します。
    pub fn to_le_bytes(&self) -> [u8; GPU_DRAW_RECORD_SIZE] {
        let mut out = [0u8; GPU_DRAW_RECORD_SIZE];
        for (dst_chunk, &word) in out.chunks_exact_mut(4).zip(self.words.iter()) {
            dst_chunk.copy_from_slice(&word.to_le_bytes());
        }
        out
    }

    /// 格納されている `order` 値を返します。
    pub const fn order(&self) -> u32 {
        let [_, _, _, _, w4, ..] = self.words;
        w4 & 0xFFFF
    }
}

const fn pack_meta(order: u32, kind: GpuPrimKind, flags: u8) -> u32 {
    let clamped_order = if order > MAX_EARLY_Z_ORDER {
        MAX_EARLY_Z_ORDER
    } else {
        order
    };
    clamped_order | ((kind as u32) << 16) | ((flags as u32) << 24)
}

const fn rect_to_span_u32(rect: RectPx) -> (u32, u32, u32, u32) {
    let x0 = rect.x as i64;
    let y0 = rect.y as i64;
    let x1_raw = x0.saturating_add(rect.width as i64);
    let y1_raw = y0.saturating_add(rect.height as i64);
    let x1 = if x1_raw > i32::MAX as i64 {
        i32::MAX
    } else if x1_raw < i32::MIN as i64 {
        i32::MIN
    } else {
        x1_raw as i32
    };
    let y1 = if y1_raw > i32::MAX as i64 {
        i32::MAX
    } else if y1_raw < i32::MIN as i64 {
        i32::MIN
    } else {
        y1_raw as i32
    };
    (x0 as i32 as u32, y0 as i32 as u32, x1 as u32, y1 as u32)
}

/// 補助関数：`PalWindowId` のキー一致判定（将来の複数ウィンドウ管理用）。
#[inline]
pub const fn window_id_eq(a: PalWindowId, b: PalWindowId) -> bool {
    a.index == b.index && a.generation == b.generation
}
