//! モーダル `DialogHost` / `MessageBox` の非ジェネリック状態・レイアウト・描画・入力コア。

use dotrs_gui_pal::{CursorIcon, KeyCode, KeyMod};

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::ui::context::Ui;
use crate::ui::layout::scale_logical_to_px;
use crate::ui::types::{BorderSpec, Sense, UiCmd, derive_scoped_id};
use crate::widgets::dialog::{btn_colors, kind_color, paint_cross, paint_kind_icon};

const TAG_STRIP: u64 = 0x444C_4753;
const TAG_CARD: u64 = 0x444C_4743;
const TAG_CLOSE: u64 = 0x444C_4758;
const TAG_BTN: u64 = 0x444C_4742;
const TAG_PERSIST: u64 = 0x444C_4750;
const TAB_MARK: u16 = 0xFFFF;

/// ダイアログ下部に配置する標準ボタン構成。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogButtons {
    None,
    Ok,
    OkCancel,
    YesNo,
    YesNoCancel,
    RetryCancel,
}

impl DialogButtons {
    pub const fn button_count(self) -> usize {
        match self {
            Self::None => 0,
            Self::Ok => 1,
            Self::OkCancel | Self::YesNo | Self::RetryCancel => 2,
            Self::YesNoCancel => 3,
        }
    }

    pub const fn button_label(self, index: usize) -> Option<&'static str> {
        match (self, index) {
            (Self::Ok, 0) | (Self::OkCancel, 0) => Some("OK"),
            (Self::OkCancel, 1) | (Self::YesNoCancel, 2) | (Self::RetryCancel, 1) => Some("Cancel"),
            (Self::YesNo, 0) | (Self::YesNoCancel, 0) => Some("Yes"),
            (Self::YesNo, 1) | (Self::YesNoCancel, 1) => Some("No"),
            (Self::RetryCancel, 0) => Some("Retry"),
            _ => None,
        }
    }

    pub const fn button_result(self, index: usize) -> Option<DialogResult> {
        match (self, index) {
            (Self::Ok, 0) | (Self::OkCancel, 0) => Some(DialogResult::Ok),
            (Self::OkCancel, 1) | (Self::YesNoCancel, 2) | (Self::RetryCancel, 1) => {
                Some(DialogResult::Cancel)
            }
            (Self::YesNo, 0) | (Self::YesNoCancel, 0) => Some(DialogResult::Yes),
            (Self::YesNo, 1) | (Self::YesNoCancel, 1) => Some(DialogResult::No),
            (Self::RetryCancel, 0) => Some(DialogResult::Retry),
            _ => None,
        }
    }

    pub const fn escape_result(self) -> DialogResult {
        match self {
            Self::OkCancel | Self::YesNoCancel | Self::RetryCancel => DialogResult::Cancel,
            Self::YesNo => DialogResult::No,
            Self::None | Self::Ok => DialogResult::Closed,
        }
    }
}

/// ダイアログ終了時の選択結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogResult {
    Ok,
    Cancel,
    Yes,
    No,
    Retry,
    Closed,
}

impl DialogResult {
    pub const fn is_affirmative(self) -> bool {
        matches!(self, Self::Ok | Self::Yes | Self::Retry)
    }
}

/// メッセージボックス左側に描画する種別アイコン。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageBoxKind {
    None,
    Info,
    Warning,
    Error,
    Question,
}

/// ダイアログの開閉・フォーカスボタン・直近結果を保持する状態。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogState {
    open: bool,
    focused_button_idx: usize,
    last_result: Option<DialogResult>,
}

impl Default for DialogState {
    fn default() -> Self {
        Self::closed()
    }
}

impl DialogState {
    pub const fn closed() -> Self {
        Self {
            open: false,
            focused_button_idx: 0,
            last_result: None,
        }
    }
    pub const fn open_default() -> Self {
        Self {
            open: true,
            focused_button_idx: 0,
            last_result: None,
        }
    }
    pub fn open(&mut self) {
        (self.open, self.focused_button_idx, self.last_result) = (true, 0, None);
    }
    pub fn close(&mut self) {
        self.open = false;
    }
    pub const fn is_open(&self) -> bool {
        self.open
    }
    pub const fn last_result(&self) -> Option<DialogResult> {
        self.last_result
    }
    pub const fn focused_button_index(&self) -> usize {
        self.focused_button_idx
    }
    pub fn set_focused_button_index(&mut self, idx: usize) {
        self.focused_button_idx = idx;
    }
    pub(crate) fn finish_with(&mut self, result: DialogResult) {
        (self.open, self.last_result) = (false, Some(result));
    }
}

#[derive(Default)]
struct DialogPersist {
    was_open: bool,
    opened_frame: u64,
    focused_idx: usize,
}

