//! ポップアップ／オーバーレイ自由矩形スコープ、純整数クランプ配置、ホバー継続タイマ基盤。

use alloc::vec::Vec;

use dotrs_gui_pal::{KeyCode, MouseButton, PalEvent};

use crate::color::{PointPx, RectPx};
use crate::ui::context::Ui;
use crate::ui::input_state::UiMemory;
use crate::ui::types::{
    ControlId, IntoUiAction, LayerId, UiCmd, dispatch_action, rect_contains_point,
};

/// カスケードサブメニューの最大ネスト段数。
pub const MAX_MENU_DEPTH: usize = 6;

/// タイムスタンプ未供給時（常時 0）の 1 フレームあたり代替経過時間（約 60fps 換算）。
const FALLBACK_FRAME_MICROS: u64 = 16_667;

/// ツールチップ既定表示遅延（マイクロ秒）。
const DEFAULT_TOOLTIP_DELAY_MICROS: u64 = 400_000;

/// メニューバー／コンテキストメニューのカスケード開閉・選択状態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PopupCascadeState {
    pub open: bool,
    pub anchor_px: (i32, i32),
    pub opened_frame: u64,
    pub active_top_index: Option<usize>,
    pub depth: usize,
    pub open_sub_indices: [Option<usize>; MAX_MENU_DEPTH],
    pub focused_item_indices: [Option<usize>; MAX_MENU_DEPTH],
}

impl Default for PopupCascadeState {
    fn default() -> Self {
        Self::new()
    }
}

impl PopupCascadeState {
    /// 閉じた状態の初期値を生成します。
    pub const fn new() -> Self {
        Self {
            open: false,
            anchor_px: (0, 0),
            opened_frame: 0,
            active_top_index: None,
            depth: 0,
            open_sub_indices: [None; MAX_MENU_DEPTH],
            focused_item_indices: [None; MAX_MENU_DEPTH],
        }
    }
}

/// ツールチップ表示までのホバー継続遅延条件。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TooltipDelay {
    Immediate,
    Frames(u32),
    Micros(u64),
}

impl Default for TooltipDelay {
    fn default() -> Self {
        Self::Micros(DEFAULT_TOOLTIP_DELAY_MICROS)
    }
}

fn clamp_dim(size: i32, viewport_dim: u32) -> i64 {
    let req = i64::from(size.max(0));
    req.min(i64::from(viewport_dim))
}

fn clamped_origin(pos: i64, dim: i64, vp_start: i64, vp_end: i64) -> i64 {
    let max_start = vp_end.saturating_sub(dim).max(vp_start);
    pos.clamp(vp_start, max_start)
}

fn build_rect_i64(x: i64, y: i64, w: i64, h: i64) -> RectPx {
    let xi = x.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    let yi = y.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    let wu = w.clamp(0, i64::from(u32::MAX)) as u32;
    let hu = h.clamp(0, i64::from(u32::MAX)) as u32;
    RectPx::new(xi, yi, wu, hu)
}

/// 任意アンカー座標のポップアップ矩形をビューポート内に純整数クランプして返します。
pub fn clamp_popup_rect(anchor_px: (i32, i32), size_px: (i32, i32), viewport: RectPx) -> RectPx {
    let w = clamp_dim(size_px.0, viewport.width);
    let h = clamp_dim(size_px.1, viewport.height);
    let vp_x = i64::from(viewport.x);
    let vp_y = i64::from(viewport.y);
    let vp_r = viewport.right();
    let vp_b = viewport.bottom();
    let x = clamped_origin(i64::from(anchor_px.0), w, vp_x, vp_r);
    let y = clamped_origin(i64::from(anchor_px.1), h, vp_y, vp_b);
    build_rect_i64(x, y, w, h)
}

