//! 2D 仮想カリング・列ドラッグリサイズ・ソート対応の高速表 `DataGridView`。

pub use crate::widgets::data_grid_types::{
    DataGridCellWriter, DataGridColumn, DataGridSort, DataGridState, GridSelectionMode,
    GridTextAlign, SortDirection,
};

use alloc::vec::Vec;

use crate::color::{ColorBgra8, RectPx};
use crate::reactive::{AsyncAction, Signal, Trigger};
use crate::resources::FontSlotId;
use crate::ui::context::{ControlCtx, Ui};
use crate::ui::painter::Painter;
use crate::ui::types::{ControlResponse, IntoControlKey, Sense, SizeSpec, UiCmd};
use crate::widgets::data_grid_core::{
    DataGridCoreConfig, DataGridCoreInput, DataGridCoreOutput, DataGridPaintHooks,
    DataGridPersistState, GridKeyPress, execute_data_grid_core,
};
use crate::widgets::label::{LabelAlignH, RawControlKey, fnv1a_64_tagged, render_text_in_rect};

const STABLE_KEY_MASK: u64 = !(1u64 << 63);

/// `DataGridView::show` 1 フレーム分の応答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataGridViewResponse {
    pub control: ControlResponse,
    pub row_count: usize,
    pub first_visible_row: usize,
    pub visible_row_count: usize,
    pub evaluated_cell_count: usize,
    pub selected_row: Option<usize>,
    pub selection_changed: bool,
    pub activated_row: Option<usize>,
    pub sort: Option<DataGridSort>,
    pub sort_changed: bool,
    pub resized_column: Option<(usize, u32)>,
    pub scroll_x_px: i32,
    pub scroll_y_px: i32,
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GridNoAction;

#[doc(hidden)]
pub trait GridUiAction<C: UiCmd> {
    fn is_disabled(&self) -> bool {
        false
    }
    fn fire(self, ctx: &mut ControlCtx<'_, C>) -> bool;
}

impl<C: UiCmd> GridUiAction<C> for GridNoAction {
    fn fire(self, _ctx: &mut ControlCtx<'_, C>) -> bool {
        false
    }
}
impl<C: UiCmd> GridUiAction<C> for C {
    fn fire(self, ctx: &mut ControlCtx<'_, C>) -> bool {
        ctx.trigger(self)
    }
}
impl<C: UiCmd> GridUiAction<C> for &Trigger {
    fn fire(self, ctx: &mut ControlCtx<'_, C>) -> bool {
        ctx.trigger(self)
    }
}
impl<C: UiCmd> GridUiAction<C> for &AsyncAction {
    fn is_disabled(&self) -> bool {
        self.is_running()
    }
    fn fire(self, ctx: &mut ControlCtx<'_, C>) -> bool {
        ctx.trigger(self)
    }
}

#[derive(Clone, Copy)]
struct GridOpts {
    header_h: u32,
    row_h: u32,
    sel_mode: GridSelectionMode,
    striped: bool,
    grid_lines: bool,
    allow_unsorted: bool,
    enabled: bool,
    font: FontSlotId,
    ppem: u16,
    size: SizeSpec,
    key: Option<RawControlKey>,
}

const DEF_OPTS: GridOpts = GridOpts {
    header_h: 28,
    row_h: 24,
    sel_mode: GridSelectionMode::SingleRow,
    striped: true,
    grid_lines: true,
    allow_unsorted: false,
    enabled: true,
    font: FontSlotId::TIER0,
    ppem: 0,
    size: SizeSpec::FILL,
    key: None,
};

/// 10 万行規模を 2D 仮想カリングで描画する高速データグリッド。
pub struct DataGridView<'a, SelA = GridNoAction, SortA = GridNoAction, ActA = GridNoAction> {
    state: &'a Signal<DataGridState>,
    columns: &'a [DataGridColumn<'a>],
    row_count: usize,
    opts: GridOpts,
    on_select: SelA,
    on_sort_change: SortA,
    on_row_activate: ActA,
}

macro_rules! dg_set {
    ($name:ident($arg:ident: $ty:ty) => $field:ident) => {
        pub const fn $name(mut self, $arg: $ty) -> Self {
            self.opts.$field = $arg;
            self
        }
    };
}

