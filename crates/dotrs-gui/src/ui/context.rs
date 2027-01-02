use alloc::vec::Vec;

use dotrs_gui_pal::{CursorIcon, KeyCode, KeyMod, PalEvent};

use crate::color::{PointPx, RectPx};
use crate::error::GuiResult;
use crate::reactive::SignalId;
use crate::resources::{ResourceStore, StreamSlotId};
use crate::ui::input_state::UiMemory;
use crate::ui::layout::{LayoutDir, LayoutNode, LayoutStack, scale_logical_to_px};
use crate::ui::painter::{LayeredPaintRecorder, Painter};
use crate::ui::theme::Theme;
use crate::ui::types::{
    ControlId, ControlResponse, IntoControlKey, IntoUiAction, LayerId, Sense, SizeSpec, UiCmd,
    dispatch_action, push_scope_salt, resolve_control_id,
};

pub use crate::ui::types::{StreamBindingRef, UiFrameOutput};

const ROOT_SCOPE_SALT: u64 = 0x517C_C1B7_2722_0A95;

/// `Ui::control` 閉包内で公開コントロール自身が状態判定・アクション発火・DnD を行うための文脈。
pub struct ControlCtx<'a, C: UiCmd> {
    pub(crate) memory: &'a mut UiMemory,
    emitted_cmds: &'a mut Vec<C>,
    requested_cursor: &'a mut CursorIcon,
    ime_spot_px: &'a mut Option<RectPx>,
    needs_repaint: &'a mut bool,
    theme: &'a Theme,
    dpi_scale_q8_8: u16,
    pub(crate) resp: ControlResponse,
    clip_rect: RectPx,
    eff_rect: Option<RectPx>,
    pub(crate) resources: Option<&'a ResourceStore>,
}

impl<'a, C: UiCmd> ControlCtx<'a, C> {
    pub const fn id(&self) -> ControlId {
        self.resp.id
    }

    pub const fn layer(&self) -> LayerId {
        self.resp.layer
    }

    pub const fn rect(&self) -> RectPx {
        self.resp.rect
    }

    pub const fn clip_rect(&self) -> RectPx {
        self.clip_rect
    }

    pub const fn dpi_scale_q8_8(&self) -> u16 {
        self.dpi_scale_q8_8
    }

    pub fn scale_px(&self, logical: i32) -> i32 {
        scale_logical_to_px(logical, self.dpi_scale_q8_8)
    }

    pub const fn theme(&self) -> &Theme {
        self.theme
    }

    pub const fn is_disabled(&self) -> bool {
        self.resp.disabled
    }

    pub const fn is_hovered(&self) -> bool {
        self.resp.hovered
    }

    pub const fn is_active(&self) -> bool {
        self.resp.active
    }

    pub const fn has_focus(&self) -> bool {
        self.resp.has_focus
    }

    pub const fn clicked(&self) -> bool {
        self.resp.clicked
    }

    pub const fn double_clicked(&self) -> bool {
        self.resp.double_clicked
    }

    pub const fn secondary_clicked(&self) -> bool {
        self.resp.secondary_clicked
    }

    pub const fn dragged(&self) -> bool {
        self.resp.dragged
    }

    pub const fn drag_started(&self) -> bool {
        self.resp.drag_started
    }

    pub const fn drag_released(&self) -> bool {
        self.resp.drag_released
    }

    pub const fn drag_delta_px(&self) -> PointPx {
        self.resp.drag_delta_px
    }

    pub const fn scroll_delta_px(&self) -> PointPx {
        self.resp.scroll_delta_px
    }

    pub const fn hover_pos_px(&self) -> Option<PointPx> {
        if self.resp.hovered {
            self.memory.pointer_pos_px()
        } else {
            None
        }
    }

    pub const fn pointer_pos_px(&self) -> Option<PointPx> {
        self.memory.pointer_pos_px()
    }

    /// 他コントロールがドラッグキャプチャ中でも、上位レイヤに遮断されず自身矩形上にポインタがあるかを返します。
    pub fn is_pointer_over_unoccluded(&self) -> bool {
        let Some(eff) = self.eff_rect else {
            return false;
        };
        self.memory
            .is_pointer_over_unoccluded(self.resp.id, self.resp.layer, eff)
    }

