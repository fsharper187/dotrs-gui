use alloc::vec;
use alloc::vec::Vec;

use dotrs_font::{CellWidth, WidthProfile};

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::dl_codec::{DisplayList, DisplayListBuilder};
use crate::dl_types::{DlGlyphInstance, DlSrcRect};
use crate::error::GuiResult;
use crate::occlusion::OcclusionCuller;
use crate::reactive::{SignalId, StreamSignal};
use crate::resources::{FontSlotId, ImageId, StreamSlotId};
use crate::ui::types::{BorderSpec, LayerId};

const TIER0_HALF_CELL_PX: u8 = 8;
const TIER0_LINE_HEIGHT_PX: u8 = 16;
const TIER0_TAB_STOP_CELLS: u16 = 4;
const TIER0_ASCENDER_PX: i32 = 13;

#[derive(Clone, Debug)]
enum PaintCmd {
    Occluder(RectPx),
    FillRect(RectPx, ColorBgra8),
    BorderRect(RectPx, u32, ColorBgra8),
    RoundedRect(RectPx, u16, u16, ColorBgra8, ColorBgra8),
    Line(PointPx, PointPx, u32, ColorBgra8),
    Triangle(PointPx, PointPx, PointPx, ColorBgra8),
    GlyphRun(FontSlotId, u16, RectPx, usize, usize, bool),
    Image(RectPx, ImageId, Option<DlSrcRect>, ColorBgra8, bool),
    Stream(RectPx, StreamSlotId, Option<DlSrcRect>, ColorBgra8, bool),
}

#[derive(Clone, Debug)]
struct PaintEntry {
    clip: RectPx,
    cmd: PaintCmd,
}

#[derive(Clone, Debug)]
struct Layered<T> {
    base: Vec<T>,
    floating: Vec<T>,
    popup: Vec<T>,
    overlay: Vec<T>,
}

impl<T> Default for Layered<T> {
    fn default() -> Self {
        Self {
            base: Vec::new(),
            floating: Vec::new(),
            popup: Vec::new(),
            overlay: Vec::new(),
        }
    }
}

impl<T> Layered<T> {
    fn get(&self, layer: LayerId) -> &Vec<T> {
        match layer {
            LayerId::Base => &self.base,
            LayerId::Floating => &self.floating,
            LayerId::Popup => &self.popup,
            LayerId::Overlay => &self.overlay,
        }
    }

    fn get_mut(&mut self, layer: LayerId) -> &mut Vec<T> {
        match layer {
            LayerId::Base => &mut self.base,
            LayerId::Floating => &mut self.floating,
            LayerId::Popup => &mut self.popup,
            LayerId::Overlay => &mut self.overlay,
        }
    }
}

/// 4 段 Z レイヤ別コマンド記録とオクルージョンカリング済み `DisplayList` 出力器。
#[derive(Clone, Debug)]
pub(crate) struct LayeredPaintRecorder {
    screen_rect: RectPx,
    dpi_scale_q8_8: u16,
    layers: Layered<PaintEntry>,
    glyph_arena: Vec<DlGlyphInstance>,
    referenced_streams: Vec<(SignalId, StreamSignal, StreamSlotId)>,
    stream_slots: Vec<(SignalId, StreamSlotId)>,
    next_stream_slot: u32,
}

impl LayeredPaintRecorder {
    pub(crate) fn new(
        width_px: u32,
        height_px: u32,
        dpi_scale_q8_8: u16,
        stream_slots: Vec<(SignalId, StreamSlotId)>,
        next_stream_slot: u32,
    ) -> Self {
        Self {
            screen_rect: RectPx::new(0, 0, width_px, height_px),
            dpi_scale_q8_8,
            layers: Layered::default(),
            glyph_arena: Vec::new(),
            referenced_streams: Vec::new(),
            stream_slots,
            next_stream_slot: next_stream_slot.max(1),
        }
    }

    pub(crate) fn take_stream_slot_table(&mut self) -> (Vec<(SignalId, StreamSlotId)>, u32) {
        (
            core::mem::take(&mut self.stream_slots),
            self.next_stream_slot,
        )
    }

    pub(crate) fn take_referenced_streams(
        &mut self,
    ) -> Vec<(SignalId, StreamSignal, StreamSlotId)> {
        core::mem::take(&mut self.referenced_streams)
    }

