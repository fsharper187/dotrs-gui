//! 純整数演算・長押しリピート・インライン数値直接編集対応の `NumericUpDown`。

use core::ops::RangeInclusive;

use dotrs_gui_pal::CursorIcon;

use crate::reactive::{AsyncAction, Signal, Trigger};
use crate::resources::FontSlotId;
use crate::ui::context::Ui;
use crate::ui::types::{ControlResponse, IntoControlKey, Sense, SizeSpec, UiCmd};
use crate::widgets::label::RawControlKey;
use crate::widgets::numeric_up_down_edit::{NumState, Run, ZONE_NONE, over, split_rects};

const DEFAULT_W: i32 = 128;

/// `NumericUpDown::show` のフレーム応答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NumericUpDownResponse {
    pub control: ControlResponse,
    pub changed: bool,
    pub value: i32,
    pub is_editing_text: bool,
}

/// `on_change` 未指定時の既定無動作マーカー。
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NumericNoChange;

/// 確定整数値の変化時に発火する内部アクション抽象。
#[doc(hidden)]
pub trait NumericChangeAction<C: UiCmd> {
    fn is_disabled(&self) -> bool {
        false
    }
    fn fire(self, ui: &mut Ui<C>) -> bool;
}
impl<C: UiCmd> NumericChangeAction<C> for NumericNoChange {
    fn fire(self, _ui: &mut Ui<C>) -> bool {
        false
    }
}
impl<C: UiCmd> NumericChangeAction<C> for C {
    fn fire(self, ui: &mut Ui<C>) -> bool {
        ui.trigger_action(self)
    }
}
impl<C: UiCmd> NumericChangeAction<C> for &Trigger {
    fn fire(self, ui: &mut Ui<C>) -> bool {
        ui.trigger_action(self)
    }
}
impl<C: UiCmd> NumericChangeAction<C> for &AsyncAction {
    fn is_disabled(&self) -> bool {
        self.is_running()
    }
    fn fire(self, ui: &mut Ui<C>) -> bool {
        ui.trigger_action(self)
    }
}

macro_rules! cfg_set {
    ($m:ident => $f:ident : $t:ty) => {
        pub const fn $m(mut self, v: $t) -> Self {
            self.cfg.$f = v;
            self
        }
    };
    ($m:ident => $f:ident : opt $t:ty) => {
        pub const fn $m(mut self, v: $t) -> Self {
            self.cfg.$f = Some(v);
            self
        }
    };
}

#[derive(Clone, Debug)]
pub(super) struct NumCfg<'a> {
    pub(super) value: &'a Signal<i32>,
    range: RangeInclusive<i32>,
    step: i32,
    page_step: Option<i32>,
    pub(super) prefix: &'a str,
    pub(super) suffix: &'a str,
    pub(super) read_only_text: bool,
    enabled: bool,
    pub(super) font_slot: FontSlotId,
    pub(super) ppem_px: u16,
    size: Option<SizeSpec>,
    key_override: Option<RawControlKey>,
}

