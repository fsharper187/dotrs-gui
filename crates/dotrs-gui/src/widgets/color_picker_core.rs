//! 純整数 HSV / RGB / Alpha / 16 進色変換と `ColorPicker` 描画・入力コア。

use alloc::string::String;

use dotrs_gui_pal::{CursorIcon, KeyCode};

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::ui::context::ControlCtx;
use crate::ui::painter::Painter;
use crate::ui::types::{UiCmd, rect_contains_point};

/// 8 桁／4 桁 16 進色文字列のアルファ位置規約。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HexAlphaOrder {
    Argb,
    Rgba,
}

/// 事前乗算なしの Straight RGBA8 カラー。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba8Straight {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Default for Rgba8Straight {
    fn default() -> Self {
        Self::rgb(0, 0, 0)
    }
}

const fn unmul(ch: u8, a: u32, half: u32) -> u8 {
    let v = (ch as u32 * 255 + half) / a;
    if v > 255 { 255 } else { v as u8 }
}
const fn hex_ch(n: u8) -> u8 {
    let v = n & 0x0F;
    if v < 10 { b'0' + v } else { b'A' + (v - 10) }
}
const fn hex_nib(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
const fn div_sym(num: i32, den: i32) -> i32 {
    if num >= 0 {
        (num + den / 2) / den
    } else {
        (num - den / 2) / den
    }
}

impl Rgba8Straight {
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }
    pub const fn to_premul_bgra8(self) -> ColorBgra8 {
        let a = self.a as u32;
        ColorBgra8::from_premul(
            ((self.b as u32 * a + 127) / 255) as u8,
            ((self.g as u32 * a + 127) / 255) as u8,
            ((self.r as u32 * a + 127) / 255) as u8,
            self.a,
        )
    }
    pub const fn from_premul_bgra8(c: ColorBgra8) -> Self {
        if c.a == 0 {
            return Self::rgba(0, 0, 0, 0);
        }
        if c.a == 255 {
            return Self::rgba(c.r, c.g, c.b, 255);
        }
        let (a, h) = (c.a as u32, c.a as u32 / 2);
        Self::rgba(unmul(c.r, a, h), unmul(c.g, a, h), unmul(c.b, a, h), c.a)
    }
    pub fn write_hex_rgb(self, out: &mut [u8; 7]) -> &str {
        *out = [
            b'#',
            hex_ch(self.r >> 4),
            hex_ch(self.r),
            hex_ch(self.g >> 4),
            hex_ch(self.g),
            hex_ch(self.b >> 4),
            hex_ch(self.b),
        ];
        core::str::from_utf8(out).unwrap_or("#000000")
    }
    pub fn write_hex_argb(self, out: &mut [u8; 9]) -> &str {
        *out = [
            b'#',
            hex_ch(self.a >> 4),
            hex_ch(self.a),
            hex_ch(self.r >> 4),
            hex_ch(self.r),
            hex_ch(self.g >> 4),
            hex_ch(self.g),
            hex_ch(self.b >> 4),
            hex_ch(self.b),
        ];
        core::str::from_utf8(out).unwrap_or("#FF000000")
    }
    pub fn to_hex_string(self, include_alpha: bool) -> String {
        if include_alpha {
            let mut b = [0u8; 9];
            String::from(self.write_hex_argb(&mut b))
        } else {
            let mut b = [0u8; 7];
            String::from(self.write_hex_rgb(&mut b))
        }
    }
    pub fn try_parse_hex(text: &str) -> Option<Self> {
        Self::try_parse_hex_with_order(text, HexAlphaOrder::Argb)
    }
    pub fn try_parse_hex_with_order(text: &str, order: HexAlphaOrder) -> Option<Self> {
        let t = text.trim();
        let body = t.strip_prefix('#').unwrap_or(t);
        let (mut d, mut n) = ([0u8; 8], 0usize);
        for b in body.bytes() {
            *d.get_mut(n)? = hex_nib(b)?;
            n += 1;
        }
        let [a, b, c, e, f, g, h, k] = d;
        let ord = |c0, c1, c2, c3| match order {
            HexAlphaOrder::Argb => Self::rgba(c1, c2, c3, c0),
            HexAlphaOrder::Rgba => Self::rgba(c0, c1, c2, c3),
        };
        match n {
            3 => Some(Self::rgb(a * 17, b * 17, c * 17)),
            4 => Some(ord(a * 17, b * 17, c * 17, e * 17)),
            6 => Some(Self::rgb((a << 4) | b, (c << 4) | e, (f << 4) | g)),
            8 => Some(ord((a << 4) | b, (c << 4) | e, (f << 4) | g, (h << 4) | k)),
            _ => None,
        }
    }
}

