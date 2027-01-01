//! `LayerId::Popup` 基盤上で動作するドロップダウン選択コントロール `ComboBox`。

use crate::{
    color::{PointPx, RectPx},
    reactive::{AsyncAction, Signal, Trigger},
    resources::FontSlotId,
    ui::{
        context::{ControlCtx, Ui},
        painter::Painter,
        types::{
            BorderSpec, ControlResponse, IntoControlKey, Sense, SizeSpec, UiCmd, resolve_control_id,
        },
    },
    widgets::{
        combo_box_popup::nav_index,
        label::{LabelAlignH, RawControlKey, fnv1a_64_tagged, render_text_in_rect},
    },
};
use dotrs_gui_pal::{CursorIcon, KeyCode, KeyMod};

const STABLE_MASK: u64 = !(1u64 << 63);
const CLOSED_NAV: [KeyCode; 4] = [KeyCode::Down, KeyCode::Up, KeyCode::Home, KeyCode::End];

/// `ComboBox` の 1 選択肢（値・表示ラベル・有効状態）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComboOption<'a, T> {
    pub value: T,
    pub label: &'a str,
    pub enabled: bool,
}
impl<'a, T> ComboOption<'a, T> {
    /// 有効な選択肢を生成する。
    pub const fn new(value: T, label: &'a str) -> Self {
        Self {
            value,
            label,
            enabled: true,
        }
    }
    /// 選択肢の操作可否を設定する。
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// `ComboBox::show` 1 フレーム分の応答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComboBoxResponse {
    pub control: ControlResponse,
    pub changed: bool,
    pub is_open: bool,
    pub selected_index: Option<usize>,
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ComboNoChange;

#[doc(hidden)]
pub trait ComboChangeAction<C: UiCmd> {
    fn is_disabled(&self) -> bool {
        false
    }
    fn fire(self, ui: &mut Ui<C>) -> bool;
}
macro_rules! impl_cb_act {
    ($c:ident; $ty:ty) => {
        impl<$c: UiCmd> ComboChangeAction<$c> for $ty {
            fn fire(self, ui: &mut Ui<$c>) -> bool {
                ui.trigger_action(self)
            }
        }
    };
}
impl_cb_act!(C; C);
impl_cb_act!(C; &Trigger);
impl<C: UiCmd> ComboChangeAction<C> for ComboNoChange {
    fn fire(self, _ui: &mut Ui<C>) -> bool {
        false
    }
}
impl<C: UiCmd> ComboChangeAction<C> for &AsyncAction {
    fn is_disabled(&self) -> bool {
        self.is_running()
    }
    fn fire(self, ui: &mut Ui<C>) -> bool {
        ui.trigger_action(self)
    }
}

fn set_if_ne<T: Clone + PartialEq + Send + Sync + 'static>(sig: &Signal<T>, val: &T) -> bool {
    let ne = sig.with(|c| *c != *val);
    if ne {
        sig.set(val.clone());
    }
    ne
}

