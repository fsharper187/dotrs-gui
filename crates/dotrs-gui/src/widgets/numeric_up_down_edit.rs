//! `NumericUpDown` のインライン数値直接編集・入力処理・スピンボタン描画ヘルパ。

use alloc::{format, vec::Vec};

use dotrs_gui_pal::{KeyCode, KeyMod};

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::reactive::Signal;
use crate::ui::types::{BorderSpec, UiCmd, rect_contains_point};
use crate::ui::{context::ControlCtx, painter::Painter};
use crate::widgets::label::{LabelAlignH, render_text_in_rect};
use crate::widgets::numeric_up_down::NumCfg;
use crate::widgets::text_edit_core::{follow_scroll_axis, ordered_pair};

const SPIN_W: i32 = 20;
const PAD_X: i32 = 6;
const INIT_REPEAT: u32 = 24;
const REPEAT_STEP: u32 = 4;
const MAX_DRAFT: usize = 16;
pub(super) const ZONE_NONE: u8 = 0;
const ZONE_TEXT: u8 = 1;
const ZONE_UP: u8 = 2;
const ZONE_DOWN: u8 = 3;

pub(super) struct Run<'a>(
    pub(super) &'a NumCfg<'a>,
    pub(super) i32,
    pub(super) i32,
    pub(super) i32,
    pub(super) i32,
    pub(super) i32,
    pub(super) i32,
);

pub(super) struct Rects(
    pub(super) RectPx,
    pub(super) RectPx,
    pub(super) RectPx,
    pub(super) RectPx,
    pub(super) RectPx,
);

#[derive(Default)]
pub(super) struct NumState {
    pub(super) edit: bool,
    draft: Vec<u8>,
    caret: usize,
    anchor: usize,
    sx: i32,
    pub(super) sig_gen: u64,
    pub(super) zone: u8,
    pub(super) hold: u32,
}