/// 純整数 HSVA 色空間表現（`h_deg: 0..360`, `s/v/a: 0..=255`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HsvaInt {
    pub h_deg: u16,
    pub s: u8,
    pub v: u8,
    pub a: u8,
}

impl HsvaInt {
    pub const fn new(h_deg: u16, s: u8, v: u8, a: u8) -> Self {
        let h_deg = h_deg % 360;
        Self { h_deg, s, v, a }
    }
    pub fn from_rgba(c: Rgba8Straight) -> Self {
        let (r, g, b) = (c.r as i32, c.g as i32, c.b as i32);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let d = max - min;
        let s = if max == 0 {
            0
        } else {
            ((d * 255 + max / 2) / max).clamp(0, 255) as u8
        };
        let hr = if d == 0 {
            0
        } else if max == r {
            div_sym(60 * (g - b), d)
        } else if max == g {
            120 + div_sym(60 * (b - r), d)
        } else {
            240 + div_sym(60 * (r - g), d)
        };
        Self::new((((hr % 360) + 360) % 360) as u16, s, max as u8, c.a)
    }
    pub fn to_rgba(self) -> Rgba8Straight {
        if self.s == 0 {
            return Rgba8Straight::rgba(self.v, self.v, self.v, self.a);
        }
        let (h, v, s) = ((self.h_deg % 360) as u32, self.v as u32, self.s as u32);
        let (sec, rem) = (h / 60, h % 60);
        let p = (v * (255 - s) + 127) / 255;
        let q = (v * (15_300 - s * rem) + 7_650) / 15_300;
        let t = (v * (15_300 - s * (60 - rem)) + 7_650) / 15_300;
        let (r, g, b) = match sec {
            0 => (v, t, p),
            1 => (q, v, p),
            2 => (p, v, t),
            3 => (p, q, v),
            4 => (t, p, v),
            _ => (v, p, q),
        };
        Rgba8Straight::rgba(r.min(255) as u8, g.min(255) as u8, b.min(255) as u8, self.a)
    }
}

/// 標準 16 色スウォッチパレット。
pub const DEFAULT_COLOR_SWATCHES: [Rgba8Straight; 16] = [
    Rgba8Straight::rgb(0, 0, 0),
    Rgba8Straight::rgb(96, 96, 96),
    Rgba8Straight::rgb(176, 176, 176),
    Rgba8Straight::rgb(255, 255, 255),
    Rgba8Straight::rgb(220, 53, 69),
    Rgba8Straight::rgb(253, 126, 20),
    Rgba8Straight::rgb(255, 193, 7),
    Rgba8Straight::rgb(140, 205, 50),
    Rgba8Straight::rgb(40, 167, 69),
    Rgba8Straight::rgb(23, 162, 184),
    Rgba8Straight::rgb(64, 156, 255),
    Rgba8Straight::rgb(13, 110, 253),
    Rgba8Straight::rgb(111, 66, 193),
    Rgba8Straight::rgb(214, 51, 132),
    Rgba8Straight::rgb(121, 85, 72),
    Rgba8Straight::rgba(64, 156, 255, 160),
];

/// 指定矩形を透過確認用の市松模様（チェッカーボード）で塗り分けます。
pub(crate) fn paint_checkerboard_rect(
    p: &mut Painter<'_>,
    r: RectPx,
    cell_px: u32,
    lt: ColorBgra8,
    dk: ColorBgra8,
) {
    if r.is_empty() {
        return;
    }
    let cell = cell_px.max(4);
    p.fill_rect(r, lt);
    let (cols, rows, rb, rr) = (
        r.width.div_ceil(cell),
        r.height.div_ceil(cell),
        r.bottom(),
        r.right(),
    );
    for row in 0..rows {
        let y = r.y.saturating_add((row.saturating_mul(cell)) as i32);
        let h = (rb - y as i64).clamp(0, cell as i64) as u32;
        let mut col = (row & 1) ^ 1;
        while h > 0 && col < cols {
            let x = r.x.saturating_add((col.saturating_mul(cell)) as i32);
            let w = (rr - x as i64).clamp(0, cell as i64) as u32;
            p.fill_rect(RectPx::new(x, y, w, h), dk);
            col = col.saturating_add(2);
        }
    }
}

