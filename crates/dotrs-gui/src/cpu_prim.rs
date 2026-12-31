use dotrs_font::{
    CanvasMut, ClipRect, DfntFont, GlyphBitmapView, GlyphId, PixelFormat, RasterBuffer,
    RasterScratch, SurfacePixelLayout, Tier0Font,
};

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::dl_types::{DlGlyphInstance, DlSrcRect};
use crate::error::GuiResult;
use crate::resources::{FontSlotId, ResourceStore};

/// CPU 描画先フレームバッファの借用ビュー。
pub struct FramebufView<'a> {
    pub pixels: &'a mut [u8],
    pub width: u32,
    pub height: u32,
    pub stride_bytes: u32,
}

/// ビットシフト法による FPU ゼロ整数平方根。
pub(crate) const fn isqrt_u64(n: u64) -> u64 {
    if n < 2 {
        return n;
    }
    let (mut op, mut res, mut one) = (n, 0u64, 1u64 << 62);
    while one > op {
        one >>= 2;
    }
    while one != 0 {
        if op >= res + one {
            op -= res + one;
            res = (res >> 1) + one;
        } else {
            res >>= 1;
        }
        one >>= 2;
    }
    res
}

/// 塗りつぶし矩形を `clip` 範囲内へ描画します。
pub fn draw_fill_rect(fb: &mut FramebufView<'_>, clip: RectPx, rect: RectPx, color: ColorBgra8) {
    if color.is_transparent() {
        return;
    }
    let Some(area) = rect.intersect(&clip) else {
        return;
    };
    let Some((x0, y0, x1, y1)) = clamp_to_fb(fb.width, fb.height, area) else {
        return;
    };
    let encoded = color.to_bytes();
    let opaque = color.is_opaque();
    for y in y0..y1 {
        if let Some(row) = row_span_mut(fb, y, x0, x1) {
            for slot in row.chunks_exact_mut(4) {
                if opaque {
                    slot.copy_from_slice(&encoded);
                } else {
                    blend_slot(slot, color);
                }
            }
        }
    }
}

/// 四隅の二重塗りを避けながら 4 矩形分解で枠線を描画します。
pub fn draw_border_rect(
    fb: &mut FramebufView<'_>,
    clip: RectPx,
    rect: RectPx,
    thickness_px: u32,
    color: ColorBgra8,
) {
    if thickness_px == 0 || rect.is_empty() || color.is_transparent() {
        return;
    }
    let double_t = thickness_px.saturating_mul(2);
    if rect.width <= double_t || rect.height <= double_t {
        draw_fill_rect(fb, clip, rect, color);
        return;
    }
    draw_fill_rect(
        fb,
        clip,
        RectPx::new(rect.x, rect.y, rect.width, thickness_px),
        color,
    );
    let inner_h = rect.height.saturating_sub(double_t);
    if let Ok(bot_i32) = i32::try_from(rect.height.saturating_sub(thickness_px))
        && let Some(by) = rect.y.checked_add(bot_i32)
    {
        draw_fill_rect(
            fb,
            clip,
            RectPx::new(rect.x, by, rect.width, thickness_px),
            color,
        );
    }
    if let Ok(t_i32) = i32::try_from(thickness_px)
        && let Some(mid_y) = rect.y.checked_add(t_i32)
    {
        draw_fill_rect(
            fb,
            clip,
            RectPx::new(rect.x, mid_y, thickness_px, inner_h),
            color,
        );
        if let Ok(rx_i32) = i32::try_from(rect.width.saturating_sub(thickness_px))
            && let Some(rx) = rect.x.checked_add(rx_i32)
        {
            draw_fill_rect(
                fb,
                clip,
                RectPx::new(rx, mid_y, thickness_px, inner_h),
                color,
            );
        }
    }
}

