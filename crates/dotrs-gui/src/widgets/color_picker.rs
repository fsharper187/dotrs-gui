//! 純整数 `ColorPicker` のジェネリックファサードおよび `Ui<Cmd>` ショートハンド。

use alloc::string::String;

use dotrs_gui_pal::KeyCode;

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::reactive::{AsyncAction, Signal};
use crate::ui::context::Ui;
use crate::ui::painter::Painter;
use crate::ui::theme::Theme;
use crate::ui::types::{BorderSpec, Sense, SizeSpec, UiCmd, rect_contains_point};
use crate::widgets::color_picker_core::{
    ColorDragPart, ColorPickerState, DEFAULT_COLOR_SWATCHES, HsvaInt, PickerCfg, PickerLayout,
    PickerStepOut, Rgba8Straight, hex_view, paint_checkerboard_rect, run_color_picker_core,
};

/// `ColorPicker::show` の 1 フレーム応答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorPickerResponse {
    pub rgba: Rgba8Straight,
    pub premul_bgra8: ColorBgra8,
    pub hsv: HsvaInt,
    pub changed: bool,
    pub active_drag: ColorDragPart,
    pub swatch_clicked: Option<usize>,
    pub hex_committed: bool,
}

/// FPU ゼロ純整数 HSV / RGB / Alpha / 16 進入力カラーピッカー。
pub struct ColorPicker<'a, Cmd: UiCmd = ()> {
    state: &'a Signal<ColorPickerState>,
    show_alpha: bool,
    show_swatches: bool,
    swatches: &'a [Rgba8Straight],
    show_hex_input: bool,
    show_channel_steppers: bool,
    width: u32,
    sv_height: u32,
    size: Option<SizeSpec>,
    enabled: bool,
    async_action: Option<&'a AsyncAction>,
    on_change: Option<fn(Rgba8Straight) -> Cmd>,
}

impl<'a, Cmd: UiCmd> ColorPicker<'a, Cmd> {
    /// 指定 `Signal<ColorPickerState>` に連動するカラーピッカーを生成します。
    pub const fn new(state: &'a Signal<ColorPickerState>) -> Self {
        Self {
            state,
            show_alpha: true,
            show_swatches: true,
            swatches: &DEFAULT_COLOR_SWATCHES,
            show_hex_input: true,
            show_channel_steppers: true,
            width: 248,
            sv_height: 132,
            size: None,
            enabled: true,
            async_action: None,
            on_change: None,
        }
    }

    pub const fn show_alpha(mut self, show: bool) -> Self {
        self.show_alpha = show;
        self
    }

    pub const fn show_swatches(mut self, show: bool) -> Self {
        self.show_swatches = show;
        self
    }

    pub const fn swatches(mut self, swatches: &'a [Rgba8Straight]) -> Self {
        self.swatches = swatches;
        self
    }

    pub const fn show_hex_input(mut self, show: bool) -> Self {
        self.show_hex_input = show;
        self
    }

    pub const fn show_channel_steppers(mut self, show: bool) -> Self {
        self.show_channel_steppers = show;
        self
    }

    pub const fn width(mut self, width: u32) -> Self {
        self.width = width;
        self
    }