/// カラーピッカー内の現在ドラッグ操作対象部位。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorDragPart {
    None,
    SvField,
    HueBar,
    AlphaBar,
}

/// カラーピッカーの色相保持済み状態。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorPickerState {
    rgba: Rgba8Straight,
    hsv: HsvaInt,
    active_drag: ColorDragPart,
    hex_editing: bool,
    hex_buf: String,
}

impl Default for ColorPickerState {
    fn default() -> Self {
        Self::new(Rgba8Straight::rgb(64, 156, 255))
    }
}

impl ColorPickerState {
    pub fn new(initial: Rgba8Straight) -> Self {
        Self {
            rgba: initial,
            hsv: HsvaInt::from_rgba(initial),
            active_drag: ColorDragPart::None,
            hex_editing: false,
            hex_buf: initial.to_hex_string(initial.a < 255),
        }
    }
    pub fn from_premul_bgra8(c: ColorBgra8) -> Self {
        Self::new(Rgba8Straight::from_premul_bgra8(c))
    }
    pub const fn rgba(&self) -> Rgba8Straight {
        self.rgba
    }
    pub const fn premul_bgra8(&self) -> ColorBgra8 {
        self.rgba.to_premul_bgra8()
    }
    pub const fn hsv(&self) -> HsvaInt {
        self.hsv
    }
    pub const fn active_drag(&self) -> ColorDragPart {
        self.active_drag
    }
    pub fn set_rgba(&mut self, c: Rgba8Straight) {
        self.rgba = c;
        self.hsv = if c.r == c.g && c.g == c.b {
            HsvaInt {
                h_deg: self.hsv.h_deg,
                s: 0,
                v: c.r,
                a: c.a,
            }
        } else {
            HsvaInt::from_rgba(c)
        };
        if !self.hex_editing {
            self.sync_hex();
        }
    }
    pub fn set_hsv(&mut self, hsv: HsvaInt) {
        let norm = HsvaInt::new(hsv.h_deg, hsv.s, hsv.v, hsv.a);
        (self.hsv, self.rgba) = (norm, norm.to_rgba());
        if !self.hex_editing {
            self.sync_hex();
        }
    }
    pub fn try_apply_hex(&mut self, hex: &str) -> bool {
        let Some(c) = Rgba8Straight::try_parse_hex(hex) else {
            return false;
        };
        self.set_rgba(c);
        true
    }
    fn sync_hex(&mut self) {
        self.hex_buf = self.rgba.to_hex_string(self.rgba.a < 255);
    }
}

pub(crate) struct PickerCfg<'a> {
    pub(crate) show_alpha: bool,
    pub(crate) show_swatches: bool,
    pub(crate) swatches: &'a [Rgba8Straight],
    pub(crate) show_hex_input: bool,
    pub(crate) show_channel_steppers: bool,
    pub(crate) width_logical: u32,
    pub(crate) sv_height_logical: u32,
    pub(crate) enabled: bool,
}

pub(crate) struct PickerStepOut {
    pub(crate) changed: bool,
    pub(crate) swatch_clicked: Option<usize>,
    pub(crate) hex_committed: bool,
    pub(crate) consume_enter: bool,
    pub(crate) consume_escape: bool,
}

pub(super) struct PickerLayout {
    pub(super) sv: RectPx,
    pub(super) hue: RectPx,
    pub(super) alpha: Option<RectPx>,
    pub(super) preview: Option<RectPx>,
    pub(super) hex: Option<RectPx>,
    pub(super) stepper_row: Option<RectPx>,
    pub(super) swatch_origin: Option<(i32, i32, u32, u32)>,
}

fn ratio_u16(pos: i32, org: i32, len: u32, max_v: i64) -> u16 {
    let span = len.saturating_sub(1).max(1) as i64;
    (((pos as i64 - org as i64).clamp(0, span) * max_v + span / 2) / span).clamp(0, max_v) as u16
}

pub(crate) fn run_color_picker_core<C: UiCmd>(
    ctx: &mut ControlCtx<'_, C>,
    st: &mut ColorPickerState,
    cfg: &PickerCfg<'_>,
    lay: &PickerLayout,
) -> (PickerStepOut, Option<PointPx>) {
    let (prev, eff) = (st.rgba, cfg.enabled && !ctx.is_disabled());
    let mut out = PickerStepOut {
        changed: false,
        swatch_clicked: None,
        hex_committed: false,
        consume_enter: false,
        consume_escape: false,
    };
    let extra_click = if eff {
        handle_input(ctx, st, lay, &mut out)
    } else {
        (st.active_drag, st.hex_editing) = (ColorDragPart::None, false);
        None
    };
    out.changed = st.rgba != prev;
    if !st.hex_editing && out.changed {
        st.sync_hex();
    }
    (out, extra_click)
}

