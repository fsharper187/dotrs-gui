//! `TreeView` の非再帰明示スタック走査・O(1) 部分木スキップ・平坦化アダプタ。

use alloc::vec::Vec;

use crate::widgets::tree_view::{FlatTreeNode, TreeNode, TreeState};
use crate::widgets::tree_view_core::{
    MAX_TREE_DEPTH, StepAcc, TreeScanSummary, TreeVirtualSource, VisibleTreeRow, apply_sel,
    apply_tog, row_at_via,
};

fn intern<Id: Clone + PartialEq>(tokens: &mut Vec<Id>, id: &Id) -> usize {
    match tokens.iter().position(|x| x == id) {
        Some(p) => p,
        None => {
            tokens.push(id.clone());
            tokens.len().saturating_sub(1)
        }
    }
}

struct SumAcc<'a, Id> {
    s: TreeScanSummary,
    pend_d: Option<usize>,
    hit: Option<(&'a Id, bool, bool, bool, Option<usize>)>,
}

impl<'a, Id: PartialEq> SumAcc<'a, Id> {
    fn new() -> Self {
        Self {
            s: TreeScanSummary::default(),
            pend_d: None,
            hit: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn node(
        &mut self,
        id: &'a Id,
        row: usize,
        d: usize,
        pr: Option<usize>,
        br: bool,
        exp: bool,
        en: bool,
        sel: Option<&Id>,
    ) {
        self.s.total_visible_nodes = row.saturating_add(1);
        if let Some(pd) = self.pend_d
            && d < pd
        {
            self.pend_d = None;
        }
        if en {
            if self.s.first_enabled_row.is_none() {
                self.s.first_enabled_row = Some(row);
            }
            self.s.last_enabled_row = Some(row);
            if self.s.selected_first_child_row.is_none() && self.pend_d.is_some() {
                self.s.selected_first_child_row = Some(row);
                self.pend_d = None;
            }
        }
        if self.hit.is_none() && sel.is_some_and(|t| t == id) {
            self.s.selected_row = Some(row);
            self.hit = Some((id, br, exp, en, pr));
            if exp {
                self.pend_d = Some(d.saturating_add(1));
            }
        }
    }

    fn finish(mut self, tokens: &mut Vec<Id>) -> TreeScanSummary
    where
        Id: Clone,
    {
        if let Some((id, br, exp, en, pr)) = self.hit {
            self.s.selected_token = Some(intern(tokens, id));
            (
                self.s.selected_is_branch,
                self.s.selected_is_expanded,
                self.s.selected_enabled,
                self.s.selected_parent_row,
            ) = (br, exp, en, pr);
        }
        self.s
    }
}

struct Frame<'a, Id> {
    nodes: &'a [TreeNode<'a, Id>],
    next: usize,
    parent_row: Option<usize>,
    mask: u64,
}

enum Visit<'a, Id> {
    Slice(
        &'a [TreeNode<'a, Id>],
        usize,
        usize,
        Option<usize>,
        usize,
        usize,
        u64,
    ),
    Node(
        &'a TreeNode<'a, Id>,
        usize,
        usize,
        Option<usize>,
        bool,
        u64,
        bool,
    ),
}

