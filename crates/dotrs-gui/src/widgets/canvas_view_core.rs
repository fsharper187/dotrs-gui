//! 有理数ズーム `ZoomScale`・Q8 サブピクセルパン・双方向座標変換・操作遷移コア。

use dotrs_gui_pal::{CursorIcon, KeyMod};

use crate::color::{PointPx, RectPx};
use crate::ui::types::rect_contains_point;

/// 標準ズーム段階定数（`10%` 〜 `1600%`、15 段階）。
pub const ZOOM_STEPS_PERCENT: [u32; 15] = [
    10, 16, 25, 33, 50, 67, 75, 100, 125, 150, 200, 300, 400, 800, 1600,
];

const MAX_ZOOM_TERM: u32 = 65_536;
const MAX_COORD_Q8: i64 = 1_i64 << 44;
const KEY_PAN_PX: i32 = 32;

const fn gcd_u32(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    if a == 0 { 1 } else { a }
}

const fn clamp_i64(v: i64, lo: i64, hi: i64) -> i64 {
    let v = if v < lo { lo } else { v };
    if v > hi { hi } else { v }
}

const fn clamp_q8(v: i64) -> i64 {
    clamp_i64(v, -MAX_COORD_Q8, MAX_COORD_Q8)
}

const fn mul_div_q8(val_q8: i64, num: u32, den: u32) -> i64 {
    let d = if den == 0 { 1 } else { den as i64 };
    let v = clamp_q8(val_q8) * (num as i64);
    let h = d / 2;
    if v >= 0 { (v + h) / d } else { (v - h) / d }
}

const fn scale_xy(x: i64, y: i64, n: u32, d: u32) -> (i64, i64) {
    (mul_div_q8(x, n, d), mul_div_q8(y, n, d))
}

pub(crate) const fn i32_clamp(v: i64) -> i32 {
    clamp_i64(v, i32::MIN as i64, i32::MAX as i64) as i32
}

pub(crate) const fn q8_to_px_i32(q8: i64) -> i32 {
    i32_clamp(q8.saturating_add(128) >> 8)
}

/// 既約化された有理数ズーム倍率（`1 <= num, den <= 65_536`、FPU 不使用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZoomScale {
    num: u32,
    den: u32,
}

impl Default for ZoomScale {
    fn default() -> Self {
        Self::ONE
    }
}

impl PartialOrd for ZoomScale {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ZoomScale {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        let lhs = (self.num as u64) * (other.den as u64);
        let rhs = (other.num as u64) * (self.den as u64);
        lhs.cmp(&rhs)
    }
}

impl ZoomScale {
    /// 等倍（`100%`）。
    pub const ONE: Self = Self { num: 1, den: 1 };
    /// パーセント値（`1..=65_536` クランプ・既約化）から生成します。
    pub const fn from_percent(pct: u32) -> Self {
        let p = clamp_i64(pct as i64, 1, MAX_ZOOM_TERM as i64) as u32;
        let g = gcd_u32(p, 100);
        Self {
            num: p / g,
            den: 100 / g,
        }
    }
    /// 整数倍率（`1..=65_536` クランプ）から生成します。
    pub const fn from_integer(factor: u32) -> Self {
        let f = clamp_i64(factor as i64, 1, MAX_ZOOM_TERM as i64) as u32;
        Self { num: f, den: 1 }
    }
    /// 任意有理数 `num / den` を既約化して生成します（ゼロまたは上限超過時は `None`）。
    pub const fn try_ratio(num: u32, den: u32) -> Option<Self> {
        if num == 0 || den == 0 {
            return None;
        }
        let g = gcd_u32(num, den);
        let (n, d) = (num / g, den / g);
        let bad = n == 0 || d == 0 || n > MAX_ZOOM_TERM || d > MAX_ZOOM_TERM;
        if bad {
            None
        } else {
            Some(Self { num: n, den: d })
        }
    }
    pub const fn numerator(self) -> u32 {
        self.num
    }
    pub const fn denominator(self) -> u32 {
        self.den
    }
    /// 四捨五入された整数パーセント値を返します。
    pub const fn approx_percent(self) -> u32 {
        (((self.num as u64) * 100 + (self.den as u64 / 2)) / (self.den as u64)) as u32
    }
    /// 範囲 `[min_zoom, max_zoom]` に収めます（逆転入力も安全正規化）。
    pub fn clamp_range(self, min_zoom: Self, max_zoom: Self) -> Self {
        let (lo, hi) = if min_zoom <= max_zoom {
            (min_zoom, max_zoom)
        } else {
            (max_zoom, min_zoom)
        };
        self.max(lo).min(hi)
    }
    /// `ZOOM_STEPS_PERCENT` における次の拡大ステップを返します。
    pub fn step_up(self) -> Self {
        let it = ZOOM_STEPS_PERCENT.iter().copied().map(Self::from_percent);
        it.filter(|s| *s > self)
            .min()
            .unwrap_or_else(|| self.max(Self::from_percent(1600)))
    }
    /// `ZOOM_STEPS_PERCENT` における次の縮小ステップを返します。
    pub fn step_down(self) -> Self {
        let it = ZOOM_STEPS_PERCENT.iter().copied().map(Self::from_percent);
        it.filter(|s| *s < self)
            .max()
            .unwrap_or_else(|| self.min(Self::from_percent(10)))
    }
}

