//! 10 万行規模を $O(\text{可視行数})$ で描画する仮想スクロールリスト `VirtualList`。

pub use crate::widgets::virtual_list_core::{ListSelectionMode, VirtualRowCtx};

use alloc::vec::Vec;

use crate::reactive::{AsyncAction, Signal, Trigger};
use crate::resources::FontSlotId;
use crate::ui::context::{ControlCtx, Ui};
use crate::ui::painter::Painter;
use crate::ui::types::{ControlResponse, IntoControlKey, Sense, SizeSpec, UiCmd};
use crate::widgets::label::{RawControlKey, fnv1a_64_tagged};
use crate::widgets::virtual_list_core::{
    ListKeyPress, RowPalette, VirtualListConfig, VirtualListCoreOutput, VirtualListInput,
    VirtualListPersistState, VirtualSelectionBackend, execute_virtual_list_core,
};
use crate::widgets::virtual_list_input::{
    vec_is_selected, vec_select_all_diff, vec_select_range_diff, vec_toggle_into,
};

const STABLE_KEY_MASK: u64 = !(1u64 << 63);
const DEFAULT_ROW_HEIGHT_LOGICAL: u32 = 24;

/// `VirtualList::show` 1 フレーム分の応答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VirtualListResponse {
    pub control: ControlResponse,
    pub total_items: usize,
    pub first_visible_index: usize,
    pub visible_rendered_count: usize,
    pub scroll_offset_px: i32,
    pub selected_index: Option<usize>,
    pub selection_changed: bool,
    pub activated_index: Option<usize>,
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ListNoAction;