fn walk_slice<'a, Id: PartialEq>(
    roots: &'a [TreeNode<'a, Id>],
    st: &TreeState<Id>,
    mut f: impl FnMut(Visit<'a, Id>) -> bool,
) {
    let (exp_total, mut found_exp, mut row) = (st.expanded_count(), 0usize, 0usize);
    let mut stack = Vec::with_capacity(16);
    if !roots.is_empty() {
        stack.push(Frame {
            nodes: roots,
            next: 0,
            parent_row: None,
            mask: 0,
        });
    }
    while !stack.is_empty() {
        let d = stack.len().saturating_sub(1);
        let Some(fr) = stack.last_mut() else {
            break;
        };
        if found_exp >= exp_total {
            if let Some(rem) = fr.nodes.get(fr.next..) {
                let keep = f(Visit::Slice(
                    rem,
                    row,
                    d,
                    fr.parent_row,
                    fr.next,
                    fr.nodes.len(),
                    fr.mask,
                ));
                row = row.saturating_add(rem.len());
                if !keep {
                    break;
                }
            }
            let _ = stack.pop();
            continue;
        }
        let Some(n) = fr.nodes.get(fr.next) else {
            let _ = stack.pop();
            continue;
        };
        let (idx, len, pr, m) = (fr.next, fr.nodes.len(), fr.parent_row, fr.mask);
        fr.next = idx.saturating_add(1);
        let (hn, exp) = (
            idx.saturating_add(1) < len,
            n.is_br() && st.is_expanded(&n.id),
        );
        if exp {
            found_exp = found_exp.saturating_add(1);
        }
        if !f(Visit::Node(n, row, d, pr, hn, m, exp)) {
            break;
        }
        if exp && !n.children.is_empty() && stack.len() < MAX_TREE_DEPTH {
            let cm = if d >= 1 && d < MAX_TREE_DEPTH && hn {
                m | (1u64 << (d - 1))
            } else {
                m
            };
            stack.push(Frame {
                nodes: n.children,
                next: 0,
                parent_row: Some(row),
                mask: cm,
            });
        }
        row = row.saturating_add(1);
    }
}

pub(crate) struct SliceAd<'a, 's, Id> {
    pub(crate) roots: &'a [TreeNode<'a, Id>],
    pub(crate) state: &'s mut TreeState<Id>,
    pub(crate) tokens: Vec<Id>,
    pub(crate) dirty: bool,
}

impl<'a, Id: Clone + PartialEq> TreeVirtualSource<'a> for SliceAd<'a, '_, Id> {
    fn scan_summary(&mut self, hint: usize) -> TreeScanSummary {
        let (mut acc, sel) = (SumAcc::new(), self.state.selected().cloned());
        walk_slice(self.roots, self.state, |v| {
            match v {
                Visit::Slice(rem, base, d, pr, ..) => {
                    acc.s.total_visible_nodes = base.saturating_add(rem.len());
                    if acc.s.first_enabled_row.is_none()
                        && let Some(o) = rem.iter().position(|n| n.enabled)
                    {
                        acc.s.first_enabled_row = Some(base.saturating_add(o));
                    }
                    if let Some(o) = rem.iter().rposition(|n| n.enabled) {
                        acc.s.last_enabled_row = Some(base.saturating_add(o));
                    }
                    if let Some(pd) = acc.pend_d
                        && d < pd
                    {
                        acc.pend_d = None;
                    } else if acc.s.selected_first_child_row.is_none()
                        && acc.pend_d.is_some()
                        && let Some(o) = rem.iter().position(|n| n.enabled)
                    {
                        acc.s.selected_first_child_row = Some(base.saturating_add(o));
                        acc.pend_d = None;
                    }
                    if acc.hit.is_none()
                        && let Some(ref t) = sel
                    {
                        let rel = hint.saturating_sub(base);
                        let off = if hint >= base
                            && hint < base.saturating_add(rem.len())
                            && rem.get(rel).is_some_and(|n| &n.id == t)
                        {
                            Some(rel)
                        } else {
                            rem.iter().position(|n| &n.id == t)
                        };
                        if let Some(o) = off
                            && let Some(n) = rem.get(o)
                        {
                            acc.s.selected_row = Some(base.saturating_add(o));
                            acc.hit = Some((&n.id, n.is_br(), false, n.enabled, pr));
                        }
                    }
                }
                Visit::Node(n, row, d, pr, _, _, exp) => {
                    acc.node(&n.id, row, d, pr, n.is_br(), exp, n.enabled, sel.as_ref())
                }
            }
            true
        });
        acc.finish(&mut self.tokens)
    }

