//! クリック開閉・隣接ホバー自動切替・キーボード遷移を備えた横並びメニューバー。

use alloc::string::String;
use alloc::vec::Vec;

use dotrs_gui_pal::CursorIcon;

use crate::color::RectPx;
use crate::resources::FontSlotId;
use crate::ui::context::Ui;
use crate::ui::popup_overlay::{MAX_MENU_DEPTH, PopupCascadeState, place_dropdown_rect};
use crate::ui::types::{ControlId, IntoControlKey, Sense, SizeSpec, UiCmd, resolve_control_id};
use crate::widgets::label::{
    LabelAlignH, RawControlKey, fnv1a_64_extend, fnv1a_64_tagged, render_text_in_rect,
    scoped_hash_id,
};
use crate::widgets::menu_common::{
    MenuItem, MenuScope, NavOutcome, first_selectable_index, measure_menu_panel, run_menu_cascade,
};

const DEFAULT_BAR_HEIGHT_LOGICAL: i32 = 24;
const HEADER_PAD_X_LOGICAL: i32 = 10;
const DEFAULT_MENU_BAR_KEY: &str = "__dotrs_default_menu_bar__";

/// メニューバー 1 フレーム分の応答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuBarResponse {
    pub rect: RectPx,
    pub active_menu: Option<usize>,
    pub action_triggered: bool,
}

struct TopMenuEntry<'a, C: UiCmd> {
    label: String,
    enabled: bool,
    items: Vec<MenuItem<'a, C>>,
}

/// トップレベルメニュー項目を宣言するスコープ。
pub struct MenuBarScope<'a, C: UiCmd> {
    entries: Vec<TopMenuEntry<'a, C>>,
}

