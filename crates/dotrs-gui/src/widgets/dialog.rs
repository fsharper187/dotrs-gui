//! モーダル `DialogHost` および定型確認ダイアログ `MessageBox` のジェネリックファサード。

use alloc::string::String;

use dotrs_font::WidthProfile;

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::reactive::{AsyncAction, Signal};
use crate::ui::context::Ui;
use crate::ui::painter::Painter;
use crate::ui::theme::Theme;
use crate::ui::types::{BorderSpec, UiCmd};
use crate::widgets::dialog_core::{
    DialogButtons, DialogResult, DialogRunConfig, DialogState, MessageBoxKind, ci32,
    clear_dialog_persist, run_dialog_begin, run_dialog_footer_and_keys, run_dialog_strips_and_card,
};

enum DialogSource<'a> {
    State(&'a Signal<DialogState>),
    OpenFlag(&'a Signal<bool>),
}

impl DialogSource<'_> {
    fn seed_id(&self) -> u64 {
        match self {
            Self::State(s) => s.id().raw(),
            Self::OpenFlag(s) => s.id().raw(),
        }
    }

    fn is_open(&self) -> bool {
        match self {
            Self::State(s) => s.with(DialogState::is_open),
            Self::OpenFlag(s) => s.get(),
        }
    }

    fn focused_button_idx(&self) -> usize {
        match self {
            Self::State(s) => s.with(DialogState::focused_button_index),
            Self::OpenFlag(_) => 0,
        }
    }

    fn apply_outcome(&self, result: Option<DialogResult>, focused_idx: usize) {
        match self {
            Self::State(sig) => {
                let _ = sig.try_update_if(|st| {
                    let mut ch = false;
                    if st.focused_button_index() != focused_idx {
                        st.set_focused_button_index(focused_idx);
                        ch = true;
                    }
                    if let Some(res) = result {
                        st.finish_with(res);
                        ch = true;
                    }
                    ch
                });
            }
            Self::OpenFlag(sig) => {
                if result.is_some() {
                    let _ = sig.set_if_changed(false);
                }
            }
        }
    }
}

/// `DialogHost` の 1 フレーム実行結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DialogHostResponse {
    pub is_open: bool,
    pub result: Option<DialogResult>,
    pub closed_this_frame: bool,
    pub backdrop_clicked: bool,
}

/// 任意本文を `LayerId::Popup` モーダル暗幕付きで表示するダイアログホスト。
pub struct DialogHost<'a, Cmd: UiCmd = ()> {
    source: DialogSource<'a>,
    title: &'a str,
    buttons: DialogButtons,
    kind: MessageBoxKind,
    width: u32,
    min_height: u32,
    show_close_button: bool,
    close_on_escape: bool,
    close_on_backdrop: bool,
    enabled: bool,
    async_action: Option<&'a AsyncAction>,
    on_result: Option<fn(DialogResult) -> Cmd>,
    on_confirm: Option<Cmd>,
    on_cancel: Option<Cmd>,
}

macro_rules! host_set {
    ($($name:ident : $ty:ty),* $(,)?) => {
        $(pub const fn $name(mut self, v: $ty) -> Self { self.$name = v; self })*
    };
}

impl<'a, Cmd: UiCmd> DialogHost<'a, Cmd> {
    fn from_source(source: DialogSource<'a>, title: &'a str) -> Self {
        Self {
            source,
            title,
            buttons: DialogButtons::Ok,
            kind: MessageBoxKind::None,
            width: 380,
            min_height: 156,
            show_close_button: true,
            close_on_escape: true,
            close_on_backdrop: false,
            enabled: true,
            async_action: None,
            on_result: None,
            on_confirm: None,
            on_cancel: None,
        }
    }
    pub fn new(state: &'a Signal<DialogState>, title: &'a str) -> Self {
        Self::from_source(DialogSource::State(state), title)
    }
    pub fn from_open_flag(open: &'a Signal<bool>, title: &'a str) -> Self {
        Self::from_source(DialogSource::OpenFlag(open), title)
    }
    host_set!(buttons: DialogButtons, kind: MessageBoxKind, width: u32, min_height: u32,
        show_close_button: bool, close_on_escape: bool, close_on_backdrop: bool, enabled: bool);
    pub fn bind_async(mut self, action: &'a AsyncAction) -> Self {
        self.async_action = Some(action);
        self
    }
    pub fn on_result(mut self, f: fn(DialogResult) -> Cmd) -> Self {
        self.on_result = Some(f);
        self
    }
    pub fn on_confirm(mut self, cmd: Cmd) -> Self {
        self.on_confirm = Some(cmd);
        self
    }
    pub fn on_cancel(mut self, cmd: Cmd) -> Self {
        self.on_cancel = Some(cmd);
        self
    }

