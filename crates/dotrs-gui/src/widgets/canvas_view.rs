//! 有理数ズーム・Q8 サブピクセルパン対応カスタム描画枠 `CanvasView` および `CanvasPaintCtx`。

use dotrs_gui_pal::{KeyCode, KeyMod};

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::reactive::{AsyncAction, Signal};
use crate::ui::context::Ui;
use crate::ui::layout::scale_logical_to_px;
use crate::ui::painter::Painter;
use crate::ui::types::{Sense, SizeSpec, UiCmd, rect_contains_point, resolve_control_id};
use crate::widgets::canvas_view_core::{
    CanvasCoreInput, CanvasPanButtons, CanvasState, CanvasTransform, CanvasWheelMode, ZoomScale,
    eval_canvas_interaction, i32_clamp,
};

const DEFAULT_WIDTH_LOGICAL: u32 = 320;
const DEFAULT_HEIGHT_LOGICAL: u32 = 240;
const MAX_GRID_LINES: usize = 512;
const MIN_GRID_GAP_PX: i64 = 8;
const WHEEL_NOTCH_Q8: i32 = 256;

const fn rpx(x: i32, y: i32, w: u32, h: u32) -> RectPx {
    RectPx::new(x, y, w, h)
}

const fn ppx(x: i32, y: i32) -> PointPx {
    PointPx::new(x, y)
}

/// ビューポート矩形へ厳密クリップされたキャンバス補助描画コンテキスト。
pub struct CanvasPaintCtx<'a, 'p> {
    painter: &'a mut Painter<'p>,
    transform: CanvasTransform,
}