/// マウスホイール操作モード。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasWheelMode {
    #[default]
    ZoomAtCursor,
    PanVerticalCtrlZoom,
    Disabled,
}

/// パンドラッグに割り当てるマウスボタン設定。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasPanButtons {
    #[default]
    MiddleOnly,
    MiddleOrRight,
    MiddleOrPrimary,
}

/// `CanvasView` のズーム倍率・Q8 パンオフセット・操作追跡状態。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanvasState {
    zoom: ZoomScale,
    pan_x_q8: i64,
    pan_y_q8: i64,
    pan_drag: Option<((i32, i32), bool, bool)>,
    pub(crate) wheel_accum_q8: i32,
}

impl Default for CanvasState {
    fn default() -> Self {
        Self::new()
    }
}

impl CanvasState {
    pub const fn new() -> Self {
        Self::with_zoom(ZoomScale::ONE)
    }
    pub const fn with_zoom(zoom: ZoomScale) -> Self {
        Self {
            zoom,
            pan_x_q8: 0,
            pan_y_q8: 0,
            pan_drag: None,
            wheel_accum_q8: 0,
        }
    }
    pub const fn zoom(&self) -> ZoomScale {
        self.zoom
    }
    pub const fn pan_q8(&self) -> (i64, i64) {
        (self.pan_x_q8, self.pan_y_q8)
    }
    pub const fn pan_px(&self) -> (i32, i32) {
        (q8_to_px_i32(self.pan_x_q8), q8_to_px_i32(self.pan_y_q8))
    }
    pub const fn is_panning(&self) -> bool {
        self.pan_drag.is_some()
    }
    pub fn set_zoom(&mut self, zoom: ZoomScale) {
        self.zoom = zoom;
    }
    pub fn set_pan_px(&mut self, pan_x_px: i32, pan_y_px: i32) {
        self.set_pan_q8(i64::from(pan_x_px) * 256, i64::from(pan_y_px) * 256);
    }
    pub fn set_pan_q8(&mut self, pan_x_q8: i64, pan_y_q8: i64) {
        (self.pan_x_q8, self.pan_y_q8) = (clamp_q8(pan_x_q8), clamp_q8(pan_y_q8));
    }
    pub fn reset_view(&mut self) {
        (self.zoom, self.pan_x_q8, self.pan_y_q8) = (ZoomScale::ONE, 0, 0);
        (self.pan_drag, self.wheel_accum_q8) = (None, 0);
    }
    pub fn pan_by_screen_delta(&mut self, dx_px: i32, dy_px: i32) {
        let nx = self.pan_x_q8.saturating_add(i64::from(dx_px) * 256);
        let ny = self.pan_y_q8.saturating_add(i64::from(dy_px) * 256);
        self.set_pan_q8(nx, ny);
    }
    /// 画面座標 `cursor_screen_px` 直下のキャンバス座標を固定したまま倍率を変更します。
    pub fn zoom_at_screen_point(
        &mut self,
        viewport_origin_px: (i32, i32),
        cursor_screen_px: (i32, i32),
        new_zoom: ZoomScale,
    ) -> bool {
        if self.zoom == new_zoom {
            return false;
        }
        let lx = (i64::from(cursor_screen_px.0) - i64::from(viewport_origin_px.0)) * 256;
        let ly = (i64::from(cursor_screen_px.1) - i64::from(viewport_origin_px.1)) * 256;
        let (cx, cy) = scale_xy(
            lx - self.pan_x_q8,
            ly - self.pan_y_q8,
            self.zoom.den,
            self.zoom.num,
        );
        let (sx, sy) = scale_xy(cx, cy, new_zoom.num, new_zoom.den);
        self.set_pan_q8(lx.saturating_sub(sx), ly.saturating_sub(sy));
        self.zoom = new_zoom;
        true
    }
    /// 指定キャンバス矩形が余白付きで収まる倍率を選び、中央へ配置します。
    pub fn fit_canvas_rect(
        &mut self,
        viewport_size_px: (u32, u32),
        canvas_rect_px: (i32, i32, u32, u32),
        margin_px: u32,
    ) {
        let pad = i64::from(margin_px).saturating_mul(2);
        let aw = i64::from(viewport_size_px.0).saturating_sub(pad).max(1) as u64;
        let ah = i64::from(viewport_size_px.1).saturating_sub(pad).max(1) as u64;
        let (rx, ry, rw, rh) = canvas_rect_px;
        let (cw, ch) = (u64::from(rw.max(1)), u64::from(rh.max(1)));
        let fit = |z: &ZoomScale| {
            cw * (z.num as u64) <= aw * (z.den as u64) && ch * (z.num as u64) <= ah * (z.den as u64)
        };
        let zoom = ZOOM_STEPS_PERCENT
            .iter()
            .copied()
            .rev()
            .map(ZoomScale::from_percent)
            .find(fit)
            .unwrap_or_else(|| {
                let (mut n, mut d) = if aw * ch <= ah * cw {
                    (aw, cw)
                } else {
                    (ah, ch)
                };
                while n > (MAX_ZOOM_TERM as u64) || d > (MAX_ZOOM_TERM as u64) {
                    (n, d) = (n >> 1, d >> 1);
                }
                ZoomScale::try_ratio(n.max(1) as u32, d.max(1) as u32)
                    .unwrap_or_else(|| ZoomScale::from_percent(10))
            });
        let cx2 = (i64::from(rx) * 2 + i64::from(rw)) * 128;
        let cy2 = (i64::from(ry) * 2 + i64::from(rh)) * 128;
        let (sx, sy) = scale_xy(cx2, cy2, zoom.num, zoom.den);
        self.set_pan_q8(
            i64::from(viewport_size_px.0) * 128 - sx,
            i64::from(viewport_size_px.1) * 128 - sy,
        );
        (self.zoom, self.pan_drag) = (zoom, None);
    }
}

