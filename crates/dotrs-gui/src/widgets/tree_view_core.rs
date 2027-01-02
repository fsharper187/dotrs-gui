//! `TreeView` 向けの非ジェネリック仮想スクロール・入力・キーボード操作コア。

use alloc::vec::Vec;
use dotrs_gui_pal::{CursorIcon, KeyCode};

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::ui::painter::Painter;
use crate::ui::theme::Theme;
use crate::ui::types::rect_contains_point;
use crate::widgets::tree_view::TreeState;
use crate::widgets::tree_view_paint::{Geom, draw_frame, ensure_visible, handle_sb, hit_row};

pub(crate) fn resolve_events<Id: Clone>(
    dirty: bool,
    tokens: &[Id],
    out: &TreeCoreOutcome,
) -> (bool, Option<(Id, bool)>, Option<Id>) {
    (
        dirty,
        out.toggled_token
            .and_then(|(t, e)| tokens.get(t).cloned().map(|id| (id, e))),
        out.activated_token.and_then(|t| tokens.get(t).cloned()),
    )
}

pub(crate) fn apply_sel<Id: Clone + PartialEq>(
    st: &mut TreeState<Id>,
    toks: &[Id],
    t: usize,
    d: &mut bool,
) -> bool {
    if let Some(id) = toks.get(t).cloned()
        && st.select(Some(id))
    {
        *d = true;
        true
    } else {
        false
    }
}

pub(crate) fn apply_tog<Id: Clone + PartialEq>(
    st: &mut TreeState<Id>,
    toks: &[Id],
    t: usize,
    d: &mut bool,
) -> Option<bool> {
    let id = toks.get(t).cloned()?;
    *d = true;
    Some(st.toggle_expanded(id))
}

/// 階層ツリーの最大走査・継続結線深さ（`u64` ビットマスクと一致）。
pub(crate) const MAX_TREE_DEPTH: usize = 64;

/// ビューポート内の可視 1 行を表す非ジェネリック描画メタデータ。
#[derive(Clone, Copy, Debug)]
pub(crate) struct VisibleTreeRow<'a> {
    pub(crate) row_index: usize,
    pub(crate) node_token: usize,
    pub(crate) depth: u16,
    pub(crate) is_branch: bool,
    pub(crate) is_expanded: bool,
    pub(crate) node_enabled: bool,
    pub(crate) has_next_sibling: bool,
    pub(crate) ancestor_mask: u64,
    pub(crate) label: &'a str,
    pub(crate) badge: Option<&'a str>,
    pub(crate) fg_override: Option<ColorBgra8>,
}

/// 全行 `Vec` を確保せずに走査から得るサマリ情報。
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TreeScanSummary {
    pub(crate) total_visible_nodes: usize,
    pub(crate) selected_row: Option<usize>,
    pub(crate) selected_token: Option<usize>,
    pub(crate) selected_is_branch: bool,
    pub(crate) selected_is_expanded: bool,
    pub(crate) selected_enabled: bool,
    pub(crate) selected_parent_row: Option<usize>,
    pub(crate) selected_first_child_row: Option<usize>,
    pub(crate) first_enabled_row: Option<usize>,
    pub(crate) last_enabled_row: Option<usize>,
}