    /// 単独呼び出しでモーダルダイアログを描画・処理します。
    pub fn show(self, ui: &mut Ui<Cmd>, body_fn: impl FnOnce(&mut Ui<Cmd>)) -> DialogHostResponse {
        if !self.source.is_open() {
            clear_dialog_persist(ui, self.source.seed_id());
            return DialogHostResponse {
                is_open: false,
                result: None,
                closed_this_frame: false,
                backdrop_clicked: false,
            };
        }
        let cfg = DialogRunConfig {
            seed_id: self.source.seed_id(),
            title: self.title,
            buttons: self.buttons,
            kind: self.kind,
            req_width: self.width,
            req_min_height: self.min_height,
            show_close_button: self.show_close_button,
            close_on_escape: self.close_on_escape,
            close_on_backdrop: self.close_on_backdrop,
            enabled: self.enabled,
            async_busy: self.async_action.is_some_and(AsyncAction::is_running),
        };
        let (foc, opened_now, lay) = run_dialog_begin(ui, &cfg, self.source.focused_button_idx());
        let (hit_mark, vp, mut out) = (ui.popup_hit_mark(), ui.viewport_rect(), None);
        ui.with_popup_rect(vp, |pui| {
            let (bd, cl) = run_dialog_strips_and_card(pui, &cfg, &lay);
            pui.scope_rect(lay.body_rect, true, |bui| {
                bui.with_disabled(!cfg.enabled, body_fn)
            });
            out = Some(run_dialog_footer_and_keys(
                pui, &cfg, &lay, foc, opened_now, bd, cl,
            ));
        });
        let Some(res_out) = out else {
            return DialogHostResponse {
                is_open: true,
                result: None,
                closed_this_frame: false,
                backdrop_clicked: false,
            };
        };
        self.source
            .apply_outcome(res_out.result, res_out.focused_idx);
        if res_out.closed_this_frame {
            ui.rollback_popup_hits(hit_mark);
            ui.request_repaint();
            if let Some(res) = res_out.result {
                emit_dialog_cmds(ui, res, self.on_result, self.on_confirm, self.on_cancel);
            }
        }
        DialogHostResponse {
            is_open: !res_out.closed_this_frame,
            result: res_out.result,
            closed_this_frame: res_out.closed_this_frame,
            backdrop_clicked: res_out.backdrop_clicked,
        }
    }

    /// 背面 UI をオープン中は自動無効化して描画し、続けてモーダルダイアログを表示します。
    pub fn show_modal(
        self,
        ui: &mut Ui<Cmd>,
        bg_fn: impl FnOnce(&mut Ui<Cmd>),
        body_fn: impl FnOnce(&mut Ui<Cmd>),
    ) -> DialogHostResponse {
        if self.source.is_open() {
            ui.with_disabled(true, bg_fn);
        } else {
            bg_fn(ui);
        }
        self.show(ui, body_fn)
    }
}

fn emit_dialog_cmds<Cmd: UiCmd>(
    ui: &mut Ui<Cmd>,
    res: DialogResult,
    on_result: Option<fn(DialogResult) -> Cmd>,
    on_confirm: Option<Cmd>,
    on_cancel: Option<Cmd>,
) {
    if let Some(f) = on_result {
        ui.trigger_action(f(res));
    }
    if res.is_affirmative() {
        if let Some(c) = on_confirm {
            ui.trigger_action(c);
        }
    } else if let Some(c) = on_cancel {
        ui.trigger_action(c);
    }
}

/// `MessageBox` の 1 フレーム実行結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageBoxResponse {
    pub is_open: bool,
    pub result: Option<DialogResult>,
    pub confirmed: bool,
    pub cancelled: bool,
}