pub(crate) struct DialogRunConfig<'a> {
    pub(crate) seed_id: u64,
    pub(crate) title: &'a str,
    pub(crate) buttons: DialogButtons,
    pub(crate) kind: MessageBoxKind,
    pub(crate) req_width: u32,
    pub(crate) req_min_height: u32,
    pub(crate) show_close_button: bool,
    pub(crate) close_on_escape: bool,
    pub(crate) close_on_backdrop: bool,
    pub(crate) enabled: bool,
    pub(crate) async_busy: bool,
}

pub(crate) struct DialogCoreOutput {
    pub(crate) result: Option<DialogResult>,
    pub(crate) closed_this_frame: bool,
    pub(crate) backdrop_clicked: bool,
    pub(crate) focused_idx: usize,
}

pub(crate) struct DialogLayout {
    pub(crate) card: RectPx,
    pub(crate) title_bar: RectPx,
    pub(crate) close_btn: RectPx,
    pub(crate) icon_rect: Option<RectPx>,
    pub(crate) body_rect: RectPx,
    pub(crate) footer_rect: Option<RectPx>,
}

pub(super) fn ci32(v: i64) -> i32 {
    v.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}
fn su32(v: i64) -> u32 {
    v.clamp(0, u32::MAX as i64) as u32
}
fn sc(dpi: u16, logical: i32, min_px: u32) -> u32 {
    scale_logical_to_px(logical, dpi).max(min_px as i32) as u32
}

pub(crate) fn compute_dialog_layout(
    vp: RectPx,
    dpi: u16,
    cfg: &DialogRunConfig<'_>,
) -> DialogLayout {
    let m = sc(dpi, 16, 0).saturating_mul(2);
    let rw = sc(dpi, cfg.req_width.min(i32::MAX as u32) as i32, 1);
    let rh = sc(dpi, cfg.req_min_height.min(i32::MAX as u32) as i32, 1);
    let w = rw.min(vp.width.saturating_sub(m).max(1));
    let h = rh.min(vp.height.saturating_sub(m).max(1));
    let cx = ci32(vp.x as i64 + (vp.width.saturating_sub(w) / 2) as i64);
    let cy = ci32(vp.y as i64 + (vp.height.saturating_sub(h) / 2) as i64);
    let card = RectPx::new(cx, cy, w, h);
    let th = sc(dpi, 32, 20).min(h);
    let csz = sc(dpi, 22, 16).min(th.saturating_sub(2)).min(w);
    let cp = th.saturating_sub(csz) / 2;
    let close_btn = RectPx::new(
        ci32(card.right() - csz as i64 - cp.max(2) as i64),
        cy.saturating_add(cp as i32),
        csz,
        csz,
    );
    let fh = if cfg.buttons == DialogButtons::None {
        0
    } else {
        sc(dpi, 44, 28).min(h - th)
    };
    let footer_rect = (fh > 0).then(|| RectPx::new(cx, ci32(card.bottom() - fh as i64), w, fh));
    let pad = sc(dpi, 12, 4).min(w / 4);
    let by = cy
        .saturating_add(th as i32)
        .saturating_add(pad.min(8) as i32);
    let bh = h.saturating_sub(th + fh).saturating_sub(pad.min(8) * 2);
    let (ix, iw) = (cx.saturating_add(pad as i32), w.saturating_sub(pad * 2));
    let (icon_rect, body_rect) = if cfg.kind != MessageBoxKind::None {
        let isz = sc(dpi, 36, 20).min(bh.max(20)).min(iw / 3);
        let step = isz.saturating_add(sc(dpi, 12, 4).min(iw.saturating_sub(isz)));
        (
            Some(RectPx::new(ix, by, isz, isz)),
            RectPx::new(ix + step as i32, by, iw - step, bh),
        )
    } else {
        (None, RectPx::new(ix, by, iw, bh))
    };
    let title_bar = RectPx::new(cx, cy, w, th);
    DialogLayout {
        card,
        title_bar,
        close_btn,
        icon_rect,
        body_rect,
        footer_rect,
    }
}

fn btn_dis(cfg: &DialogRunConfig<'_>, idx: usize) -> bool {
    let aff = cfg
        .buttons
        .button_result(idx)
        .is_some_and(DialogResult::is_affirmative);
    !cfg.enabled || (cfg.async_busy && aff)
}

fn step_focus(cfg: &DialogRunConfig<'_>, cur: usize, fwd: bool) -> usize {
    let n = cfg.buttons.button_count();
    if n == 0 {
        return 0;
    }
    let s = cur % n;
    for d in 1..=n {
        let c = if fwd { (s + d) % n } else { (s + n - d) % n };
        if !btn_dis(cfg, c) {
            return c;
        }
    }
    s
}

