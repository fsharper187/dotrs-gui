//! 折りたたみ部分木 O(1) スキップ・階層結線・キーボード操作対応の仮想スクロール `TreeView`。

use alloc::vec::Vec;
use dotrs_gui_pal::KeyMod;

use crate::color::ColorBgra8;
use crate::reactive::{AsyncAction, Signal, Trigger};
use crate::resources::FontSlotId;
use crate::ui::context::{ControlCtx, Ui};
use crate::ui::painter::Painter;
use crate::ui::types::{ControlResponse, IntoControlKey, Sense, SizeSpec, UiCmd};
use crate::widgets::label::{LabelAlignH, RawControlKey, fnv1a_64_tagged, render_text_in_rect};
use crate::widgets::tree_view_core::{
    TreeCoreConfig, TreeCoreInput, TreeCoreOutcome, TreePaintHooks, TreePersistState,
    resolve_events, run_tree_view_core,
};
use crate::widgets::tree_view_walk::{FlatAd, SliceAd};

const STABLE_KEY_MASK: u64 = !(1u64 << 63);

macro_rules! opt_setters {
    () => {
        pub const fn enabled(mut self, enabled: bool) -> Self {
            self.enabled = enabled;
            self
        }
        pub const fn badge(mut self, badge: &'a str) -> Self {
            self.badge = Some(badge);
            self
        }
        pub const fn fg_color(mut self, color: ColorBgra8) -> Self {
            self.fg_override = Some(color);
            self
        }
    };
}

/// 再帰スライス型の `TreeView` ノード。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeNode<'a, Id> {
    pub id: Id,
    pub label: &'a str,
    pub children: &'a [TreeNode<'a, Id>],
    pub is_branch: bool,
    pub enabled: bool,
    pub badge: Option<&'a str>,
    pub fg_override: Option<ColorBgra8>,
}

impl<'a, Id> TreeNode<'a, Id> {
    pub const fn leaf(id: Id, label: &'a str) -> Self {
        Self {
            id,
            label,
            children: &[],
            is_branch: false,
            enabled: true,
            badge: None,
            fg_override: None,
        }
    }
    pub const fn branch(id: Id, label: &'a str, children: &'a [TreeNode<'a, Id>]) -> Self {
        Self {
            id,
            label,
            children,
            is_branch: true,
            enabled: true,
            badge: None,
            fg_override: None,
        }
    }
    opt_setters!();
    pub const fn force_branch(mut self, is_branch: bool) -> Self {
        self.is_branch = is_branch;
        self
    }
    pub(crate) const fn is_br(&self) -> bool {
        self.is_branch || !self.children.is_empty()
    }
}

/// 事前平坦化（前順）型の `TreeView` ノード。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlatTreeNode<'a, Id> {
    pub id: Id,
    pub parent_id: Option<Id>,
    pub label: &'a str,
    pub depth: u16,
    pub has_children: bool,
    pub enabled: bool,
    pub badge: Option<&'a str>,
    pub fg_override: Option<ColorBgra8>,
}

impl<'a, Id> FlatTreeNode<'a, Id> {
    pub const fn new(id: Id, depth: u16, label: &'a str) -> Self {
        Self {
            id,
            parent_id: None,
            label,
            depth,
            has_children: false,
            enabled: true,
            badge: None,
            fg_override: None,
        }
    }
    pub fn parent(mut self, parent_id: Id) -> Self {
        self.parent_id = Some(parent_id);
        self
    }
    pub const fn has_children(mut self, has_children: bool) -> Self {
        self.has_children = has_children;
        self
    }
    opt_setters!();
}

/// `TreeView` の選択・展開・スクロール位置を保持する状態。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeState<Id> {
    selected: Option<Id>,
    expanded: Vec<Id>,
    scroll_offset_px: i32,
}

impl<Id> Default for TreeState<Id> {
    fn default() -> Self {
        Self::new()
    }
}