/// 種別アイコンと折り返し本文を持つ定型確認メッセージボックス。
pub struct MessageBox<'a, Cmd: UiCmd = ()> {
    host: DialogHost<'a, Cmd>,
    message: &'a str,
}

macro_rules! msg_set {
    ($($name:ident : $ty:ty),* $(,)?) => {
        $(pub fn $name(mut self, v: $ty) -> Self { self.host = self.host.$name(v); self })*
    };
}

impl<'a, Cmd: UiCmd> MessageBox<'a, Cmd> {
    pub fn new(state: &'a Signal<DialogState>, title: &'a str, message: &'a str) -> Self {
        Self {
            host: DialogHost::new(state, title).kind(MessageBoxKind::Info),
            message,
        }
    }
    pub fn from_open_flag(open: &'a Signal<bool>, title: &'a str, message: &'a str) -> Self {
        Self {
            host: DialogHost::from_open_flag(open, title).kind(MessageBoxKind::Info),
            message,
        }
    }
    msg_set!(kind: MessageBoxKind, buttons: DialogButtons, width: u32, close_on_escape: bool, enabled: bool);
    pub fn bind_async(mut self, a: &'a AsyncAction) -> Self {
        self.host = self.host.bind_async(a);
        self
    }
    pub fn on_result(mut self, f: fn(DialogResult) -> Cmd) -> Self {
        self.host = self.host.on_result(f);
        self
    }
    pub fn on_confirm(mut self, c: Cmd) -> Self {
        self.host = self.host.on_confirm(c);
        self
    }
    pub fn on_cancel(mut self, c: Cmd) -> Self {
        self.host = self.host.on_cancel(c);
        self
    }

    pub fn show(self, ui: &mut Ui<Cmd>) -> MessageBoxResponse {
        let (msg, fg) = (self.message, ui.theme().fg);
        let resp = self.host.show(ui, |bui| {
            let r = bui.avail_rect();
            bui.paint(|p| paint_wrapped_message(p, r, msg, fg));
        });
        to_msg_resp(resp)
    }

    pub fn show_modal(
        self,
        ui: &mut Ui<Cmd>,
        bg_fn: impl FnOnce(&mut Ui<Cmd>),
    ) -> MessageBoxResponse {
        let (msg, fg) = (self.message, ui.theme().fg);
        let resp = self.host.show_modal(ui, bg_fn, |bui| {
            let r = bui.avail_rect();
            bui.paint(|p| paint_wrapped_message(p, r, msg, fg));
        });
        to_msg_resp(resp)
    }
}

fn to_msg_resp(resp: DialogHostResponse) -> MessageBoxResponse {
    MessageBoxResponse {
        is_open: resp.is_open,
        result: resp.result,
        confirmed: resp.result.is_some_and(DialogResult::is_affirmative),
        cancelled: resp.result.is_some_and(|r| !r.is_affirmative()),
    }
}

/// 改行および幅超過を純整数文字幅計算で折り返して描画します。
fn paint_wrapped_message(p: &mut Painter<'_>, r: RectPx, msg: &str, col: ColorBgra8) {
    if r.is_empty() || msg.is_empty() {
        return;
    }
    let (prof, max_w, bot) = (WidthProfile::MsGothicStrict, r.width.max(8), r.bottom());
    let (mut line, mut cw, mut y) = (String::new(), 0u32, r.y);
    p.with_clip(r, |cp| {
        for ch in msg.chars().filter(|&c| c != '\r') {
            let adv = prof.classify_char(ch).advance_px(8) as u32;
            if ch == '\n' || (cw > 0 && cw.saturating_add(adv) > max_w) {
                if (y as i64) >= bot {
                    return;
                }
                if !line.is_empty() {
                    cp.text(PointPx::new(r.x, y), line.as_str(), col);
                    line.clear();
                }
                cw = 0;
                y = y.saturating_add(16);
                if ch == '\n' {
                    continue;
                }
            }
            line.push(ch);
            cw = cw.saturating_add(adv);
        }
        if !line.is_empty() && (y as i64) < bot {
            cp.text(PointPx::new(r.x, y), line.as_str(), col);
        }
    });
}