/// 整数 SDF アンチエイリアス付きの角丸矩形（任意枠線幅対応）を描画します。
pub fn draw_rounded_rect(
    fb: &mut FramebufView<'_>,
    clip: RectPx,
    rect: RectPx,
    radius_px: u16,
    border_width_px: u16,
    fill: ColorBgra8,
    border: ColorBgra8,
) {
    if rect.is_empty() {
        return;
    }
    let bw = (border_width_px as u32)
        .min(rect.width / 2)
        .min(rect.height / 2);
    if fill.is_transparent() && (bw == 0 || border.is_transparent()) {
        return;
    }
    let r = (radius_px as u32).min(rect.width / 2).min(rect.height / 2);
    if r == 0 {
        if bw == 0 {
            draw_fill_rect(fb, clip, rect, fill);
        } else {
            draw_border_rect(fb, clip, rect, bw, border);
            let iw = rect.width.saturating_sub(bw.saturating_mul(2));
            let ih = rect.height.saturating_sub(bw.saturating_mul(2));
            if iw > 0
                && ih > 0
                && let Ok(bw_i32) = i32::try_from(bw)
                && let (Some(ix), Some(iy)) =
                    (rect.x.checked_add(bw_i32), rect.y.checked_add(bw_i32))
            {
                draw_fill_rect(fb, clip, RectPx::new(ix, iy, iw, ih), fill);
            }
        }
        return;
    }
    let Some(area) = rect.intersect(&clip) else {
        return;
    };
    let Some((x0, y0, x1, y1)) = clamp_to_fb(fb.width, fb.height, area) else {
        return;
    };

    let (hx, hy) = (rect.width as i64, rect.height as i64);
    let mx = (rect.x as i64).saturating_mul(2).saturating_add(hx);
    let my = (rect.y as i64).saturating_mul(2).saturating_add(hy);
    let r2 = (r as i64).saturating_mul(2);
    let (ihx, ihy) = (hx.saturating_sub(r2), hy.saturating_sub(r2));
    let (r_q8, bw_q8) = ((r as i64) * 256, (bw as i64) * 256);

    for py in y0..y1 {
        let qy = (py as i64 * 2 + 1)
            .saturating_sub(my)
            .abs()
            .saturating_sub(ihy);
        let Some(row) = row_span_mut(fb, py, x0, x1) else {
            continue;
        };
        for (rel_x, slot) in row.chunks_exact_mut(4).enumerate() {
            let px = x0.saturating_add(rel_x) as i64;
            let qx = (px * 2 + 1).saturating_sub(mx).abs().saturating_sub(ihx);
            let sd_outer_q8 = rounded_box_sdf_q8(qx, qy, r_q8);
            let cov_outer = (128i64.saturating_sub(sd_outer_q8)).clamp(0, 255) as u8;
            if cov_outer == 0 {
                continue;
            }
            let src = if bw == 0 {
                fill.scale_coverage(cov_outer)
            } else {
                let sd_inner_q8 = sd_outer_q8.saturating_add(bw_q8);
                let cov_fill = (128i64.saturating_sub(sd_inner_q8)).clamp(0, 255) as u8;
                let cov_border = cov_outer.saturating_sub(cov_fill);
                ColorBgra8::blend_over_premul(
                    border.scale_coverage(cov_border),
                    fill.scale_coverage(cov_fill),
                )
            };
            if !src.is_transparent() {
                blend_slot(slot, src);
            }
        }
    }
}