impl<Id> TreeState<Id> {
    pub const fn new() -> Self {
        Self {
            selected: None,
            expanded: Vec::new(),
            scroll_offset_px: 0,
        }
    }
    pub fn with_expanded(expanded: Vec<Id>) -> Self
    where
        Id: PartialEq,
    {
        let mut unique = Vec::with_capacity(expanded.len());
        for id in expanded {
            if !unique.iter().any(|x| x == &id) {
                unique.push(id);
            }
        }
        Self {
            selected: None,
            expanded: unique,
            scroll_offset_px: 0,
        }
    }
    pub fn selected(&self) -> Option<&Id> {
        self.selected.as_ref()
    }
    pub fn select(&mut self, next: Option<Id>) -> bool
    where
        Id: PartialEq,
    {
        if self.selected == next {
            return false;
        }
        self.selected = next;
        true
    }
    pub fn is_expanded(&self, id: &Id) -> bool
    where
        Id: PartialEq,
    {
        self.expanded.iter().any(|x| x == id)
    }
    pub fn set_expanded(&mut self, id: Id, expanded: bool) -> bool
    where
        Id: PartialEq,
    {
        match (self.expanded.iter().position(|x| x == &id), expanded) {
            (Some(_), true) | (None, false) => false,
            (None, true) => {
                self.expanded.push(id);
                true
            }
            (Some(p), false) => {
                let _ = self.expanded.swap_remove(p);
                true
            }
        }
    }
    pub fn toggle_expanded(&mut self, id: Id) -> bool
    where
        Id: PartialEq,
    {
        let next = !self.is_expanded(&id);
        let _ = self.set_expanded(id, next);
        next
    }
    pub fn collapse_all(&mut self) {
        self.expanded.clear();
    }
    pub fn expanded_count(&self) -> usize {
        self.expanded.len()
    }
    pub const fn scroll_offset_px(&self) -> i32 {
        self.scroll_offset_px
    }
    pub fn set_scroll_offset_px(&mut self, offset_px: i32) {
        self.scroll_offset_px = offset_px.max(0);
    }
}

/// `TreeView::show` の 1 フレーム応答。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeViewResponse<Id> {
    pub control: ControlResponse,
    pub selected: Option<Id>,
    pub selection_changed: bool,
    pub toggled_node: Option<(Id, bool)>,
    pub activated_node: Option<Id>,
    pub total_visible_nodes: usize,
    pub first_visible_row: usize,
    pub visible_rendered_count: usize,
    pub scroll_offset_px: i32,
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeNoAction;

#[doc(hidden)]
pub trait TreeUiAction<C: UiCmd> {
    fn is_disabled(&self) -> bool {
        false
    }
    fn fire(self, ctx: &mut ControlCtx<'_, C>) -> bool;
}
impl<C: UiCmd> TreeUiAction<C> for TreeNoAction {
    fn fire(self, _ctx: &mut ControlCtx<'_, C>) -> bool {
        false
    }
}
macro_rules! impl_tv_act {
    ($c:ident; $ty:ty) => {
        impl<$c: UiCmd> TreeUiAction<$c> for $ty {
            fn fire(self, ctx: &mut ControlCtx<'_, $c>) -> bool {
                ctx.trigger(self)
            }
        }
    };
}
impl_tv_act!(C; C);
impl_tv_act!(C; &Trigger);
impl<C: UiCmd> TreeUiAction<C> for &AsyncAction {
    fn is_disabled(&self) -> bool {
        self.is_running()
    }
    fn fire(self, ctx: &mut ControlCtx<'_, C>) -> bool {
        ctx.trigger(self)
    }
}

enum TreeInputData<'a, Id> {
    Recursive(&'a [TreeNode<'a, Id>]),
    Flat(&'a [FlatTreeNode<'a, Id>]),
}

#[derive(Clone, Copy)]
struct TreeCfg {
    row_h: u32,
    indent: u32,
    guides: bool,
    dbl_toggle: bool,
    enabled: bool,
    font: FontSlotId,
    ppem: u16,
    size: SizeSpec,
    key: Option<RawControlKey>,
}

const DEF_CFG: TreeCfg = TreeCfg {
    row_h: 24,
    indent: 16,
    guides: true,
    dbl_toggle: true,
    enabled: true,
    font: FontSlotId::TIER0,
    ppem: 0,
    size: SizeSpec::FILL,
    key: None,
};