    fn find_enabled_step(&mut self, from: usize, step: isize) -> Option<usize> {
        let (mut acc, mut early) = (StepAcc::new(from, step), None);
        walk_slice(self.roots, self.state, |v| match v {
            Visit::Slice(rem, base, ..) => {
                let end = base.saturating_add(rem.len());
                if step == 0 && base <= from && from < end {
                    early = rem.get(from - base).filter(|n| n.enabled).map(|_| from);
                    return false;
                }
                if step > 0 && end > from {
                    let lo = from.saturating_add(1).saturating_sub(base);
                    if let Some(tail) = rem.get(lo..) {
                        for (k, n) in tail.iter().enumerate() {
                            let (keep, res) = acc.node(base.saturating_add(lo + k), n.enabled);
                            if res.is_some() {
                                early = res;
                                return false;
                            }
                            if !keep {
                                return false;
                            }
                        }
                    }
                } else if step < 0
                    && base < from
                    && let Some(head) = rem.get(..(from - base).min(rem.len()))
                {
                    let tr = acc.bwd_t.saturating_sub(base);
                    if acc.bwd_t >= base
                        && let Some(l) = head.get(..tr.saturating_add(1).min(head.len()))
                        && let Some(p) = l.iter().rposition(|n| n.enabled)
                    {
                        acc.bef = Some(base.saturating_add(p));
                    }
                    let lo = if acc.bwd_t >= base {
                        tr.saturating_add(1)
                    } else {
                        0
                    };
                    if acc.bef.is_none()
                        && acc.aft.is_none()
                        && acc.bwd_t < end
                        && let Some(rt) = head.get(lo..)
                        && let Some(p) = rt.iter().position(|n| n.enabled)
                    {
                        acc.aft = Some(base.saturating_add(lo + p));
                    }
                } else if step < 0 {
                    return false;
                }
                true
            }
            Visit::Node(n, row, ..) => {
                let (keep, res) = acc.node(row, n.enabled);
                if res.is_some() {
                    early = res;
                }
                keep
            }
        });
        match early {
            Some(v) => Some(v),
            None => acc.finish(),
        }
    }

    fn row_at(&mut self, r: usize) -> Option<VisibleTreeRow<'a>> {
        row_at_via(self, r)
    }

    fn apply_select(&mut self, t: usize) -> bool {
        apply_sel(self.state, &self.tokens, t, &mut self.dirty)
    }

    fn apply_toggle(&mut self, t: usize) -> Option<bool> {
        apply_tog(self.state, &self.tokens, t, &mut self.dirty)
    }

    fn collect_visible_window(&mut self, st: usize, ed: usize, out: &mut Vec<VisibleTreeRow<'a>>) {
        out.clear();
        if st >= ed {
            return;
        }
        let (tokens, state) = (&mut self.tokens, &*self.state);
        let mut push = |n: &'a TreeNode<'a, Id>, ri, d: usize, hn, m, exp| {
            out.push(VisibleTreeRow {
                row_index: ri,
                node_token: intern(tokens, &n.id),
                depth: d.min(u16::MAX as usize) as u16,
                is_branch: n.is_br(),
                is_expanded: exp,
                node_enabled: n.enabled,
                has_next_sibling: hn,
                ancestor_mask: m,
                label: n.label,
                badge: n.badge,
                fg_override: n.fg_override,
            });
        };
        walk_slice(self.roots, state, |v| match v {
            Visit::Slice(rem, base, d, _, bi, len, m) => {
                if base >= ed {
                    return false;
                }
                if base.saturating_add(rem.len()) > st
                    && let Some(win) =
                        rem.get(st.saturating_sub(base)..ed.saturating_sub(base).min(rem.len()))
                {
                    let lo = st.saturating_sub(base);
                    for (k, n) in win.iter().enumerate() {
                        push(n, base + lo + k, d, bi + lo + k + 1 < len, m, false);
                    }
                }
                true
            }
            Visit::Node(n, row, d, _, hn, m, exp) => {
                if row >= ed {
                    return false;
                }
                if row >= st {
                    push(n, row, d, hn, m, exp);
                }
                true
            }
        });
    }
}

pub(crate) struct FlatAd<'a, 's, Id> {
    pub(crate) nodes: &'a [FlatTreeNode<'a, Id>],
    pub(crate) state: &'s mut TreeState<Id>,
    pub(crate) tokens: Vec<Id>,
    pub(crate) dirty: bool,
}