/// 任意太さ（`thickness_px >= 1`）の純整数線分（太線時は AA 付き）を描画します。
pub fn draw_line(
    fb: &mut FramebufView<'_>,
    clip: RectPx,
    p0: PointPx,
    p1: PointPx,
    thickness_px: u32,
    color: ColorBgra8,
) {
    if thickness_px == 0 || color.is_transparent() {
        return;
    }
    let half_lo = (thickness_px / 2) as i64;
    if p0.y == p1.y {
        let x0 = (p0.x as i64).min(p1.x as i64);
        let x1 = (p0.x as i64).max(p1.x as i64).saturating_add(1);
        let y0 = (p0.y as i64).saturating_sub(half_lo);
        if let (Ok(rx), Ok(ry), Ok(rw)) = (
            i32::try_from(x0),
            i32::try_from(y0),
            u32::try_from(x1.saturating_sub(x0)),
        ) {
            draw_fill_rect(fb, clip, RectPx::new(rx, ry, rw, thickness_px), color);
        }
        return;
    }
    if p0.x == p1.x {
        let y0 = (p0.y as i64).min(p1.y as i64);
        let y1 = (p0.y as i64).max(p1.y as i64).saturating_add(1);
        let x0 = (p0.x as i64).saturating_sub(half_lo);
        if let (Ok(rx), Ok(ry), Ok(rh)) = (
            i32::try_from(x0),
            i32::try_from(y0),
            u32::try_from(y1.saturating_sub(y0)),
        ) {
            draw_fill_rect(fb, clip, RectPx::new(rx, ry, thickness_px, rh), color);
        }
        return;
    }
    if thickness_px == 1 {
        draw_line_bresenham(fb, clip, p0, p1, color);
        return;
    }

    let pad = (thickness_px as i64) / 2 + 1;
    let bx0 = (p0.x as i64).min(p1.x as i64).saturating_sub(pad);
    let by0 = (p0.y as i64).min(p1.y as i64).saturating_sub(pad);
    let bx1 = (p0.x as i64).max(p1.x as i64).saturating_add(pad + 1);
    let by1 = (p0.y as i64).max(p1.y as i64).saturating_add(pad + 1);
    let Some((x0, y0, x1, y1)) = clamp_span(fb.width, fb.height, clip, bx0, by0, bx1, by1) else {
        return;
    };

    let dx = (p1.x as i64).saturating_sub(p0.x as i64);
    let dy = (p1.y as i64).saturating_sub(p0.y as i64);
    let len_sq = dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy));
    let half_q8 = (thickness_px as i64).saturating_mul(128);

    for py in y0..y1 {
        let vy = (py as i64).saturating_sub(p0.y as i64);
        let Some(row) = row_span_mut(fb, py, x0, x1) else {
            continue;
        };
        for (rel_x, slot) in row.chunks_exact_mut(4).enumerate() {
            let vx = (x0.saturating_add(rel_x) as i64).saturating_sub(p0.x as i64);
            let (nx_q8, ny_q8) = if len_sq == 0 {
                (vx.saturating_mul(256), vy.saturating_mul(256))
            } else {
                let dot = vx.saturating_mul(dx).saturating_add(vy.saturating_mul(dy));
                let t_q12 = if dot <= 0 {
                    0
                } else if dot >= len_sq {
                    4096
                } else {
                    dot.saturating_mul(4096) / len_sq
                };
                (
                    vx.saturating_mul(256)
                        .saturating_sub(dx.saturating_mul(t_q12) / 16),
                    vy.saturating_mul(256)
                        .saturating_sub(dy.saturating_mul(t_q12) / 16),
                )
            };
            let (nxa, nya) = (nx_q8.unsigned_abs(), ny_q8.unsigned_abs());
            let dist_sq = nxa
                .saturating_mul(nxa)
                .saturating_add(nya.saturating_mul(nya));
            let dist_q8 = isqrt_u64(dist_sq) as i64;
            let cov = (half_q8.saturating_add(128).saturating_sub(dist_q8)).clamp(0, 255) as u8;
            if cov != 0 {
                blend_slot(slot, color.scale_coverage(cov));
            }
        }
    }
}