    /// 左ボタン解放フレームかつ遮断なしに自身矩形上で離されたかを返します。
    pub fn is_drop_released_here(&self) -> bool {
        self.memory.frame.left_released && self.is_pointer_over_unoccluded()
    }

    pub fn request_focus(&mut self) {
        if !self.resp.disabled {
            self.memory.request_focus(self.resp.id);
            *self.needs_repaint = true;
        }
    }

    pub fn release_focus(&mut self) {
        if self.memory.focused_id() == Some(self.resp.id) {
            self.memory.clear_focus();
            *self.needs_repaint = true;
        }
    }

    pub fn key_pressed(&self, key: KeyCode) -> bool {
        self.resp.has_focus && self.memory.key_pressed(key, None)
    }

    pub fn key_pressed_with_mods(&self, mods: KeyMod, key: KeyCode) -> bool {
        self.resp.has_focus && self.memory.key_pressed(key, Some(mods))
    }

    pub fn modifiers(&self) -> KeyMod {
        self.memory.modifiers
    }

    pub fn text_inputs(&self) -> &[char] {
        if self.resp.has_focus {
            &self.memory.frame.text_inputs
        } else {
            &[]
        }
    }

    pub fn set_cursor(&mut self, icon: CursorIcon) {
        *self.requested_cursor = icon;
    }

    pub fn set_ime_spot(&mut self, rect_px: RectPx) {
        *self.ime_spot_px = Some(rect_px);
    }

    pub fn request_repaint(&mut self) {
        *self.needs_repaint = true;
    }

    /// コマンド・`Trigger`・`AsyncAction` を統一的に発火します。
    pub fn trigger<'b>(&mut self, action: impl IntoUiAction<'b, C>) -> bool {
        if self.resp.disabled || action.is_action_disabled() {
            return false;
        }
        let fired = dispatch_action(action.into_ui_action(), self.emitted_cmds);
        if fired {
            *self.needs_repaint = true;
        }
        fired
    }

    pub fn set_drag_payload<T: Send + Sync + 'static>(&mut self, payload: T) {
        self.memory.set_drag_payload(self.resp.id, payload);
    }

    pub fn drag_payload<T: 'static>(&self) -> Option<&T> {
        self.memory.drag_payload::<T>()
    }

    pub fn has_drag_payload(&self) -> bool {
        self.memory.has_drag_payload()
    }

    pub fn take_dropped_payload<T: 'static>(&mut self) -> Option<T> {
        if !self.is_drop_released_here() {
            return None;
        }
        self.memory.take_dropped_payload::<T>()
    }

    /// このコントロールが `Tab` キーを優先消費することを登録します。
    pub fn register_tab_capturer(&mut self) {
        self.memory.register_tab_capturer(self.resp.id);
    }

    /// このコントロールが今フレームの `Tab` キーを消費済みと通知します。
    pub fn mark_tab_consumed(&mut self) {
        self.memory.frame.tab_consumed_by_widget = true;
        for (k, _, c) in &mut self.memory.frame.keys {
            if *k == KeyCode::Tab {
                *c = true;
            }
        }
    }

    /// 現在 IME プリエディット変換中かを返します。
    pub fn is_ime_composing(&self) -> bool {
        self.memory.ime_preedit.is_composing()
    }

    /// 現在の IME プリエディット状態を参照します。
    pub const fn ime_preedit(&self) -> &crate::ui::ime_preedit_view::ImePreeditState {
        &self.memory.ime_preedit
    }

    /// ドロップ座標が自身矩形内かつ上位レイヤ非遮蔽の場合のみファイルパス配列を返します。
    pub fn dropped_files_here(&self) -> &[alloc::string::String] {
        if self.memory.frame.dropped_files.is_empty() {
            return &[];
        }
        let (Some(pos), Some(eff)) = (self.memory.frame.dropped_pos_px, self.eff_rect) else {
            return &[];
        };
        if self
            .memory
            .is_pos_over_unoccluded(self.resp.id, self.resp.layer, eff, pos)
        {
            self.memory.frame.dropped_files.as_slice()
        } else {
            &[]
        }
    }
}