    fn assign_stream_slot(&mut self, sig_id: SignalId) -> StreamSlotId {
        if let Some((_, slot)) = self.stream_slots.iter().find(|(id, _)| *id == sig_id) {
            return *slot;
        }
        let slot = StreamSlotId(self.next_stream_slot);
        self.next_stream_slot = self.next_stream_slot.saturating_add(1).max(1);
        self.stream_slots.push((sig_id, slot));
        slot
    }

    fn record_stream_ref(&mut self, signal: &StreamSignal, slot: StreamSlotId) {
        let sig_id = signal.id();
        if !self
            .referenced_streams
            .iter()
            .any(|(id, _, _)| *id == sig_id)
        {
            self.referenced_streams.push((sig_id, signal.clone(), slot));
        }
    }

    fn push(&mut self, layer: LayerId, clip: RectPx, cmd: PaintCmd) {
        if !clip.is_empty() {
            self.layers.get_mut(layer).push(PaintEntry { clip, cmd });
        }
    }

    /// 手前→奥の逆順 CPU オクルージョンカリング後、奥→手前の Early-Z 順で `DisplayList` を構築します。
    pub(crate) fn try_finish_display_list(
        &self,
        width_px: u32,
        height_px: u32,
        dpi_scale_q8_8: u16,
        clear_color: ColorBgra8,
    ) -> GuiResult<DisplayList> {
        let mut culler = OcclusionCuller::new();
        let mut culled = Layered {
            base: vec![false; self.layers.base.len()],
            floating: vec![false; self.layers.floating.len()],
            popup: vec![false; self.layers.popup.len()],
            overlay: vec![false; self.layers.overlay.len()],
        };
        for layer in LayerId::ALL_DESC {
            let flags = culled.get_mut(layer);
            for (idx, entry) in self.layers.get(layer).iter().enumerate().rev() {
                if let PaintCmd::Occluder(rect) = entry.cmd {
                    if let Some(clipped) = rect.intersect(&entry.clip) {
                        culler.register_opaque_rect(clipped);
                    }
                    set_flag(flags, idx);
                    continue;
                }
                let Some(clipped) = cmd_bounds(&entry.cmd).intersect(&entry.clip) else {
                    set_flag(flags, idx);
                    continue;
                };
                if culler.is_occluded(clipped) {
                    set_flag(flags, idx);
                    continue;
                }
                register_occluder(&mut culler, &entry.cmd, entry.clip, clipped);
            }
        }

        let mut builder = DisplayListBuilder::new(width_px, height_px, dpi_scale_q8_8, clear_color);
        let root = RectPx::new(0, 0, width_px, height_px);
        let (mut last_clip, mut last_idx) = (root, 0u16);
        for layer in LayerId::ALL_ASC {
            let flags = culled.get(layer);
            for (idx, entry) in self.layers.get(layer).iter().enumerate() {
                if flags.get(idx).copied().unwrap_or(true) {
                    continue;
                }
                let ci = if entry.clip == root {
                    0
                } else if entry.clip == last_clip {
                    last_idx
                } else {
                    let pushed = builder.try_push_clip(entry.clip)?;
                    last_clip = entry.clip;
                    last_idx = pushed;
                    pushed
                };
                self.emit_cmd(&mut builder, ci, &entry.cmd)?;
            }
        }
        builder.try_build()
    }

    fn emit_cmd(&self, b: &mut DisplayListBuilder, ci: u16, cmd: &PaintCmd) -> GuiResult<()> {
        match cmd {
            PaintCmd::Occluder(_) => Ok(()),
            PaintCmd::FillRect(r, c) => b.try_fill_rect(ci, *r, *c),
            PaintCmd::BorderRect(r, t, c) => b.try_border_rect(ci, *r, *t, *c),
            PaintCmd::RoundedRect(r, rad, bw, f, bd) => {
                b.try_rounded_rect(ci, *r, *rad, *bw, *f, *bd)
            }
            PaintCmd::Line(p0, p1, t, c) => b.try_draw_line(ci, *p0, *p1, *t, *c),
            PaintCmd::Triangle(p0, p1, p2, f) => b.try_fill_triangle(ci, *p0, *p1, *p2, *f),
            PaintCmd::GlyphRun(slot, ppem, bounds, start, len, aa) => {
                let gs = self
                    .glyph_arena
                    .get(*start..start.saturating_add(*len))
                    .unwrap_or(&[]);
                b.try_draw_glyph_run(ci, *slot, *ppem, Some(*bounds), gs, *aa)
            }
            PaintCmd::Image(dst, id, src, tint, lin) => {
                b.try_blit_image(ci, *dst, *id, *src, *tint, *lin)
            }
            PaintCmd::Stream(dst, id, src, tint, lin) => {
                b.try_blit_stream(ci, *dst, *id, *src, *tint, *lin)
            }
        }
    }
}