/// はみ出し時にアンカー左側／上側へ折り返した上でビューポート内へクランプします。
pub fn flip_or_clamp_popup_rect(
    anchor_px: (i32, i32),
    size_px: (i32, i32),
    viewport: RectPx,
) -> RectPx {
    let w = clamp_dim(size_px.0, viewport.width);
    let h = clamp_dim(size_px.1, viewport.height);
    let ax = i64::from(anchor_px.0);
    let ay = i64::from(anchor_px.1);
    let vp_x = i64::from(viewport.x);
    let vp_y = i64::from(viewport.y);
    let vp_r = viewport.right();
    let vp_b = viewport.bottom();
    let raw_x = if ax.saturating_add(w) > vp_r && ax.saturating_sub(w) >= vp_x {
        ax.saturating_sub(w)
    } else {
        ax
    };
    let raw_y = if ay.saturating_add(h) > vp_b && ay.saturating_sub(h) >= vp_y {
        ay.saturating_sub(h)
    } else {
        ay
    };
    let x = clamped_origin(raw_x, w, vp_x, vp_r);
    let y = clamped_origin(raw_y, h, vp_y, vp_b);
    build_rect_i64(x, y, w, h)
}

/// メニューバー見出し矩形を基準にドロップダウン矩形を配置します（下端超過時は上側へ折り返し）。
pub fn place_dropdown_rect(header_rect: RectPx, size_px: (i32, i32), viewport: RectPx) -> RectPx {
    let w = clamp_dim(size_px.0, viewport.width);
    let h = clamp_dim(size_px.1, viewport.height);
    let vp_x = i64::from(viewport.x);
    let vp_y = i64::from(viewport.y);
    let vp_r = viewport.right();
    let vp_b = viewport.bottom();
    let below = header_rect.bottom();
    let above = i64::from(header_rect.y).saturating_sub(h);
    let raw_y = if below.saturating_add(h) > vp_b && above >= vp_y {
        above
    } else {
        below
    };
    let x = clamped_origin(i64::from(header_rect.x), w, vp_x, vp_r);
    let y = clamped_origin(raw_y, h, vp_y, vp_b);
    build_rect_i64(x, y, w, h)
}

/// 親メニュー項目矩形を基準にネストサブメニュー矩形を配置します（右端超過時は左側へ折り返し）。
pub fn place_submenu_rect(
    parent_item_rect: RectPx,
    size_px: (i32, i32),
    viewport: RectPx,
) -> RectPx {
    let w = clamp_dim(size_px.0, viewport.width);
    let h = clamp_dim(size_px.1, viewport.height);
    let vp_x = i64::from(viewport.x);
    let vp_y = i64::from(viewport.y);
    let vp_r = viewport.right();
    let vp_b = viewport.bottom();
    let right_side = parent_item_rect.right();
    let left_side = i64::from(parent_item_rect.x).saturating_sub(w);
    let raw_x = if right_side.saturating_add(w) > vp_r {
        left_side
    } else {
        right_side
    };
    let x = clamped_origin(raw_x, w, vp_x, vp_r);
    let y = clamped_origin(i64::from(parent_item_rect.y), h, vp_y, vp_b);
    build_rect_i64(x, y, w, h)
}

/// 対象矩形・ポインタ座標を基準にツールチップ矩形を配置します（下端超過時は上側へ折り返し）。
pub fn place_tooltip_rect(
    target_rect: RectPx,
    pointer_px: Option<(i32, i32)>,
    size_px: (i32, i32),
    gap_y_px: i32,
    viewport: RectPx,
) -> RectPx {
    let w = clamp_dim(size_px.0, viewport.width);
    let h = clamp_dim(size_px.1, viewport.height);
    let gap = i64::from(gap_y_px.max(0));
    let vp_x = i64::from(viewport.x);
    let vp_y = i64::from(viewport.y);
    let vp_r = viewport.right();
    let vp_b = viewport.bottom();
    let raw_x = match pointer_px {
        Some((px, _)) => i64::from(px),
        None => i64::from(target_rect.x),
    };
    let below_y = target_rect.bottom().saturating_add(gap);
    let above_y = i64::from(target_rect.y)
        .saturating_sub(h)
        .saturating_sub(gap);
    let raw_y = if below_y.saturating_add(h) > vp_b {
        above_y
    } else {
        below_y
    };
    let x = clamped_origin(raw_x, w, vp_x, vp_r);
    let y = clamped_origin(raw_y, h, vp_y, vp_b);
    build_rect_i64(x, y, w, h)
}