pub(super) enum ComboSource<'a, T> {
    Options(&'a Signal<T>, &'a [ComboOption<'a, T>]),
    Pairs(&'a Signal<T>, &'a [(T, &'a str)]),
    Index(&'a Signal<usize>, &'a [&'a str]),
}
pub(super) trait ComboDataSource<'a> {
    fn len(&self) -> usize;
    fn item(&self, idx: usize) -> Option<(&'a str, bool)>;
    fn selected_index(&self) -> Option<usize>;
    fn commit_index(&mut self, idx: usize) -> bool;
}
impl<'a, T: Clone + PartialEq + Send + Sync + 'static> ComboDataSource<'a> for ComboSource<'a, T> {
    fn len(&self) -> usize {
        match *self {
            Self::Options(_, o) => o.len(),
            Self::Pairs(_, p) => p.len(),
            Self::Index(_, i) => i.len(),
        }
    }
    fn item(&self, idx: usize) -> Option<(&'a str, bool)> {
        match *self {
            Self::Options(_, o) => o.get(idx).map(|x| (x.label, x.enabled)),
            Self::Pairs(_, p) => p.get(idx).map(|(_, l)| (*l, true)),
            Self::Index(_, i) => i.get(idx).map(|&l| (l, true)),
        }
    }
    fn selected_index(&self) -> Option<usize> {
        match *self {
            Self::Options(s, o) => s.with(|c| o.iter().position(|x| x.value == *c)),
            Self::Pairs(s, p) => s.with(|c| p.iter().position(|(v, _)| *v == *c)),
            Self::Index(s, i) => Some(s.get()).filter(|&x| x < i.len()),
        }
    }
    fn commit_index(&mut self, idx: usize) -> bool {
        match *self {
            Self::Options(s, o) => o
                .get(idx)
                .is_some_and(|x| x.enabled && set_if_ne(s, &x.value)),
            Self::Pairs(s, p) => p.get(idx).is_some_and(|(v, _)| set_if_ne(s, v)),
            Self::Index(s, i) => (idx < i.len()).then(|| set_if_ne(s, &idx)).unwrap_or(false),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct ComboCfg<'a> {
    pub(super) placeholder: &'a str,
    pub(super) max_vis: usize,
    pub(super) enabled: bool,
    pub(super) font: FontSlotId,
    pub(super) ppem: u16,
    pub(super) size: Option<SizeSpec>,
    pub(super) key: Option<RawControlKey>,
}
const DEF_CFG: ComboCfg<'static> = ComboCfg {
    placeholder: "",
    max_vis: 8,
    enabled: true,
    font: FontSlotId::TIER0,
    ppem: 0,
    size: None,
    key: None,
};
#[derive(Clone, Copy, Default)]
pub(super) struct ComboState {
    pub(super) open: bool,
    pub(super) opened_frame: u64,
    pub(super) hl: Option<usize>,
    pub(super) top: usize,
    pub(super) grab: Option<i32>,
}

/// 任意の `&Signal<T>` または `&Signal<usize>` に直結するドロップダウン選択ボックス。
pub struct ComboBox<'a, T, A = ComboNoChange> {
    src: ComboSource<'a, T>,
    cfg: ComboCfg<'a>,
    on_change: A,
}
impl<'a, T> ComboBox<'a, T, ComboNoChange> {
    /// `ComboOption` スライスから `ComboBox` を生成する。
    pub const fn new(selected: &'a Signal<T>, options: &'a [ComboOption<'a, T>]) -> Self {
        Self {
            src: ComboSource::Options(selected, options),
            cfg: DEF_CFG,
            on_change: ComboNoChange,
        }
    }
    /// `(値, ラベル)` ペアスライスから `ComboBox` を生成する（全項目有効）。
    pub const fn from_pairs(selected: &'a Signal<T>, pairs: &'a [(T, &'a str)]) -> Self {
        Self {
            src: ComboSource::Pairs(selected, pairs),
            cfg: DEF_CFG,
            on_change: ComboNoChange,
        }
    }
}
impl<'a> ComboBox<'a, usize, ComboNoChange> {
    /// インデックス直結の `&Signal<usize>` と文字列スライスから `ComboBox` を生成する。
    pub const fn from_index(selected: &'a Signal<usize>, items: &'a [&'a str]) -> Self {
        Self {
            src: ComboSource::Index(selected, items),
            cfg: DEF_CFG,
            on_change: ComboNoChange,
        }
    }
}
macro_rules! cb_set {
    ($name:ident($arg:ident: $ty:ty) => $field:ident = $val:expr) => {
        pub const fn $name(mut self, $arg: $ty) -> Self {
            self.cfg.$field = $val;
            self
        }
    };
}
impl<'a, T, A> ComboBox<'a, T, A> {
    cb_set!(placeholder(text: &'a str) => placeholder = text);
    cb_set!(max_visible_items(count: usize) => max_vis = count);
    cb_set!(enabled(enabled: bool) => enabled = enabled);
    cb_set!(font(font_slot: FontSlotId) => font = font_slot);
    cb_set!(ppem(ppem_px: u16) => ppem = ppem_px);
    cb_set!(size(size: SizeSpec) => size = Some(size));
    /// コントロール識別キーを明示指定する。
    pub fn key<K: IntoControlKey>(mut self, key: K) -> Self {
        let (raw, stable) = key.into_control_key();
        self.cfg.key = Some(RawControlKey(raw, stable));
        self
    }
    /// 確定選択値が変化したフレームで発火するアクションを接続する。
    pub fn on_change<NextA>(self, action: NextA) -> ComboBox<'a, T, NextA> {
        ComboBox {
            src: self.src,
            cfg: self.cfg,
            on_change: action,
        }
    }
    /// レイアウト・入力処理・ポップアップ描画を実行する。
    pub fn show<C: UiCmd>(mut self, ui: &mut Ui<C>) -> ComboBoxResponse
    where
        T: Clone + PartialEq + Send + Sync + 'static,
        A: ComboChangeAction<C>,
    {
        let mut cfg = self.cfg;
        cfg.enabled = cfg.enabled && !self.on_change.is_disabled();
        let sig_raw = match self.src {
            ComboSource::Options(s, _) | ComboSource::Pairs(s, _) => s.id().raw(),
            ComboSource::Index(s, _) => s.id().raw(),
        };
        let mut act = Some(self.on_change);
        let mut fire = |u: &mut Ui<C>| act.take().is_some_and(|a| a.fire(u));
        show_combo_core(ui, &mut self.src, sig_raw, cfg, &mut fire)
    }
}

fn draw_header<C: UiCmd>(
    c: &ControlCtx<'_, C>,
    p: &mut Painter<'_>,
    cfg: ComboCfg<'_>,
    txt: &str,
    muted: bool,
    (open, en): (bool, bool),
) {
    let (r, th) = (c.rect(), *c.theme());
    if r.is_empty() {
        return;
    }
    let (bw, rad) = (
        c.scale_px(th.border_width_logical as i32)
            .clamp(1, u16::MAX as i32) as u16,
        c.scale_px(th.corner_radius_logical as i32)
            .clamp(0, u16::MAX as i32) as u16,
    );
    let key = (
        en,
        c.has_focus() || open,
        c.is_active() || open,
        c.is_hovered(),
    );
    let (bg, bc, bw_e, fg) = match key {
        (false, ..) => (th.surface_disabled, th.border, bw, th.fg_disabled),
        (true, foc, act, hov) => (
            match (act, hov) {
                (true, _) => th.surface_active,
                (false, true) => th.surface_hover,
                _ => th.surface,
            },
            match (foc, hov) {
                (true, _) => th.focus_ring,
                (false, true) => th.border_strong,
                _ => th.border,
            },
            match foc {
                true => bw.max(2),
                false => bw,
            },
            match muted {
                true => th.fg_muted,
                false => th.fg,
            },
        ),
    };
    p.rounded_rect(r, rad, bg, BorderSpec::px(bw_e, bc));
    let (cw, px) = (
        (c.scale_px(24).max(12) as u32).min(r.width / 2),
        c.scale_px(8).max(4) as u32,
    );
    let tw = r
        .width
        .saturating_sub(cw)
        .saturating_sub(px.saturating_mul(2));
    let tr = RectPx::new(r.x.saturating_add(px as i32), r.y, tw, r.height);
    render_text_in_rect(
        c,
        p,
        tr,
        cfg.font,
        cfg.ppem,
        txt,
        fg,
        LabelAlignH::Left,
        false,
    );
    if cw < 8 || r.height < 8 {
        return;
    }
    let (dx, dy0) = (
        r.right().saturating_sub(i64::from(cw)) as i32,
        r.y.saturating_add(4),
    );
    let dy1 = (r.bottom().saturating_sub(5) as i32).max(dy0);
    p.line(PointPx::new(dx, dy0), PointPx::new(dx, dy1), 1, th.border);
    let (cx, cy) = (
        dx.saturating_add((cw / 2) as i32),
        r.y.saturating_add((r.height / 2) as i32),
    );
    let aw = c.scale_px(4).max(3).min((cw / 3) as i32);
    let ah = (aw * 3 / 4).max(2);
    let (tip, base) = match open {
        true => (cy.saturating_sub(ah), cy.saturating_add(ah)),
        false => (cy.saturating_add(ah), cy.saturating_sub(ah)),
    };
    let ac = match en {
        true => th.fg,
        false => th.fg_disabled,
    };
    let p1 = PointPx::new(cx.saturating_sub(aw), base);
    let p2 = PointPx::new(cx.saturating_add(aw), base);
    p.fill_triangle(PointPx::new(cx, tip), p1, p2, ac);
}

fn show_combo_core<'a, C: UiCmd>(
    ui: &mut Ui<C>,
    src: &mut dyn ComboDataSource<'a>,
    sig_raw: u64,
    cfg: ComboCfg<'a>,
    fire: &mut dyn FnMut(&mut Ui<C>) -> bool,
) -> ComboBoxResponse {
    let key = cfg.key.unwrap_or_else(|| {
        RawControlKey(
            fnv1a_64_tagged(b"DG:CBX", &sig_raw.to_le_bytes()) & STABLE_MASK,
            true,
        )
    });
    let (id, th, frame) = (
        resolve_control_id(ui.scope_salt, key),
        *ui.theme(),
        ui.frame_index(),
    );
    let en = cfg.enabled && !ui.disabled;
    let mut sel = src.selected_index();
    let mut st = ui
        .memory
        .bridge
        .with_state_mut(id, ComboState::default, |s| *s);
    if !en {
        (st.open, st.grab) = (false, None);
    }
    let def_sz = SizeSpec::fixed(160, th.control_height_logical.max(1));
    let hrect = ui.allocate_space(cfg.size.unwrap_or(def_sz));
    let sense = match en {
        true => Sense::HOVER | Sense::CLICK | Sense::KEY_FOCUS,
        false => Sense::NONE,
    };
    let (mut changed, mut consume_k) = (false, None::<KeyCode>);
    let control = ui.control_at_rect(id, hrect, sense, en, |c, p| {
        if en && (c.is_hovered() || c.is_active()) {
            c.set_cursor(CursorIcon::Hand);
        }
        if en && c.clicked() {
            c.request_focus();
            if st.open {
                (st.open, st.grab) = (false, None);
            } else {
                st.open_at(frame, src, sel);
            }
            c.request_repaint();
        } else if en && !st.open && c.has_focus() {
            let ok = if c.key_pressed_with_mods(KeyMod::ALT, KeyCode::Down) {
                Some(KeyCode::Down)
            } else if c.key_pressed_with_mods(KeyMod::NONE, KeyCode::Space) {
                Some(KeyCode::Space)
            } else if c.key_pressed_with_mods(KeyMod::NONE, KeyCode::Enter) {
                Some(KeyCode::Enter)
            } else {
                None
            };
            if let Some(k) = ok {
                st.open_at(frame, src, sel);
                consume_k = Some(k);
                c.request_repaint();
            } else if let Some(&k) = CLOSED_NAV
                .iter()
                .find(|&&k| c.key_pressed_with_mods(KeyMod::NONE, k))
            {
                consume_k = Some(k);
                if let Some(n) = nav_index(src, sel, 1, k)
                    && src.commit_index(n)
                {
                    (sel, changed) = (Some(n), true);
                    c.request_repaint();
                }
            }
        }
        let txt = sel
            .and_then(|i| src.item(i))
            .map_or(cfg.placeholder, |x| x.0);
        draw_header(c, p, cfg, txt, sel.is_none(), (st.open, en));
    });
    if let Some(k) = consume_k {
        let _ = ui.consume_key_press(k);
    }
    if st.open && en && st.run_popup(ui, id, hrect, src, cfg, &mut sel) {
        changed = true;
    }
    ui.memory
        .bridge
        .with_state_mut(id, ComboState::default, |s| *s = st);
    if changed {
        let _ = fire(ui);
        ui.request_repaint();
    }
    ComboBoxResponse {
        control,
        changed,
        is_open: st.open,
        selected_index: sel,
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// `(値, ラベル)` ペアスライスから `ComboBox` を描画するショートハンド。
    pub fn combo_box<T>(&mut self, selected: &Signal<T>, pairs: &[(T, &str)]) -> ComboBoxResponse
    where
        T: Clone + PartialEq + Send + Sync + 'static,
    {
        ComboBox::from_pairs(selected, pairs).show(self)
    }
    /// インデックス直結の `&Signal<usize>` と文字列スライスから `ComboBox` を描画するショートハンド。
    pub fn combo_box_index(
        &mut self,
        selected: &Signal<usize>,
        items: &[&str],
    ) -> ComboBoxResponse {
        ComboBox::from_index(selected, items).show(self)
    }
}