/// 再帰ツリー・平坦化ツリーを統一的に扱う非ジェネリック仮想データソース。
pub(crate) trait TreeVirtualSource<'a> {
    fn scan_summary(&mut self, selected_row_hint: usize) -> TreeScanSummary;
    fn find_enabled_step(&mut self, from_row: usize, step: isize) -> Option<usize>;
    fn row_at(&mut self, target_row: usize) -> Option<VisibleTreeRow<'a>>;
    fn apply_select(&mut self, node_token: usize) -> bool;
    fn apply_toggle(&mut self, node_token: usize) -> Option<bool>;
    fn collect_visible_window(
        &mut self,
        start_row: usize,
        end_row: usize,
        out: &mut Vec<VisibleTreeRow<'a>>,
    );
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TreePersistState {
    pub(crate) dragging_scrollbar: bool,
    pub(crate) drag_grab_offset_px: i32,
    pub(crate) selected_row_hint: usize,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TreeCoreConfig {
    pub(crate) rect: RectPx,
    pub(crate) dpi_scale_q8_8: u16,
    pub(crate) theme: Theme,
    pub(crate) line_height_px: u16,
    pub(crate) row_height_logical: u32,
    pub(crate) indent_logical: u32,
    pub(crate) show_guide_lines: bool,
    pub(crate) toggle_on_double_click: bool,
    pub(crate) effective_enabled: bool,
    pub(crate) initial_scroll_px: i32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TreeCoreInput<'k> {
    pub(crate) has_focus: bool,
    pub(crate) is_hovered: bool,
    pub(crate) is_active: bool,
    pub(crate) clicked: bool,
    pub(crate) double_clicked: bool,
    pub(crate) pointer_pressed: bool,
    pub(crate) drag_released: bool,
    pub(crate) pointer_pos_px: Option<PointPx>,
    pub(crate) press_pos_px: Option<PointPx>,
    pub(crate) scroll_delta_px: PointPx,
    pub(crate) keys: &'k [KeyCode],
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TreeCoreOutcome {
    pub(crate) selection_changed: bool,
    pub(crate) toggled_token: Option<(usize, bool)>,
    pub(crate) activated_token: Option<usize>,
    pub(crate) total_visible_nodes: usize,
    pub(crate) first_visible_row: usize,
    pub(crate) visible_rendered_count: usize,
    pub(crate) scroll_offset_px: i32,
    pub(crate) request_focus: bool,
    pub(crate) request_repaint: bool,
    pub(crate) cursor: Option<CursorIcon>,
}

pub(crate) struct TreePaintHooks<'f> {
    pub(crate) measure_width_px: &'f dyn Fn(&str) -> u32,
    pub(crate) draw_text: &'f mut dyn FnMut(&mut Painter<'_>, RectPx, &str, ColorBgra8),
}

pub(crate) fn row_at_via<'a, S: TreeVirtualSource<'a> + ?Sized>(
    s: &mut S,
    r: usize,
) -> Option<VisibleTreeRow<'a>> {
    let mut out = Vec::with_capacity(1);
    s.collect_visible_window(r, r.saturating_add(1), &mut out);
    out.pop()
}

pub(crate) struct StepAcc {
    from: usize,
    step: isize,
    fwd_t: usize,
    pub(crate) bwd_t: usize,
    last_en: Option<usize>,
    pub(crate) bef: Option<usize>,
    pub(crate) aft: Option<usize>,
}

impl StepAcc {
    pub(crate) fn new(from: usize, step: isize) -> Self {
        let abs = step.unsigned_abs();
        Self {
            from,
            step,
            last_en: None,
            bef: None,
            aft: None,
            fwd_t: if step > 0 {
                from.saturating_add(abs)
            } else {
                0
            },
            bwd_t: if step < 0 {
                from.saturating_sub(abs)
            } else {
                0
            },
        }
    }

    pub(crate) fn node(&mut self, row: usize, en: bool) -> (bool, Option<usize>) {
        if self.step == 0 {
            return (
                row < self.from,
                if row == self.from && en {
                    Some(row)
                } else {
                    None
                },
            );
        }
        if self.step > 0 {
            if row > self.from && en {
                if row >= self.fwd_t {
                    return (false, Some(row));
                }
                self.last_en = Some(row);
            }
            (true, None)
        } else if row < self.from {
            if en && row <= self.bwd_t {
                self.bef = Some(row);
            } else if en && self.aft.is_none() {
                self.aft = Some(row);
            }
            (true, None)
        } else {
            (false, None)
        }
    }

    pub(crate) fn finish(self) -> Option<usize> {
        if self.step > 0 {
            self.last_en
        } else if self.step < 0 {
            match self.bef {
                Some(v) => Some(v),
                None => self.aft,
            }
        } else {
            None
        }
    }
}