/// 整数エッジ関数（Half-Space 法）で塗りつぶし三角形を描画します。
pub fn draw_fill_triangle(
    fb: &mut FramebufView<'_>,
    clip: RectPx,
    p0: PointPx,
    p1: PointPx,
    p2: PointPx,
    fill: ColorBgra8,
) {
    if fill.is_transparent() {
        return;
    }
    let area = edge_fn(
        p0.x as i64,
        p0.y as i64,
        p1.x as i64,
        p1.y as i64,
        p2.x as i64,
        p2.y as i64,
    );
    if area == 0 {
        return;
    }
    let (v0, v1, v2) = if area > 0 { (p0, p1, p2) } else { (p0, p2, p1) };
    let bx0 = (v0.x as i64).min(v1.x as i64).min(v2.x as i64);
    let by0 = (v0.y as i64).min(v1.y as i64).min(v2.y as i64);
    let bx1 = (v0.x as i64)
        .max(v1.x as i64)
        .max(v2.x as i64)
        .saturating_add(1);
    let by1 = (v0.y as i64)
        .max(v1.y as i64)
        .max(v2.y as i64)
        .saturating_add(1);
    let Some((x0, y0, x1, y1)) = clamp_span(fb.width, fb.height, clip, bx0, by0, bx1, by1) else {
        return;
    };

    let (ax, ay) = (v0.x as i64 * 2, v0.y as i64 * 2);
    let (bx, by) = (v1.x as i64 * 2, v1.y as i64 * 2);
    let (cx, cy) = (v2.x as i64 * 2, v2.y as i64 * 2);
    let encoded = fill.to_bytes();
    let opaque = fill.is_opaque();

    for py in y0..y1 {
        let sy = py as i64 * 2 + 1;
        let Some(row) = row_span_mut(fb, py, x0, x1) else {
            continue;
        };
        for (rel_x, slot) in row.chunks_exact_mut(4).enumerate() {
            let sx = x0.saturating_add(rel_x) as i64 * 2 + 1;
            if edge_fn(ax, ay, bx, by, sx, sy) >= 0
                && edge_fn(bx, by, cx, cy, sx, sy) >= 0
                && edge_fn(cx, cy, ax, ay, sx, sy) >= 0
            {
                if opaque {
                    slot.copy_from_slice(&encoded);
                } else {
                    blend_slot(slot, fill);
                }
            }
        }
    }
}

/// Premultiplied BGRA8 画像・ストリームを Nearest または整数 Bilinear で転送します。
#[allow(clippy::too_many_arguments)]
pub fn draw_blit(
    fb: &mut FramebufView<'_>,
    clip: RectPx,
    dst: RectPx,
    src_w: u32,
    src_h: u32,
    src_pixels: &[u8],
    src_rect: Option<DlSrcRect>,
    tint: ColorBgra8,
    linear_filter: bool,
) {
    if dst.is_empty() || src_w == 0 || src_h == 0 || tint.is_transparent() {
        return;
    }
    let Some(area) = dst.intersect(&clip) else {
        return;
    };
    let Some((x0, y0, x1, y1)) = clamp_to_fb(fb.width, fb.height, area) else {
        return;
    };
    let (sx0, sy0, sw, sh) = match src_rect {
        Some(sr) => {
            if sr.x >= src_w || sr.y >= src_h || sr.width == 0 || sr.height == 0 {
                return;
            }
            let cw = sr.width.min(src_w.saturating_sub(sr.x));
            let ch = sr.height.min(src_h.saturating_sub(sr.y));
            if cw == 0 || ch == 0 {
                return;
            }
            (sr.x, sr.y, cw, ch)
        }
        None => (0, 0, src_w, src_h),
    };

    let apply_tint = tint != ColorBgra8::WHITE;
    let (dst_w, dst_h) = (dst.width as u64, dst.height as u64);
    for py in y0..y1 {
        let dy = (py as i64).saturating_sub(dst.y as i64).max(0) as u64;
        let Some(row) = row_span_mut(fb, py, x0, x1) else {
            continue;
        };
        for (rel_x, slot) in row.chunks_exact_mut(4).enumerate() {
            let dx = (x0.saturating_add(rel_x) as i64)
                .saturating_sub(dst.x as i64)
                .max(0) as u64;
            let mut sample = if linear_filter {
                sample_bilinear(src_w, src_pixels, sx0, sy0, sw, sh, dx, dy, dst_w, dst_h)
            } else {
                let u = sx0.saturating_add(((dx.saturating_mul(sw as u64)) / dst_w) as u32);
                let v = sy0.saturating_add(((dy.saturating_mul(sh as u64)) / dst_h) as u32);
                read_src_px(src_w, src_pixels, u.min(src_w - 1), v.min(src_h - 1))
            };
            if apply_tint {
                sample = sample.modulate_premul(tint);
            }
            if !sample.is_transparent() {
                blend_slot(slot, sample);
            }
        }
    }
}