    pub const fn sv_height(mut self, sv_height: u32) -> Self {
        self.sv_height = sv_height;
        self
    }

    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = Some(size);
        self
    }

    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn bind_async(mut self, action: &'a AsyncAction) -> Self {
        self.async_action = Some(action);
        self
    }

    pub fn on_change(mut self, map_fn: fn(Rgba8Straight) -> Cmd) -> Self {
        self.on_change = Some(map_fn);
        self
    }

    /// カラーピッカーをレイアウト・入力処理・描画します。
    pub fn show(self, ui: &mut Ui<Cmd>) -> ColorPickerResponse {
        let eff = self.enabled && !self.async_action.is_some_and(AsyncAction::is_running);
        let cfg = PickerCfg {
            show_alpha: self.show_alpha,
            show_swatches: self.show_swatches,
            swatches: self.swatches,
            show_hex_input: self.show_hex_input,
            show_channel_steppers: self.show_channel_steppers,
            width_logical: self.width.max(120),
            sv_height_logical: self.sv_height.max(64),
            enabled: eff,
        };
        let h_logical = compute_picker_height_logical(&cfg);
        let stretch = self.size.is_some() || ui.layout.has_precomputed_cell();
        let size = self.size.unwrap_or_else(|| {
            if ui.layout.has_precomputed_cell() {
                SizeSpec::Fill
            } else {
                SizeSpec::fixed(
                    cfg.width_logical.min(i32::MAX as u32) as i32,
                    h_logical.min(i32::MAX as u32) as i32,
                )
            }
        });
        let sense = if eff {
            Sense::HOVER | Sense::CLICK | Sense::DRAG | Sense::KEY_FOCUS
        } else {
            Sense::NONE
        };
        let mut next_state = self.state.get();
        let mut step_out = None;
        ui.control_enabled(self.state, size, sense, eff, |ctx, p| {
            let lay = build_layout(ctx.rect(), &cfg, stretch, |v| ctx.scale_px(v));
            let prev = next_state.rgba();
            let (mut out, extra_click) = run_color_picker_core(ctx, &mut next_state, &cfg, &lay);
            let sw_h = ctx.scale_px(18).max(10) as u32;
            if let Some(pos) = extra_click
                && handle_click_extras(&mut next_state, &cfg, &lay, sw_h, pos, &mut out)
            {
                out.changed = next_state.rgba() != prev;
                ctx.request_repaint();
            }
            paint_picker(
                ctx.theme(),
                ctx.rect(),
                ctx.has_focus(),
                sw_h,
                p,
                &next_state,
                &cfg,
                &lay,
                eff && !ctx.is_disabled(),
            );
            step_out = Some(out);
        });
        let rgba = next_state.rgba();
        let premul_bgra8 = next_state.premul_bgra8();
        let hsv = next_state.hsv();
        let active_drag = next_state.active_drag();
        let _ = self.state.set_if_changed(next_state);
        let (changed, swatch_clicked, hex_committed) = match step_out {
            Some(o) => {
                if o.consume_enter {
                    let _ = ui.consume_key_press(KeyCode::Enter);
                }
                if o.consume_escape {
                    let _ = ui.consume_key_press(KeyCode::Escape);
                }
                (o.changed, o.swatch_clicked, o.hex_committed)
            }
            None => (false, None, false),
        };
        if changed && let Some(map_fn) = self.on_change {
            ui.trigger_action(map_fn(rgba));
        }
        ColorPickerResponse {
            rgba,
            premul_bgra8,
            hsv,
            changed,
            active_drag,
            swatch_clicked,
            hex_committed,
        }
    }
}

impl<Cmd: UiCmd> crate::ui::Ui<'_, Cmd> {
    /// 既定設定の純整数 `ColorPicker` を配置するショートハンド。
    pub fn color_picker(&mut self, state: &Signal<ColorPickerState>) -> ColorPickerResponse {
        ColorPicker::new(state).show(self)
    }
}

fn s_u32(sc: impl Fn(i32) -> i32, v: i32, min_v: u32) -> u32 {
    sc(v).max(min_v as i32) as u32
}

fn compute_picker_height_logical(cfg: &PickerCfg<'_>) -> u32 {
    let mut h = cfg.sv_height_logical.max(64) + 16;
    if cfg.show_alpha {
        h += 22;
    }
    if cfg.show_hex_input {
        h += 30;
    }
    if cfg.show_channel_steppers {
        h += 28;
    }
    if cfg.show_swatches && !cfg.swatches.is_empty() {
        h += (cfg.swatches.len().div_ceil(8) as u32) * 21 + 5;
    }
    h
}