pub(super) fn hex_view(st: &ColorPickerState) -> (bool, &str) {
    (st.hex_editing, st.hex_buf.as_str())
}

fn handle_input<C: UiCmd>(
    ctx: &mut ControlCtx<'_, C>,
    st: &mut ColorPickerState,
    lay: &PickerLayout,
    out: &mut PickerStepOut,
) -> Option<PointPx> {
    let mut extra_click = None;
    if ctx.drag_started()
        && let Some(pos) = ctx.pointer_press_pos_px()
    {
        st.active_drag = if rect_contains_point(lay.sv, pos) {
            ColorDragPart::SvField
        } else if rect_contains_point(lay.hue, pos) {
            ColorDragPart::HueBar
        } else if lay.alpha.is_some_and(|r| rect_contains_point(r, pos)) {
            ColorDragPart::AlphaBar
        } else {
            ColorDragPart::None
        };
        if st.active_drag != ColorDragPart::None {
            st.hex_editing = false;
            ctx.request_focus();
        }
    }
    if (ctx.dragged() || ctx.is_active() || ctx.drag_started())
        && let Some(pos) = ctx.pointer_pos_px()
    {
        match st.active_drag {
            ColorDragPart::SvField => {
                let s = ratio_u16(pos.x, lay.sv.x, lay.sv.width, 255) as u8;
                let v = 255u8.saturating_sub(ratio_u16(pos.y, lay.sv.y, lay.sv.height, 255) as u8);
                st.set_hsv(HsvaInt { s, v, ..st.hsv });
                ctx.request_repaint();
            }
            ColorDragPart::HueBar => {
                let h_deg = ratio_u16(pos.y, lay.hue.y, lay.hue.height, 359);
                st.set_hsv(HsvaInt { h_deg, ..st.hsv });
                ctx.request_repaint();
            }
            ColorDragPart::AlphaBar => {
                if let Some(ar) = lay.alpha {
                    let a = ratio_u16(pos.x, ar.x, ar.width, 255) as u8;
                    st.set_hsv(HsvaInt { a, ..st.hsv });
                    ctx.request_repaint();
                }
            }
            ColorDragPart::None => {}
        }
    }
    if ctx.drag_released() || !ctx.is_active() {
        st.active_drag = ColorDragPart::None;
    }
    if ctx.clicked()
        && let Some(pos) = ctx.pointer_press_pos_px()
    {
        if lay.hex.is_some_and(|hr| rect_contains_point(hr, pos)) {
            st.hex_editing = true;
            st.sync_hex();
            ctx.request_focus();
            ctx.request_repaint();
        } else {
            if st.hex_editing {
                st.hex_editing = false;
                st.sync_hex();
            }
            extra_click = Some(pos);
        }
    }
    if st.hex_editing && !ctx.has_focus() {
        st.hex_editing = false;
        st.sync_hex();
    }
    if st.hex_editing && ctx.has_focus() {
        let mut dirty = false;
        for &ch in ctx.text_inputs() {
            if (ch == '#' || ch.is_ascii_hexdigit()) && st.hex_buf.len() < 9 {
                st.hex_buf.push(ch);
                dirty = true;
            }
        }
        if ctx.key_pressed(KeyCode::Backspace) {
            st.hex_buf.pop();
            dirty = true;
        }
        if ctx.key_pressed(KeyCode::Enter) {
            let buf = st.hex_buf.clone();
            out.hex_committed = st.try_apply_hex(&buf);
            (st.hex_editing, out.consume_enter, dirty) = (false, true, true);
            st.sync_hex();
        } else if ctx.key_pressed(KeyCode::Escape) {
            (st.hex_editing, out.consume_escape, dirty) = (false, true, true);
            st.sync_hex();
        }
        if dirty {
            ctx.request_repaint();
        }
    }
    if ctx.is_hovered()
        && let Some(pos) = ctx.pointer_pos_px()
    {
        let ic = if lay.hex.is_some_and(|r| rect_contains_point(r, pos)) {
            CursorIcon::IBeam
        } else if rect_contains_point(lay.sv, pos) {
            CursorIcon::Crosshair
        } else {
            CursorIcon::Hand
        };
        ctx.set_cursor(ic);
    }
    extra_click
}