/// `DrawGlyphRun` を `Tier0Font` / `DfntFont` と `CanvasMut` 経由で描画します。
#[allow(clippy::too_many_arguments)]
pub fn draw_glyph_run(
    fb: &mut FramebufView<'_>,
    clip: RectPx,
    font_slot: u16,
    ppem_px: u16,
    glyphs: &[DlGlyphInstance],
    resources: &ResourceStore,
    tier0: &Tier0Font,
    scratch: &mut RasterScratch,
    raster_buf: &mut RasterBuffer,
) -> GuiResult<()> {
    if glyphs.is_empty() || clip.is_empty() {
        return Ok(());
    }
    let clip_rect = ClipRect {
        x: clip.x,
        y: clip.y,
        width: clip.width,
        height: clip.height,
    };

    if font_slot == FontSlotId::TIER0.0 {
        for inst in glyphs {
            let fg = ColorBgra8::from_bytes(inst.fg_bgra8);
            if fg.is_transparent() {
                continue;
            }
            let ch = match char::from_u32(inst.glyph_id) {
                Some(c) => c,
                None => '\u{FFFD}',
            };
            let view = tier0.resolve_char(ch);
            blit_glyph_color(fb, inst.x_px, inst.baseline_y_px, &view, fg, clip_rect)?;
        }
        return Ok(());
    }

    let Some((dfnt_bytes, _rev)) = resources.font_entry(FontSlotId(font_slot)) else {
        return Ok(());
    };
    let dfnt = DfntFont::try_load(dfnt_bytes)?;
    for inst in glyphs {
        let fg = ColorBgra8::from_bytes(inst.fg_bgra8);
        if fg.is_transparent() {
            continue;
        }
        if let Some(resolved) = dfnt.try_resolve_glyph_bitmap(
            GlyphId(inst.glyph_id),
            ppem_px,
            PixelFormat::Alpha8bpp,
            scratch,
            raster_buf,
        )? {
            blit_glyph_color(
                fb,
                inst.x_px,
                inst.baseline_y_px,
                resolved.as_view(),
                fg,
                clip_rect,
            )?;
        }
    }
    Ok(())
}

fn blit_glyph_color(
    fb: &mut FramebufView<'_>,
    x_px: i32,
    baseline_y_px: i32,
    view: &GlyphBitmapView<'_>,
    fg: ColorBgra8,
    clip_rect: ClipRect,
) -> GuiResult<()> {
    if view.width_px == 0 || view.height_px == 0 {
        return Ok(());
    }
    if fg.is_opaque() {
        let mut canvas = CanvasMut::try_from_slice(
            fb.pixels,
            fb.width,
            fb.height,
            fb.stride_bytes,
            SurfacePixelLayout::Bgra8,
        )?;
        // CanvasMut は RGBA 順を受け取るため R と B を正しく並べ替える
        canvas.try_blit_glyph(
            x_px,
            baseline_y_px,
            view,
            [fg.r, fg.g, fg.b, 255],
            None,
            Some(clip_rect),
        )?;
        return Ok(());
    }
    let gx0 = (x_px as i64).saturating_add(view.bearing_x as i64);
    let gy0 = (baseline_y_px as i64).saturating_sub(view.bearing_y as i64);
    let gx1 = gx0.saturating_add(view.width_px as i64);
    let gy1 = gy0.saturating_add(view.height_px as i64);
    let clip_px = RectPx::new(clip_rect.x, clip_rect.y, clip_rect.width, clip_rect.height);
    let Some((dx0, dy0, dx1, dy1)) = clamp_span(fb.width, fb.height, clip_px, gx0, gy0, gx1, gy1)
    else {
        return Ok(());
    };
    for py in dy0..dy1 {
        let sy = (py as i64).saturating_sub(gy0) as usize;
        let row_start = sy.saturating_mul(view.row_stride_bytes);
        let Some(dst_row) = row_span_mut(fb, py, dx0, dx1) else {
            continue;
        };
        for (rel_x, slot) in dst_row.chunks_exact_mut(4).enumerate() {
            let sx = (dx0.saturating_add(rel_x) as i64).saturating_sub(gx0) as usize;
            let cov = read_glyph_cov(view, row_start, sx);
            if cov != 0 {
                blend_slot(slot, fg.scale_coverage(cov));
            }
        }
    }
    Ok(())
}

