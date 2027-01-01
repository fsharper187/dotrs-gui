//! メニューバー・ポップアップ／コンテキストメニュー共通の項目モデルと寸法計測基盤。

use alloc::string::String;
use alloc::vec::Vec;

use crate::reactive::Signal;
use crate::resources::FontSlotId;
use crate::ui::context::Ui;
use crate::ui::types::{IntoUiAction, UiAction, UiCmd};

pub(crate) use crate::widgets::menu_cascade::run_menu_cascade;

const PAD_X_L: i32 = 8;
const PAD_Y_L: i32 = 4;
const GUTTER_W_L: i32 = 20;
const ARROW_W_L: i32 = 14;
const MID_GAP_L: i32 = 20;
const ROW_H_L: i32 = 24;
const SEP_H_L: i32 = 7;
const MIN_W_L: i32 = 120;
const INSET_X_L: i32 = 2;

pub(crate) enum MenuItem<'a, C: UiCmd> {
    Action {
        label: String,
        shortcut: Option<String>,
        enabled: bool,
        checked: Option<bool>,
        action: Option<UiAction<'a, C>>,
    },
    CheckSignal {
        label: String,
        shortcut: Option<String>,
        checked: &'a Signal<bool>,
    },
    Separator,
    Submenu {
        label: String,
        enabled: bool,
        items: Vec<MenuItem<'a, C>>,
    },
}

/// 宣言的にメニュー項目・チェック項目・区切り線・サブメニューを構築するスコープ。
pub struct MenuScope<'a, C: UiCmd> {
    pub(crate) items: Vec<MenuItem<'a, C>>,
}