impl<'a> DataGridView<'a, GridNoAction, GridNoAction, GridNoAction> {
    /// 状態 `Signal`・列定義・総行数から `DataGridView` を生成します。
    pub fn new(
        state: &'a Signal<DataGridState>,
        columns: &'a [DataGridColumn<'a>],
        row_count: usize,
    ) -> Self {
        Self {
            state,
            columns,
            row_count,
            opts: DEF_OPTS,
            on_select: GridNoAction,
            on_sort_change: GridNoAction,
            on_row_activate: GridNoAction,
        }
    }
}

impl<'a, SelA, SortA, ActA> DataGridView<'a, SelA, SortA, ActA> {
    dg_set!(header_height(logical_px: u32) => header_h);
    dg_set!(row_height(logical_px: u32) => row_h);
    dg_set!(selection_mode(mode: GridSelectionMode) => sel_mode);
    dg_set!(striped(striped: bool) => striped);
    dg_set!(grid_lines(show: bool) => grid_lines);
    dg_set!(allow_unsorted_cycle(allow: bool) => allow_unsorted);
    dg_set!(enabled(enabled: bool) => enabled);
    dg_set!(font(font_slot: FontSlotId) => font);
    dg_set!(ppem(ppem_px: u16) => ppem);
    dg_set!(size(size: SizeSpec) => size);

    /// コントロール識別キーを明示指定します。
    pub fn key<K: IntoControlKey>(mut self, key: K) -> Self {
        let (raw, is_stable) = key.into_control_key();
        self.opts.key = Some(RawControlKey(raw, is_stable));
        self
    }