fn read_glyph_cov(view: &GlyphBitmapView<'_>, row_start: usize, sx: usize) -> u8 {
    match view.format {
        PixelFormat::Mono1bpp => match view.data.get(row_start.saturating_add(sx / 8)) {
            Some(&b) if (b & (0x80u8 >> (sx & 7))) != 0 => 255,
            _ => 0,
        },
        PixelFormat::Alpha8bpp => view
            .data
            .get(row_start.saturating_add(sx))
            .copied()
            .unwrap_or(0),
        PixelFormat::SubpixelRgb24 => {
            let base = row_start.saturating_add(sx.saturating_mul(3));
            let r = view.data.get(base).copied().unwrap_or(0) as u32;
            let g = view.data.get(base.saturating_add(1)).copied().unwrap_or(0) as u32;
            let b = view.data.get(base.saturating_add(2)).copied().unwrap_or(0) as u32;
            ((r + g + b) / 3) as u8
        }
    }
}

fn rounded_box_sdf_q8(qx: i64, qy: i64, r_q8: i64) -> i64 {
    if qx > 0 && qy > 0 {
        let sx = qx.min(1_000_000).saturating_mul(128);
        let sy = qy.min(1_000_000).saturating_mul(128);
        let sq = (sx.saturating_mul(sx) as u64).saturating_add(sy.saturating_mul(sy) as u64);
        (isqrt_u64(sq) as i64).saturating_sub(r_q8)
    } else {
        qx.max(qy).saturating_mul(128).saturating_sub(r_q8)
    }
}

