//! カテゴリ開閉・2 列スプリッタ・仮想カリング・6 種インライン編集を備えた `PropertyGrid` コア。

use alloc::string::String;
use alloc::vec::Vec;

use crate::color::{PointPx, RectPx};
use crate::ui::painter::Painter;
use crate::ui::theme::Theme;
use crate::ui::types::rect_contains_point;
use crate::widgets::color_picker_core::Rgba8Straight;
use crate::widgets::property_grid::{commit_inline_edit, handle_row_click, step_value_dir};
#[allow(unused_imports)]
pub use crate::widgets::property_grid_paint::format_fixed_point_i64;
use crate::widgets::property_grid_paint::{
    FlatRow, GridGeom, GridStepOut, compute_geom, flatten_rows, is_on_splitter, paint_grid,
    row_index_at, swatch_rect, val_rect_for,
};

pub(super) fn norm_range(v: i64, a: i64, b: i64, step: i64) -> (i64, i64, i64, i64) {
    let (lo, hi, st) = (a.min(b), a.max(b), step.saturating_abs().max(1));
    (v.clamp(lo, hi), lo, hi, st)
}

pub(super) fn mk_chg(entry_index: usize, id: u32, value: PropertyValue) -> Option<PropertyChange> {
    Some(PropertyChange {
        entry_index,
        id,
        value,
    })
}

/// `PropertyGrid` が扱う標準 6 種のプロパティ値。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PropertyValue {
    Bool(bool),
    Int {
        value: i64,
        min: i64,
        max: i64,
        step: i64,
    },
    FixedPoint {
        raw_value: i64,
        decimals: u8,
        min_raw: i64,
        max_raw: i64,
        step_raw: i64,
    },
    Text(String),
    Choice {
        selected: usize,
        options: Vec<String>,
    },
    Color(Rgba8Straight),
}

impl PropertyValue {
    pub const fn as_bool(&self) -> Option<bool> {
        match *self {
            Self::Bool(v) => Some(v),
            _ => None,
        }
    }
    pub const fn as_int(&self) -> Option<i64> {
        match *self {
            Self::Int { value, .. } => Some(value),
            _ => None,
        }
    }
    pub const fn as_fixed_raw(&self) -> Option<(i64, u8)> {
        match *self {
            Self::FixedPoint {
                raw_value,
                decimals,
                ..
            } => Some((raw_value, decimals)),
            _ => None,
        }
    }
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s.as_str()),
            _ => None,
        }
    }
    pub const fn as_choice_index(&self) -> Option<usize> {
        match *self {
            Self::Choice { selected, .. } => Some(selected),
            _ => None,
        }
    }
    pub const fn as_color(&self) -> Option<Rgba8Straight> {
        match *self {
            Self::Color(c) => Some(c),
            _ => None,
        }
    }
}

/// `PropertyGrid` 内の 1 プロパティ項目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PropertyEntry {
    pub id: u32,
    pub category: String,
    pub name: String,
    pub value: PropertyValue,
    pub read_only: bool,
}

impl PropertyEntry {
    fn make(id: u32, cat: &str, name: &str, value: PropertyValue) -> Self {
        Self {
            id,
            category: String::from(cat),
            name: String::from(name),
            value,
            read_only: false,
        }
    }
    pub fn bool(id: u32, cat: &str, name: &str, val: bool) -> Self {
        Self::make(id, cat, name, PropertyValue::Bool(val))
    }
    pub fn int(id: u32, cat: &str, name: &str, val: i64, min: i64, max: i64, step: i64) -> Self {
        let (v, lo, hi, st) = norm_range(val, min, max, step);
        Self::make(
            id,
            cat,
            name,
            PropertyValue::Int {
                value: v,
                min: lo,
                max: hi,
                step: st,
            },
        )
    }
    #[allow(clippy::too_many_arguments)]
    pub fn fixed_point(
        id: u32,
        cat: &str,
        name: &str,
        raw: i64,
        decimals: u8,
        min_raw: i64,
        max_raw: i64,
        step_raw: i64,
    ) -> Self {
        let (v, lo, hi, st) = norm_range(raw, min_raw, max_raw, step_raw);
        let pv = PropertyValue::FixedPoint {
            raw_value: v,
            decimals: decimals.min(9),
            min_raw: lo,
            max_raw: hi,
            step_raw: st,
        };
        Self::make(id, cat, name, pv)
    }
    pub fn text(id: u32, cat: &str, name: &str, text: &str) -> Self {
        Self::make(id, cat, name, PropertyValue::Text(String::from(text)))
    }
    pub fn choice(id: u32, cat: &str, name: &str, selected: usize, options: &[&str]) -> Self {
        let sel = if options.is_empty() {
            0
        } else {
            selected.min(options.len().saturating_sub(1))
        };
        let opts = options.iter().map(|s| String::from(*s)).collect();
        Self::make(
            id,
            cat,
            name,
            PropertyValue::Choice {
                selected: sel,
                options: opts,
            },
        )
    }
    pub fn color(id: u32, cat: &str, name: &str, rgba: Rgba8Straight) -> Self {
        Self::make(id, cat, name, PropertyValue::Color(rgba))
    }
    pub const fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }
}