fn consume_tab<C: UiCmd>(ui: &mut Ui<C>) -> Option<bool> {
    if ui.is_ime_composing() {
        return None;
    }
    for (k, m, _) in ui.memory.frame.keys.iter_mut() {
        if *k == KeyCode::Tab && !m.contains(KeyMod::CTRL) && !m.contains(KeyMod::ALT) {
            *k = KeyCode::Unknown(TAB_MARK);
            return Some(m.contains(KeyMod::SHIFT));
        }
    }
    None
}

pub(crate) fn run_dialog_begin<C: UiCmd>(
    ui: &mut Ui<C>,
    cfg: &DialogRunConfig<'_>,
    init_foc: usize,
) -> (usize, bool, DialogLayout) {
    let (pid, now) = (derive_scoped_id(cfg.seed_id, TAG_PERSIST), ui.frame_index());
    let (opened, mut foc) = ui
        .memory
        .bridge
        .with_state_mut(pid, DialogPersist::default, |st| {
            if !st.was_open {
                (st.was_open, st.opened_frame, st.focused_idx) = (true, now, init_foc);
            }
            (st.opened_frame == now, st.focused_idx)
        });
    let n = cfg.buttons.button_count();
    foc = if n == 0 { 0 } else { foc.min(n - 1) };
    (
        foc,
        opened,
        compute_dialog_layout(ui.viewport_rect(), ui.dpi_scale_q8_8(), cfg),
    )
}

pub(crate) fn run_dialog_strips_and_card<C: UiCmd>(
    ui: &mut Ui<C>,
    cfg: &DialogRunConfig<'_>,
    lay: &DialogLayout,
) -> (bool, bool) {
    let vp = ui.viewport_rect();
    ui.paint(|p| p.fill_rect(vp, ColorBgra8::from_premul(0, 0, 0, 136)));
    let (cb, cr) = (lay.card.bottom(), lay.card.right());
    let strips = [
        RectPx::new(vp.x, vp.y, vp.width, su32(lay.card.y as i64 - vp.y as i64)),
        RectPx::new(vp.x, ci32(cb), vp.width, su32(vp.bottom() - cb)),
        RectPx::new(
            vp.x,
            lay.card.y,
            su32(lay.card.x as i64 - vp.x as i64),
            lay.card.height,
        ),
        RectPx::new(ci32(cr), lay.card.y, su32(vp.right() - cr), lay.card.height),
    ];
    let sense = Sense::HOVER | Sense::CLICK | Sense::DRAG | Sense::SCROLL;
    let mut bd_click = false;
    for (i, r) in strips.into_iter().enumerate() {
        if !r.is_empty() {
            let sid = derive_scoped_id(cfg.seed_id, TAG_STRIP + i as u64);
            bd_click |= ui.control_at_rect(sid, r, sense, true, |_, _| {}).clicked;
        }
    }
    let th = *ui.theme();
    let cid = derive_scoped_id(cfg.seed_id, TAG_CARD);
    ui.control_at_rect(cid, lay.card, Sense::CLICK | Sense::SCROLL, true, |_, p| {
        let sh = RectPx::new(
            lay.card.x + 2,
            lay.card.y + 3,
            lay.card.width,
            lay.card.height,
        );
        p.rounded_rect(
            sh,
            6,
            ColorBgra8::from_premul(0, 0, 0, 72),
            BorderSpec::NONE,
        );
        p.rounded_rect(lay.card, 6, th.surface, BorderSpec::px(1, th.border_strong));
        p.fill_rect(lay.title_bar, th.panel_bg);
        let sy = ci32(lay.title_bar.bottom()) - 1;
        p.fill_rect(RectPx::new(lay.card.x, sy, lay.card.width, 1), th.border);
        if cfg.kind != MessageBoxKind::None {
            let bar = RectPx::new(lay.card.x, lay.card.y, lay.card.width, 3);
            p.fill_rect(bar, kind_color(cfg.kind, &th));
        }
        let tx = lay.title_bar.x.saturating_add(12);
        let ty = lay.title_bar.y + lay.title_bar.height.saturating_sub(16) as i32 / 2;
        let tw = lay.close_btn.x.saturating_sub(tx).max(0) as u32;
        let tclip = RectPx::new(tx, lay.title_bar.y, tw, lay.title_bar.height);
        p.with_clip(tclip, |cp| cp.text(PointPx::new(tx, ty), cfg.title, th.fg));
        if let Some(ir) = lay.icon_rect {
            paint_kind_icon(p, ir, cfg.kind, &th);
        }
        if let Some(fr) = lay.footer_rect {
            p.fill_rect(fr, th.panel_bg);
            p.fill_rect(RectPx::new(fr.x, fr.y, fr.width, 1), th.border);
        }
    });
    let mut close_click = false;
    if cfg.show_close_button {
        let xid = derive_scoped_id(cfg.seed_id, TAG_CLOSE);
        let xs = Sense::HOVER | Sense::CLICK;
        close_click = ui
            .control_at_rect(xid, lay.close_btn, xs, cfg.enabled, |c, p| {
                let r = c.rect();
                if c.is_hovered() {
                    c.set_cursor(CursorIcon::Hand);
                    p.rounded_rect(r, 3, th.danger, BorderSpec::NONE);
                }
                let fg = if c.is_hovered() {
                    th.fg_on_accent
                } else {
                    th.fg_muted
                };
                paint_cross(p, r, (r.width.min(r.height) / 4).max(3) as i32, 2, fg);
            })
            .clicked;
    }
    (bd_click, close_click)
}