/// ポップアップ開閉状態・押下位置リスト・ホバー継続タイマを保持する内部メモリ。
#[derive(Default)]
pub(crate) struct PopupOverlayMemory {
    frame_index: u64,
    elapsed_micros: u64,
    ever_nonzero_clock: bool,
    manual_clock_active: bool,
    pointer_moved: bool,
    mouse_presses_px: Vec<(i32, i32)>,
    popup_states: Vec<(ControlId, PopupCascadeState)>,
    hover_timers: Vec<(ControlId, u64, u64)>,
}

impl PopupOverlayMemory {
    pub(crate) fn begin_frame(&mut self, now_micros: u64, events: &[PalEvent]) {
        self.frame_index = self.frame_index.saturating_add(1);
        if now_micros > 0 {
            self.ever_nonzero_clock = true;
            if !self.manual_clock_active || now_micros >= self.elapsed_micros {
                self.elapsed_micros = now_micros;
                self.manual_clock_active = false;
            }
        }
        self.pointer_moved = events
            .iter()
            .any(|ev| matches!(ev, PalEvent::MouseMove { .. } | PalEvent::MouseDown { .. }));
        self.mouse_presses_px.clear();
        for ev in events {
            if let PalEvent::MouseDown {
                button: MouseButton::Left | MouseButton::Right | MouseButton::Middle,
                x_px,
                y_px,
                ..
            } = ev
            {
                self.mouse_presses_px.push((*x_px, *y_px));
            }
        }
    }

    pub(crate) const fn frame_index(&self) -> u64 {
        self.frame_index
    }

    pub(crate) const fn elapsed_micros(&self) -> u64 {
        self.elapsed_micros
    }

    pub(crate) const fn pointer_moved(&self) -> bool {
        self.pointer_moved
    }

    pub(crate) fn set_elapsed_micros(&mut self, micros: u64) {
        self.elapsed_micros = micros;
        self.manual_clock_active = true;
        if micros > 0 {
            self.ever_nonzero_clock = true;
        }
    }

    pub(crate) fn advance_elapsed_micros(&mut self, delta_micros: u64) {
        self.elapsed_micros = self.elapsed_micros.saturating_add(delta_micros);
        self.manual_clock_active = true;
        if delta_micros > 0 {
            self.ever_nonzero_clock = true;
        }
    }

    pub(crate) fn popup_state(&self, id: ControlId) -> PopupCascadeState {
        self.popup_states
            .iter()
            .find(|(k, _)| *k == id)
            .map(|(_, st)| *st)
            .unwrap_or_else(PopupCascadeState::new)
    }

    pub(crate) fn set_popup_state(&mut self, id: ControlId, state: PopupCascadeState) -> bool {
        if let Some((_, existing)) = self.popup_states.iter_mut().find(|(k, _)| *k == id) {
            let changed = *existing != state;
            *existing = state;
            return changed;
        }
        let changed = state != PopupCascadeState::new();
        self.popup_states.push((id, state));
        changed
    }

    pub(crate) fn close_popup_state(&mut self, id: ControlId) {
        if let Some((_, existing)) = self.popup_states.iter_mut().find(|(k, _)| *k == id) {
            *existing = PopupCascadeState::new();
        }
    }