/// プロパティ値変更時の通知ペイロード。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PropertyChange {
    pub entry_index: usize,
    pub id: u32,
    pub value: PropertyValue,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct InlineEditState {
    pub(super) entry_index: usize,
    pub(super) entry_id: u32,
    pub(super) category: String,
    pub(super) is_color_hex: bool,
    pub(super) buffer: String,
}

/// `PropertyGrid` の開閉・列幅・スクロール・選択・インライン編集状態。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PropertyGridState {
    collapsed_categories: Vec<String>,
    name_column_width_px: u32,
    scroll_y_px: i32,
    pub(super) selected_entry_idx: Option<usize>,
    splitter_dragging: bool,
    scrollbar_drag_anchor: Option<(i32, i32)>,
    pub(super) active_inline_edit: Option<InlineEditState>,
}

impl Default for PropertyGridState {
    fn default() -> Self {
        Self::new()
    }
}

impl PropertyGridState {
    pub fn new() -> Self {
        Self::with_name_column_width(148)
    }
    pub fn with_name_column_width(width_px: u32) -> Self {
        Self {
            collapsed_categories: Vec::new(),
            name_column_width_px: width_px.max(48),
            scroll_y_px: 0,
            selected_entry_idx: None,
            splitter_dragging: false,
            scrollbar_drag_anchor: None,
            active_inline_edit: None,
        }
    }
    pub const fn name_column_width_px(&self) -> u32 {
        self.name_column_width_px
    }
    pub const fn scroll_y_px(&self) -> i32 {
        self.scroll_y_px
    }
    pub const fn selected_entry_index(&self) -> Option<usize> {
        self.selected_entry_idx
    }
    pub fn set_name_column_width_px(&mut self, w: u32) {
        self.name_column_width_px = w.max(48);
    }
    pub fn set_scroll_y_px(&mut self, y: i32) {
        self.scroll_y_px = y.max(0);
    }
    pub fn is_category_collapsed(&self, category: &str) -> bool {
        self.collapsed_categories.iter().any(|c| c == category)
    }
    pub fn set_category_collapsed(&mut self, category: &str, collapsed: bool) {
        if !collapsed {
            self.collapsed_categories.retain(|c| c != category);
            return;
        }
        if !self.is_category_collapsed(category) {
            self.collapsed_categories.push(String::from(category));
        }
        if self
            .active_inline_edit
            .as_ref()
            .is_some_and(|e| e.category == category)
        {
            self.active_inline_edit = None;
        }
    }
    pub fn toggle_category(&mut self, category: &str) -> bool {
        let next = !self.is_category_collapsed(category);
        self.set_category_collapsed(category, next);
        next
    }
}

pub(crate) struct PropGridInput<'a> {
    pub(crate) rect: RectPx,
    pub(crate) row_h: i32,
    pub(crate) min_c: u32,
    pub(crate) theme: Theme,
    pub(crate) scroll_dy: i32,
    pub(crate) ptr: Option<PointPx>,
    pub(crate) press: Option<PointPx>,
    pub(crate) texts: &'a [char],
    /// bit0=eff,1=foc,2=hov,3=act,4=clk,5=ds,6=dr,7=bs,8=ent,9=esc,10=sp,11=lt,12=rt
    pub(crate) flags: u16,
}

impl PropGridInput<'_> {
    #[inline]
    pub(crate) const fn f(&self, bit: u16) -> bool {
        (self.flags & (1 << bit)) != 0
    }
}