fn build_layout(
    r: RectPx,
    cfg: &PickerCfg<'_>,
    stretch: bool,
    sc: impl Fn(i32) -> i32,
) -> PickerLayout {
    let (pad, gap) = (s_u32(&sc, 6, 2), s_u32(&sc, 6, 2));
    let (ix, iw, mut y) = (
        r.x + pad as i32,
        r.width.saturating_sub(pad * 2),
        r.y + pad as i32,
    );
    let hue_w = s_u32(&sc, 18, 12).min((iw / 4).max(1));
    let ah = if cfg.show_alpha {
        s_u32(&sc, 16, 10)
    } else {
        0
    };
    let hh = if cfg.show_hex_input {
        s_u32(&sc, 24, 16)
    } else {
        0
    };
    let sh_row = if cfg.show_channel_steppers {
        s_u32(&sc, 22, 16)
    } else {
        0
    };
    let sw_sg = s_u32(&sc, 3, 1);
    let sw_cell = (iw.saturating_sub(sw_sg * 7) / 8).max(8);
    let sw_h_est = if cfg.show_swatches && !cfg.swatches.is_empty() {
        let rows = cfg.swatches.len().div_ceil(8) as u32;
        let sw_h = s_u32(&sc, 18, 10).min(sw_cell.max(12));
        rows.saturating_mul(sw_h.saturating_add(sw_sg))
    } else {
        0
    };
    let sv_h = if stretch {
        let mut extras = pad.saturating_mul(2).saturating_add(gap);
        if ah > 0 {
            extras = extras.saturating_add(ah.saturating_add(gap));
        }
        if hh > 0 {
            extras = extras.saturating_add(hh.saturating_add(gap));
        }
        if sh_row > 0 {
            extras = extras.saturating_add(sh_row.saturating_add(gap));
        }
        extras = extras.saturating_add(sw_h_est);
        r.height.saturating_sub(extras).max(16)
    } else {
        s_u32(&sc, cfg.sv_height_logical.min(i32::MAX as u32) as i32, 48)
    };
    let sv_w = iw.saturating_sub(hue_w + gap).max(16);
    let sv = RectPx::new(ix, y, sv_w, sv_h);
    let hue = RectPx::new(ix + (sv_w + gap) as i32, y, hue_w, sv_h);
    y += (sv_h + gap) as i32;
    let alpha = cfg.show_alpha.then(|| {
        let rr = RectPx::new(ix, y, iw, ah);
        y += (ah + gap) as i32;
        rr
    });
    let (preview, hex) = if cfg.show_hex_input {
        let pw = s_u32(&sc, 44, 24).min((iw / 3).max(1));
        let hr = RectPx::new(ix + (pw + gap) as i32, y, iw.saturating_sub(pw + gap), hh);
        let pr = RectPx::new(ix, y, pw, hh);
        y += (hh + gap) as i32;
        (Some(pr), Some(hr))
    } else {
        (None, None)
    };
    let stepper_row = cfg.show_channel_steppers.then(|| {
        let rr = RectPx::new(ix, y, iw, sh_row);
        y += (sh_row + gap) as i32;
        rr
    });
    let swatch_origin =
        (cfg.show_swatches && !cfg.swatches.is_empty()).then_some((ix, y, sw_cell, sw_sg));
    PickerLayout {
        sv,
        hue,
        alpha,
        preview,
        hex,
        stepper_row,
        swatch_origin,
    }
}

fn seg_span(org: i32, len: u32, i: u32, n: u32) -> (i32, u32) {
    let a = org + (i * len / n) as i32;
    let b = org + ((i + 1) * len / n) as i32;
    (a, (b - a).max(1) as u32)
}

fn swatch_rect(ox: i32, oy: i32, cell: u32, sh: u32, sg: u32, i: usize) -> RectPx {
    let x = ox + ((i % 8) as u32 * (cell + sg)) as i32;
    let y = oy + ((i / 8) as u32 * (sh + sg)) as i32;
    RectPx::new(x, y, cell, sh)
}