impl<'a, 'p> CanvasPaintCtx<'a, 'p> {
    pub fn painter(&mut self) -> &mut Painter<'p> {
        self.painter
    }

    pub const fn transform(&self) -> &CanvasTransform {
        &self.transform
    }

    pub const fn viewport_origin_px(&self) -> (i32, i32) {
        self.transform.viewport_origin_px()
    }

    pub const fn viewport_size_px(&self) -> (u32, u32) {
        self.transform.viewport_size_px()
    }

    fn vp_rect(&self) -> RectPx {
        let ((ox, oy), (w, h)) = (self.viewport_origin_px(), self.viewport_size_px());
        rpx(ox, oy, w, h)
    }

    pub fn fill_canvas_rect(&mut self, x: i32, y: i32, w: u32, h: u32, color: ColorBgra8) {
        let (sx, sy, sw, sh) = self.transform.canvas_rect_to_screen(x, y, w, h);
        let r = rpx(sx, sy, sw.max(0) as u32, sh.max(0) as u32);
        if !r.is_empty() && r.intersect(&self.vp_rect()).is_some() {
            self.painter.fill_rect(r, color);
        }
    }

    pub fn stroke_canvas_rect(&mut self, x: i32, y: i32, w: u32, h: u32, t: u32, col: ColorBgra8) {
        let (sx, sy, sw, sh) = self.transform.canvas_rect_to_screen(x, y, w, h);
        if sw > 0 && sh > 0 && t > 0 {
            self.painter
                .border_rect(rpx(sx, sy, sw as u32, sh as u32), t, col);
        }
    }

    pub fn draw_canvas_line(&mut self, p0: (i32, i32), p1: (i32, i32), t: u32, color: ColorBgra8) {
        let (x0, y0) = self.transform.canvas_to_screen_px(p0.0, p0.1);
        let (x1, y1) = self.transform.canvas_to_screen_px(p1.0, p1.1);
        self.painter.line(ppx(x0, y0), ppx(x1, y1), t, color);
    }

    /// キャンバス矩形内にズーム非依存の画面セル幅で市松模様を描画します。
    #[allow(clippy::too_many_arguments)]
    pub fn paint_checkerboard_canvas_rect(
        &mut self,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        screen_cell_px: u32,
        light: ColorBgra8,
        dark: ColorBgra8,
    ) {
        let (sx, sy, sw, sh) = self.transform.canvas_rect_to_screen(x, y, w, h);
        let Some(clip) = (sw > 0 && sh > 0)
            .then(|| rpx(sx, sy, sw as u32, sh as u32))
            .and_then(|r| r.intersect(&self.vp_rect()))
        else {
            return;
        };
        self.painter.fill_rect(clip, light);
        let (cell, ox, oy) = (
            i64::from(screen_cell_px.max(4)),
            i64::from(sx),
            i64::from(sy),
        );
        let (x0, y0, x1, y1) = (
            i64::from(clip.x),
            i64::from(clip.y),
            clip.right(),
            clip.bottom(),
        );
        for row in (y0 - oy).div_euclid(cell)..(y1 - oy + cell - 1).div_euclid(cell) {
            let (ty0, ty1) = ((oy + row * cell).max(y0), (oy + (row + 1) * cell).min(y1));
            for col in (x0 - ox).div_euclid(cell)..(x1 - ox + cell - 1).div_euclid(cell) {
                let (tx0, tx1) = ((ox + col * cell).max(x0), (ox + (col + 1) * cell).min(x1));
                if ty1 > ty0 && tx1 > tx0 && ((col & 1) ^ (row & 1)) != 0 {
                    let tr = rpx(
                        tx0 as i32,
                        ty0 as i32,
                        (tx1 - tx0) as u32,
                        (ty1 - ty0) as u32,
                    );
                    self.painter.fill_rect(tr, dark);
                }
            }
        }
    }

    /// 縮小ズーム時に 1-2-5 系列で自動間引きする適応グリッドを描画します。
    pub fn paint_grid(
        &mut self,
        base_step: u32,
        minor: ColorBgra8,
        major_every: u32,
        major: ColorBgra8,
    ) {
        let vp = self.vp_rect();
        if vp.is_empty() {
            return;
        }
        let step = adaptive_grid_step(base_step, self.transform.zoom());
        let (x0, y0, x1, y1) = self.transform.visible_canvas_bounds_px();
        let maj = i64::from(major_every);
        self.paint_grid_axis(vp, false, step, maj, (x0, x1), (minor, major));
        self.paint_grid_axis(vp, true, step, maj, (y0, y1), (minor, major));
    }

    fn paint_grid_axis(
        &mut self,
        vp: RectPx,
        horiz: bool,
        step: i64,
        major: i64,
        range: (i32, i32),
        colors: (ColorBgra8, ColorBgra8),
    ) {
        let (ex, ey) = (i32_clamp(vp.right() - 1), i32_clamp(vp.bottom() - 1));
        let mut c = i64::from(range.0).div_euclid(step).saturating_mul(step);
        for _ in 0..MAX_GRID_LINES {
            if c > i64::from(range.1) {
                break;
            }
            let is_maj = major > 1 && c.div_euclid(step).rem_euclid(major) == 0;
            let col = if is_maj { colors.1 } else { colors.0 };
            if horiz {
                let sy = self.transform.canvas_to_screen_px(0, i32_clamp(c)).1;
                if i64::from(sy) >= i64::from(vp.y) && i64::from(sy) < vp.bottom() {
                    self.painter.line(ppx(vp.x, sy), ppx(ex, sy), 1, col);
                }
            } else {
                let sx = self.transform.canvas_to_screen_px(i32_clamp(c), 0).0;
                if i64::from(sx) >= i64::from(vp.x) && i64::from(sx) < vp.right() {
                    self.painter.line(ppx(sx, vp.y), ppx(sx, ey), 1, col);
                }
            }
            c = c.saturating_add(step);
        }
    }

    pub fn paint_origin_axes(&mut self, x_axis_color: ColorBgra8, y_axis_color: ColorBgra8) {
        let pos = self.transform.canvas_to_screen_px(0, 0);
        self.paint_span_lines(pos, x_axis_color, y_axis_color, false);
    }

    pub fn paint_crosshair(&mut self, screen_pos_px: (i32, i32), color: ColorBgra8) {
        self.paint_span_lines(screen_pos_px, color, color, true);
    }

    fn paint_span_lines(&mut self, pos: (i32, i32), hc: ColorBgra8, vc: ColorBgra8, req_in: bool) {
        let vp = self.vp_rect();
        if vp.is_empty() || (req_in && !rect_contains_point(vp, ppx(pos.0, pos.1))) {
            return;
        }
        let (ex, ey) = (i32_clamp(vp.right() - 1), i32_clamp(vp.bottom() - 1));
        if i64::from(pos.1) >= i64::from(vp.y) && i64::from(pos.1) < vp.bottom() {
            self.painter.line(ppx(vp.x, pos.1), ppx(ex, pos.1), 1, hc);
        }
        if i64::from(pos.0) >= i64::from(vp.x) && i64::from(pos.0) < vp.right() {
            self.painter.line(ppx(pos.0, vp.y), ppx(pos.0, ey), 1, vc);
        }
    }
}