/// 純整数双方向座標変換（キャンバス座標 ⇄ 画面座標）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CanvasTransform {
    origin: (i32, i32),
    size: (u32, u32),
    zoom: ZoomScale,
    pan: (i64, i64),
}

impl CanvasTransform {
    pub const fn new(
        viewport_origin_px: (i32, i32),
        viewport_size_px: (u32, u32),
        zoom: ZoomScale,
        pan_q8: (i64, i64),
    ) -> Self {
        Self {
            origin: viewport_origin_px,
            size: viewport_size_px,
            zoom,
            pan: (clamp_q8(pan_q8.0), clamp_q8(pan_q8.1)),
        }
    }
    pub const fn viewport_origin_px(&self) -> (i32, i32) {
        self.origin
    }
    pub const fn viewport_size_px(&self) -> (u32, u32) {
        self.size
    }
    pub const fn zoom(&self) -> ZoomScale {
        self.zoom
    }
    pub const fn pan_q8(&self) -> (i64, i64) {
        self.pan
    }
    pub fn canvas_to_screen_q8(&self, cx_q8: i64, cy_q8: i64) -> (i64, i64) {
        let (sx, sy) = scale_xy(cx_q8, cy_q8, self.zoom.num, self.zoom.den);
        let ox = (i64::from(self.origin.0) * 256).saturating_add(self.pan.0);
        let oy = (i64::from(self.origin.1) * 256).saturating_add(self.pan.1);
        (ox.saturating_add(sx), oy.saturating_add(sy))
    }
    pub fn screen_to_canvas_q8(&self, sx_px: i32, sy_px: i32) -> (i64, i64) {
        let lx = (i64::from(sx_px) - i64::from(self.origin.0)) * 256 - self.pan.0;
        let ly = (i64::from(sy_px) - i64::from(self.origin.1)) * 256 - self.pan.1;
        scale_xy(lx, ly, self.zoom.den, self.zoom.num)
    }
    pub fn canvas_to_screen_px(&self, cx_px: i32, cy_px: i32) -> (i32, i32) {
        let (sx, sy) = self.canvas_to_screen_q8(i64::from(cx_px) * 256, i64::from(cy_px) * 256);
        (q8_to_px_i32(sx), q8_to_px_i32(sy))
    }
    pub fn screen_to_canvas_px(&self, sx_px: i32, sy_px: i32) -> (i32, i32) {
        let (cx, cy) = self.screen_to_canvas_q8(sx_px, sy_px);
        (q8_to_px_i32(cx), q8_to_px_i32(cy))
    }
    pub fn canvas_rect_to_screen(&self, x: i32, y: i32, w: u32, h: u32) -> (i32, i32, i32, i32) {
        let (x0, y0) = self.canvas_to_screen_px(x, y);
        let (x1, y1) =
            self.canvas_to_screen_px(x.saturating_add_unsigned(w), y.saturating_add_unsigned(h));
        let sw = clamp_i64(i64::from(x1) - i64::from(x0), 0, i32::MAX as i64) as i32;
        let sh = clamp_i64(i64::from(y1) - i64::from(y0), 0, i32::MAX as i64) as i32;
        (x0, y0, sw, sh)
    }
    /// ビューポートと交差するキャンバス座標境界 `(min_x, min_y, max_x, max_y)` を返します。
    pub fn visible_canvas_bounds_px(&self) -> (i32, i32, i32, i32) {
        let ((vx, vy), (vw, vh)) = (self.origin, self.size);
        let (x0, y0) = self.screen_to_canvas_px(vx, vy);
        let (ex, ey) = (
            vx.saturating_add_unsigned(vw),
            vy.saturating_add_unsigned(vh),
        );
        let (x1, y1) = self.screen_to_canvas_px(ex, ey);
        (
            x0.min(x1).saturating_sub(1),
            y0.min(y1).saturating_sub(1),
            x0.max(x1).saturating_add(1),
            y0.max(y1).saturating_add(1),
        )
    }
}