pub(crate) fn step_and_paint_property_grid(
    inp: &PropGridInput<'_>,
    p: &mut Painter<'_>,
    st: &mut PropertyGridState,
    entries: &[PropertyEntry],
) -> GridStepOut {
    let mut out = GridStepOut::default();
    let rows = flatten_rows(entries, st);
    let g = compute_geom(inp.rect, inp.row_h, inp.min_c, rows.len(), st);
    let cs = st.scroll_y_px.clamp(0, g.max_scroll_y);
    if cs != st.scroll_y_px {
        (st.scroll_y_px, out.state_dirty) = (cs, true);
    }
    let eff = inp.f(0);
    if let Some(ref e) = st.active_inline_edit {
        let valid = entries.get(e.entry_index).is_some_and(|x| {
            x.id == e.entry_id && !x.read_only && !st.is_category_collapsed(&x.category)
        });
        if !eff || !valid {
            (st.active_inline_edit, out.state_dirty) = (None, true);
        }
    }
    if eff {
        if inp.scroll_dy != 0 && g.max_scroll_y > 0 {
            let ns = st
                .scroll_y_px
                .saturating_add(inp.scroll_dy)
                .clamp(0, g.max_scroll_y);
            if ns != st.scroll_y_px {
                (st.scroll_y_px, out.state_dirty, out.req_repaint) = (ns, true, true);
            }
        }
        handle_pointer_and_keys(inp, st, entries, &rows, &g, &mut out);
    } else if st.splitter_dragging || st.scrollbar_drag_anchor.is_some() {
        (
            st.splitter_dragging,
            st.scrollbar_drag_anchor,
            out.state_dirty,
        ) = (false, None, true);
    }
    let rows2 = if out.toggled_category.is_some() {
        flatten_rows(entries, st)
    } else {
        rows
    };
    out.total_visible_rows = rows2.len();
    let g2 = compute_geom(inp.rect, inp.row_h, inp.min_c, rows2.len(), st);
    let hot = st.splitter_dragging
        || (eff && inp.f(2) && is_on_splitter(inp.ptr, &rows2, &g2, st.scroll_y_px));
    out.visible_rendered_rows = paint_grid(
        p,
        &inp.theme,
        inp.rect,
        inp.f(1),
        &g2,
        &rows2,
        entries,
        st,
        eff,
        hot,
    );
    out
}