#[doc(hidden)]
pub trait ListUiAction<C: UiCmd> {
    fn is_disabled(&self) -> bool {
        false
    }
    fn fire(self, ctx: &mut ControlCtx<'_, C>) -> bool;
}

impl<C: UiCmd> ListUiAction<C> for ListNoAction {
    fn fire(self, _ctx: &mut ControlCtx<'_, C>) -> bool {
        false
    }
}
impl<C: UiCmd> ListUiAction<C> for C {
    fn fire(self, ctx: &mut ControlCtx<'_, C>) -> bool {
        ctx.trigger(self)
    }
}
impl<C: UiCmd> ListUiAction<C> for &Trigger {
    fn fire(self, ctx: &mut ControlCtx<'_, C>) -> bool {
        ctx.trigger(self)
    }
}
impl<C: UiCmd> ListUiAction<C> for &AsyncAction {
    fn is_disabled(&self) -> bool {
        self.is_running()
    }
    fn fire(self, ctx: &mut ControlCtx<'_, C>) -> bool {
        ctx.trigger(self)
    }
}

pub(crate) fn derive_stable_list_key(tag: &[u8], sig_raw: u64) -> RawControlKey {
    RawControlKey(
        fnv1a_64_tagged(tag, &sig_raw.to_le_bytes()) & STABLE_KEY_MASK,
        true,
    )
}

enum VirtualSelectionBinding<'a> {
    None,
    Single(&'a Signal<Option<usize>>),
    Multi(&'a Signal<Vec<usize>>),
}

impl VirtualSelectionBackend for VirtualSelectionBinding<'_> {
    fn mode(&self) -> ListSelectionMode {
        match self {
            Self::None => ListSelectionMode::None,
            Self::Single(_) => ListSelectionMode::Single,
            Self::Multi(_) => ListSelectionMode::Multiple,
        }
    }
    fn all_items_enabled(&self) -> bool {
        true
    }
    fn is_item_enabled(&self, _index: usize) -> bool {
        true
    }
    fn is_selected(&self, index: usize) -> bool {
        match self {
            Self::None => false,
            Self::Single(sig) => sig.get() == Some(index),
            Self::Multi(sig) => sig.with(|v| vec_is_selected(v, index)),
        }
    }
    fn primary_selected(&self) -> Option<usize> {
        match self {
            Self::None => None,
            Self::Single(sig) => sig.get(),
            Self::Multi(sig) => sig.with(|v| v.first().copied()),
        }
    }
    fn select_single(&mut self, index: usize) -> bool {
        match self {
            Self::None => false,
            Self::Single(sig) => {
                let next = Some(index);
                if sig.get() != next {
                    sig.set(next);
                    true
                } else {
                    false
                }
            }
            Self::Multi(sig) => {
                let changed = sig.with(|v| v.len() != 1 || v.first().copied() != Some(index));
                if changed {
                    let mut next = Vec::with_capacity(1);
                    next.push(index);
                    sig.set(next);
                }
                changed
            }
        }
    }
    fn toggle_multi(&mut self, index: usize) -> bool {
        match self {
            Self::Multi(sig) => {
                sig.set(sig.with(|v| vec_toggle_into(v, index)));
                true
            }
            _ => false,
        }
    }
    fn select_range_multi(&mut self, anchor: usize, target: usize, additive: bool) -> bool {
        match self {
            Self::Multi(sig) => {
                if let Some(next) = sig.with(|v| vec_select_range_diff(v, anchor, target, additive))
                {
                    sig.set(next);
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }
    fn select_all_multi(&mut self, total_items: usize) -> bool {
        match self {
            Self::Multi(sig) => {
                if let Some(next) = sig.with(|v| vec_select_all_diff(v, total_items)) {
                    sig.set(next);
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }
}

/// `VirtualList` と `ListBox` が共有する非ジェネリック実行パラメータ。
pub(crate) struct ListControlParams<'a> {
    pub(crate) key: RawControlKey,
    pub(crate) size: SizeSpec,
    pub(crate) config: VirtualListConfig,
    pub(crate) scroll_sig: Option<&'a Signal<i32>>,
    pub(crate) enabled: bool,
    pub(crate) actions_enabled: bool,
    pub(crate) font_slot: FontSlotId,
    pub(crate) ppem_px: u16,
}

/// `Ui::control_enabled` を通じて `execute_virtual_list_core` を実行する共通ブリッジ。
pub(crate) fn run_virtual_list_control<C: UiCmd>(
    ui: &mut Ui<C>,
    params: ListControlParams<'_>,
    selection: &mut dyn VirtualSelectionBackend,
    render_row: &mut dyn FnMut(&VirtualRowCtx, &mut Painter<'_>),
    on_select: &mut dyn FnMut(&mut ControlCtx<'_, C>),
    on_activate: &mut dyn FnMut(&mut ControlCtx<'_, C>),
) -> (ControlResponse, VirtualListCoreOutput) {
    let sense = if params.enabled && params.actions_enabled {
        Sense::HOVER | Sense::CLICK | Sense::DRAG | Sense::SCROLL | Sense::KEY_FOCUS
    } else {
        Sense::NONE
    };
    let mut out = VirtualListCoreOutput {
        first_visible_index: 0,
        visible_rendered_count: 0,
        scroll_offset_px: match params.scroll_sig {
            Some(s) => s.get().max(0),
            None => 0,
        },
        selected_index: selection.primary_selected(),
        selection_changed: false,
        activated_index: None,
        request_focus: false,
        request_repaint: false,
        cursor: None,
    };
    let control = ui.control_enabled(
        params.key,
        params.size,
        sense,
        params.enabled && params.actions_enabled,
        |ctx, painter| {
            let effective_enabled = !ctx.is_disabled();
            let has_focus = ctx.has_focus();
            let mut keys = Vec::new();
            if effective_enabled && has_focus {
                ctx.for_each_key_down(|key, mods| keys.push(ListKeyPress { key, mods }));
            }
            let theme = *ctx.theme();
            let dpi = ctx.dpi_scale_q8_8();
            let input = VirtualListInput {
                resp: ctx.resp,
                dpi,
                metrics: ctx.font_cell_metrics(params.font_slot, params.ppem_px),
                palette: RowPalette::from_theme(&theme, effective_enabled, dpi),
                press_pos_px: ctx.pointer_press_pos_px(),
                ptr_pos_px: ctx.pointer_pos_px(),
                modifiers: ctx.modifiers(),
                keys: &keys,
            };
            let prev_scroll = params.scroll_sig.map(Signal::get);
            let core_out = ctx.with_state_default(|persist: &mut VirtualListPersistState| {
                let init_scroll = match prev_scroll {
                    Some(v) => v,
                    None => persist.scroll_offset_px,
                };
                execute_virtual_list_core(
                    &input,
                    params.config,
                    init_scroll,
                    persist,
                    selection,
                    painter,
                    render_row,
                )
            });
            if let Some(sig) = params.scroll_sig
                && prev_scroll != Some(core_out.scroll_offset_px)
            {
                sig.set(core_out.scroll_offset_px);
            }
            if core_out.request_focus {
                ctx.request_focus();
            }
            if let Some(icon) = core_out.cursor {
                ctx.set_cursor(icon);
            }
            if core_out.request_repaint {
                ctx.request_repaint();
            }
            if core_out.selection_changed {
                on_select(ctx);
            }
            if core_out.activated_index.is_some() {
                on_activate(ctx);
            }
            out = core_out;
        },
    );
    (control, out)
}

/// 固定行高・可視行のみコールバック呼び出しの仮想スクロールリスト。
pub struct VirtualList<'a, SelA = ListNoAction, ActA = ListNoAction> {
    total_items: usize,
    selection: VirtualSelectionBinding<'a>,
    scroll_sig: Option<&'a Signal<i32>>,
    row_height_logical: u32,
    striped: bool,
    enabled: bool,
    font_slot: FontSlotId,
    ppem_px: u16,
    size: SizeSpec,
    default_key: Option<RawControlKey>,
    explicit_key: Option<RawControlKey>,
    on_select: SelA,
    on_activate: ActA,
}

impl<'a> VirtualList<'a, ListNoAction, ListNoAction> {
    /// 選択状態を持たない仮想スクロールリストを生成します。
    pub const fn new(total_items: usize) -> Self {
        Self {
            total_items,
            selection: VirtualSelectionBinding::None,
            scroll_sig: None,
            row_height_logical: DEFAULT_ROW_HEIGHT_LOGICAL,
            striped: false,
            enabled: true,
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
            size: SizeSpec::FILL,
            default_key: None,
            explicit_key: None,
            on_select: ListNoAction,
            on_activate: ListNoAction,
        }
    }
    /// 単一選択 `Signal<Option<usize>>` と連動する仮想スクロールリストを生成します。
    pub fn with_selected(total_items: usize, selected: &'a Signal<Option<usize>>) -> Self {
        let mut this = Self::new(total_items);
        this.selection = VirtualSelectionBinding::Single(selected);
        this.default_key = Some(derive_stable_list_key(b"DG:VLST", selected.id().raw()));
        this
    }
    /// 複数選択 `Signal<Vec<usize>>` と連動する仮想スクロールリストを生成します。
    pub fn with_multi_selected(
        total_items: usize,
        selected_indices: &'a Signal<Vec<usize>>,
    ) -> Self {
        let mut this = Self::new(total_items);
        this.selection = VirtualSelectionBinding::Multi(selected_indices);
        this.default_key = Some(derive_stable_list_key(
            b"DG:VLST",
            selected_indices.id().raw(),
        ));
        this
    }
}

impl<'a, SelA, ActA> VirtualList<'a, SelA, ActA> {
    /// 外部スクロール位置 `Signal<i32>`（物理 px）を接続します。
    pub fn scroll_offset(mut self, scroll_px: &'a Signal<i32>) -> Self {
        self.scroll_sig = Some(scroll_px);
        if self.default_key.is_none() {
            self.default_key = Some(derive_stable_list_key(b"DG:VLST", scroll_px.id().raw()));
        }
        self
    }
    /// 1 行あたりの論理高さを指定します（既定 `24`）。
    pub const fn row_height(mut self, logical_px: u32) -> Self {
        self.row_height_logical = logical_px;
        self
    }
    /// 偶数／奇数行の交互ストライプ背景を切り替えます。
    pub const fn striped(mut self, striped: bool) -> Self {
        self.striped = striped;
        self
    }
    /// 操作可否を指定します。
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// 使用するフォントスロットを指定します。
    pub const fn font(mut self, font_slot: FontSlotId) -> Self {
        self.font_slot = font_slot;
        self
    }
    /// 使用するフォントサイズ（物理 ppem、`0` は既定ストライク）を指定します。
    pub const fn ppem(mut self, ppem_px: u16) -> Self {
        self.ppem_px = ppem_px;
        self
    }
    /// 要求サイズを指定します（既定 `SizeSpec::FILL`）。
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = size;
        self
    }
    /// コントロール識別キーを明示指定します。
    pub fn key<K: IntoControlKey>(mut self, key: K) -> Self {
        let (raw, is_stable) = key.into_control_key();
        self.explicit_key = Some(RawControlKey(raw, is_stable));
        self
    }
    /// 選択状態変化時に発火するアクションを接続します。
    pub fn on_select<NextA>(self, action: NextA) -> VirtualList<'a, NextA, ActA> {
        VirtualList {
            total_items: self.total_items,
            selection: self.selection,
            scroll_sig: self.scroll_sig,
            row_height_logical: self.row_height_logical,
            striped: self.striped,
            enabled: self.enabled,
            font_slot: self.font_slot,
            ppem_px: self.ppem_px,
            size: self.size,
            default_key: self.default_key,
            explicit_key: self.explicit_key,
            on_select: action,
            on_activate: self.on_activate,
        }
    }
    /// ダブルクリックまたは `Enter` 確定時に発火するアクションを接続します。
    pub fn on_activate<NextA>(self, action: NextA) -> VirtualList<'a, SelA, NextA> {
        VirtualList {
            total_items: self.total_items,
            selection: self.selection,
            scroll_sig: self.scroll_sig,
            row_height_logical: self.row_height_logical,
            striped: self.striped,
            enabled: self.enabled,
            font_slot: self.font_slot,
            ppem_px: self.ppem_px,
            size: self.size,
            default_key: self.default_key,
            explicit_key: self.explicit_key,
            on_select: self.on_select,
            on_activate: action,
        }
    }
    /// 仮想スクロールリストをレイアウト・入力処理・可視行描画します。
    pub fn show<C: UiCmd, F>(mut self, ui: &mut Ui<C>, mut render_row: F) -> VirtualListResponse
    where
        SelA: ListUiAction<C>,
        ActA: ListUiAction<C>,
        F: FnMut(&VirtualRowCtx, &mut Painter<'_>),
    {
        let key = match self.explicit_key {
            Some(k) => k,
            None => match self.default_key {
                Some(k) => k,
                None => RawControlKey(
                    fnv1a_64_tagged(b"DG:VLST", &(self.total_items as u64).to_le_bytes()),
                    false,
                ),
            },
        };
        let params = ListControlParams {
            key,
            size: self.size,
            config: VirtualListConfig {
                total_items: self.total_items,
                row_height_logical: self.row_height_logical,
                striped: self.striped,
            },
            scroll_sig: self.scroll_sig,
            enabled: self.enabled,
            actions_enabled: !self.on_select.is_disabled() && !self.on_activate.is_disabled(),
            font_slot: self.font_slot,
            ppem_px: self.ppem_px,
        };
        let (mut sel_act, mut act_act) = (Some(self.on_select), Some(self.on_activate));
        let mut fire_sel = |ctx: &mut ControlCtx<'_, C>| {
            if let Some(a) = sel_act.take() {
                let _ = a.fire(ctx);
            }
        };
        let mut fire_act = |ctx: &mut ControlCtx<'_, C>| {
            if let Some(a) = act_act.take() {
                let _ = a.fire(ctx);
            }
        };
        let (control, out) = run_virtual_list_control(
            ui,
            params,
            &mut self.selection,
            &mut render_row,
            &mut fire_sel,
            &mut fire_act,
        );
        VirtualListResponse {
            control,
            total_items: self.total_items,
            first_visible_index: out.first_visible_index,
            visible_rendered_count: out.visible_rendered_count,
            scroll_offset_px: out.scroll_offset_px,
            selected_index: out.selected_index,
            selection_changed: out.selection_changed,
            activated_index: out.activated_index,
        }
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 外部スクロール位置 `Signal<i32>` 付きの `VirtualList` を配置するショートハンド。
    pub fn virtual_list<F>(
        &mut self,
        total_items: usize,
        scroll_offset_px: &Signal<i32>,
        render_row: F,
    ) -> VirtualListResponse
    where
        F: FnMut(&VirtualRowCtx, &mut Painter<'_>),
    {
        VirtualList::new(total_items)
            .scroll_offset(scroll_offset_px)
            .show(self, render_row)
    }
}