/// 浮動小数点ゼロ・桁あふれゼロの整数スピンボックス＆インライン数値編集コントロール。
#[derive(Clone, Debug)]
pub struct NumericUpDown<'a, A = NumericNoChange> {
    cfg: NumCfg<'a>,
    on_change: A,
}
impl<'a> NumericUpDown<'a, NumericNoChange> {
    /// 値シグナルと許容範囲を指定して `NumericUpDown` を生成する。
    pub const fn new(value: &'a Signal<i32>, range: RangeInclusive<i32>) -> Self {
        Self {
            cfg: NumCfg {
                value,
                range,
                step: 1,
                page_step: None,
                prefix: "",
                suffix: "",
                read_only_text: false,
                enabled: true,
                font_slot: FontSlotId::TIER0,
                ppem_px: 0,
                size: None,
                key_override: None,
            },
            on_change: NumericNoChange,
        }
    }
}
impl<'a, A> NumericUpDown<'a, A> {
    cfg_set!(step => step: i32);
    cfg_set!(page_step => page_step: opt i32);
    cfg_set!(prefix => prefix: &'a str);
    cfg_set!(suffix => suffix: &'a str);
    cfg_set!(read_only_text => read_only_text: bool);
    cfg_set!(enabled => enabled: bool);
    cfg_set!(font => font_slot: FontSlotId);
    cfg_set!(ppem => ppem_px: u16);
    cfg_set!(size => size: opt SizeSpec);
    pub fn key<K: IntoControlKey>(mut self, key: K) -> Self {
        let (r, s) = key.into_control_key();
        self.cfg.key_override = Some(RawControlKey(r, s));
        self
    }
    pub fn on_change<NextA>(self, action: NextA) -> NumericUpDown<'a, NextA> {
        NumericUpDown {
            cfg: self.cfg,
            on_change: action,
        }
    }
    pub fn show<C: UiCmd>(self, ui: &mut Ui<C>) -> NumericUpDownResponse
    where
        A: NumericChangeAction<C>,
    {
        let eff = self.cfg.enabled && !self.on_change.is_disabled();
        let resp = show_numeric_core(ui, &self.cfg, eff);
        let _ = resp.changed.then(|| self.on_change.fire(ui));
        resp
    }
}

fn show_numeric_core<C: UiCmd>(
    ui: &mut Ui<C>,
    cfg: &NumCfg<'_>,
    enabled: bool,
) -> NumericUpDownResponse {
    let eff = enabled && !ui.disabled;
    let (s, e) = (*cfg.range.start(), *cfg.range.end());
    let (lo, hi, step) = (s.min(e), s.max(e), cfg.step.max(1));
    let m = ui.font_cell_metrics(cfg.font_slot, cfg.ppem_px);
    let page = cfg.page_step.map_or(step.saturating_mul(10), |p| p.max(1));
    let (hw, lh) = (
        m.half_width_px.max(1) as i32,
        m.line_height_px.max(1) as i32,
    );
    let run = Run(cfg, lo, hi, step, page, hw, lh);
    let dh = ui.theme().control_height_logical.max(20);
    let size = cfg.size.unwrap_or(SizeSpec::fixed(DEFAULT_W, dh));
    let (kr, kt) = cfg.value.into_control_key();
    let key = cfg.key_override.unwrap_or(RawControlKey(kr, kt));
    let sense = if eff {
        Sense::HOVER | Sense::CLICK | Sense::DRAG | Sense::SCROLL | Sense::KEY_FOCUS
    } else {
        Sense::NONE
    };
    let (mut changed, mut editing) = (false, false);
    let control = ui.control_enabled(key, size, sense, eff, |ctx, p| {
        let mut st = ctx.with_state_default::<NumState, _, _>(core::mem::take);
        let r = split_rects(ctx.rect(), |v| ctx.scale_px(v));
        let (en, cur_gen) = (eff && !ctx.is_disabled(), cfg.value.generation());
        let _ = (st.edit && st.sig_gen != cur_gen).then(|| st.cancel());
        st.sig_gen = cur_gen;
        if !en {
            st.cancel();
            (st.zone, st.hold) = (ZONE_NONE, 0);
        } else {
            if st.edit && !ctx.has_focus() {
                changed |= st.commit(&run);
                ctx.request_repaint();
            }
            changed |= st.on_ptr(&run, ctx, &r);
            let wy = ctx.scroll_delta_px().y;
            if wy != 0 && (ctx.is_hovered() || ctx.has_focus()) {
                changed |= (st.edit && st.commit(&run))
                    | st.step_by(&run, if wy < 0 { 1 } else { -1 }, run.3);
                ctx.request_repaint();
            }
            changed |= ctx.has_focus() && st.on_keys(&run, ctx);
            let (ptr, cur) = (ctx.pointer_pos_px(), cfg.value.get());
            let hot = ctx.is_hovered() || ctx.is_active();
            let icon = match (hot && over(r.1, ptr) && !cfg.read_only_text, hot) {
                (true, _) => Some(CursorIcon::IBeam),
                (_, true) if (over(r.3, ptr) && cur < hi) || (over(r.4, ptr) && cur > lo) => {
                    Some(CursorIcon::Hand)
                }
                _ => None,
            };
            if let Some(c) = icon {
                ctx.set_cursor(c);
            }
        }
        st.draw(&run, ctx, p, &r, en);
        editing = st.edit;
        ctx.with_state_default::<NumState, _, _>(|slot| *slot = st);
    });
    NumericUpDownResponse {
        control,
        changed,
        value: cfg.value.get(),
        is_editing_text: editing,
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 既定設定の整数スピンボックス `NumericUpDown` を配置するショートハンド。
    pub fn numeric_up_down(
        &mut self,
        value: &Signal<i32>,
        range: RangeInclusive<i32>,
    ) -> NumericUpDownResponse {
        NumericUpDown::new(value, range).show(self)
    }
}