fn handle_pointer_and_keys(
    inp: &PropGridInput<'_>,
    st: &mut PropertyGridState,
    entries: &[PropertyEntry],
    rows: &[FlatRow<'_>],
    g: &GridGeom,
    out: &mut GridStepOut,
) {
    let (ptr, press) = (inp.ptr, inp.press);
    if inp.f(5)
        && let Some(pp) = press
    {
        if let Some(sbr) = g.sb_rect
            && rect_contains_point(sbr, pp)
        {
            let ay = if g.thumb_rect.is_some_and(|tr| rect_contains_point(tr, pp)) {
                st.scroll_y_px
            } else {
                let th_h = g.thumb_rect.map_or(16, |t| t.height as i64);
                let rel =
                    (i64::from(pp.y) - i64::from(sbr.y) - th_h / 2).clamp(0, g.thumb_travel.max(0));
                let ns = if g.thumb_travel > 0 {
                    (rel.saturating_mul(g.max_scroll_y as i64) / g.thumb_travel) as i32
                } else {
                    0
                };
                st.scroll_y_px = ns.clamp(0, g.max_scroll_y);
                (out.state_dirty, out.req_repaint) = (true, true);
                st.scroll_y_px
            };
            (st.scrollbar_drag_anchor, out.state_dirty, out.req_focus) =
                (Some((pp.y, ay)), true, true);
        } else if is_on_splitter(Some(pp), rows, g, st.scroll_y_px) {
            (st.splitter_dragging, out.state_dirty, out.req_focus) = (true, true, true);
        }
    }
    if inp.f(3)
        && let Some(pt) = ptr
    {
        if let Some((sy, ss)) = st.scrollbar_drag_anchor
            && g.thumb_travel > 0
            && g.max_scroll_y > 0
        {
            let ds = (i64::from(pt.y) - i64::from(sy)).saturating_mul(g.max_scroll_y as i64)
                / g.thumb_travel;
            let ns = (i64::from(ss) + ds).clamp(0, g.max_scroll_y as i64) as i32;
            if ns != st.scroll_y_px {
                (st.scroll_y_px, out.state_dirty, out.req_repaint) = (ns, true, true);
            }
        } else if st.splitter_dragging {
            let nw = (i64::from(pt.x) - i64::from(g.inner.x)).clamp(g.min_w as i64, g.max_w as i64)
                as u32;
            if nw != st.name_column_width_px {
                st.name_column_width_px = nw;
                out.splitter_resized = Some(nw);
                (out.state_dirty, out.req_repaint) = (true, true);
            }
        }
    }
    if (inp.f(6) || !inp.f(3)) && (st.splitter_dragging || st.scrollbar_drag_anchor.is_some()) {
        (
            st.splitter_dragging,
            st.scrollbar_drag_anchor,
            out.state_dirty,
        ) = (false, None, true);
    }
    out.resize_cursor =
        st.splitter_dragging || (inp.f(2) && is_on_splitter(ptr, rows, g, st.scroll_y_px));
    if st.active_inline_edit.is_some() && !inp.f(1) && !inp.f(4) {
        (st.active_inline_edit, out.state_dirty) = (None, true);
    }
    if inp.f(4)
        && let Some(pp) = press
        && rect_contains_point(g.inner, pp)
        && !g.sb_rect.is_some_and(|s| rect_contains_point(s, pp))
        && !is_on_splitter(Some(pp), rows, g, st.scroll_y_px)
    {
        out.req_focus = true;
        let ridx = row_index_at(g, pp.y, st.scroll_y_px);
        let same_edit = st.active_inline_edit.as_ref().is_some_and(|ed| {
            let in_cell = matches!(rows.get(ridx), Some(FlatRow::Property { entry_index }) if *entry_index == ed.entry_index && pp.x > g.split_x);
            let on_sw = ed.is_color_hex
                && rect_contains_point(swatch_rect(val_rect_for(g, ridx, st.scroll_y_px), g.row_h), pp);
            in_cell && !on_sw
        });
        if !same_edit {
            if st.active_inline_edit.is_some() {
                if let Some(chg) = commit_inline_edit(st, entries) {
                    out.change = Some(chg);
                }
                out.state_dirty = true;
            }
            handle_row_click(st, entries, rows, g, ridx, pp, out);
        }
        out.req_repaint = true;
    }
    if inp.f(1) {
        handle_keys(inp, st, entries, out);
    }
}

fn handle_keys(
    inp: &PropGridInput<'_>,
    st: &mut PropertyGridState,
    entries: &[PropertyEntry],
    out: &mut GridStepOut,
) {
    if let Some(ref mut edit) = st.active_inline_edit {
        let mut rep = false;
        for &ch in inp.texts {
            let ok = if edit.is_color_hex {
                (ch == '#' || ch.is_ascii_hexdigit()) && edit.buffer.len() < 9
            } else {
                !ch.is_control()
            };
            if ok {
                edit.buffer.push(ch);
                rep = true;
            }
        }
        if inp.f(7) && edit.buffer.pop().is_some() {
            rep = true;
        }
        if inp.f(8) {
            if let Some(chg) = commit_inline_edit(st, entries) {
                out.change = Some(chg);
            }
            (out.state_dirty, out.req_repaint) = (true, true);
        } else if inp.f(9) {
            (st.active_inline_edit, out.state_dirty, out.req_repaint) = (None, true, true);
        } else if rep {
            (out.state_dirty, out.req_repaint) = (true, true);
        }
        return;
    }
    let Some(eidx) = st.selected_entry_idx else {
        return;
    };
    let Some(entry) = entries.get(eidx).filter(|e| !e.read_only) else {
        return;
    };
    let (sp, lt, rt) = (inp.f(10), inp.f(11), inp.f(12));
    let next = match &entry.value {
        PropertyValue::Bool(v) if sp => Some(PropertyValue::Bool(!*v)),
        PropertyValue::Choice { .. } if sp || rt => step_value_dir(&entry.value, 1),
        PropertyValue::Int { .. } | PropertyValue::FixedPoint { .. } if rt => {
            step_value_dir(&entry.value, 1)
        }
        PropertyValue::Int { .. }
        | PropertyValue::FixedPoint { .. }
        | PropertyValue::Choice { .. }
            if lt =>
        {
            step_value_dir(&entry.value, -1)
        }
        _ => None,
    };
    if let Some(nv) = next {
        out.change = mk_chg(eidx, entry.id, nv);
        out.req_repaint = true;
    }
}