impl<'a, C: UiCmd> MenuBarScope<'a, C> {
    const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// トップレベルサブメニュー（ドロップダウン）を追加する。
    pub fn submenu(&mut self, label: &str, build: impl FnOnce(&mut MenuScope<'a, C>)) {
        self.submenu_enabled(label, true, build);
    }

    /// `submenu` と同義の利便エイリアス。
    pub fn menu(&mut self, label: &str, build: impl FnOnce(&mut MenuScope<'a, C>)) {
        self.submenu_enabled(label, true, build);
    }

    /// 有効／無効状態を指定してトップレベルサブメニューを追加する。
    pub fn submenu_enabled(
        &mut self,
        label: &str,
        enabled: bool,
        build: impl FnOnce(&mut MenuScope<'a, C>),
    ) {
        let mut child = MenuScope::new();
        build(&mut child);
        self.entries.push(TopMenuEntry {
            label: String::from(label),
            enabled,
            items: child.items,
        });
    }
}

/// ウィンドウ上部等に配置する横並びメニューバー。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuBar {
    key: RawControlKey,
    height_logical: i32,
    size: Option<SizeSpec>,
    font_slot: FontSlotId,
    ppem_px: u16,
}

impl MenuBar {
    /// 識別キーを指定してメニューバーを生成する。
    pub fn new<K: IntoControlKey>(key: K) -> Self {
        let (raw, is_stable) = key.into_control_key();
        Self {
            key: RawControlKey(raw, is_stable),
            height_logical: DEFAULT_BAR_HEIGHT_LOGICAL,
            size: None,
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
        }
    }

    /// バーの高さ（論理 px）を設定する。
    pub const fn height(mut self, height_logical_px: i32) -> Self {
        self.height_logical = height_logical_px;
        self
    }

    /// 要求サイズを明示指定する。
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = Some(size);
        self
    }

    /// ラベル描画フォントスロットを指定する。
    pub const fn font(mut self, font_slot: FontSlotId) -> Self {
        self.font_slot = font_slot;
        self
    }

    /// ラベルフォントサイズ（物理 ppem、`0` は既定ストライク）を指定する。
    pub const fn ppem(mut self, ppem_px: u16) -> Self {
        self.ppem_px = ppem_px;
        self
    }

    /// メニューバーおよび展開中ドロップダウンを描画・入力処理する。
    pub fn show<'a, C: UiCmd>(
        self,
        ui: &mut Ui<C>,
        build: impl FnOnce(&mut MenuBarScope<'a, C>),
    ) -> MenuBarResponse {
        let bar_id = resolve_control_id(ui.scope_salt, self.key);
        let avail = ui.avail_rect();
        let bar_size = self.size.unwrap_or_else(|| {
            if ui.layout.has_precomputed_cell() {
                SizeSpec::Fill
            } else {
                SizeSpec::fill_width(self.height_logical.max(1))
            }
        });
        let raw_rect = ui.allocate_space(bar_size);
        let bar_h = if avail.height > 0 {
            raw_rect.height.min(avail.height)
        } else {
            raw_rect.height
        };
        let bar_rect = RectPx::new(raw_rect.x, raw_rect.y, raw_rect.width, bar_h);

        let mut scope = MenuBarScope::new();
        build(&mut scope);

        let theme = *ui.theme();
        ui.paint(|p| {
            p.fill_rect(bar_rect, theme.panel_bg);
            if bar_rect.height > 0 {
                let bottom_y = bar_rect.bottom().saturating_sub(1) as i32;
                p.fill_rect(
                    RectPx::new(bar_rect.x, bottom_y, bar_rect.width, 1),
                    theme.border,
                );
            }
        });
        ui.block_pointer_rect(bar_rect);

        let mut state = ui.popup_state(bar_id);
        let mut state_changed = false;
        let pad_x = ui.scale_px(HEADER_PAD_X_LOGICAL).max(4) as u32;
        let header_h = bar_rect.height.saturating_sub(1).max(1);
        let mut cursor_x = bar_rect.x;
        let mut header_rects = Vec::with_capacity(scope.entries.len());

        for (idx, entry) in scope.entries.iter().enumerate() {
            let text_w = ui
                .measure_text_px(self.font_slot, self.ppem_px, entry.label.as_str())
                .0;
            let item_w = text_w.saturating_add(pad_x.saturating_mul(2));
            let remaining = bar_rect.right().saturating_sub(i64::from(cursor_x)).max(0) as u32;
            let clamped_w = item_w.min(remaining);
            let header_rect = RectPx::new(cursor_x, bar_rect.y, clamped_w, header_h);
            cursor_x = cursor_x.saturating_add(clamped_w as i32);
            header_rects.push(header_rect);

            let header_id = derive_header_id(bar_id, idx);
            let is_active = state.open && state.active_top_index == Some(idx);
            let label = entry.label.as_str();
            let enabled = entry.enabled;

            let resp = ui.control_at_rect(
                header_id,
                header_rect,
                Sense::HOVER | Sense::CLICK | Sense::KEY_FOCUS,
                enabled,
                |ctx, painter| {
                    if enabled && ctx.is_hovered() {
                        ctx.set_cursor(CursorIcon::Hand);
                    }
                    let fg = if !enabled {
                        theme.fg_disabled
                    } else if is_active {
                        theme.fg_on_accent
                    } else {
                        theme.fg
                    };
                    if enabled && is_active {
                        painter.fill_rect(header_rect, theme.accent);
                    } else if enabled && ctx.is_hovered() {
                        painter.fill_rect(header_rect, theme.surface_hover);
                    }
                    render_text_in_rect(
                        ctx,
                        painter,
                        header_rect,
                        self.font_slot,
                        self.ppem_px,
                        label,
                        fg,
                        LabelAlignH::Center,
                        false,
                    );
                },
            );

            if !enabled {
                continue;
            }
            if resp.clicked {
                if state.open && state.active_top_index == Some(idx) {
                    state = PopupCascadeState::new();
                    state_changed = true;
                } else {
                    state.open = true;
                    state.active_top_index = Some(idx);
                    state.opened_frame = ui.frame_index();
                    state.depth = 0;
                    state.open_sub_indices = [None; MAX_MENU_DEPTH];
                    state.focused_item_indices = [None; MAX_MENU_DEPTH];
                    state_changed = true;
                }
            } else if state.open
                && ui.pointer_moved()
                && resp.hovered
                && state.active_top_index != Some(idx)
            {
                state.active_top_index = Some(idx);
                state.depth = 0;
                state.open_sub_indices = [None; MAX_MENU_DEPTH];
                state.focused_item_indices = [None; MAX_MENU_DEPTH];
                state_changed = true;
            }
        }

        if state_changed {
            if state.open {
                ui.set_popup_state(bar_id, state);
            } else {
                ui.close_popup_state(bar_id);
            }
        }

        let mut action_triggered = false;
        if state.open {
            if let Some(active_idx) = state.active_top_index {
                let valid = scope.entries.get(active_idx).is_some_and(|e| e.enabled);
                if !valid {
                    ui.close_popup_state(bar_id);
                    state = PopupCascadeState::new();
                } else {
                    let header_rect = header_rects.get(active_idx).copied().unwrap_or(bar_rect);
                    let extra_rects = [bar_rect];
                    let outcome = if let Some(entry) = scope.entries.get_mut(active_idx) {
                        let metrics = measure_menu_panel(
                            ui,
                            entry.items.as_slice(),
                            self.font_slot,
                            self.ppem_px,
                        );
                        let root_rect = place_dropdown_rect(
                            header_rect,
                            (metrics.panel_w, metrics.panel_h),
                            ui.viewport_rect(),
                        );
                        run_menu_cascade(
                            ui,
                            bar_id,
                            root_rect,
                            metrics,
                            entry.items.as_mut_slice(),
                            self.font_slot,
                            self.ppem_px,
                            state,
                            &extra_rects,
                            true,
                        )
                    } else {
                        ui.close_popup_state(bar_id);
                        return MenuBarResponse {
                            rect: bar_rect,
                            active_menu: None,
                            action_triggered: false,
                        };
                    };

                    action_triggered = outcome.triggered;
                    if outcome.closed {
                        state = PopupCascadeState::new();
                    } else if outcome.nav != NavOutcome::None {
                        let forward = outcome.nav == NavOutcome::NextTopMenu;
                        if let Some(next_idx) =
                            step_enabled_top_index(&scope.entries, active_idx, forward)
                        {
                            let focus = scope
                                .entries
                                .get(next_idx)
                                .and_then(|e| first_selectable_index(e.items.as_slice()));
                            state.active_top_index = Some(next_idx);
                            state.depth = 0;
                            state.open_sub_indices = [None; MAX_MENU_DEPTH];
                            state.focused_item_indices = [None; MAX_MENU_DEPTH];
                            if let Some(slot) = state.focused_item_indices.get_mut(0) {
                                *slot = focus;
                            }
                            ui.set_popup_state(bar_id, state);
                        }
                    } else {
                        state = ui.popup_state(bar_id);
                    }
                }
            } else {
                ui.close_popup_state(bar_id);
                state = PopupCascadeState::new();
            }
        }

        MenuBarResponse {
            rect: bar_rect,
            active_menu: if state.open {
                state.active_top_index
            } else {
                None
            },
            action_triggered,
        }
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 既定キーと高さ（24 論理 px）のメニューバーを配置するショートハンド。
    pub fn menu_bar<'a>(
        &mut self,
        build: impl FnOnce(&mut MenuBarScope<'a, C>),
    ) -> MenuBarResponse {
        MenuBar::new(DEFAULT_MENU_BAR_KEY).show(self, build)
    }
}

fn derive_header_id(bar_id: ControlId, index: usize) -> ControlId {
    let mut h = fnv1a_64_tagged(b"DG:MBHD", &bar_id.0.to_le_bytes());
    h = fnv1a_64_extend(h, &(index as u64).to_le_bytes());
    scoped_hash_id(h)
}

fn step_enabled_top_index<C: UiCmd>(
    entries: &[TopMenuEntry<'_, C>],
    current: usize,
    forward: bool,
) -> Option<usize> {
    let len = entries.len();
    if len == 0 {
        return None;
    }
    for offset in 1..=len {
        let idx = if forward {
            current.saturating_add(offset) % len
        } else {
            (current.saturating_add(len).saturating_sub(offset)) % len
        };
        if entries.get(idx).is_some_and(|e| e.enabled) {
            return Some(idx);
        }
    }
    None
}