/// 公開コントロール描画キャンバス（`DisplayList` v1 全 8 オペコード＋4 段 Z レイヤ対応）。
pub struct Painter<'a> {
    recorder: &'a mut LayeredPaintRecorder,
    layer: LayerId,
    clip: RectPx,
}

impl<'a> Painter<'a> {
    pub(crate) fn new(
        recorder: &'a mut LayeredPaintRecorder,
        layer: LayerId,
        clip: RectPx,
    ) -> Self {
        Self {
            recorder,
            layer,
            clip,
        }
    }

    pub const fn layer(&self) -> LayerId {
        self.layer
    }

    pub const fn clip_rect(&self) -> RectPx {
        self.clip
    }

    pub fn dpi_scale_q8_8(&self) -> u16 {
        self.recorder.dpi_scale_q8_8
    }

    pub fn register_opaque_occluder(&mut self, rect: RectPx) {
        if !rect.is_empty() {
            self.recorder
                .push(self.layer, self.clip, PaintCmd::Occluder(rect));
        }
    }

    pub fn with_clip(&mut self, sub_clip: RectPx, f: impl FnOnce(&mut Painter<'_>)) {
        let Some(next) = self.clip.intersect(&sub_clip) else {
            return;
        };
        let prev = self.clip;
        self.clip = next;
        f(self);
        self.clip = prev;
    }

    pub fn with_layer(&mut self, layer: LayerId, f: impl FnOnce(&mut Painter<'_>)) {
        let (prev_l, prev_c) = (self.layer, self.clip);
        self.layer = layer;
        self.clip = self.recorder.screen_rect;
        f(self);
        self.layer = prev_l;
        self.clip = prev_c;
    }

    pub fn fill_rect(&mut self, rect: RectPx, color: ColorBgra8) {
        if !rect.is_empty() && !color.is_transparent() {
            self.recorder
                .push(self.layer, self.clip, PaintCmd::FillRect(rect, color));
        }
    }

    pub fn border_rect(&mut self, rect: RectPx, thickness_px: u32, color: ColorBgra8) {
        if !rect.is_empty() && thickness_px > 0 && !color.is_transparent() {
            let cmd = PaintCmd::BorderRect(rect, thickness_px, color);
            self.recorder.push(self.layer, self.clip, cmd);
        }
    }

    pub fn rounded_rect(
        &mut self,
        rect: RectPx,
        radius_px: u16,
        fill: ColorBgra8,
        border: BorderSpec,
    ) {
        let has_bd = border.width_px > 0 && !border.color.is_transparent();
        if !rect.is_empty() && (!fill.is_transparent() || has_bd) {
            let cmd = PaintCmd::RoundedRect(rect, radius_px, border.width_px, fill, border.color);
            self.recorder.push(self.layer, self.clip, cmd);
        }
    }

    pub fn line(&mut self, p0: PointPx, p1: PointPx, thickness_px: u32, color: ColorBgra8) {
        if thickness_px > 0 && !color.is_transparent() {
            let cmd = PaintCmd::Line(p0, p1, thickness_px, color);
            self.recorder.push(self.layer, self.clip, cmd);
        }
    }

    pub fn fill_triangle(&mut self, p0: PointPx, p1: PointPx, p2: PointPx, fill: ColorBgra8) {
        if !fill.is_transparent() {
            let cmd = PaintCmd::Triangle(p0, p1, p2, fill);
            self.recorder.push(self.layer, self.clip, cmd);
        }
    }

    pub fn glyph_run(
        &mut self,
        font_slot: FontSlotId,
        ppem_px: u16,
        bounds: RectPx,
        glyphs: &[DlGlyphInstance],
        subpixel_aa: bool,
    ) {
        if !glyphs.is_empty() && !bounds.is_empty() {
            let start = self.recorder.glyph_arena.len();
            self.recorder.glyph_arena.extend_from_slice(glyphs);
            let cmd =
                PaintCmd::GlyphRun(font_slot, ppem_px, bounds, start, glyphs.len(), subpixel_aa);
            self.recorder.push(self.layer, self.clip, cmd);
        }
    }

    /// 内蔵 `Tier0Font`（8×16 等幅・`WidthProfile::MsGothicStrict`）で文字列を描画します。
    pub fn text(&mut self, pos: PointPx, text: &str, color: ColorBgra8) {
        if text.is_empty() || color.is_transparent() {
            return;
        }
        let fg = color.to_bytes();
        let start = self.recorder.glyph_arena.len();
        let profile = WidthProfile::MsGothicStrict;
        let (mut cx, mut ly) = (pos.x, pos.y);
        let (mut mx, mut my) = (pos.x, pos.y.saturating_add(TIER0_LINE_HEIGHT_PX as i32));
        let tab_px = (TIER0_HALF_CELL_PX as i32).saturating_mul(TIER0_TAB_STOP_CELLS as i32);
        for ch in text.chars() {
            match ch {
                '\n' => {
                    cx = pos.x;
                    ly = ly.saturating_add(TIER0_LINE_HEIGHT_PX as i32);
                    my = my.max(ly.saturating_add(TIER0_LINE_HEIGHT_PX as i32));
                }
                '\r' => {}
                '\t' => {
                    let next = ((cx.saturating_sub(pos.x).max(0) / tab_px).saturating_add(1))
                        .saturating_mul(tab_px);
                    cx = pos.x.saturating_add(next);
                    mx = mx.max(cx);
                }
                other => {
                    let cw = profile.classify_char(other);
                    if cw != CellWidth::Zero {
                        self.recorder.glyph_arena.push(DlGlyphInstance {
                            glyph_id: other as u32,
                            x_px: cx,
                            baseline_y_px: ly.saturating_add(TIER0_ASCENDER_PX),
                            fg_bgra8: fg,
                        });
                        cx = cx.saturating_add(cw.advance_px(TIER0_HALF_CELL_PX) as i32);
                        mx = mx.max(cx);
                    }
                }
            }
        }
        let len = self.recorder.glyph_arena.len().saturating_sub(start);
        if len > 0 {
            let w = (mx as i64)
                .saturating_sub(pos.x as i64)
                .clamp(1, u32::MAX as i64) as u32;
            let h = (my as i64)
                .saturating_sub(pos.y as i64)
                .clamp(1, u32::MAX as i64) as u32;
            let cmd = PaintCmd::GlyphRun(
                FontSlotId::TIER0,
                TIER0_LINE_HEIGHT_PX as u16,
                RectPx::new(pos.x, pos.y, w, h),
                start,
                len,
                false,
            );
            self.recorder.push(self.layer, self.clip, cmd);
        }
    }

    /// 矩形中央に整数ピクセルスナップで文字列を描画します（`rect` クリップ適用）。
    pub fn text_centered(&mut self, rect: RectPx, text: &str, color: ColorBgra8) {
        if rect.is_empty() || text.is_empty() || color.is_transparent() {
            return;
        }
        let m = WidthProfile::MsGothicStrict.measure_text(
            text,
            TIER0_HALF_CELL_PX,
            TIER0_LINE_HEIGHT_PX,
            TIER0_TAB_STOP_CELLS,
        );
        let dx = (rect.width as i64).saturating_sub(m.width_px as i64) / 2;
        let dy = (rect.height as i64).saturating_sub(m.height_px as i64) / 2;
        let px = (rect.x as i64)
            .saturating_add(dx)
            .clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        let py = (rect.y as i64)
            .saturating_add(dy)
            .clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        self.with_clip(rect, |p| p.text(PointPx::new(px, py), text, color));
    }

    pub fn image(
        &mut self,
        dst: RectPx,
        image_id: ImageId,
        src_rect: Option<DlSrcRect>,
        tint: ColorBgra8,
        linear_filter: bool,
    ) {
        if !dst.is_empty() && !tint.is_transparent() {
            let cmd = PaintCmd::Image(dst, image_id, src_rect, tint, linear_filter);
            self.recorder.push(self.layer, self.clip, cmd);
        }
    }

    pub fn stream(
        &mut self,
        dst: RectPx,
        stream_slot_id: StreamSlotId,
        src_rect: Option<DlSrcRect>,
        tint: ColorBgra8,
        linear_filter: bool,
    ) {
        if !dst.is_empty() && !tint.is_transparent() {
            let cmd = PaintCmd::Stream(dst, stream_slot_id, src_rect, tint, linear_filter);
            self.recorder.push(self.layer, self.clip, cmd);
        }
    }

    /// `StreamSignal` へ `StreamSlotId` を自動採番して転送します（`(0, 0)` の間は発行スキップ）。
    pub fn stream_signal(
        &mut self,
        dst: RectPx,
        signal: &StreamSignal,
        src_rect: Option<DlSrcRect>,
        tint: ColorBgra8,
        linear_filter: bool,
    ) {
        if dst.is_empty() || tint.is_transparent() {
            return;
        }
        let slot = self.recorder.assign_stream_slot(signal.id());
        self.recorder.record_stream_ref(signal, slot);
        let (sw, sh) = signal.dimensions_px();
        if sw > 0 && sh > 0 {
            self.stream(dst, slot, src_rect, tint, linear_filter);
        }
    }
}

fn set_flag(flags: &mut [bool], idx: usize) {
    if let Some(slot) = flags.get_mut(idx) {
        *slot = true;
    }
}

fn cmd_bounds(cmd: &PaintCmd) -> RectPx {
    match *cmd {
        PaintCmd::Occluder(r)
        | PaintCmd::FillRect(r, _)
        | PaintCmd::BorderRect(r, _, _)
        | PaintCmd::RoundedRect(r, _, _, _, _)
        | PaintCmd::GlyphRun(_, _, r, _, _, _)
        | PaintCmd::Image(r, _, _, _, _)
        | PaintCmd::Stream(r, _, _, _, _) => r,
        PaintCmd::Line(p0, p1, thick, _) => {
            if thick == 0 {
                return RectPx::new(0, 0, 0, 0);
            }
            let pad = (thick as i64) / 2 + 1;
            let x0 = (p0.x as i64).min(p1.x as i64).saturating_sub(pad);
            let y0 = (p0.y as i64).min(p1.y as i64).saturating_sub(pad);
            let x1 = (p0.x as i64).max(p1.x as i64).saturating_add(pad + 1);
            let y1 = (p0.y as i64).max(p1.y as i64).saturating_add(pad + 1);
            span_to_rect(x0, y0, x1, y1)
        }
        PaintCmd::Triangle(p0, p1, p2, _) => {
            let x0 = (p0.x as i64).min(p1.x as i64).min(p2.x as i64);
            let y0 = (p0.y as i64).min(p1.y as i64).min(p2.y as i64);
            let x1 = (p0.x as i64)
                .max(p1.x as i64)
                .max(p2.x as i64)
                .saturating_add(1);
            let y1 = (p0.y as i64)
                .max(p1.y as i64)
                .max(p2.y as i64)
                .saturating_add(1);
            span_to_rect(x0, y0, x1, y1)
        }
    }
}

fn register_occluder(culler: &mut OcclusionCuller, cmd: &PaintCmd, clip: RectPx, clipped: RectPx) {
    match *cmd {
        PaintCmd::FillRect(_, fill) if fill.is_opaque() => culler.register_opaque_rect(clipped),
        PaintCmd::RoundedRect(rect, rad, _, fill, _) if fill.is_opaque() => {
            let r = (rad as u32).min((rect.width / 2).min(rect.height / 2));
            if r == 0 {
                culler.register_opaque_rect(clipped);
            } else if clip.contains_rect(&rect) {
                culler.register_rounded_rect(rect, rad);
            } else if let Ok(ri) = i32::try_from(r) {
                let d = r.saturating_mul(2);
                let mut reg = |x: i32, y: i32, w: u32, h: u32| {
                    if let Some(c) = RectPx::new(x, y, w, h).intersect(&clip) {
                        culler.register_opaque_rect(c);
                    }
                };
                if rect.height > d
                    && let Some(hy) = rect.y.checked_add(ri)
                {
                    reg(rect.x, hy, rect.width, rect.height - d);
                }
                if rect.width > d
                    && let Some(vx) = rect.x.checked_add(ri)
                {
                    reg(vx, rect.y, rect.width - d, rect.height);
                }
            }
        }
        _ => {}
    }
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