fn adaptive_grid_step(base_px: u32, zoom: ZoomScale) -> i64 {
    let base = i64::from(base_px.max(1));
    let (zn, zd) = (i64::from(zoom.numerator()), i64::from(zoom.denominator()));
    let (mut scale, mut sub, mut step) = (1_i64, 1_i64, base);
    while step.saturating_mul(zn) / zd < MIN_GRID_GAP_PX {
        sub = match sub {
            1 => 2,
            2 => 5,
            _ => {
                let Some(ns) = scale.checked_mul(10) else {
                    break;
                };
                scale = ns;
                1
            }
        };
        let Some(next) = base.checked_mul(scale).and_then(|v| v.checked_mul(sub)) else {
            break;
        };
        if next > i64::from(i32::MAX) / 2 {
            break;
        }
        step = next;
    }
    step
}

/// `CanvasView::show` の 1 フレーム分の応答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CanvasViewResponse {
    pub transform: CanvasTransform,
    pub hovered: bool,
    pub is_panning: bool,
    pub zoom_changed: bool,
    pub panned: bool,
    pub cursor_canvas_px: Option<(i32, i32)>,
    pub cursor_canvas_q8: Option<(i64, i64)>,
    pub clicked_canvas_px: Option<(i32, i32)>,
}

/// 整数・有理数ズーム倍率と Q8 パン変換を備えた特権なしカスタム描画枠。
pub struct CanvasView<'a, Cmd: UiCmd = ()> {
    state: &'a Signal<CanvasState>,
    width: u32,
    height: u32,
    size: Option<SizeSpec>,
    background: Option<ColorBgra8>,
    show_border: bool,
    wheel_mode: CanvasWheelMode,
    pan_buttons: CanvasPanButtons,
    min_zoom: ZoomScale,
    max_zoom: ZoomScale,
    enabled: bool,
    async_action: Option<&'a AsyncAction>,
    on_zoom_change: Option<fn(ZoomScale) -> Cmd>,
    on_canvas_click: Option<fn((i32, i32)) -> Cmd>,
}

macro_rules! cv_set {
    ($name:ident($arg:ident: $ty:ty) => $field:ident) => {
        pub const fn $name(mut self, $arg: $ty) -> Self {
            self.$field = $arg;
            self
        }
    };
}

impl<'a, Cmd: UiCmd> CanvasView<'a, Cmd> {
    /// 状態 `Signal` から既定設定の `CanvasView` を生成します。
    pub fn new(state: &'a Signal<CanvasState>) -> Self {
        Self {
            state,
            width: DEFAULT_WIDTH_LOGICAL,
            height: DEFAULT_HEIGHT_LOGICAL,
            size: None,
            background: None,
            show_border: true,
            wheel_mode: CanvasWheelMode::ZoomAtCursor,
            pan_buttons: CanvasPanButtons::MiddleOnly,
            min_zoom: ZoomScale::from_percent(10),
            max_zoom: ZoomScale::from_percent(1600),
            enabled: true,
            async_action: None,
            on_zoom_change: None,
            on_canvas_click: None,
        }
    }