pub(crate) fn run_dialog_footer_and_keys<C: UiCmd>(
    ui: &mut Ui<C>,
    cfg: &DialogRunConfig<'_>,
    lay: &DialogLayout,
    mut foc: usize,
    opened_now: bool,
    bd_click: bool,
    close_click: bool,
) -> DialogCoreOutput {
    let (mut result, th, n) = (None, *ui.theme(), cfg.buttons.button_count());
    if let Some(fr) = lay.footer_rect
        && n > 0
    {
        let dpi = ui.dpi_scale_q8_8();
        let bw = sc(dpi, 76, 48)
            .min(fr.width.saturating_sub(16) / n as u32)
            .max(24);
        let bh = sc(dpi, 28, 20).min(fr.height.saturating_sub(6));
        let (gap, rpad) = (sc(dpi, 8, 4), sc(dpi, 12, 4));
        let tot = bw * n as u32 + gap * n.saturating_sub(1) as u32;
        let sx = ci32(fr.right() - rpad as i64 - tot as i64).max(fr.x + 4);
        let by = fr.y + fr.height.saturating_sub(bh) as i32 / 2;
        for i in 0..n {
            let br = RectPx::new(sx + (i as u32 * (bw + gap)) as i32, by, bw, bh);
            let (dis, is_foc) = (btn_dis(cfg, i), foc == i);
            let lbl = cfg.buttons.button_label(i).unwrap_or("");
            let bid = derive_scoped_id(cfg.seed_id, TAG_BTN + i as u64);
            let r = ui.control_at_rect(bid, br, Sense::HOVER | Sense::CLICK, !dis, |c, p| {
                if c.is_hovered() {
                    c.set_cursor(CursorIcon::Hand);
                }
                let (bg, fg) = btn_colors(&th, i == 0, dis, c.is_active(), c.is_hovered());
                let bd = if is_foc && !dis {
                    BorderSpec::px(2, th.focus_ring)
                } else {
                    BorderSpec::px(1, th.border_strong)
                };
                p.rounded_rect(br, 4, bg, bd);
                p.text_centered(br, lbl, fg);
            });
            if r.clicked && !dis {
                (foc, result) = (i, cfg.buttons.button_result(i));
            }
        }
    }
    if result.is_none() && close_click {
        result = Some(DialogResult::Closed);
    }
    if result.is_none() && cfg.enabled {
        if let Some(shift) = consume_tab(ui) {
            foc = step_focus(cfg, foc, !shift);
            ui.request_repaint();
        } else if ui.consume_key_press(KeyCode::Right) {
            foc = step_focus(cfg, foc, true);
            ui.request_repaint();
        } else if ui.consume_key_press(KeyCode::Left) {
            foc = step_focus(cfg, foc, false);
            ui.request_repaint();
        }
        if ui.consume_key_press(KeyCode::Enter)
            && !btn_dis(cfg, foc)
            && let Some(res) = cfg.buttons.button_result(foc)
        {
            result = Some(res);
        }
        if result.is_none() && cfg.close_on_escape && ui.consume_key_press(KeyCode::Escape) {
            result = Some(cfg.buttons.escape_result());
        }
    }
    if result.is_none() && bd_click && cfg.close_on_backdrop && !opened_now {
        result = Some(DialogResult::Closed);
    }
    let closed_this_frame = result.is_some();
    let pid = derive_scoped_id(cfg.seed_id, TAG_PERSIST);
    ui.memory
        .bridge
        .with_state_mut(pid, DialogPersist::default, |st| {
            st.focused_idx = foc;
            st.was_open &= !closed_this_frame;
        });
    DialogCoreOutput {
        result,
        closed_this_frame,
        backdrop_clicked: bd_click,
        focused_idx: foc,
    }
}

pub(crate) fn clear_dialog_persist<C: UiCmd>(ui: &mut Ui<C>, seed_id: u64) {
    let pid = derive_scoped_id(seed_id, TAG_PERSIST);
    ui.memory
        .bridge
        .with_state_mut(pid, DialogPersist::default, |st| st.was_open = false);
}