pub(crate) struct CanvasCoreInput {
    pub(crate) vp: RectPx,
    pub(crate) dpi: u16,
    /// bit0=en,1=hov,2=act,3=foc,4=clk,5=rclk,6=ds,7=dr,8=mov,9=ap_blk,10=p_blk
    pub(crate) flags: u16,
    /// bit0=home,1=ctrl0,2=left,3=right,4=up,5=down
    pub(crate) keys: u8,
    pub(crate) scroll: PointPx,
    pub(crate) mods: KeyMod,
    pub(crate) ptr: Option<(i32, i32)>,
    pub(crate) press: (Option<(i32, i32)>, Option<(i32, i32)>),
    pub(crate) wheel: CanvasWheelMode,
    pub(crate) pan: CanvasPanButtons,
    pub(crate) bounds: (ZoomScale, ZoomScale),
}

pub(crate) struct CanvasCoreOutcome {
    pub(crate) tr: CanvasTransform,
    pub(crate) cur: Option<((i32, i32), (i64, i64))>,
    pub(crate) click: Option<(i32, i32)>,
    pub(crate) focus: bool,
    pub(crate) repaint: bool,
    pub(crate) icon: Option<CursorIcon>,
}

const fn bit(flags: u16, b: u16) -> bool {
    (flags & b) != 0
}

