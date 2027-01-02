//! 仮想スクロール基盤上で動作する単一／複数選択リストボックス `ListBox`。

use alloc::vec::Vec;

use crate::reactive::Signal;
use crate::resources::FontSlotId;
use crate::ui::context::{ControlCtx, Ui};
use crate::ui::painter::Painter;
use crate::ui::types::{ControlResponse, IntoControlKey, SizeSpec, UiCmd};
use crate::widgets::label::RawControlKey;
use crate::widgets::virtual_list::{
    ListControlParams, ListNoAction, ListUiAction, derive_stable_list_key, run_virtual_list_control,
};
use crate::widgets::virtual_list_core::{
    ListSelectionMode, VirtualListConfig, VirtualRowCtx, VirtualSelectionBackend,
    paint_standard_list_row,
};
use crate::widgets::virtual_list_input::{
    vec_is_selected, vec_select_all_diff, vec_select_range_diff, vec_toggle_into,
};

const DEFAULT_ROW_HEIGHT_LOGICAL: u32 = 24;
const DEFAULT_WIDTH_LOGICAL: i32 = 180;
const DEFAULT_HEIGHT_LOGICAL: i32 = 160;

/// `ListBox::from_options` 用の 1 選択肢（値・表示ラベル・有効状態）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListOption<'a, T> {
    pub value: T,
    pub label: &'a str,
    pub enabled: bool,
}

impl<'a, T> ListOption<'a, T> {
    /// 有効な選択肢を生成します。
    pub const fn new(value: T, label: &'a str) -> Self {
        Self {
            value,
            label,
            enabled: true,
        }
    }
    /// 選択肢の操作可否を設定します。
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// `ListBox::show` 1 フレーム分の応答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListBoxResponse {
    pub control: ControlResponse,
    pub changed: bool,
    pub activated_index: Option<usize>,
    pub selected_index: Option<usize>,
    pub first_visible_index: usize,
    pub visible_rendered_count: usize,
    pub scroll_offset_px: i32,
}

fn set_if_ne<T: Clone + PartialEq + Send + Sync + 'static>(sig: &Signal<T>, val: &T) -> bool {
    let ne = sig.with(|cur| *cur != *val);
    if ne {
        sig.set(val.clone());
    }
    ne
}

enum ListLabelRef<'a, T> {
    Strings(&'a [&'a str]),
    Options(&'a [ListOption<'a, T>]),
    Pairs(&'a [(T, &'a str)]),
}

impl<'a, T> ListLabelRef<'a, T> {
    fn len(&self) -> usize {
        match *self {
            Self::Strings(items) => items.len(),
            Self::Options(opts) => opts.len(),
            Self::Pairs(pairs) => pairs.len(),
        }
    }
    fn label_at(&self, index: usize) -> &'a str {
        match *self {
            Self::Strings(items) => match items.get(index) {
                Some(&s) => s,
                None => "",
            },
            Self::Options(opts) => match opts.get(index) {
                Some(o) => o.label,
                None => "",
            },
            Self::Pairs(pairs) => match pairs.get(index) {
                Some(&(_, l)) => l,
                None => "",
            },
        }
    }
}