    cv_set!(width(width_logical: u32) => width);
    cv_set!(height(height_logical: u32) => height);
    cv_set!(show_border(show: bool) => show_border);

    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = Some(size);
        self
    }
    cv_set!(wheel_mode(mode: CanvasWheelMode) => wheel_mode);
    cv_set!(pan_buttons(buttons: CanvasPanButtons) => pan_buttons);
    cv_set!(min_zoom(min_zoom: ZoomScale) => min_zoom);
    cv_set!(max_zoom(max_zoom: ZoomScale) => max_zoom);
    cv_set!(enabled(enabled: bool) => enabled);

    pub const fn background(mut self, color: ColorBgra8) -> Self {
        self.background = Some(color);
        self
    }

    pub const fn bind_async(mut self, action: &'a AsyncAction) -> Self {
        self.async_action = Some(action);
        self
    }

    pub const fn on_zoom_change(mut self, handler: fn(ZoomScale) -> Cmd) -> Self {
        self.on_zoom_change = Some(handler);
        self
    }

    pub const fn on_canvas_click(mut self, handler: fn((i32, i32)) -> Cmd) -> Self {
        self.on_canvas_click = Some(handler);
        self
    }

    /// 入力解決・最新変換適用・内側クリップ付きカスタム描画・枠線描画を実行します。
    pub fn show(
        self,
        ui: &mut Ui<'_, Cmd>,
        paint_fn: impl FnOnce(&mut CanvasPaintCtx<'_, '_>),
    ) -> CanvasViewResponse {
        let eff_en = self.enabled && self.async_action.is_none_or(|a| !a.is_running());
        let sz = self.size.unwrap_or_else(|| {
            if ui.layout.has_precomputed_cell() {
                SizeSpec::Fill
            } else {
                SizeSpec::fixed(
                    self.width.min(i32::MAX as u32) as i32,
                    self.height.min(i32::MAX as u32) as i32,
                )
            }
        });
        let rect = ui.allocate_space(sz);
        let inner = if self.show_border && rect.width > 2 && rect.height > 2 {
            rpx(rect.x + 1, rect.y + 1, rect.width - 2, rect.height - 2)
        } else if self.show_border {
            rpx(rect.x, rect.y, 0, 0)
        } else {
            rect
        };
        let layer = ui.current_layer();
        let any_p = ui.pointer_press_pos_px();
        let left_p = ui.memory.bridge.press_pos_px.map(|p| (p.x, p.y));
        let (moved, ptr) = (ui.pointer_moved(), ui.pointer_pos_px());
        let blk = |pt: Option<(i32, i32)>| {
            pt.is_some_and(|(x, y)| ui.memory.is_blocked_by_curr_higher_layer(layer, ppx(x, y)))
        };
        let (ap_blk, p_blk) = (blk(any_p), blk(ptr));
        let sense = if eff_en {
            Sense::HOVER | Sense::CLICK | Sense::DRAG | Sense::SCROLL | Sense::KEY_FOCUS
        } else {
            Sense::NONE
        };
        let id = resolve_control_id(ui.scope_salt, self.state);
        let mut work = self.state.get();
        let tr0 = CanvasTransform::new(
            (inner.x, inner.y),
            (inner.width, inner.height),
            work.zoom(),
            work.pan_q8(),
        );
        let mut out = CanvasViewResponse {
            transform: tr0,
            hovered: false,
            is_panning: work.is_panning(),
            zoom_changed: false,
            panned: false,
            cursor_canvas_px: None,
            cursor_canvas_q8: None,
            clicked_canvas_px: None,
        };
        let (sig, border, bg_opt) = (self.state, self.show_border, self.background);
        let (wheel, pan) = (self.wheel_mode, self.pan_buttons);
        let bounds = (self.min_zoom, self.max_zoom);
        let (on_zoom, on_click) = (self.on_zoom_change, self.on_canvas_click);
        let mut paint_opt = Some(paint_fn);

        ui.control_at_rect(id, rect, sense, eff_en, |ctx, painter| {
            let theme = *ctx.theme();
            let def_bg = if ctx.is_disabled() {
                theme.surface_disabled
            } else {
                theme.window_bg
            };
            if !rect.is_empty() {
                painter.fill_rect(rect, bg_opt.unwrap_or(def_bg));
            }
            let keys = (ctx.key_pressed(KeyCode::Home) as u8)
                | ((ctx.key_pressed_with_mods(KeyMod::CTRL, KeyCode::Digit0) as u8) << 1)
                | ((ctx.key_pressed(KeyCode::Left) as u8) << 2)
                | ((ctx.key_pressed(KeyCode::Right) as u8) << 3)
                | ((ctx.key_pressed(KeyCode::Up) as u8) << 4)
                | ((ctx.key_pressed(KeyCode::Down) as u8) << 5);
            let flags = (!ctx.is_disabled() as u16)
                | ((ctx.is_hovered() as u16) << 1)
                | ((ctx.is_active() as u16) << 2)
                | ((ctx.has_focus() as u16) << 3)
                | ((ctx.clicked() as u16) << 4)
                | ((ctx.secondary_clicked() as u16) << 5)
                | ((ctx.drag_started() as u16) << 6)
                | ((ctx.drag_released() as u16) << 7)
                | ((moved as u16) << 8)
                | ((ap_blk as u16) << 9)
                | ((p_blk as u16) << 10);
            let inp = CanvasCoreInput {
                vp: inner,
                dpi: ctx.dpi_scale_q8_8(),
                flags,
                keys,
                scroll: ctx.scroll_delta_px(),
                mods: ctx.modifiers(),
                ptr,
                press: (any_p, left_p),
                wheel,
                pan,
                bounds,
            };
            let prev = work.clone();
            let mut w_rep = false;
            apply_wheel(&mut work, &inp, &mut w_rep);
            let res = eval_canvas_interaction(&mut work, &inp);
            let (dirty, zoomed) = (work != prev, work.zoom() != prev.zoom());
            let panned = work.pan_q8() != prev.pan_q8();
            if dirty {
                sig.set_if_changed(work.clone());
            }
            if res.focus {
                ctx.request_focus();
            }
            if let Some(icon) = res.icon {
                ctx.set_cursor(icon);
            }
            if res.repaint || w_rep || dirty {
                ctx.request_repaint();
            }
            if zoomed && let Some(cb) = on_zoom {
                ctx.trigger(cb(work.zoom()));
            }
            if let Some(pt) = res.click
                && let Some(cb) = on_click
            {
                ctx.trigger(cb(pt));
            }
            if !inner.is_empty()
                && let Some(f) = paint_opt.take()
            {
                painter.with_clip(inner, |clipped| {
                    let mut pctx = CanvasPaintCtx {
                        painter: clipped,
                        transform: res.tr,
                    };
                    f(&mut pctx);
                });
            }
            if border && !rect.is_empty() {
                let bc = if !ctx.is_disabled() && ctx.has_focus() {
                    theme.focus_ring
                } else {
                    theme.border
                };
                painter.border_rect(rect, 1, bc);
            }
            out = CanvasViewResponse {
                transform: res.tr,
                hovered: ctx.is_hovered() && !p_blk,
                is_panning: work.is_panning(),
                zoom_changed: zoomed,
                panned,
                cursor_canvas_px: res.cur.map(|c| c.0),
                cursor_canvas_q8: res.cur.map(|c| c.1),
                clicked_canvas_px: res.click,
            };
        });
        out
    }
}