/// 仮想スクロール・階層結線・キーボード操作対応の階層ツリーコントロール。
pub struct TreeView<'a, Id, SelA = TreeNoAction, ActA = TreeNoAction> {
    state: &'a Signal<TreeState<Id>>,
    data: TreeInputData<'a, Id>,
    cfg: TreeCfg,
    on_select: SelA,
    on_activate: ActA,
}

macro_rules! tv_set {
    ($name:ident($arg:ident: $ty:ty) => $field:ident) => {
        pub const fn $name(mut self, $arg: $ty) -> Self {
            self.cfg.$field = $arg;
            self
        }
    };
}

impl<'a, Id> TreeView<'a, Id, TreeNoAction, TreeNoAction> {
    pub const fn new(state: &'a Signal<TreeState<Id>>, roots: &'a [TreeNode<'a, Id>]) -> Self {
        Self {
            state,
            data: TreeInputData::Recursive(roots),
            cfg: DEF_CFG,
            on_select: TreeNoAction,
            on_activate: TreeNoAction,
        }
    }
    pub const fn from_flat(
        state: &'a Signal<TreeState<Id>>,
        flat_nodes: &'a [FlatTreeNode<'a, Id>],
    ) -> Self {
        Self {
            state,
            data: TreeInputData::Flat(flat_nodes),
            cfg: DEF_CFG,
            on_select: TreeNoAction,
            on_activate: TreeNoAction,
        }
    }
}

impl<'a, Id, SelA, ActA> TreeView<'a, Id, SelA, ActA> {
    tv_set!(row_height(row_height: u32) => row_h);
    tv_set!(indent_px(indent: u32) => indent);
    tv_set!(show_guide_lines(show: bool) => guides);
    tv_set!(toggle_on_double_click(toggle: bool) => dbl_toggle);
    tv_set!(enabled(enabled: bool) => enabled);
    tv_set!(font(font_slot: FontSlotId) => font);
    tv_set!(ppem(ppem_px: u16) => ppem);
    tv_set!(size(size: SizeSpec) => size);