/// 公開コントロール自作基盤・整数レイアウト・4 段 Z レイヤを統合するフレーム構築文脈。
pub struct Ui<'m, C: UiCmd = ()> {
    pub(crate) memory: &'m mut UiMemory,
    pub(crate) recorder: LayeredPaintRecorder,
    pub(crate) emitted_cmds: Vec<C>,
    requested_cursor: CursorIcon,
    ime_spot_px: Option<RectPx>,
    pub(crate) needs_repaint: bool,
    pub(crate) theme: Theme,
    pub(crate) dpi_scale_q8_8: u16,
    pub(crate) screen_rect: RectPx,
    pub(crate) scope_salt: u64,
    pub(crate) current_layer: LayerId,
    pub(crate) disabled: bool,
    pub(crate) layout: LayoutStack,
    pub(crate) resources: Option<&'m ResourceStore>,
}

impl<'m, C: UiCmd> Ui<'m, C> {
    /// 1 フレーム分の入力処理・UI 構築・オクルージョンカリング済み `DisplayList` 生成を行います。
    #[allow(clippy::too_many_arguments)]
    pub fn try_run_frame<F>(
        memory: &'m mut UiMemory,
        width_px: u32,
        height_px: u32,
        dpi_scale_q8_8: u16,
        theme: Theme,
        events: &[PalEvent],
        now_micros: u64,
        build_view: F,
    ) -> GuiResult<UiFrameOutput<C>>
    where
        F: FnOnce(&mut Ui<C>),
    {
        Self::try_run_frame_with_resources(
            memory,
            width_px,
            height_px,
            dpi_scale_q8_8,
            theme,
            events,
            now_micros,
            None,
            build_view,
        )
    }

    /// `ResourceStore` 参照付きで 1 フレーム分の UI 構築と `DisplayList` 生成を行います。
    #[allow(clippy::too_many_arguments)]
    pub fn try_run_frame_with_resources<F>(
        memory: &'m mut UiMemory,
        width_px: u32,
        height_px: u32,
        dpi_scale_q8_8: u16,
        theme: Theme,
        events: &[PalEvent],
        now_micros: u64,
        resources: Option<&'m ResourceStore>,
        build_view: F,
    ) -> GuiResult<UiFrameOutput<C>>
    where
        F: FnOnce(&mut Ui<C>),
    {
        let eff_dpi = if dpi_scale_q8_8 == 0 {
            256
        } else {
            dpi_scale_q8_8
        };
        memory.begin_frame(events, now_micros, eff_dpi);
        let (stream_slots, next_stream_slot) = memory.take_stream_slot_table();
        let screen_rect = RectPx::new(0, 0, width_px, height_px);
        let mut ui = Ui {
            memory,
            recorder: LayeredPaintRecorder::new(
                width_px,
                height_px,
                eff_dpi,
                stream_slots,
                next_stream_slot,
            ),
            emitted_cmds: Vec::new(),
            requested_cursor: CursorIcon::Arrow,
            ime_spot_px: None,
            needs_repaint: false,
            theme,
            dpi_scale_q8_8: eff_dpi,
            screen_rect,
            scope_salt: ROOT_SCOPE_SALT,
            current_layer: LayerId::Base,
            disabled: false,
            layout: LayoutStack::new(screen_rect),
            resources,
        };
        build_view(&mut ui);

        let display_list = ui.recorder.try_finish_display_list(
            width_px,
            height_px,
            eff_dpi,
            ui.theme.window_bg,
        )?;
        let stream_bindings = ui
            .recorder
            .take_referenced_streams()
            .into_iter()
            .map(|(_, signal, assigned_slot)| StreamBindingRef {
                signal,
                assigned_slot,
            })
            .collect();
        let (slots_back, next_back) = ui.recorder.take_stream_slot_table();
        ui.memory.restore_stream_slot_table(slots_back, next_back);
        ui.memory.end_frame();

        Ok(UiFrameOutput {
            display_list,
            emitted_cmds: ui.emitted_cmds,
            requested_cursor: ui.requested_cursor,
            ime_spot_px: ui.ime_spot_px,
            needs_repaint: ui.needs_repaint,
            stream_bindings,
        })
    }