fn apply_wheel(s: &mut CanvasState, i: &CanvasCoreInput, repaint: &mut bool) {
    let d = i.scroll;
    if (i.flags & 1) == 0 || (i.flags & 2) == 0 || (i.flags & 1024) != 0 || (d.x == 0 && d.y == 0) {
        return;
    }
    let do_zoom = match i.wheel {
        CanvasWheelMode::ZoomAtCursor => true,
        CanvasWheelMode::PanVerticalCtrlZoom => i.mods.contains(KeyMod::CTRL),
        CanvasWheelMode::Disabled => return,
    };
    if !do_zoom {
        let (dx, dy) = if i.mods.contains(KeyMod::SHIFT) {
            ((-d.y).saturating_sub(d.x), 0)
        } else {
            (-d.x, -d.y)
        };
        s.pan_by_screen_delta(dx, dy);
        *repaint = true;
        return;
    }
    if d.y == 0 {
        return;
    }
    // `input_state.rs` はホイール上回転を負の `scroll_delta_px.y` で格納するため符号を戻す。
    let notch = i64::from(scale_logical_to_px(40, i.dpi).max(1));
    s.wheel_accum_q8 = s
        .wheel_accum_q8
        .saturating_add(i32_clamp((-i64::from(d.y)).saturating_mul(256) / notch));
    let origin = (i.vp.x, i.vp.y);
    let anchor = i.ptr.unwrap_or((
        origin.0.saturating_add_unsigned(i.vp.width / 2),
        origin.1.saturating_add_unsigned(i.vp.height / 2),
    ));
    while s.wheel_accum_q8 >= WHEEL_NOTCH_Q8 || s.wheel_accum_q8 <= -WHEEL_NOTCH_Q8 {
        let up = s.wheel_accum_q8 > 0;
        let step = if up {
            s.zoom().step_up()
        } else {
            s.zoom().step_down()
        };
        s.wheel_accum_q8 = s.wheel_accum_q8.saturating_add(if up { -256 } else { 256 });
        let target = step.clamp_range(i.bounds.0, i.bounds.1);
        *repaint |= s.zoom_at_screen_point(origin, anchor, target);
    }
}

impl<Cmd: UiCmd> Ui<'_, Cmd> {
    /// 既定設定の `CanvasView` を配置するショートハンド。
    pub fn canvas_view(
        &mut self,
        state: &Signal<CanvasState>,
        width: u32,
        height: u32,
        paint_fn: impl FnOnce(&mut CanvasPaintCtx<'_, '_>),
    ) -> CanvasViewResponse {
        CanvasView::new(state)
            .width(width)
            .height(height)
            .show(self, paint_fn)
    }
}