/// 1 フレーム分の入力処理・即時状態再評価・可視行カリング描画を実行する。
pub(crate) fn run_tree_view_core<'a>(
    cfg: &TreeCoreConfig,
    inp: &TreeCoreInput<'_>,
    st: &mut TreePersistState,
    src: &mut dyn TreeVirtualSource<'a>,
    painter: &mut Painter<'_>,
    hooks: &mut TreePaintHooks<'_>,
) -> TreeCoreOutcome {
    let mut out = TreeCoreOutcome::default();
    if cfg.rect.is_empty() {
        st.dragging_scrollbar = false;
        out.scroll_offset_px = cfg.initial_scroll_px.max(0);
        return out;
    }
    let mut sum = src.scan_summary(st.selected_row_hint);
    let mut g = Geom::new(cfg, sum.total_visible_nodes);
    let mut msc = g.max_scroll(sum.total_visible_nodes);
    let mut sc = cfg.initial_scroll_px.clamp(0, msc);
    let mut was_sb = false;
    if !cfg.effective_enabled {
        st.dragging_scrollbar = false;
    } else {
        was_sb = handle_sb(
            inp,
            st,
            &g,
            g.thumb(sum.total_visible_nodes, sc),
            msc,
            &mut sc,
            &mut out,
        );
        if inp.scroll_delta_px.y != 0 && msc > 0 {
            let next = sc.saturating_add(inp.scroll_delta_px.y).clamp(0, msc);
            if next != sc {
                sc = next;
                out.request_repaint = true;
            }
        }
        if handle_ptr(
            cfg,
            inp,
            was_sb || st.dragging_scrollbar,
            &g,
            &sum,
            sc,
            src,
            &mut out,
        ) {
            sum = src.scan_summary(st.selected_row_hint);
            g = Geom::new(cfg, sum.total_visible_nodes);
            msc = g.max_scroll(sum.total_visible_nodes);
            sc = sc.clamp(0, msc);
        }
        if inp.has_focus && sum.total_visible_nodes > 0 && !inp.keys.is_empty() {
            handle_keys(inp.keys, &g, src, &mut sum, &mut msc, &mut sc, &mut out, st);
            g = Geom::new(cfg, sum.total_visible_nodes);
        }
    }
    st.selected_row_hint = match sum.selected_row {
        Some(r) => r,
        None => 0,
    };
    let hov = if cfg.effective_enabled
        && !st.dragging_scrollbar
        && !was_sb
        && inp.is_hovered
        && let Some(pos) = inp.pointer_pos_px
        && rect_contains_point(g.rows_vp, pos)
    {
        let r = hit_row(pos.y, g.inner.y, sc, g.row_h);
        (r < sum.total_visible_nodes).then_some(r)
    } else {
        None
    };
    if cfg.effective_enabled {
        let on_sb = inp
            .pointer_pos_px
            .is_some_and(|p| g.has_sb && rect_contains_point(g.sb, p));
        if st.dragging_scrollbar || (inp.is_hovered && on_sb) {
            out.cursor = Some(CursorIcon::Arrow);
        } else if let Some(hr) = hov
            && src.row_at(hr).is_some_and(|row| row.node_enabled)
        {
            out.cursor = Some(CursorIcon::Hand);
        }
    }
    let rh = g.row_h as i64;
    let first_vis = if rh > 0 {
        (sc.max(0) as i64 / rh) as usize
    } else {
        0
    };
    let end_vis = if rh > 0 && g.inner.height > 0 {
        let n = (sc.max(0) as i64)
            .saturating_add(g.inner.height as i64)
            .saturating_add(rh - 1);
        ((n / rh) as usize).min(sum.total_visible_nodes)
    } else {
        0
    };
    let mut vis = Vec::with_capacity(end_vis.saturating_sub(first_vis).min(64));
    if first_vis < end_vis {
        src.collect_visible_window(first_vis, end_vis, &mut vis);
    }
    draw_frame(cfg, inp, &g, &sum, hov, sc, st, &vis, painter, hooks);
    out.total_visible_nodes = sum.total_visible_nodes;
    out.first_visible_row = first_vis.min(sum.total_visible_nodes);
    out.visible_rendered_count = vis.len();
    out.scroll_offset_px = sc;
    out
}