enum ListSource<'a, T> {
    SingleIndex(&'a Signal<Option<usize>>, &'a [&'a str]),
    MultiIndex(&'a Signal<Vec<usize>>, &'a [&'a str]),
    Options(&'a Signal<T>, &'a [ListOption<'a, T>]),
    Pairs(&'a Signal<T>, &'a [(T, &'a str)]),
}

impl<'a, T> ListSource<'a, T> {
    fn signal_raw_id(&self) -> u64 {
        match *self {
            Self::SingleIndex(s, _) => s.id().raw(),
            Self::MultiIndex(s, _) => s.id().raw(),
            Self::Options(s, _) => s.id().raw(),
            Self::Pairs(s, _) => s.id().raw(),
        }
    }
    fn labels(&self) -> ListLabelRef<'a, T> {
        match *self {
            Self::SingleIndex(_, items) | Self::MultiIndex(_, items) => {
                ListLabelRef::Strings(items)
            }
            Self::Options(_, opts) => ListLabelRef::Options(opts),
            Self::Pairs(_, pairs) => ListLabelRef::Pairs(pairs),
        }
    }
}

impl<T: Clone + PartialEq + Send + Sync + 'static> VirtualSelectionBackend for ListSource<'_, T> {
    fn mode(&self) -> ListSelectionMode {
        match self {
            Self::MultiIndex(_, _) => ListSelectionMode::Multiple,
            Self::SingleIndex(_, _) | Self::Options(_, _) | Self::Pairs(_, _) => {
                ListSelectionMode::Single
            }
        }
    }
    fn all_items_enabled(&self) -> bool {
        !matches!(self, Self::Options(_, _))
    }
    fn is_item_enabled(&self, index: usize) -> bool {
        match *self {
            Self::SingleIndex(_, items) | Self::MultiIndex(_, items) => index < items.len(),
            Self::Options(_, opts) => opts.get(index).is_some_and(|o| o.enabled),
            Self::Pairs(_, pairs) => index < pairs.len(),
        }
    }
    fn is_selected(&self, index: usize) -> bool {
        match *self {
            Self::SingleIndex(sig, items) => index < items.len() && sig.get() == Some(index),
            Self::MultiIndex(sig, items) => {
                index < items.len() && sig.with(|v| vec_is_selected(v, index))
            }
            Self::Options(sig, opts) => {
                opts.get(index).is_some_and(|o| sig.with(|c| *c == o.value))
            }
            Self::Pairs(sig, pairs) => pairs
                .get(index)
                .is_some_and(|(v, _)| sig.with(|c| *c == *v)),
        }
    }
    fn primary_selected(&self) -> Option<usize> {
        match *self {
            Self::SingleIndex(sig, items) => sig.get().filter(|&i| i < items.len()),
            Self::MultiIndex(sig, items) => {
                sig.with(|v| v.first().copied().filter(|&i| i < items.len()))
            }
            Self::Options(sig, opts) => sig.with(|c| opts.iter().position(|o| o.value == *c)),
            Self::Pairs(sig, pairs) => sig.with(|c| pairs.iter().position(|(v, _)| *v == *c)),
        }
    }
    fn select_single(&mut self, index: usize) -> bool {
        match *self {
            Self::SingleIndex(sig, items) if index < items.len() => {
                let next = Some(index);
                if sig.get() != next {
                    sig.set(next);
                    true
                } else {
                    false
                }
            }
            Self::MultiIndex(sig, items) if index < items.len() => {
                let changed = sig.with(|v| v.len() != 1 || v.first().copied() != Some(index));
                if changed {
                    let mut next = Vec::with_capacity(1);
                    next.push(index);
                    sig.set(next);
                }
                changed
            }
            Self::Options(sig, opts) => opts
                .get(index)
                .is_some_and(|o| o.enabled && set_if_ne(sig, &o.value)),
            Self::Pairs(sig, pairs) => pairs.get(index).is_some_and(|(v, _)| set_if_ne(sig, v)),
            _ => false,
        }
    }
    fn toggle_multi(&mut self, index: usize) -> bool {
        match *self {
            Self::MultiIndex(sig, items) if index < items.len() => {
                sig.set(sig.with(|v| vec_toggle_into(v, index)));
                true
            }
            _ => false,
        }
    }
    fn select_range_multi(&mut self, anchor: usize, target: usize, additive: bool) -> bool {
        match *self {
            Self::MultiIndex(sig, items) if !items.is_empty() => {
                let last = items.len().saturating_sub(1);
                if let Some(next) = sig.with(|v| {
                    vec_select_range_diff(v, anchor.min(last), target.min(last), additive)
                }) {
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
        match *self {
            Self::MultiIndex(sig, items) => {
                if let Some(next) =
                    sig.with(|v| vec_select_all_diff(v, total_items.min(items.len())))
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
}

/// 4 コンストラクタ統合型の仮想スクロール `ListBox`。
pub struct ListBox<'a, T = usize, SelA = ListNoAction, ActA = ListNoAction> {
    src: ListSource<'a, T>,
    scroll_sig: Option<&'a Signal<i32>>,
    row_height_logical: u32,
    striped: bool,
    enabled: bool,
    font_slot: FontSlotId,
    ppem_px: u16,
    size: SizeSpec,
    explicit_key: Option<RawControlKey>,
    on_change: SelA,
    on_activate: ActA,
}

impl<'a> ListBox<'a, usize, ListNoAction, ListNoAction> {
    /// 単一選択 `Signal<Option<usize>>` と文字列スライスから `ListBox` を生成します。
    pub const fn new(selected: &'a Signal<Option<usize>>, items: &'a [&'a str]) -> Self {
        Self::with_source(ListSource::SingleIndex(selected, items))
    }
    /// 複数選択 `Signal<Vec<usize>>` と文字列スライスから `ListBox` を生成します。
    pub const fn multi(selected_indices: &'a Signal<Vec<usize>>, items: &'a [&'a str]) -> Self {
        Self::with_source(ListSource::MultiIndex(selected_indices, items))
    }
}

impl<'a, T> ListBox<'a, T, ListNoAction, ListNoAction> {
    const fn with_source(src: ListSource<'a, T>) -> Self {
        Self {
            src,
            scroll_sig: None,
            row_height_logical: DEFAULT_ROW_HEIGHT_LOGICAL,
            striped: false,
            enabled: true,
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
            size: SizeSpec::fixed(DEFAULT_WIDTH_LOGICAL, DEFAULT_HEIGHT_LOGICAL),
            explicit_key: None,
            on_change: ListNoAction,
            on_activate: ListNoAction,
        }
    }
    /// `ListOption` スライス（個別 `enabled` 対応）から `ListBox` を生成します。
    pub const fn from_options(selected: &'a Signal<T>, options: &'a [ListOption<'a, T>]) -> Self
    where
        T: Clone + PartialEq + Send + Sync + 'static,
    {
        Self::with_source(ListSource::Options(selected, options))
    }
    /// `(値, ラベル)` ペアスライスから `ListBox` を生成します（全項目有効）。
    pub const fn from_pairs(selected: &'a Signal<T>, pairs: &'a [(T, &'a str)]) -> Self
    where
        T: Clone + PartialEq + Send + Sync + 'static,
    {
        Self::with_source(ListSource::Pairs(selected, pairs))
    }
}

impl<'a, T, SelA, ActA> ListBox<'a, T, SelA, ActA> {
    /// 外部スクロール位置 `Signal<i32>`（物理 px）を接続します。
    pub const fn scroll_offset(mut self, scroll_px: &'a Signal<i32>) -> Self {
        self.scroll_sig = Some(scroll_px);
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
    /// 要求サイズを指定します（既定 `180×160` 論理 px）。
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
    pub fn on_change<NextA>(self, action: NextA) -> ListBox<'a, T, NextA, ActA> {
        ListBox {
            src: self.src,
            scroll_sig: self.scroll_sig,
            row_height_logical: self.row_height_logical,
            striped: self.striped,
            enabled: self.enabled,
            font_slot: self.font_slot,
            ppem_px: self.ppem_px,
            size: self.size,
            explicit_key: self.explicit_key,
            on_change: action,
            on_activate: self.on_activate,
        }
    }
    /// ダブルクリックまたは `Enter` 確定時に発火するアクションを接続します。
    pub fn on_activate<NextA>(self, action: NextA) -> ListBox<'a, T, SelA, NextA> {
        ListBox {
            src: self.src,
            scroll_sig: self.scroll_sig,
            row_height_logical: self.row_height_logical,
            striped: self.striped,
            enabled: self.enabled,
            font_slot: self.font_slot,
            ppem_px: self.ppem_px,
            size: self.size,
            explicit_key: self.explicit_key,
            on_change: self.on_change,
            on_activate: action,
        }
    }
    /// リストボックスをレイアウト・入力処理・可視行描画します。
    pub fn show<C: UiCmd>(mut self, ui: &mut Ui<C>) -> ListBoxResponse
    where
        T: Clone + PartialEq + Send + Sync + 'static,
        SelA: ListUiAction<C>,
        ActA: ListUiAction<C>,
    {
        let key = match self.explicit_key {
            Some(k) => k,
            None => derive_stable_list_key(b"DG:LBOX", self.src.signal_raw_id()),
        };
        let label_ref = self.src.labels();
        let params = ListControlParams {
            key,
            size: self.size,
            config: VirtualListConfig {
                total_items: label_ref.len(),
                row_height_logical: self.row_height_logical,
                striped: self.striped,
            },
            scroll_sig: self.scroll_sig,
            enabled: self.enabled,
            actions_enabled: !self.on_change.is_disabled() && !self.on_activate.is_disabled(),
            font_slot: self.font_slot,
            ppem_px: self.ppem_px,
        };
        let mut render_row = |row_ctx: &VirtualRowCtx, painter: &mut Painter<'_>| {
            paint_standard_list_row(
                row_ctx,
                label_ref.label_at(row_ctx.index),
                row_ctx.enabled,
                painter,
            );
        };
        let (mut chg_act, mut act_act) = (Some(self.on_change), Some(self.on_activate));
        let mut fire_chg = |ctx: &mut ControlCtx<'_, C>| {
            if let Some(a) = chg_act.take() {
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
            &mut self.src,
            &mut render_row,
            &mut fire_chg,
            &mut fire_act,
        );
        ListBoxResponse {
            control,
            changed: out.selection_changed,
            activated_index: out.activated_index,
            selected_index: out.selected_index,
            first_visible_index: out.first_visible_index,
            visible_rendered_count: out.visible_rendered_count,
            scroll_offset_px: out.scroll_offset_px,
        }
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 単一選択 `ListBox` を配置するショートハンド。
    pub fn list_box(
        &mut self,
        selected: &Signal<Option<usize>>,
        items: &[&str],
    ) -> ListBoxResponse {
        ListBox::new(selected, items).show(self)
    }
    /// 複数選択 `ListBox` を配置するショートハンド。
    pub fn list_box_multi(
        &mut self,
        selected_indices: &Signal<Vec<usize>>,
        items: &[&str],
    ) -> ListBoxResponse {
        ListBox::multi(selected_indices, items).show(self)
    }
}