    pub(crate) fn check_hover_delay(
        &mut self,
        id: ControlId,
        is_hovered: bool,
        delay: TooltipDelay,
    ) -> bool {
        if !is_hovered {
            if let Some(pos) = self.hover_timers.iter().position(|(k, _, _)| *k == id) {
                self.hover_timers.swap_remove(pos);
            }
            return false;
        }
        let (start_frame, start_micros) =
            if let Some(&(_, sf, sm)) = self.hover_timers.iter().find(|(k, _, _)| *k == id) {
                (sf, sm)
            } else {
                let sf = self.frame_index;
                let sm = self.elapsed_micros;
                self.hover_timers.push((id, sf, sm));
                (sf, sm)
            };
        let elapsed_frames = self.frame_index.saturating_sub(start_frame);
        let elapsed_us = if self.ever_nonzero_clock || self.elapsed_micros > start_micros {
            self.elapsed_micros.saturating_sub(start_micros)
        } else {
            elapsed_frames.saturating_mul(FALLBACK_FRAME_MICROS)
        };
        match delay {
            TooltipDelay::Immediate | TooltipDelay::Frames(0) | TooltipDelay::Micros(0) => true,
            TooltipDelay::Frames(n) => elapsed_frames >= u64::from(n),
            TooltipDelay::Micros(us) => elapsed_us >= us,
        }
    }
}

impl UiMemory {
    /// 同一フレーム内で既に登録された上位レイヤの遮蔽領域に `pos` が覆われているかを判定します。
    pub(crate) fn is_blocked_by_curr_higher_layer(&self, layer: LayerId, pos: PointPx) -> bool {
        for top in LayerId::ALL_DESC {
            if top <= layer {
                break;
            }
            for r in self.curr_hits.get(top) {
                if r.blocks
                    && r.rect
                        .intersect(&r.clip)
                        .is_some_and(|eff| rect_contains_point(eff, pos))
                {
                    return true;
                }
            }
        }
        false
    }
}

impl<'m, C: UiCmd> Ui<'m, C> {
    /// 現在のウィンドウクライアント領域全体の物理ピクセル矩形を返します。
    pub const fn viewport_rect(&self) -> RectPx {
        self.screen_rect
    }

    /// 現在のアクティブ `LayerId` を返します。
    pub const fn current_layer(&self) -> LayerId {
        self.current_layer
    }

    /// 背面入力を遮断する `LayerId::Popup` の自由矩形スコープを実行します。
    pub fn with_popup_rect(&mut self, rect_px: RectPx, f: impl FnOnce(&mut Ui<C>)) {
        self.with_layer_rect(LayerId::Popup, rect_px, true, f);
    }

    /// マウス透過な `LayerId::Overlay` の自由矩形スコープを実行します。
    pub fn with_overlay_rect(&mut self, rect_px: RectPx, f: impl FnOnce(&mut Ui<C>)) {
        self.with_layer_rect(LayerId::Overlay, rect_px, false, f);
    }

    /// 単調増加するフレーム番号（初回フレーム = 1）を返します。
    pub fn frame_index(&self) -> u64 {
        self.memory.bridge.popup.frame_index()
    }

    /// 現在のポインタ物理座標を `(x, y)` で返します。
    pub fn pointer_pos_px(&self) -> Option<(i32, i32)> {
        self.memory.pointer_pos_px().map(|p| (p.x, p.y))
    }

    /// 今フレームでポインタ移動またはマウスボタン押下が発生したかを返します。
    pub fn pointer_moved(&self) -> bool {
        self.memory.bridge.popup.pointer_moved()
    }

    /// 今フレームで発生したマウスボタン（左・右・中）押下座標を返します。
    pub fn pointer_press_pos_px(&self) -> Option<(i32, i32)> {
        self.memory.bridge.popup.mouse_presses_px.first().copied()
    }

    /// 今フレームのマウス押下のいずれかが全指定矩形の外側で発生したかを返します。
    pub fn was_pointer_pressed_outside(&self, interactive_rects: &[RectPx]) -> bool {
        self.memory
            .bridge
            .popup
            .mouse_presses_px
            .iter()
            .any(|&(px, py)| {
                let pt = PointPx::new(px, py);
                !interactive_rects
                    .iter()
                    .any(|r| rect_contains_point(*r, pt))
            })
    }