    pub fn key<K: IntoControlKey>(mut self, key: K) -> Self {
        let (raw, stable) = key.into_control_key();
        self.cfg.key = Some(RawControlKey(raw, stable));
        self
    }
    pub fn on_select<NextA>(self, action: NextA) -> TreeView<'a, Id, NextA, ActA> {
        TreeView {
            state: self.state,
            data: self.data,
            cfg: self.cfg,
            on_select: action,
            on_activate: self.on_activate,
        }
    }
    pub fn on_activate<NextA>(self, action: NextA) -> TreeView<'a, Id, SelA, NextA> {
        TreeView {
            state: self.state,
            data: self.data,
            cfg: self.cfg,
            on_select: self.on_select,
            on_activate: action,
        }
    }
    pub fn show<C: UiCmd>(self, ui: &mut Ui<C>) -> TreeViewResponse<Id>
    where
        Id: Clone + PartialEq + Send + Sync + 'static,
        SelA: TreeUiAction<C>,
        ActA: TreeUiAction<C>,
    {
        let tc = self.cfg;
        let key = match tc.key {
            Some(k) => k,
            None => RawControlKey(
                fnv1a_64_tagged(b"DG:TREE", &self.state.id().raw().to_le_bytes()) & STABLE_KEY_MASK,
                true,
            ),
        };
        let act_en = !self.on_select.is_disabled() && !self.on_activate.is_disabled();
        let sense = Sense::HOVER | Sense::CLICK | Sense::DRAG | Sense::SCROLL | Sense::KEY_FOCUS;
        let mut work = self.state.get();
        let init_sc = work.scroll_offset_px();
        let (mut out, mut toggled, mut activated) = (TreeCoreOutcome::default(), None, None);
        let (sel_act, act_act, state_sig, data) =
            (self.on_select, self.on_activate, self.state, self.data);
        let control = ui.control_enabled(key, tc.size, sense, tc.enabled && act_en, |c, p| {
            let eff = !c.is_disabled();
            let mut keys = Vec::new();
            if eff && c.has_focus() {
                c.for_each_key_down(|k, m| {
                    if !m.contains(KeyMod::CTRL) && !m.contains(KeyMod::ALT) {
                        keys.push(k);
                    }
                });
            }
            let cfg = TreeCoreConfig {
                rect: c.rect(),
                dpi_scale_q8_8: c.dpi_scale_q8_8(),
                theme: *c.theme(),
                line_height_px: c.font_cell_metrics(tc.font, tc.ppem).line_height_px,
                row_height_logical: tc.row_h,
                indent_logical: tc.indent,
                show_guide_lines: tc.guides,
                toggle_on_double_click: tc.dbl_toggle,
                effective_enabled: eff,
                initial_scroll_px: init_sc,
            };
            let input = TreeCoreInput {
                has_focus: c.has_focus(),
                is_hovered: c.is_hovered(),
                is_active: c.is_active(),
                clicked: c.clicked(),
                double_clicked: c.double_clicked(),
                pointer_pressed: c.pointer_pressed(),
                drag_released: c.drag_released(),
                pointer_pos_px: c.pointer_pos_px(),
                press_pos_px: c.pointer_press_pos_px(),
                scroll_delta_px: c.scroll_delta_px(),
                keys: &keys,
            };
            let mut persist = c.with_state_default(|s: &mut TreePersistState| *s);
            let mw = |t: &str| c.measure_text_px(tc.font, tc.ppem, t).0;
            let mut dt = |pt: &mut Painter<'_>, r, t: &str, col| {
                render_text_in_rect(c, pt, r, tc.font, tc.ppem, t, col, LabelAlignH::Left, false);
            };
            let mut hooks = TreePaintHooks {
                measure_width_px: &mw,
                draw_text: &mut dt,
            };
            let (mut dirty, tog, act) = match data {
                TreeInputData::Recursive(roots) => {
                    let mut ad = SliceAd {
                        roots,
                        state: &mut work,
                        tokens: Vec::new(),
                        dirty: false,
                    };
                    out = run_tree_view_core(&cfg, &input, &mut persist, &mut ad, p, &mut hooks);
                    resolve_events(ad.dirty, &ad.tokens, &out)
                }
                TreeInputData::Flat(nodes) => {
                    let mut ad = FlatAd {
                        nodes,
                        state: &mut work,
                        tokens: Vec::new(),
                        dirty: false,
                    };
                    out = run_tree_view_core(&cfg, &input, &mut persist, &mut ad, p, &mut hooks);
                    resolve_events(ad.dirty, &ad.tokens, &out)
                }
            };
            (toggled, activated) = (tog, act);
            c.with_state_default(|s: &mut TreePersistState| *s = persist);
            if out.request_focus {
                c.request_focus();
            }
            if let Some(cur) = out.cursor {
                c.set_cursor(cur);
            }
            if out.scroll_offset_px != init_sc {
                work.set_scroll_offset_px(out.scroll_offset_px);
                dirty = true;
            }
            if dirty {
                state_sig.set(work.clone());
                c.request_repaint();
            } else if out.request_repaint {
                c.request_repaint();
            }
            if out.selection_changed {
                let _ = sel_act.fire(c);
            }
            if activated.is_some() {
                let _ = act_act.fire(c);
            }
        });
        TreeViewResponse {
            control,
            selected: work.selected().cloned(),
            selection_changed: out.selection_changed,
            toggled_node: toggled,
            activated_node: activated,
            total_visible_nodes: out.total_visible_nodes,
            first_visible_row: out.first_visible_row,
            visible_rendered_count: out.visible_rendered_count,
            scroll_offset_px: out.scroll_offset_px,
        }
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 再帰スライスから既定設定の `TreeView` を描画するショートハンド。
    pub fn tree_view<Id>(
        &mut self,
        state: &Signal<TreeState<Id>>,
        roots: &[TreeNode<'_, Id>],
    ) -> TreeViewResponse<Id>
    where
        Id: Clone + PartialEq + Send + Sync + 'static,
    {
        TreeView::new(state, roots).show(self)
    }
}