#[allow(clippy::too_many_arguments)]
fn handle_ptr<'a>(
    cfg: &TreeCoreConfig,
    inp: &TreeCoreInput<'_>,
    skip: bool,
    g: &Geom,
    sum: &TreeScanSummary,
    sc: i32,
    src: &mut dyn TreeVirtualSource<'a>,
    out: &mut TreeCoreOutcome,
) -> bool {
    if skip || sum.total_visible_nodes == 0 || (!inp.clicked && !inp.double_clicked) {
        return false;
    }
    let Some(pos) = inp.pointer_pos_px.or(inp.press_pos_px) else {
        return false;
    };
    if !rect_contains_point(g.rows_vp, pos) {
        return false;
    }
    let r = hit_row(pos.y, g.inner.y, sc, g.row_h);
    let Some(row) = (r < sum.total_visible_nodes)
        .then(|| src.row_at(r))
        .flatten()
    else {
        return false;
    };
    if !row.node_enabled {
        return false;
    }
    let nx = g.node_x(row.depth);
    let on_chev = row.is_branch && pos.x >= nx && pos.x < nx.saturating_add(g.indent_w);
    out.request_focus = true;
    let (mut dirty, mut toggled) = (false, false);
    if inp.clicked {
        if on_chev {
            if let Some(exp) = src.apply_toggle(row.node_token) {
                out.toggled_token = Some((row.node_token, exp));
                out.request_repaint = true;
                (dirty, toggled) = (true, true);
            }
        } else if src.apply_select(row.node_token) {
            out.selection_changed = true;
            out.request_repaint = true;
            dirty = true;
        }
    }
    if inp.double_clicked && !on_chev {
        out.activated_token = Some(row.node_token);
        out.request_repaint = true;
        if cfg.toggle_on_double_click
            && row.is_branch
            && !toggled
            && let Some(exp) = src.apply_toggle(row.node_token)
        {
            out.toggled_token = Some((row.node_token, exp));
            dirty = true;
        }
    }
    dirty
}

#[allow(clippy::too_many_arguments)]
fn handle_keys<'a>(
    keys: &[KeyCode],
    g: &Geom,
    src: &mut dyn TreeVirtualSource<'a>,
    sum: &mut TreeScanSummary,
    msc: &mut i32,
    sc: &mut i32,
    out: &mut TreeCoreOutcome,
    st: &mut TreePersistState,
) {
    let page = ((g.inner.height as i32) / g.row_h.max(1)).max(1) as isize;
    for &key in keys {
        let (mut target, mut toggle) = (None, None);
        match key {
            KeyCode::Down => target = step_or_edge(src, sum, 1, true),
            KeyCode::Up => target = step_or_edge(src, sum, -1, false),
            KeyCode::PageDown => target = step_or_edge(src, sum, page, true),
            KeyCode::PageUp => target = step_or_edge(src, sum, -page, false),
            KeyCode::Home => target = sum.first_enabled_row,
            KeyCode::End => target = sum.last_enabled_row,
            KeyCode::Right if sum.selected_enabled && sum.selected_is_branch => {
                if !sum.selected_is_expanded {
                    toggle = sum.selected_token;
                } else {
                    target = sum.selected_first_child_row;
                }
            }
            KeyCode::Left => {
                if sum.selected_enabled && sum.selected_is_branch && sum.selected_is_expanded {
                    toggle = sum.selected_token;
                } else {
                    target = sum.selected_parent_row;
                }
            }
            KeyCode::Enter if sum.selected_enabled => {
                if let Some(tok) = sum.selected_token {
                    out.activated_token = Some(tok);
                    out.request_repaint = true;
                }
            }
            KeyCode::Space if sum.selected_enabled && sum.selected_is_branch => {
                toggle = sum.selected_token
            }
            KeyCode::Space if sum.selected_row.is_none() => target = sum.first_enabled_row,
            _ => {}
        }
        if let Some(tok) = toggle
            && let Some(exp) = src.apply_toggle(tok)
        {
            out.toggled_token = Some((tok, exp));
            out.request_repaint = true;
            *sum = src.scan_summary(st.selected_row_hint);
            *msc = g.max_scroll(sum.total_visible_nodes);
            *sc = (*sc).clamp(0, *msc);
        }
        if let Some(nr) = target
            && let Some(row) = src.row_at(nr)
            && row.node_enabled
        {
            if src.apply_select(row.node_token) {
                out.selection_changed = true;
                out.request_repaint = true;
                st.selected_row_hint = nr;
                *sum = src.scan_summary(st.selected_row_hint);
            }
            ensure_visible(nr, g.row_h, g.inner.height as i32, *msc, sc);
        }
    }
}

fn step_or_edge<'a>(
    src: &mut dyn TreeVirtualSource<'a>,
    sum: &TreeScanSummary,
    step: isize,
    fb: bool,
) -> Option<usize> {
    match sum.selected_row {
        Some(c) => src.find_enabled_step(c, step),
        None if fb => sum.first_enabled_row,
        None => sum.last_enabled_row,
    }
}