fn flat_walk<'a, Id: PartialEq>(
    nodes: &'a [FlatTreeNode<'a, Id>],
    st: &TreeState<Id>,
    mut f: impl FnMut(usize, usize, &'a FlatTreeNode<'a, Id>, bool) -> bool,
) {
    let (mut skip, mut row) = (None::<u16>, 0usize);
    for (idx, n) in nodes.iter().enumerate() {
        if let Some(d) = skip {
            if n.depth > d {
                continue;
            }
            skip = None;
        }
        let exp = n.has_children && st.is_expanded(&n.id);
        if n.has_children && !exp {
            skip = Some(n.depth);
        }
        if !f(idx, row, n, exp) {
            break;
        }
        row = row.saturating_add(1);
    }
}

fn flat_lines<Id>(nodes: &[FlatTreeNode<'_, Id>], idx: usize, depth: u16) -> (bool, u64) {
    if depth == 0 {
        return (false, 0);
    }
    let ed = (depth as usize).min(MAX_TREE_DEPTH - 1);
    let (mut need, mut mask, mut hn) = ((1u64 << ed).saturating_sub(1), 0u64, false);
    let Some(rest) = nodes.get(idx.saturating_add(1)..) else {
        return (false, 0);
    };
    for nxt in rest {
        let nd = nxt.depth as usize;
        if nd == 0 {
            break;
        }
        if nd <= ed {
            let b = nd - 1;
            if (need & (1u64 << b)) != 0 {
                if nd == ed {
                    hn = true;
                } else {
                    mask |= 1u64 << b;
                }
            }
            need &= (1u64 << b).saturating_sub(1);
            if need == 0 {
                break;
            }
        }
    }
    (hn, mask)
}

impl<'a, Id: Clone + PartialEq> TreeVirtualSource<'a> for FlatAd<'a, '_, Id> {
    fn scan_summary(&mut self, _hint: usize) -> TreeScanSummary {
        let (mut acc, sel) = (SumAcc::new(), self.state.selected().cloned());
        let mut parents = Vec::<(u16, usize)>::with_capacity(16);
        flat_walk(self.nodes, self.state, |_, row, n, exp| {
            while parents.last().is_some_and(|&(pd, _)| pd >= n.depth) {
                let _ = parents.pop();
            }
            acc.node(
                &n.id,
                row,
                n.depth as usize,
                parents.last().map(|&(_, r)| r),
                n.has_children,
                exp,
                n.enabled,
                sel.as_ref(),
            );
            if exp {
                parents.push((n.depth, row));
            }
            true
        });
        acc.finish(&mut self.tokens)
    }

    fn find_enabled_step(&mut self, from: usize, step: isize) -> Option<usize> {
        let (mut acc, mut early) = (StepAcc::new(from, step), None);
        flat_walk(self.nodes, self.state, |_, row, n, _| {
            let (keep, res) = acc.node(row, n.enabled);
            if res.is_some() {
                early = res;
            }
            keep
        });
        match early {
            Some(v) => Some(v),
            None => acc.finish(),
        }
    }

    fn row_at(&mut self, r: usize) -> Option<VisibleTreeRow<'a>> {
        row_at_via(self, r)
    }

    fn apply_select(&mut self, t: usize) -> bool {
        apply_sel(self.state, &self.tokens, t, &mut self.dirty)
    }

    fn apply_toggle(&mut self, t: usize) -> Option<bool> {
        apply_tog(self.state, &self.tokens, t, &mut self.dirty)
    }

    fn collect_visible_window(&mut self, st: usize, ed: usize, out: &mut Vec<VisibleTreeRow<'a>>) {
        out.clear();
        if st >= ed {
            return;
        }
        let (nodes, tokens) = (self.nodes, &mut self.tokens);
        flat_walk(nodes, self.state, |idx, row, n, exp| {
            if row >= ed {
                return false;
            }
            if row >= st {
                let (hn, mask) = flat_lines(nodes, idx, n.depth);
                out.push(VisibleTreeRow {
                    row_index: row,
                    node_token: intern(tokens, &n.id),
                    depth: n.depth,
                    is_branch: n.has_children,
                    is_expanded: exp,
                    node_enabled: n.enabled,
                    has_next_sibling: hn,
                    ancestor_mask: mask,
                    label: n.label,
                    badge: n.badge,
                    fg_override: n.fg_override,
                });
            }
            true
        });
    }
}