impl<Cmd: UiCmd> crate::ui::Ui<'_, Cmd> {
    pub fn dialog_host(
        &mut self,
        state: &Signal<DialogState>,
        title: &str,
        buttons: DialogButtons,
        body_fn: impl FnOnce(&mut Ui<Cmd>),
    ) -> DialogHostResponse {
        DialogHost::new(state, title)
            .buttons(buttons)
            .show(self, body_fn)
    }

    pub fn message_box(
        &mut self,
        state: &Signal<DialogState>,
        title: &str,
        message: &str,
        kind: MessageBoxKind,
        buttons: DialogButtons,
    ) -> MessageBoxResponse {
        MessageBox::new(state, title, message)
            .kind(kind)
            .buttons(buttons)
            .show(self)
    }
}

pub(super) fn btn_colors(
    th: &Theme,
    prim: bool,
    dis: bool,
    act: bool,
    hov: bool,
) -> (ColorBgra8, ColorBgra8) {
    if dis {
        (th.surface_disabled, th.fg_disabled)
    } else if prim {
        let bg = if act {
            th.accent_pressed
        } else if hov {
            th.accent_hover
        } else {
            th.accent
        };
        (bg, th.fg_on_accent)
    } else {
        let bg = if act {
            th.surface_active
        } else if hov {
            th.surface_hover
        } else {
            th.surface
        };
        (bg, th.fg)
    }
}

pub(super) fn paint_cross(p: &mut Painter<'_>, r: RectPx, pad: i32, thick: u32, col: ColorBgra8) {
    let (x0, y0) = (r.x + pad, r.y + pad);
    let (x1, y1) = (
        ci32(r.right() - pad as i64 - 1),
        ci32(r.bottom() - pad as i64 - 1),
    );
    p.line(PointPx::new(x0, y0), PointPx::new(x1, y1), thick, col);
    p.line(PointPx::new(x1, y0), PointPx::new(x0, y1), thick, col);
}

pub(super) fn kind_color(kind: MessageBoxKind, th: &Theme) -> ColorBgra8 {
    match kind {
        MessageBoxKind::None => th.accent,
        MessageBoxKind::Info => ColorBgra8::from_rgb(30, 136, 229),
        MessageBoxKind::Warning => ColorBgra8::from_rgb(245, 166, 35),
        MessageBoxKind::Error => th.danger,
        MessageBoxKind::Question => ColorBgra8::from_rgb(0, 150, 136),
    }
}

pub(super) fn paint_kind_icon(p: &mut Painter<'_>, r: RectPx, kind: MessageBoxKind, th: &Theme) {
    let (col, w, h) = (kind_color(kind, th), r.width as i32, r.height as i32);
    let (cx, rad) = (r.x + w / 2, (r.width / 2) as u16);
    if kind != MessageBoxKind::None && kind != MessageBoxKind::Warning {
        p.rounded_rect(r, rad, col, BorderSpec::NONE);
    }
    match kind {
        MessageBoxKind::None => {}
        MessageBoxKind::Info => {
            let dw = (w / 7).max(3) as u32;
            let dx = cx - dw as i32 / 2;
            p.fill_rect(RectPx::new(dx, r.y + h / 5, dw, dw), ColorBgra8::WHITE);
            p.fill_rect(
                RectPx::new(dx, r.y + h * 2 / 5, dw, (h * 2 / 5).max(4) as u32),
                ColorBgra8::WHITE,
            );
        }
        MessageBoxKind::Warning => {
            let bl = PointPx::new(r.x + 1, ci32(r.bottom() - 2));
            let br = PointPx::new(ci32(r.right() - 2), ci32(r.bottom() - 2));
            p.fill_triangle(PointPx::new(cx, r.y + 2), bl, br, col);
            let (dk, dw) = (ColorBgra8::from_rgb(32, 24, 8), (w / 8).max(3) as u32);
            let dx = cx - dw as i32 / 2;
            p.fill_rect(
                RectPx::new(dx, r.y + h * 2 / 5, dw, (h / 3).max(4) as u32),
                dk,
            );
            p.fill_rect(RectPx::new(dx, r.y + h * 4 / 5 - 1, dw, dw), dk);
        }
        MessageBoxKind::Error => paint_cross(p, r, (w.min(h) / 3).max(4), 3, ColorBgra8::WHITE),
        MessageBoxKind::Question => p.text_centered(r, "?", ColorBgra8::WHITE),
    }
}