fn draw_line_bresenham(
    fb: &mut FramebufView<'_>,
    clip: RectPx,
    p0: PointPx,
    p1: PointPx,
    color: ColorBgra8,
) {
    let (mut x, mut y) = (p0.x as i64, p0.y as i64);
    let (x1, y1) = (p1.x as i64, p1.y as i64);
    let (dx, sx) = ((x1 - x).abs(), if x < x1 { 1i64 } else { -1i64 });
    let (dy, sy) = (-(y1 - y).abs(), if y < y1 { 1i64 } else { -1i64 });
    let mut err = dx + dy;
    let (cx0, cy0) = ((clip.x as i64).max(0), (clip.y as i64).max(0));
    let (cx1, cy1) = (
        clip.right().min(fb.width as i64),
        clip.bottom().min(fb.height as i64),
    );

    loop {
        if x >= cx0
            && x < cx1
            && y >= cy0
            && y < cy1
            && let Some(slot) =
                row_span_mut(fb, y as usize, x as usize, (x as usize).saturating_add(1))
        {
            blend_slot(slot, color);
        }
        if x == x1 && y == y1 {
            break;
        }
        let e2 = err.saturating_mul(2);
        if e2 >= dy {
            if x == x1 {
                break;
            }
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            if y == y1 {
                break;
            }
            err += dx;
            y += sy;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn sample_bilinear(
    src_w: u32,
    src_pixels: &[u8],
    sx0: u32,
    sy0: u32,
    sw: u32,
    sh: u32,
    dx: u64,
    dy: u64,
    dst_w: u64,
    dst_h: u64,
) -> ColorBgra8 {
    let u_q8 = (((dx * 2 + 1).saturating_mul(sw as u64).saturating_mul(128) / dst_w) as i64 - 128)
        .clamp(0, (sw.saturating_sub(1) as i64) * 256);
    let v_q8 = (((dy * 2 + 1).saturating_mul(sh as u64).saturating_mul(128) / dst_h) as i64 - 128)
        .clamp(0, (sh.saturating_sub(1) as i64) * 256);
    let max_x = sx0.saturating_add(sw - 1);
    let max_y = sy0.saturating_add(sh - 1);
    let ix0 = sx0.saturating_add((u_q8 >> 8) as u32).min(max_x);
    let iy0 = sy0.saturating_add((v_q8 >> 8) as u32).min(max_y);
    let ix1 = ix0.saturating_add(1).min(max_x);
    let iy1 = iy0.saturating_add(1).min(max_y);
    let (fx, fy) = ((u_q8 & 255) as u32, (v_q8 & 255) as u32);
    let c00 = read_src_px(src_w, src_pixels, ix0, iy0);
    let c10 = read_src_px(src_w, src_pixels, ix1, iy0);
    let c01 = read_src_px(src_w, src_pixels, ix0, iy1);
    let c11 = read_src_px(src_w, src_pixels, ix1, iy1);
    let (w00, w10) = ((256 - fx) * (256 - fy), fx * (256 - fy));
    let (w01, w11) = ((256 - fx) * fy, fx * fy);
    let lerp = |a: u8, b: u8, c: u8, d: u8| -> u8 {
        ((a as u32 * w00 + b as u32 * w10 + c as u32 * w01 + d as u32 * w11 + 32_768) >> 16)
            .min(255) as u8
    };
    ColorBgra8::from_premul(
        lerp(c00.b, c10.b, c01.b, c11.b),
        lerp(c00.g, c10.g, c01.g, c11.g),
        lerp(c00.r, c10.r, c01.r, c11.r),
        lerp(c00.a, c10.a, c01.a, c11.a),
    )
}

fn read_src_px(src_w: u32, src_pixels: &[u8], x: u32, y: u32) -> ColorBgra8 {
    let off = ((y as usize)
        .saturating_mul(src_w as usize)
        .saturating_add(x as usize))
    .saturating_mul(4);
    match src_pixels.get(off..off.saturating_add(4)) {
        Some(&[b, g, r, a]) => ColorBgra8::from_premul(b, g, r, a),
        _ => ColorBgra8::TRANSPARENT,
    }
}

fn row_span_mut<'a>(
    fb: &'a mut FramebufView<'_>,
    y: usize,
    x0: usize,
    x1: usize,
) -> Option<&'a mut [u8]> {
    let row_off = y.saturating_mul(fb.stride_bytes as usize);
    fb.pixels.get_mut(
        row_off.saturating_add(x0.saturating_mul(4))..row_off.saturating_add(x1.saturating_mul(4)),
    )
}

fn blend_slot(slot: &mut [u8], src: ColorBgra8) {
    if let [b, g, r, a] = slot {
        let out = ColorBgra8::blend_over_premul(src, ColorBgra8::from_premul(*b, *g, *r, *a));
        *b = out.b;
        *g = out.g;
        *r = out.r;
        *a = out.a;
    }
}

const fn edge_fn(ax: i64, ay: i64, bx: i64, by: i64, px: i64, py: i64) -> i64 {
    (px - ax) * (by - ay) - (py - ay) * (bx - ax)
}

fn clamp_to_fb(width: u32, height: u32, rect: RectPx) -> Option<(usize, usize, usize, usize)> {
    let x0 = (rect.x as i64).max(0);
    let y0 = (rect.y as i64).max(0);
    let x1 = rect.right().min(width as i64);
    let y1 = rect.bottom().min(height as i64);
    if x0 >= x1 || y0 >= y1 {
        None
    } else {
        Some((x0 as usize, y0 as usize, x1 as usize, y1 as usize))
    }
}

fn clamp_span(
    width: u32,
    height: u32,
    clip: RectPx,
    bx0: i64,
    by0: i64,
    bx1: i64,
    by1: i64,
) -> Option<(usize, usize, usize, usize)> {
    let x0 = bx0.max(clip.x as i64).max(0);
    let y0 = by0.max(clip.y as i64).max(0);
    let x1 = bx1.min(clip.right()).min(width as i64);
    let y1 = by1.min(clip.bottom()).min(height as i64);
    if x0 >= x1 || y0 >= y1 {
        None
    } else {
        Some((x0 as usize, y0 as usize, x1 as usize, y1 as usize))
    }
}