impl<'a, C: UiCmd> Default for MenuScope<'a, C> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a, C: UiCmd> MenuScope<'a, C> {
    pub(crate) const fn new() -> Self {
        Self { items: Vec::new() }
    }

    fn push_act(
        &mut self,
        lbl: &str,
        sc: Option<&str>,
        en: bool,
        chk: Option<bool>,
        act: impl IntoUiAction<'a, C>,
    ) {
        let dis = act.is_action_disabled();
        let a = act.into_ui_action();
        self.items.push(MenuItem::Action {
            label: String::from(lbl),
            shortcut: sc.map(String::from),
            enabled: en && !dis,
            checked: chk,
            action: Some(a),
        });
    }

    /// 標準アクション項目を追加する（`&AsyncAction` 実行中は自動無効）。
    pub fn item(&mut self, label: &str, action: impl IntoUiAction<'a, C>) {
        self.push_act(label, None, true, None, action);
    }

    /// 右寄せショートカット表記付きのアクション項目を追加する。
    pub fn item_shortcut(&mut self, label: &str, shortcut: &str, action: impl IntoUiAction<'a, C>) {
        self.push_act(label, Some(shortcut), true, None, action);
    }

    /// 有効フラグと任意ショートカット表記付きのアクション項目を追加する。
    pub fn item_enabled(
        &mut self,
        label: &str,
        shortcut: Option<&str>,
        enabled: bool,
        action: impl IntoUiAction<'a, C>,
    ) {
        self.push_act(label, shortcut, enabled, None, action);
    }

    /// `&Signal<bool>` 直結のチェック項目を追加する（選択時に反転して閉じる）。
    pub fn check_item(&mut self, label: &str, shortcut: Option<&str>, checked: &'a Signal<bool>) {
        self.items.push(MenuItem::CheckSignal {
            label: String::from(label),
            shortcut: shortcut.map(String::from),
            checked,
        });
    }

    /// 任意のチェック状態を表示しつつアクションを発火する項目を追加する。
    pub fn item_checked(
        &mut self,
        label: &str,
        shortcut: Option<&str>,
        checked: bool,
        action: impl IntoUiAction<'a, C>,
    ) {
        self.push_act(label, shortcut, true, Some(checked), action);
    }

    /// 水平区切り線（セパレータ）を追加する。
    pub fn separator(&mut self) {
        self.items.push(MenuItem::Separator);
    }

    /// ネスト展開されるカスケードサブメニュー項目を追加する。
    pub fn submenu(&mut self, label: &str, build: impl FnOnce(&mut MenuScope<'a, C>)) {
        let mut child = MenuScope::new();
        build(&mut child);
        let items = child.items;
        self.items.push(MenuItem::Submenu {
            label: String::from(label),
            enabled: true,
            items,
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NavOutcome {
    None,
    NextTopMenu,
    PrevTopMenu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MenuCascadeOutcome {
    pub(crate) triggered: bool,
    pub(crate) closed: bool,
    pub(crate) nav: NavOutcome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MenuPanelMetrics {
    pub(crate) panel_w: i32,
    pub(crate) panel_h: i32,
    pub(crate) pad_x: u32,
    pub(crate) pad_y: u32,
    pub(crate) gutter_w: u32,
    pub(crate) row_h: u32,
    pub(crate) sep_h: u32,
    pub(crate) inset_x: u32,
}

pub(crate) fn is_sel<C: UiCmd>(it: &MenuItem<'_, C>) -> bool {
    match it {
        MenuItem::Action { enabled, .. } | MenuItem::Submenu { enabled, .. } => *enabled,
        MenuItem::CheckSignal { .. } => true,
        MenuItem::Separator => false,
    }
}

pub(crate) fn first_selectable_index<C: UiCmd>(items: &[MenuItem<'_, C>]) -> Option<usize> {
    items.iter().position(is_sel)
}

/// 指定フォントと現在 DPI に基づきメニューパネル寸法を純整数で算出する。
pub(crate) fn measure_menu_panel<C: UiCmd>(
    ui: &Ui<C>,
    items: &[MenuItem<'_, C>],
    font: FontSlotId,
    ppem: u16,
) -> MenuPanelMetrics {
    let pad_x = ui.scale_px(PAD_X_L).max(2) as u32;
    let pad_y = ui.scale_px(PAD_Y_L).max(2) as u32;
    let gutter_w = ui.scale_px(GUTTER_W_L).max(12) as u32;
    let arrow_w = ui.scale_px(ARROW_W_L).max(8) as u32;
    let lh = ui.font_cell_metrics(font, ppem).line_height_px as u32;
    let row_h = (ui.scale_px(ROW_H_L).max(16) as u32).max(lh.saturating_add(6));
    let sep_h = ui.scale_px(SEP_H_L).max(3) as u32;
    let inset_x = ui.scale_px(INSET_X_L).max(1) as u32;
    let (mut lw, mut tw, mut ch) = (0u32, 0u32, 0u32);
    for it in items {
        match it {
            MenuItem::Action {
                label, shortcut, ..
            }
            | MenuItem::CheckSignal {
                label, shortcut, ..
            } => {
                lw = lw.max(ui.measure_text_px(font, ppem, label).0);
                if let Some(sc) = shortcut {
                    tw = tw.max(ui.measure_text_px(font, ppem, sc).0);
                }
                ch = ch.saturating_add(row_h);
            }
            MenuItem::Submenu { label, .. } => {
                lw = lw.max(ui.measure_text_px(font, ppem, label).0);
                tw = tw.max(arrow_w);
                ch = ch.saturating_add(row_h);
            }
            MenuItem::Separator => ch = ch.saturating_add(sep_h),
        }
    }
    let gap = if tw > 0 {
        ui.scale_px(MID_GAP_L).max(8) as u32
    } else {
        0
    };
    let vp = ui.viewport_rect();
    let w = pad_x
        .saturating_mul(2)
        .saturating_add(gutter_w)
        .saturating_add(lw)
        .saturating_add(gap)
        .saturating_add(tw)
        .max(ui.scale_px(MIN_W_L).max(48) as u32);
    let h = pad_y.saturating_mul(2).saturating_add(ch);
    MenuPanelMetrics {
        panel_w: w.min(vp.width).min(i32::MAX as u32) as i32,
        panel_h: h.min(vp.height).min(i32::MAX as u32) as i32,
        pad_x,
        pad_y,
        gutter_w,
        row_h,
        sep_h,
        inset_x,
    }
}