pub(crate) fn eval_canvas_interaction(
    s: &mut CanvasState,
    i: &CanvasCoreInput,
) -> CanvasCoreOutcome {
    let (origin, size, fl) = ((i.vp.x, i.vp.y), (i.vp.width, i.vp.height), i.flags);
    let (mut focus, mut repaint, mut sup_click) = (false, false, false);
    if !bit(fl, 1) {
        s.pan_drag = None;
    } else {
        if bit(fl, 8) {
            if (i.keys & 3) != 0 {
                s.reset_view();
                repaint = true;
            }
            let k = i.keys;
            let dx = if (k & 4) != 0 { KEY_PAN_PX } else { 0 }
                - if (k & 8) != 0 { KEY_PAN_PX } else { 0 };
            let dy = if (k & 16) != 0 { KEY_PAN_PX } else { 0 }
                - if (k & 32) != 0 { KEY_PAN_PX } else { 0 };
            if dx != 0 || dy != 0 {
                s.pan_by_screen_delta(dx, dy);
                repaint = true;
            }
        }
        apply_pan_drag(s, i, &mut focus, &mut repaint, &mut sup_click);
    }
    let tr = CanvasTransform::new(origin, size, s.zoom, (s.pan_x_q8, s.pan_y_q8));
    let show_cur = (bit(fl, 2) && !bit(fl, 1024)) || s.is_panning();
    let cur = show_cur.then_some(i.ptr).flatten().map(|(x, y)| {
        let q = tr.screen_to_canvas_q8(x, y);
        ((q8_to_px_i32(q.0), q8_to_px_i32(q.1)), q)
    });
    let can_clk = bit(fl, 1) && bit(fl, 16) && !sup_click && !s.is_panning() && !bit(fl, 1024);
    let click = can_clk.then_some(i.ptr).flatten().map(|(x, y)| {
        (focus, repaint) = (true, true);
        tr.screen_to_canvas_px(x, y)
    });
    CanvasCoreOutcome {
        tr,
        cur,
        click,
        focus,
        repaint,
        icon: (bit(fl, 1) && s.is_panning()).then_some(CursorIcon::Hand),
    }
}

fn apply_pan_drag(
    s: &mut CanvasState,
    i: &CanvasCoreInput,
    focus: &mut bool,
    repaint: &mut bool,
    sup_click: &mut bool,
) {
    let (fl, (any_p, left_p)) = (i.flags, i.press);
    if s.pan_drag.is_none() {
        let want_p = i.pan == CanvasPanButtons::MiddleOrPrimary || i.mods.contains(KeyMod::ALT);
        let start = if bit(fl, 64) && want_p {
            left_p.or(i.ptr).map(|p| (p, true))
        } else if !bit(fl, 32) && any_p.is_some() && left_p.is_none() && !bit(fl, 512) {
            any_p.map(|p| (p, false))
        } else {
            None
        };
        if let Some((st, primary)) = start
            && rect_contains_point(i.vp, PointPx::new(st.0, st.1))
        {
            s.pan_drag = Some((st, primary, false));
            (*focus, *repaint) = (true, true);
        }
    }
    if let Some((mut last, primary, mut moved)) = s.pan_drag {
        if let Some(cur) = i.ptr {
            let (dx, dy) = (cur.0.saturating_sub(last.0), cur.1.saturating_sub(last.1));
            if dx != 0 || dy != 0 {
                s.pan_by_screen_delta(dx, dy);
                (last, moved, *repaint) = (cur, true, true);
            }
        }
        let end = if primary {
            bit(fl, 128) || !bit(fl, 4)
        } else {
            (any_p.is_none() && !bit(fl, 256)) || bit(fl, 32) || left_p.is_some()
        };
        if end {
            *sup_click |= primary && moved;
            (s.pan_drag, *repaint) = (None, true);
        } else {
            s.pan_drag = Some((last, primary, moved));
        }
    }
}