    pub const fn theme(&self) -> &Theme {
        &self.theme
    }

    pub fn set_theme(&mut self, theme: Theme) {
        if self.theme != theme {
            self.theme = theme;
            self.needs_repaint = true;
        }
    }

    pub const fn screen_rect(&self) -> RectPx {
        self.screen_rect
    }

    pub fn avail_rect(&self) -> RectPx {
        self.layout.avail_rect()
    }

    pub fn viewport_clip_rect(&self) -> RectPx {
        self.layout.clip_rect()
    }

    pub fn is_rect_visible(&self, rect: RectPx) -> bool {
        rect.intersect(&self.layout.clip_rect()).is_some()
    }

    pub const fn dpi_scale_q8_8(&self) -> u16 {
        self.dpi_scale_q8_8
    }

    pub fn scale_px(&self, logical: i32) -> i32 {
        scale_logical_to_px(logical, self.dpi_scale_q8_8)
    }

    pub fn request_repaint(&mut self) {
        self.needs_repaint = true;
    }

    /// 現在ウィンドウがキーボードフォーカスを保持しているかを返します。
    pub const fn is_window_focused(&self) -> bool {
        self.memory.window_focused
    }

    /// 現在 IME 未確定文字列を変換中かを返します。
    pub fn is_ime_composing(&self) -> bool {
        self.memory.ime_preedit.is_composing()
    }

    /// 現在の IME プリエディット状態を参照します。
    pub const fn ime_preedit(&self) -> &crate::ui::ime_preedit_view::ImePreeditState {
        &self.memory.ime_preedit
    }

    /// `Tab` / `Shift + Tab` によるフォーカス巡回が有効かを返します。
    pub const fn tab_navigation(&self) -> bool {
        self.memory.tab_navigation_enabled
    }

    /// `Tab` / `Shift + Tab` によるフォーカス巡回の有効・無効を切り替えます。
    pub fn set_tab_navigation(&mut self, enabled: bool) {
        self.memory.tab_navigation_enabled = enabled;
    }

    /// 今フレームに届いた OS ドロップファイルのパス一覧を返します。
    pub fn dropped_files(&self) -> &[alloc::string::String] {
        self.memory.frame.dropped_files.as_slice()
    }

    /// 今フレームの OS ファイルドロップ座標（物理 px）を返します。
    pub const fn dropped_files_pos_px(&self) -> Option<PointPx> {
        self.memory.frame.dropped_pos_px
    }

    pub fn with_id<K: IntoControlKey>(&mut self, key: K, f: impl FnOnce(&mut Ui<C>)) {
        let prev = self.scope_salt;
        self.scope_salt = push_scope_salt(prev, key);
        f(self);
        self.scope_salt = prev;
    }

    pub fn with_layer(&mut self, layer: LayerId, f: impl FnOnce(&mut Ui<C>)) {
        self.with_layer_rect(layer, self.screen_rect, false, f);
    }

    pub fn with_layer_rect(
        &mut self,
        layer: LayerId,
        rect_px: RectPx,
        block_pointer_behind: bool,
        f: impl FnOnce(&mut Ui<C>),
    ) {
        let prev_layer = self.current_layer;
        self.current_layer = layer;
        let clip = rect_px.intersect(&self.screen_rect).unwrap_or_default();
        if block_pointer_behind {
            self.memory.block_pointer_rect(layer, rect_px, clip);
        }
        self.layout
            .push(LayoutNode::new(rect_px, clip, LayoutDir::Vertical, 0));
        f(self);
        self.layout.pop();
        self.current_layer = prev_layer;
    }

    pub fn block_pointer_rect(&mut self, rect_px: RectPx) {
        self.memory
            .block_pointer_rect(self.current_layer, rect_px, self.layout.clip_rect());
    }