    /// 今フレームで指定キーの未消費押下があるかを返します（IME 変換中の制御キーは抑止）。
    pub fn key_pressed(&self, key: KeyCode) -> bool {
        if self.memory.ime_preedit.is_composing()
            && matches!(
                key,
                KeyCode::Escape
                    | KeyCode::Tab
                    | KeyCode::Enter
                    | KeyCode::Left
                    | KeyCode::Right
                    | KeyCode::Up
                    | KeyCode::Down
            )
        {
            return false;
        }
        self.memory.key_pressed(key, None)
    }

    /// 今フレームで指定キーの未消費押下があれば消費済みにマークして `true` を返します。
    pub fn consume_key_press(&mut self, key: KeyCode) -> bool {
        if self.memory.ime_preedit.is_composing()
            && matches!(
                key,
                KeyCode::Escape
                    | KeyCode::Tab
                    | KeyCode::Enter
                    | KeyCode::Left
                    | KeyCode::Right
                    | KeyCode::Up
                    | KeyCode::Down
            )
        {
            return false;
        }
        if let Some((_, _, consumed)) = self
            .memory
            .frame
            .keys
            .iter_mut()
            .find(|(k, _, consumed)| !*consumed && *k == key)
        {
            *consumed = true;
            true
        } else {
            false
        }
    }

    /// アクションが有効な場合のみコマンド／`Trigger`／`AsyncAction` を発火します。
    pub fn trigger_action<'a>(&mut self, action: impl IntoUiAction<'a, C>) -> bool {
        if self.disabled || action.is_action_disabled() {
            return false;
        }
        let fired = dispatch_action(action.into_ui_action(), &mut self.emitted_cmds);
        if fired {
            self.needs_repaint = true;
        }
        fired
    }

    /// 指定 `ControlId` のポップアップ開閉状態（未登録時は既定値）を返します。
    pub fn popup_state(&self, id: ControlId) -> PopupCascadeState {
        self.memory.bridge.popup.popup_state(id)
    }

    /// 指定 `ControlId` のポップアップ開閉状態を保存します。
    pub fn set_popup_state(&mut self, id: ControlId, state: PopupCascadeState) {
        if self.memory.bridge.popup.set_popup_state(id, state) {
            self.needs_repaint = true;
        }
    }

    /// 指定 `ControlId` のポップアップ開閉状態を閉じた状態へリセットし再描画を要求します。
    pub fn close_popup_state(&mut self, id: ControlId) {
        self.memory.bridge.popup.close_popup_state(id);
        self.needs_repaint = true;
    }

    pub(crate) fn popup_hit_mark(&self) -> usize {
        self.memory.curr_hits.popup.len()
    }

    pub(crate) fn rollback_popup_hits(&mut self, mark: usize) {
        self.memory.curr_hits.popup.truncate(mark);
    }

    /// 現在フレームの経過マイクロ秒タイムスタンプを返します。
    pub fn elapsed_micros(&self) -> u64 {
        self.memory.bridge.popup.elapsed_micros()
    }

    /// 決定論的テスト向けに経過マイクロ秒タイムスタンプを設定します。
    pub fn set_elapsed_micros(&mut self, micros: u64) {
        self.memory.bridge.popup.set_elapsed_micros(micros);
    }

    /// 決定論的テスト向けに経過マイクロ秒タイムスタンプを前方加算します。
    pub fn advance_elapsed_micros(&mut self, delta_micros: u64) {
        self.memory
            .bridge
            .popup
            .advance_elapsed_micros(delta_micros);
    }

    /// コントロール単位のホバー継続状態が遅延閾値に達したかを判定します。
    pub fn check_hover_delay(
        &mut self,
        id: ControlId,
        is_hovered: bool,
        delay: TooltipDelay,
    ) -> bool {
        self.memory
            .bridge
            .popup
            .check_hover_delay(id, is_hovered, delay)
    }
}