impl NumState {
    fn sel(&self) -> (usize, usize) {
        let n = self.draft.len();
        ordered_pair(self.anchor.min(n), self.caret.min(n))
    }
    fn mv(&mut self, pos: usize, sh: bool) {
        self.anchor = if sh { self.anchor } else { pos };
        self.caret = pos;
    }
    fn begin(&mut self, sig: &Signal<i32>) {
        self.draft = format!("{}", sig.get()).into_bytes();
        let n = self.draft.len();
        (self.edit, self.sig_gen, self.anchor, self.caret) = (true, sig.generation(), 0, n);
    }
    pub(super) fn cancel(&mut self) {
        self.draft.clear();
        (self.edit, self.caret, self.anchor, self.sx) = (false, 0, 0, 0);
    }
    fn set_val(&mut self, sig: &Signal<i32>, next: i32) -> bool {
        let ch = sig.get() != next;
        if ch {
            sig.set(next);
            self.sig_gen = sig.generation();
        }
        ch
    }
    pub(super) fn step_by(&mut self, r: &Run<'_>, dir: i64, sz: i32) -> bool {
        let (l, h, d) = (r.1 as i64, r.2 as i64, dir.saturating_mul(sz.max(1) as i64));
        let v = (r.0.value.get() as i64).clamp(l, h).saturating_add(d);
        self.set_val(r.0.value, v.clamp(l, h) as i32)
    }
    pub(super) fn commit(&mut self, run: &Run<'_>) -> bool {
        let v = parse_draft(&self.draft, run.1, run.2);
        self.cancel();
        v.is_some_and(|n| self.set_val(run.0.value, n))
    }
    fn replace(&mut self, lo: usize, hi: usize, ins: &[u8]) {
        let n = self.draft.len();
        let (l, h) = ordered_pair(lo.min(n), hi.min(n));
        let mut next: Vec<u8> = self.draft.iter().copied().take(l).collect();
        next.extend(ins.iter().copied());
        next.extend(self.draft.iter().copied().skip(h));
        self.draft = next;
        let nc = l.saturating_add(ins.len()).min(self.draft.len());
        (self.caret, self.anchor) = (nc, nc);
    }
    fn insert_byte(&mut self, sig: &Signal<i32>, b: u8) -> bool {
        let _ = (!self.edit).then(|| self.begin(sig));
        let (lo, hi) = self.sel();
        let it = self.draft.iter().copied();
        let hd = it.clone().take(lo).chain(it.skip(hi)).next();
        let rem = self.draft.len().saturating_sub(hi.saturating_sub(lo));
        let dig = b.is_ascii_digit() && !(lo == 0 && hd == Some(b'-'));
        let ok = rem < MAX_DRAFT && (dig || (b == b'-' && lo == 0 && hd != Some(b'-')));
        ok.then(|| self.replace(lo, hi, &[b])).is_some()
    }
    pub(super) fn on_ptr<C: UiCmd>(
        &mut self,
        run: &Run<'_>,
        ctx: &mut ControlCtx<'_, C>,
        r: &Rects,
    ) -> bool {
        let (ptr, sig, hw, mut ch) = (ctx.pointer_pos_px(), run.0.value, run.5, false);
        let hit = |px: i32, sx: i32, n: usize| {
            ((px.saturating_sub(r.2.x)
                .saturating_add(sx)
                .max(0)
                .saturating_add(hw / 2)
                / hw) as usize)
                .min(n)
        };
        if ctx.pointer_pressed() || ctx.double_clicked() {
            let Some(pos) = ctx.pointer_press_pos_px().or(ptr) else {
                return false;
            };
            let (in_u, in_d) = (rect_contains_point(r.3, pos), rect_contains_point(r.4, pos));
            if ctx.pointer_pressed() && (in_u || in_d) {
                ctx.request_focus();
                ch |= self.edit && self.commit(run);
                let ok = if in_u {
                    sig.get() < run.2
                } else {
                    sig.get() > run.1
                };
                ch |= ok && self.step_by(run, if in_u { 1 } else { -1 }, run.3);
                (self.zone, self.hold) = (if in_u { ZONE_UP } else { ZONE_DOWN }, 0);
            } else if rect_contains_point(r.1, pos) {
                ctx.request_focus();
                (self.zone, self.hold) = (ZONE_TEXT, 0);
                if !run.0.read_only_text && (!self.edit || ctx.double_clicked()) {
                    self.begin(sig);
                } else if !run.0.read_only_text {
                    let sh = ctx.modifiers().contains(KeyMod::SHIFT);
                    self.mv(hit(pos.x, self.sx, self.draft.len()), sh);
                }
            } else {
                return false;
            }
        } else if ctx.is_active() && (self.zone == ZONE_UP || self.zone == ZONE_DOWN) {
            let up = self.zone == ZONE_UP;
            let ok = if up {
                sig.get() < run.2
            } else {
                sig.get() > run.1
            };
            if !ok || !over(if up { r.3 } else { r.4 }, ptr) {
                return false;
            }
            self.hold = self.hold.saturating_add(1);
            ch |= self.hold >= INIT_REPEAT
                && (self.hold - INIT_REPEAT) % REPEAT_STEP == 0
                && self.step_by(run, if up { 1 } else { -1 }, run.3);
        } else if ctx.is_active() && self.zone == ZONE_TEXT && self.edit && ctx.dragged() {
            let Some(pos) = ptr else { return false };
            self.caret = hit(pos.x, self.sx, self.draft.len());
        } else {
            self.zone = if ctx.is_active() {
                self.zone
            } else {
                ZONE_NONE
            };
            self.hold = if ctx.is_active() { self.hold } else { 0 };
            return false;
        }
        ctx.request_repaint();
        ch
    }
    pub(super) fn on_keys<C: UiCmd>(&mut self, run: &Run<'_>, ctx: &mut ControlCtx<'_, C>) -> bool {
        let mut keys = Vec::new();
        ctx.for_each_key_down(|k, m| keys.push((k, m)));
        let (sig, mut ch) = (run.0.value, false);
        for (k, mods) in keys {
            if mods.contains(KeyMod::ALT) {
                continue;
            }
            let (c, sh) = (mods.contains(KeyMod::CTRL), mods.contains(KeyMod::SHIFT));
            match k {
                KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown if !c => {
                    let d = if matches!(k, KeyCode::Up | KeyCode::PageUp) {
                        1
                    } else {
                        -1
                    };
                    let sz = if matches!(k, KeyCode::Up | KeyCode::Down) {
                        run.3
                    } else {
                        run.4
                    };
                    ch |= (self.edit && self.commit(run)) | self.step_by(run, d, sz);
                }
                KeyCode::Home | KeyCode::End if !c => {
                    let h = k == KeyCode::Home;
                    if self.edit {
                        self.mv(if h { 0 } else { self.draft.len() }, sh);
                    } else {
                        ch |= self.set_val(sig, if h { run.1 } else { run.2 });
                    }
                }
                KeyCode::Enter if self.edit && !c => ch |= self.commit(run),
                KeyCode::Escape if self.edit && !c => self.cancel(),
                KeyCode::Left | KeyCode::Right if self.edit => {
                    let (l, (lo, hi)) = (k == KeyCode::Left, self.sel());
                    let nx = if !sh && lo != hi {
                        if l { lo } else { hi }
                    } else if l {
                        self.caret.saturating_sub(1)
                    } else {
                        self.caret.saturating_add(1).min(self.draft.len())
                    };
                    self.mv(nx, sh);
                }
                KeyCode::A if self.edit && c => (self.anchor, self.caret) = (0, self.draft.len()),
                KeyCode::Backspace | KeyCode::Delete if !run.0.read_only_text && !c => {
                    let _ = (!self.edit).then(|| self.begin(sig));
                    let (mut lo, mut hi) = self.sel();
                    if lo == hi {
                        let d = (k == KeyCode::Delete) as usize;
                        lo = lo.saturating_sub((k == KeyCode::Backspace) as usize);
                        hi = hi.saturating_add(d).min(self.draft.len());
                    }
                    let _ = (lo < hi).then(|| self.replace(lo, hi, &[]));
                }
                _ => continue,
            }
            ctx.request_repaint();
        }
        let mut ins = false;
        if !run.0.read_only_text && !ctx.has_shortcut_keydown_this_frame() {
            for &x in ctx.text_inputs() {
                ins |= matches!(x, '0'..='9' | '-') && self.insert_byte(sig, x as u8);
            }
        }
        let _ = ins.then(|| ctx.request_repaint());
        ch
    }
    pub(super) fn draw<C: UiCmd>(
        &mut self,
        run: &Run<'_>,
        ctx: &mut ControlCtx<'_, C>,
        p: &mut Painter<'_>,
        r: &Rects,
        en: bool,
    ) {
        let (th, cfg, cur, hw, lh) = (*ctx.theme(), run.0, run.0.value.get(), run.5, run.6);
        let bw = ctx
            .scale_px(th.border_width_logical as i32)
            .clamp(1, u16::MAX as i32) as u16;
        let rad = ctx
            .scale_px(th.corner_radius_logical as i32)
            .clamp(0, u16::MAX as i32) as u16;
        let (bc, bdw) = match (en, ctx.has_focus(), ctx.is_hovered()) {
            (false, _, _) => (th.border, bw),
            (true, true, _) => (th.focus_ring, bw.max(2)),
            (true, false, true) => (th.border_strong, bw),
            (true, false, false) => (th.border, bw),
        };
        let bg = if en { th.surface } else { th.surface_disabled };
        p.rounded_rect(r.0, rad, bg, BorderSpec::NONE);
        let (ptr, bi, bu) = (ctx.pointer_pos_px(), bw as i32, bw as u32);
        let thw = ctx.scale_px(4).max(2).min((r.3.width / 3).max(2) as i32);
        let thh = ctx.scale_px(2).max(1).min((r.3.height / 3).max(1) as i32);
        for (up, zr, can) in [
            (true, r.3, en && cur < run.2),
            (false, r.4, en && cur > run.1),
        ] {
            if zr.is_empty() {
                continue;
            }
            let z = if up { ZONE_UP } else { ZONE_DOWN };
            let act = can && self.zone == z && ctx.is_active();
            let hov = can && ctx.is_hovered() && over(zr, ptr);
            let fill = match (act, hov) {
                (true, _) => th.surface_active,
                (_, true) => th.surface_hover,
                _ => ColorBgra8::TRANSPARENT,
            };
            let iy = if up { zr.y.saturating_add(bi) } else { zr.y };
            let (fw, fh) = (zr.width.saturating_sub(bu), zr.height.saturating_sub(bu));
            p.fill_rect(RectPx::new(zr.x, iy, fw, fh), fill);
            let cx = zr.x.saturating_add((zr.width / 2) as i32);
            let cy = zr.y.saturating_add((zr.height / 2) as i32);
            let (da, db) = if up { (-thh, thh) } else { (thh, -thh) };
            let (yt, yb) = (cy.saturating_add(da), cy.saturating_add(db));
            let (xl, xr) = (cx.saturating_sub(thw), cx.saturating_add(thw));
            let fg = if can { th.fg } else { th.fg_disabled };
            p.fill_triangle(
                PointPx::new(cx, yt),
                PointPx::new(xl, yb),
                PointPx::new(xr, yb),
                fg,
            );
        }
        if !r.3.is_empty() {
            let (sx, y1) = (r.3.x, r.0.bottom().min(i32::MAX as i64) as i32);
            let x1 = r.3.right().min(i32::MAX as i64) as i32;
            p.line(PointPx::new(sx, r.0.y), PointPx::new(sx, y1), bu, th.border);
            p.line(
                PointPx::new(sx, r.4.y),
                PointPx::new(x1, r.4.y),
                bu,
                th.border,
            );
        }
        p.rounded_rect(r.0, rad, ColorBgra8::TRANSPARENT, BorderSpec::px(bdw, bc));
        let (cw, iw) = (
            ctx.scale_px(2).max(1),
            r.2.width.min(i32::MAX as u32) as i32,
        );
        let cxl = (self.caret.min(self.draft.len()) as i32).saturating_mul(hw);
        let tw = (self.draft.len() as i32).saturating_mul(hw);
        if self.edit {
            let max_sx = tw.saturating_add(cw).saturating_sub(iw).max(0);
            self.sx = follow_scroll_axis(self.sx, cxl, cw, iw).clamp(0, max_sx);
        }
        let bx = r.2.x.saturating_sub(self.sx);
        let ty =
            r.2.y
                .saturating_add((r.2.height as i32).saturating_sub(lh) / 2);
        let cr = RectPx::new(bx.saturating_add(cxl), ty, cw as u32, lh as u32);
        let disp = (!self.edit).then(|| format!("{}{cur}{}", cfg.prefix, cfg.suffix));
        let dr = RectPx::new(
            bx,
            r.2.y,
            tw.saturating_add(cw).max(iw).max(0) as u32,
            r.2.height,
        );
        let (txt, tr, fg) = match disp.as_deref() {
            Some(s) => (s, r.2, if en { th.fg } else { th.fg_disabled }),
            None => (core::str::from_utf8(&self.draft).unwrap_or(""), dr, th.fg),
        };
        let ((sl, sh), sc) = (self.sel(), self.edit && ctx.has_focus() && en);
        p.with_clip(r.2, |cp| {
            if self.edit && sl < sh {
                let sw = (sh.saturating_sub(sl) as i32).saturating_mul(hw).max(2) as u32;
                let x0 = bx.saturating_add((sl as i32).saturating_mul(hw));
                cp.fill_rect(RectPx::new(x0, ty, sw, lh as u32), th.selection_bg);
            }
            render_text_in_rect(
                ctx,
                cp,
                tr,
                cfg.font_slot,
                cfg.ppem_px,
                txt,
                fg,
                LabelAlignH::Left,
                false,
            );
            let _ = sc.then(|| cp.fill_rect(cr, th.focus_ring));
        });
        let _ = sc.then(|| ctx.set_ime_spot(cr.intersect(&r.2).unwrap_or(cr)));
    }
}