fn stepper_rects(row: RectPx, count: usize) -> [RectPx; 4] {
    let n = count.max(1) as u32;
    let cw = row.width.saturating_sub(3 * n.saturating_sub(1)) / n;
    let mut out = [RectPx::default(); 4];
    for (i, slot) in out.iter_mut().enumerate().take(count.min(4)) {
        *slot = RectPx::new(row.x + (i as u32 * (cw + 3)) as i32, row.y, cw, row.height);
    }
    out
}

fn handle_click_extras(
    st: &mut ColorPickerState,
    cfg: &PickerCfg<'_>,
    lay: &PickerLayout,
    sw_h_base: u32,
    pos: PointPx,
    out: &mut PickerStepOut,
) -> bool {
    if let Some(row) = lay.stepper_row {
        let cnt = if cfg.show_alpha { 4 } else { 3 };
        for (i, cell) in stepper_rects(row, cnt).into_iter().enumerate().take(cnt) {
            if rect_contains_point(cell, pos) {
                let (third, rel) = ((cell.width / 3).max(8) as i64, pos.x as i64 - cell.x as i64);
                let step = |v: u8| {
                    if rel < third {
                        v.saturating_sub(1)
                    } else if rel >= cell.width as i64 - third {
                        v.saturating_add(1)
                    } else {
                        v
                    }
                };
                let mut c = st.rgba();
                match i {
                    0 => c.r = step(c.r),
                    1 => c.g = step(c.g),
                    2 => c.b = step(c.b),
                    _ => c.a = step(c.a),
                }
                if c != st.rgba() {
                    st.set_rgba(c);
                    return true;
                }
                return false;
            }
        }
    }
    if let Some((ox, oy, cell, sg)) = lay.swatch_origin {
        let sh = sw_h_base.min(cell.max(12));
        for (i, &col) in cfg.swatches.iter().enumerate() {
            if rect_contains_point(swatch_rect(ox, oy, cell, sh, sg, i), pos) {
                st.set_rgba(col);
                out.swatch_clicked = Some(i);
                return true;
            }
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn paint_picker(
    th: &Theme,
    rect: RectPx,
    has_focus: bool,
    sw_h_base: u32,
    p: &mut Painter<'_>,
    st: &ColorPickerState,
    cfg: &PickerCfg<'_>,
    lay: &PickerLayout,
    eff: bool,
) {
    let fg = if eff { th.fg } else { th.fg_disabled };
    let bd = if has_focus && eff {
        th.focus_ring
    } else {
        th.border
    };
    let (rgba, hsv) = (st.rgba(), st.hsv());
    p.rounded_rect(rect, 4, th.panel_bg, BorderSpec::px(1, bd));
    for ry in 0..12u32 {
        let (y, h) = seg_span(lay.sv.y, lay.sv.height, ry, 12);
        let v = 255u8.saturating_sub(((ry * 255 + 6) / 11).min(255) as u8);
        for cx in 0..16u32 {
            let (x, w) = seg_span(lay.sv.x, lay.sv.width, cx, 16);
            let s = ((cx * 255 + 8) / 15).min(255) as u8;
            let c = HsvaInt::new(hsv.h_deg, s, v, 255)
                .to_rgba()
                .to_premul_bgra8();
            p.fill_rect(RectPx::new(x, y, w, h), c);
        }
    }
    let tx = lay.sv.x + (hsv.s as u32 * lay.sv.width.saturating_sub(1) / 255) as i32;
    let ty = lay.sv.y + ((255 - hsv.v) as u32 * lay.sv.height.saturating_sub(1) / 255) as i32;
    p.border_rect(RectPx::new(tx - 4, ty - 4, 9, 9), 1, ColorBgra8::BLACK);
    p.border_rect(RectPx::new(tx - 3, ty - 3, 7, 7), 1, ColorBgra8::WHITE);
    for i in 0..24u32 {
        let (y, h) = seg_span(lay.hue.y, lay.hue.height, i, 24);
        let c = HsvaInt::new(((i * 359 + 12) / 23).min(359) as u16, 255, 255, 255)
            .to_rgba()
            .to_premul_bgra8();
        p.fill_rect(RectPx::new(lay.hue.x, y, lay.hue.width, h), c);
    }
    let hy = lay.hue.y + (hsv.h_deg as u32 * lay.hue.height.saturating_sub(4) / 359) as i32;
    p.border_rect(
        RectPx::new(lay.hue.x, hy, lay.hue.width, 4),
        1,
        ColorBgra8::WHITE,
    );
    let (lt, dk) = (
        ColorBgra8::from_rgb(208, 208, 208),
        ColorBgra8::from_rgb(156, 156, 156),
    );
    if let Some(ar) = lay.alpha {
        paint_checkerboard_rect(p, ar, 6, lt, dk);
        for i in 0..16u32 {
            let (x, w) = seg_span(ar.x, ar.width, i, 16);
            let a = ((i * 255 + 8) / 15).min(255) as u8;
            let c = Rgba8Straight::rgba(rgba.r, rgba.g, rgba.b, a).to_premul_bgra8();
            p.fill_rect(RectPx::new(x, ar.y, w, ar.height), c);
        }
        p.border_rect(ar, 1, th.border_strong);
        let ax = ar.x + (rgba.a as u32 * ar.width.saturating_sub(4) / 255) as i32;
        p.border_rect(RectPx::new(ax, ar.y, 4, ar.height), 1, ColorBgra8::WHITE);
    }
    if let (Some(pr), Some(hr)) = (lay.preview, lay.hex) {
        let half = pr.width / 2;
        let opq = Rgba8Straight::rgb(rgba.r, rgba.g, rgba.b).to_premul_bgra8();
        p.fill_rect(RectPx::new(pr.x, pr.y, half, pr.height), opq);
        let rt = RectPx::new(
            pr.x + half as i32,
            pr.y,
            pr.width.saturating_sub(half),
            pr.height,
        );
        paint_checkerboard_rect(p, rt, 6, lt, dk);
        p.fill_rect(rt, rgba.to_premul_bgra8());
        p.border_rect(pr, 1, th.border_strong);
        let (editing, hex_text) = hex_view(st);
        let hbd = if editing { th.focus_ring } else { th.border };
        p.rounded_rect(hr, 3, th.surface, BorderSpec::px(1, hbd));
        p.text_centered(hr, hex_text, fg);
    }
    if let Some(row) = lay.stepper_row {
        let (cnt, labels) = (if cfg.show_alpha { 4 } else { 3 }, ['R', 'G', 'B', 'A']);
        let vals = [rgba.r, rgba.g, rgba.b, rgba.a];
        for (i, cell) in stepper_rects(row, cnt).into_iter().enumerate().take(cnt) {
            p.rounded_rect(cell, 2, th.surface, BorderSpec::px(1, th.border));
            let mut s = String::new();
            if let Some(&ch) = labels.get(i) {
                s.push(ch);
            }
            if let Some(&v) = vals.get(i) {
                let nb = [b'0' + (v / 100), b'0' + ((v / 10) % 10), b'0' + (v % 10)];
                let t = core::str::from_utf8(&nb)
                    .unwrap_or("0")
                    .trim_start_matches('0');
                s.push_str(if t.is_empty() { "0" } else { t });
            }
            p.text_centered(cell, s.as_str(), fg);
        }
    }
    if let Some((ox, oy, cell, sg)) = lay.swatch_origin {
        let sh = sw_h_base.min(cell.max(12));
        for (i, &col) in cfg.swatches.iter().enumerate() {
            let sr = swatch_rect(ox, oy, cell, sh, sg, i);
            if col.a < 255 {
                paint_checkerboard_rect(p, sr, 4, lt, dk);
            }
            p.fill_rect(sr, col.to_premul_bgra8());
            let (bw, bc) = if col == rgba {
                (2, th.focus_ring)
            } else {
                (1, th.border)
            };
            p.border_rect(sr, bw, bc);
        }
    }
}