    pub fn with_disabled(&mut self, disabled: bool, f: impl FnOnce(&mut Ui<C>)) {
        let prev = self.disabled;
        self.disabled = prev || disabled;
        f(self);
        self.disabled = prev;
    }

    pub fn shortcut<'a>(
        &mut self,
        mods: KeyMod,
        key: KeyCode,
        action: impl IntoUiAction<'a, C>,
    ) -> bool {
        if self.disabled || action.is_action_disabled() || !self.memory.consume_shortcut(mods, key)
        {
            return false;
        }
        let fired = dispatch_action(action.into_ui_action(), &mut self.emitted_cmds);
        if fired {
            self.needs_repaint = true;
        }
        fired
    }

    /// 特権なしの公開コントロール自作基盤。
    pub fn control<K: IntoControlKey, F>(
        &mut self,
        key: K,
        size: SizeSpec,
        sense: Sense,
        build: F,
    ) -> ControlResponse
    where
        F: FnOnce(&mut ControlCtx<'_, C>, &mut Painter<'_>),
    {
        self.control_enabled(key, size, sense, true, build)
    }

    /// 有効／無効状態を明示した公開コントロール構築。
    pub fn control_enabled<K: IntoControlKey, F>(
        &mut self,
        key: K,
        size: SizeSpec,
        sense: Sense,
        enabled: bool,
        build: F,
    ) -> ControlResponse
    where
        F: FnOnce(&mut ControlCtx<'_, C>, &mut Painter<'_>),
    {
        let id = resolve_control_id(self.scope_salt, key);
        let rect = self.layout.allocate_rect(size, self.dpi_scale_q8_8);
        self.control_at_rect(id, rect, sense, enabled, build)
    }

    pub(crate) fn control_at_rect<F>(
        &mut self,
        id: ControlId,
        rect: RectPx,
        sense: Sense,
        enabled: bool,
        build: F,
    ) -> ControlResponse
    where
        F: FnOnce(&mut ControlCtx<'_, C>, &mut Painter<'_>),
    {
        let clip_rect = self.layout.clip_rect();
        let eff_enabled = enabled && !self.disabled;
        let resp =
            self.memory
                .eval_control(id, self.current_layer, rect, clip_rect, sense, eff_enabled);
        let eff_rect = rect.intersect(&clip_rect);
        let mut ctx = ControlCtx {
            memory: self.memory,
            emitted_cmds: &mut self.emitted_cmds,
            requested_cursor: &mut self.requested_cursor,
            ime_spot_px: &mut self.ime_spot_px,
            needs_repaint: &mut self.needs_repaint,
            theme: &self.theme,
            dpi_scale_q8_8: self.dpi_scale_q8_8,
            resp,
            clip_rect,
            eff_rect,
            resources: self.resources,
        };
        let mut painter = Painter::new(&mut self.recorder, self.current_layer, clip_rect);
        build(&mut ctx, &mut painter);
        resp
    }

    pub(crate) fn run_sub_rect(
        &mut self,
        rect: RectPx,
        dir: LayoutDir,
        gap_px: u32,
        f: impl FnOnce(&mut Ui<C>),
    ) {
        let clip = rect.intersect(&self.layout.clip_rect()).unwrap_or_default();
        self.layout.push(LayoutNode::new(rect, clip, dir, gap_px));
        f(self);
        self.layout.pop();
        if let Some(cur) = self.layout.current_mut() {
            cur.track_rect(rect);
        }
    }
}

impl UiMemory {
    pub(crate) fn take_stream_slot_table(&mut self) -> (Vec<(SignalId, StreamSlotId)>, u32) {
        (
            core::mem::take(&mut self.stream_slots),
            self.next_stream_slot.max(1),
        )
    }

    pub(crate) fn restore_stream_slot_table(
        &mut self,
        slots: Vec<(SignalId, StreamSlotId)>,
        next: u32,
    ) {
        self.stream_slots = slots;
        self.next_stream_slot = next.max(1);
    }
}