pub(super) fn over(r: RectPx, pos: Option<PointPx>) -> bool {
    pos.is_some_and(|p| rect_contains_point(r, p))
}

pub(super) fn split_rects(o: RectPx, scale_px: impl Fn(i32) -> i32) -> Rects {
    let sw = (scale_px(SPIN_W).max(0) as u32).min(o.width / 2);
    let (tw, uh) = (o.width.saturating_sub(sw), o.height / 2);
    let pad = (scale_px(PAD_X).max(0) as u32).min(tw / 2);
    let sx = o.x.saturating_add(tw.min(i32::MAX as u32) as i32);
    let dy = o.y.saturating_add(uh.min(i32::MAX as u32) as i32);
    let ix = o.x.saturating_add(pad.min(i32::MAX as u32) as i32);
    let inner = RectPx::new(ix, o.y, tw.saturating_sub(pad.saturating_mul(2)), o.height);
    let up = RectPx::new(sx, o.y, sw, uh);
    Rects(
        o,
        RectPx::new(o.x, o.y, tw, o.height),
        inner,
        up,
        RectPx::new(sx, dy, sw, o.height - uh),
    )
}

fn parse_draft(bytes: &[u8], lo: i32, hi: i32) -> Option<i32> {
    let f = bytes.iter().position(|b| !b.is_ascii_whitespace())?;
    let l = bytes.iter().rposition(|b| !b.is_ascii_whitespace())?;
    let mut it = bytes.get(f..=l)?.iter().copied();
    let (neg, mut acc, mut has_d) = match it.next()? {
        b'-' => (true, 0i64, false),
        b'+' => (false, 0i64, false),
        d @ b'0'..=b'9' => (false, (d - b'0') as i64, true),
        _ => return None,
    };
    for b in it {
        if !b.is_ascii_digit() {
            return None;
        }
        has_d = true;
        let d = (b - b'0') as i64;
        let m = acc.saturating_mul(10);
        acc = if neg {
            m.saturating_sub(d)
        } else {
            m.saturating_add(d)
        };
    }
    has_d.then(|| acc.clamp(lo as i64, hi as i64) as i32)
}