    /// 行選択変化時に発火するアクションを接続します。
    pub fn on_select<NextA>(self, action: NextA) -> DataGridView<'a, NextA, SortA, ActA> {
        DataGridView {
            state: self.state,
            columns: self.columns,
            row_count: self.row_count,
            opts: self.opts,
            on_select: action,
            on_sort_change: self.on_sort_change,
            on_row_activate: self.on_row_activate,
        }
    }

    /// 列ソート変化時に発火するアクションを接続します。
    pub fn on_sort_change<NextA>(self, action: NextA) -> DataGridView<'a, SelA, NextA, ActA> {
        DataGridView {
            state: self.state,
            columns: self.columns,
            row_count: self.row_count,
            opts: self.opts,
            on_select: self.on_select,
            on_sort_change: action,
            on_row_activate: self.on_row_activate,
        }
    }

    /// 行ダブルクリックまたは `Enter` 確定時に発火するアクションを接続します。
    pub fn on_row_activate<NextA>(self, action: NextA) -> DataGridView<'a, SelA, SortA, NextA> {
        DataGridView {
            state: self.state,
            columns: self.columns,
            row_count: self.row_count,
            opts: self.opts,
            on_select: self.on_select,
            on_sort_change: self.on_sort_change,
            on_row_activate: action,
        }
    }

    /// グリッドをレイアウト・入力処理・2D 仮想カリング描画します。
    pub fn show<C: UiCmd, F>(self, ui: &mut Ui<C>, mut cell_fn: F) -> DataGridViewResponse
    where
        SelA: GridUiAction<C>,
        SortA: GridUiAction<C>,
        ActA: GridUiAction<C>,
        F: FnMut(usize, usize, &mut DataGridCellWriter<'_>),
    {
        let opts = self.opts;
        let key = match opts.key {
            Some(k) => k,
            None => RawControlKey(
                fnv1a_64_tagged(b"DG:GRID", &self.state.id().raw().to_le_bytes()) & STABLE_KEY_MASK,
                true,
            ),
        };
        let req_en = opts.enabled
            && !self.on_select.is_disabled()
            && !self.on_sort_change.is_disabled()
            && !self.on_row_activate.is_disabled();
        let sense = if req_en {
            Sense::HOVER | Sense::CLICK | Sense::DRAG | Sense::SCROLL | Sense::KEY_FOCUS
        } else {
            Sense::NONE
        };
        let mut work = self.state.get();
        let mut out = DataGridCoreOutput {
            scroll_x_px: work.scroll_x_px(),
            scroll_y_px: work.scroll_y_px(),
            ..DataGridCoreOutput::default()
        };
        let (state_sig, cols, row_count) = (self.state, self.columns, self.row_count);
        let (sel_act, sort_act, act_act) =
            (self.on_select, self.on_sort_change, self.on_row_activate);
        let control = ui.control_enabled(key, opts.size, sense, req_en, |ctx, painter| {
            let eff_en = !ctx.is_disabled();
            let mut keys = Vec::new();
            if eff_en && ctx.has_focus() {
                ctx.for_each_key_down(|k, m| keys.push(GridKeyPress { key: k, mods: m }));
            }
            let cfg = DataGridCoreConfig {
                row_count,
                header_height_logical: opts.header_h,
                row_height_logical: opts.row_h,
                selection_mode: opts.sel_mode,
                striped: opts.striped,
                grid_lines: opts.grid_lines,
                allow_unsorted_cycle: opts.allow_unsorted,
                effective_enabled: eff_en,
            };
            let input = DataGridCoreInput {
                rect: ctx.rect(),
                dpi: ctx.dpi_scale_q8_8(),
                theme: *ctx.theme(),
                metrics: ctx.font_cell_metrics(opts.font, opts.ppem),
                has_focus: ctx.has_focus(),
                is_hovered: ctx.is_hovered(),
                is_active: ctx.is_active(),
                clicked: ctx.clicked(),
                double_clicked: ctx.double_clicked(),
                drag_started: ctx.drag_started(),
                drag_released: ctx.drag_released(),
                ptr_pos_px: ctx.pointer_pos_px(),
                press_pos_px: ctx.pointer_press_pos_px(),
                scroll_delta_px: ctx.scroll_delta_px(),
                modifiers: ctx.modifiers(),
                keys: &keys,
            };
            let mut persist =
                ctx.with_state_default(|s: &mut DataGridPersistState| core::mem::take(s));
            let mut dt =
                |p: &mut Painter<'_>, r: RectPx, s: &str, c: ColorBgra8, a: GridTextAlign| {
                    let ah = match a {
                        GridTextAlign::Left => LabelAlignH::Left,
                        GridTextAlign::Center => LabelAlignH::Center,
                        GridTextAlign::Right => LabelAlignH::Right,
                    };
                    render_text_in_rect(ctx, p, r, opts.font, opts.ppem, s, c, ah, false);
                };
            let mut hooks = DataGridPaintHooks { draw_text: &mut dt };
            out = execute_data_grid_core(
                &input,
                cfg,
                cols,
                &mut work,
                &mut persist,
                painter,
                &mut hooks,
                &mut cell_fn,
            );
            ctx.with_state_default(|s: &mut DataGridPersistState| *s = persist);
            if out.state_dirty {
                state_sig.set(work.clone());
            }
            if out.request_focus {
                ctx.request_focus();
            }
            if let Some(icon) = out.cursor {
                ctx.set_cursor(icon);
            }
            if out.request_repaint {
                ctx.request_repaint();
            }
            if out.selection_changed {
                let _ = sel_act.fire(ctx);
            }
            if out.sort_changed {
                let _ = sort_act.fire(ctx);
            }
            if out.activated_row.is_some() {
                let _ = act_act.fire(ctx);
            }
        });
        DataGridViewResponse {
            control,
            row_count,
            first_visible_row: out.first_visible_row,
            visible_row_count: out.visible_row_count,
            evaluated_cell_count: out.evaluated_cell_count,
            selected_row: work.selected_row(),
            selection_changed: out.selection_changed,
            activated_row: out.activated_row,
            sort: work.sort(),
            sort_changed: out.sort_changed,
            resized_column: out.resized_column,
            scroll_x_px: out.scroll_x_px,
            scroll_y_px: out.scroll_y_px,
        }
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 既定設定の `DataGridView` を配置するショートハンド。
    pub fn data_grid_view<'a, F>(
        &mut self,
        state: &'a Signal<DataGridState>,
        columns: &'a [DataGridColumn<'a>],
        row_count: usize,
        cell_fn: F,
    ) -> DataGridViewResponse
    where
        F: FnMut(usize, usize, &mut DataGridCellWriter<'_>),
    {
        DataGridView::new(state, columns, row_count).show(self, cell_fn)
    }
}
