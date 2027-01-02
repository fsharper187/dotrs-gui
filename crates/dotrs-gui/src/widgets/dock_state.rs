//! VS Code 型 5 ゾーン動的ドッキングの分割ツリー状態およびペイン恒久 `ControlId` 管理層。

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::ui::types::{ControlId, mix_hash};
use crate::widgets::split_container::SplitAxis;
use DockNode::{Leaf, Split};

const SCOPED_ID_TAG_BIT: u64 = 1u64 << 63;
const DOCK_STABLE_DOMAIN: u64 = 0x444F_434B_5041_4E45;
pub(crate) const MIN_DOCK_RATIO_BP: u16 = 500;
pub(crate) const MAX_DOCK_RATIO_BP: u16 = 9_500;
pub(crate) const DEFAULT_DOCK_RATIO_BP: u16 = 5_000;

/// ドッキングドロップ時の 5 方向ゾーン。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DockDropZone {
    Center,
    Left,
    Right,
    Top,
    Bottom,
}

/// ドッキングツリー内のタブグループ（リーフ）識別子。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DockLeafId(pub u64);

/// ドッキング分割ツリーのノード表現。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DockNode<Pane> {
    Leaf {
        id: DockLeafId,
        tabs: Vec<Pane>,
        active_tab: usize,
    },
    Split {
        id: u64,
        axis: SplitAxis,
        ratio_bp: u16,
        first: Box<DockNode<Pane>>,
        second: Box<DockNode<Pane>>,
    },
}

/// 5 ゾーン動的ドッキングのツリー・フォーカス・タイトル・恒久 ID 状態コンテナ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DockState<Pane> {
    root: Option<DockNode<Pane>>,
    focused_leaf: Option<DockLeafId>,
    next_leaf_id: u64,
    next_split_id: u64,
    titles: Vec<(Pane, String)>,
    stable_tokens: Vec<(Pane, u64)>,
    next_token: u64,
}

impl<Pane> Default for DockState<Pane> {
    fn default() -> Self {
        Self::empty()
    }
}

impl<Pane> DockState<Pane> {
    pub fn empty() -> Self {
        Self {
            root: None,
            focused_leaf: None,
            next_leaf_id: 1,
            next_split_id: 1,
            titles: Vec::new(),
            stable_tokens: Vec::new(),
            next_token: 1,
        }
    }
    pub const fn root(&self) -> Option<&DockNode<Pane>> {
        self.root.as_ref()
    }
    pub fn root_mut(&mut self) -> Option<&mut DockNode<Pane>> {
        self.root.as_mut()
    }
    pub fn leaf_count(&self) -> usize {
        self.root.as_ref().map_or(0, |n| fold_tree(n, false))
    }
    pub fn pane_count(&self) -> usize {
        self.root.as_ref().map_or(0, |n| fold_tree(n, true))
    }
    pub fn first_leaf_id(&self) -> Option<DockLeafId> {
        self.root.as_ref().and_then(first_leaf)
    }
    pub const fn focused_leaf_id(&self) -> Option<DockLeafId> {
        self.focused_leaf
    }
    pub(crate) fn leaf_tabs(&self, target: DockLeafId) -> Option<(&[Pane], usize)> {
        match find_leaf(self.root.as_ref()?, target)? {
            DockNode::Leaf {
                tabs, active_tab, ..
            } => Some((tabs.as_slice(), *active_tab)),
            DockNode::Split { .. } => None,
        }
    }
    pub fn active_pane(&self) -> Option<&Pane> {
        let root = self.root.as_ref()?;
        let lid = self.focused_leaf.or_else(|| first_leaf(root))?;
        let leaf = find_leaf(root, lid).or_else(|| find_leaf(root, first_leaf(root)?))?;
        match leaf {
            DockNode::Leaf {
                tabs, active_tab, ..
            } => tabs.get(*active_tab).or_else(|| tabs.first()),
            DockNode::Split { .. } => None,
        }
    }
    pub(crate) fn set_split_ratio(&mut self, split_id: u64, ratio_bp: u16) -> bool {
        let bp = ratio_bp.clamp(MIN_DOCK_RATIO_BP, MAX_DOCK_RATIO_BP);
        self.root
            .as_mut()
            .is_some_and(|r| update_ratio(r, split_id, bp))
    }
    pub(crate) fn reorder_tabs_in_leaf(&mut self, lid: DockLeafId, from: usize, to: usize) -> bool {
        let Some(DockNode::Leaf {
            tabs, active_tab, ..
        }) = self.root.as_mut().and_then(|r| find_leaf_mut(r, lid))
        else {
            return false;
        };
        if from >= tabs.len() || to >= tabs.len() || from == to {
            return false;
        }
        let item = tabs.remove(from);
        tabs.insert(to, item);
        *active_tab = shift_active_after_reorder(*active_tab, from, to);
        true
    }
    fn alloc_leaf_id(&mut self) -> DockLeafId {
        let id = self.next_leaf_id.max(1);
        self.next_leaf_id = id.saturating_add(1).max(1);
        DockLeafId(id)
    }
    fn alloc_split_id(&mut self) -> u64 {
        let id = self.next_split_id.max(1);
        self.next_split_id = id.saturating_add(1).max(1);
        id
    }
}

impl<Pane: Eq> DockState<Pane> {
    pub fn find_pane_leaf(&self, pane: &Pane) -> Option<(DockLeafId, usize)> {
        self.root.as_ref().and_then(|n| find_pane(n, pane))
    }
    pub fn pane_title(&self, pane: &Pane) -> Option<&str> {
        self.titles
            .iter()
            .find(|(p, _)| p == pane)
            .map(|(_, s)| s.as_str())
    }
    pub fn activate_pane(&mut self, pane: &Pane) -> bool {
        let Some((lid, idx)) = self.find_pane_leaf(pane) else {
            return false;
        };
        let Some(DockNode::Leaf {
            tabs, active_tab, ..
        }) = self.root.as_mut().and_then(|r| find_leaf_mut(r, lid))
        else {
            return false;
        };
        if tabs.is_empty() {
            return false;
        }
        let c = idx.min(tabs.len().saturating_sub(1));
        let ch = *active_tab != c;
        *active_tab = c;
        self.focused_leaf = Some(lid);
        ch
    }
    pub fn close_pane(&mut self, pane: &Pane) -> bool {
        let Some(old) = self.root.take() else {
            return false;
        };
        let (collapsed, removed) = remove_and_collapse(old, pane);
        self.root = collapsed;
        if !self.focused_leaf.is_some_and(|fid| {
            self.root
                .as_ref()
                .is_some_and(|r| find_leaf(r, fid).is_some())
        }) {
            self.focused_leaf = self.root.as_ref().and_then(first_leaf);
        }
        removed
    }
}

impl<Pane: Clone + Eq> DockState<Pane> {
    pub fn new(initial_tabs: Vec<Pane>) -> Self {
        if initial_tabs.is_empty() {
            return Self::empty();
        }
        let mut st = Self::empty();
        for p in &initial_tabs {
            let _ = st.ensure_token(p);
        }
        let lid = st.alloc_leaf_id();
        st.focused_leaf = Some(lid);
        st.root = Some(mk_leaf(lid, initial_tabs, 0));
        st
    }
    pub fn set_pane_title(&mut self, pane: Pane, title: impl Into<String>) {
        let val = title.into();
        if let Some((_, slot)) = self.titles.iter_mut().find(|(p, _)| p == &pane) {
            *slot = val;
        } else {
            self.titles.push((pane, val));
        }
    }
    pub fn split_leaf(
        &mut self,
        target_leaf: DockLeafId,
        axis: SplitAxis,
        ratio_bp: u16,
        place_new_first: bool,
        new_tabs: Vec<Pane>,
    ) -> Option<DockLeafId> {
        if new_tabs.is_empty() {
            return None;
        }
        for p in &new_tabs {
            let _ = self.ensure_token(p);
        }
        let Some(root) = self.root.take() else {
            let lid = self.alloc_leaf_id();
            self.root = Some(mk_leaf(lid, new_tabs, 0));
            self.focused_leaf = Some(lid);
            return Some(lid);
        };
        if find_leaf(&root, target_leaf).is_none() {
            self.root = Some(root);
            return None;
        }
        let (lid, sid) = (self.alloc_leaf_id(), self.alloc_split_id());
        let bp = ratio_bp.clamp(MIN_DOCK_RATIO_BP, MAX_DOCK_RATIO_BP);
        let (replaced, ok) = split_node(
            root,
            target_leaf,
            sid,
            axis,
            bp,
            place_new_first,
            mk_leaf(lid, new_tabs, 0),
        );
        self.root = Some(replaced);
        ok.then(|| {
            self.focused_leaf = Some(lid);
            lid
        })
    }
    pub fn dock_pane_to_zone(
        &mut self,
        pane: Pane,
        target_leaf: DockLeafId,
        zone: DockDropZone,
    ) -> bool {
        let Some(root_ref) = self.root.as_ref() else {
            return false;
        };
        let Some(DockNode::Leaf { tabs: tgt_tabs, .. }) = find_leaf(root_ref, target_leaf) else {
            return false;
        };
        if let Some((src_leaf, src_idx)) = find_pane(root_ref, &pane) {
            if src_leaf == target_leaf && tgt_tabs.len() == 1 {
                return false;
            }
            if src_leaf == target_leaf && zone == DockDropZone::Center {
                if let Some(DockNode::Leaf {
                    tabs, active_tab, ..
                }) = self
                    .root
                    .as_mut()
                    .and_then(|r| find_leaf_mut(r, target_leaf))
                    && !tabs.is_empty()
                {
                    *active_tab = src_idx.min(tabs.len().saturating_sub(1));
                }
                self.focused_leaf = Some(target_leaf);
                return false;
            }
        }
        let _ = self.ensure_token(&pane);
        let Some(old) = self.root.take() else {
            return false;
        };
        let (collapsed, _) = remove_and_collapse(old, &pane);
        let Some(mut next) = collapsed else {
            let lid = self.alloc_leaf_id();
            self.root = Some(mk_leaf(lid, vec![pane], 0));
            self.focused_leaf = Some(lid);
            return true;
        };
        if find_leaf(&next, target_leaf).is_none() {
            self.root = Some(next);
            return false;
        }
        if zone == DockDropZone::Center {
            let ok = if let Some(DockNode::Leaf {
                tabs, active_tab, ..
            }) = find_leaf_mut(&mut next, target_leaf)
            {
                tabs.push(pane);
                *active_tab = tabs.len().saturating_sub(1);
                self.focused_leaf = Some(target_leaf);
                true
            } else {
                false
            };
            self.root = Some(next);
            return ok;
        }
        self.root = Some(next);
        let (axis, first_new) = match zone {
            DockDropZone::Left => (SplitAxis::Horizontal, true),
            DockDropZone::Right => (SplitAxis::Horizontal, false),
            DockDropZone::Top => (SplitAxis::Vertical, true),
            _ => (SplitAxis::Vertical, false),
        };
        self.split_leaf(
            target_leaf,
            axis,
            DEFAULT_DOCK_RATIO_BP,
            first_new,
            vec![pane],
        )
        .is_some()
    }
    pub fn stable_control_id_for_pane(&mut self, pane: &Pane) -> ControlId {
        ControlId(mix_hash(DOCK_STABLE_DOMAIN, self.ensure_token(pane)) & !SCOPED_ID_TAG_BIT)
    }
    pub(crate) fn fallback_pane_title(&mut self, pane: &Pane) -> String {
        pane_fallback_title(self.ensure_token(pane))
    }
    fn ensure_token(&mut self, pane: &Pane) -> u64 {
        if let Some((_, tok)) = self.stable_tokens.iter().find(|(p, _)| p == pane) {
            return *tok;
        }
        let tok = self.next_token.max(1);
        self.next_token = tok.saturating_add(1).max(1);
        self.stable_tokens.push((pane.clone(), tok));
        tok
    }
}

fn pane_fallback_title(mut n: u64) -> String {
    let mut buf = [0u8; 20];
    let mut pos = buf.len();
    if n == 0 {
        pos = pos.saturating_sub(1);
        if let Some(slot) = buf.get_mut(pos) {
            *slot = b'0';
        }
    } else {
        while n > 0 && pos > 0 {
            pos = pos.saturating_sub(1);
            if let Some(slot) = buf.get_mut(pos) {
                *slot = b'0' + (n % 10) as u8;
            }
            n /= 10;
        }
    }
    let mut s = String::from("Pane #");
    if let Some(tail) = buf.get(pos..) {
        for &b in tail {
            s.push(b as char);
        }
    }
    s
}

fn clamp_active_after_remove(active_tab: usize, pos: usize, len: usize) -> usize {
    if active_tab >= len {
        len.saturating_sub(1)
    } else if pos < active_tab {
        active_tab.saturating_sub(1)
    } else {
        active_tab
    }
}

fn shift_active_after_reorder(active: usize, from: usize, to: usize) -> usize {
    if active == from {
        to
    } else if from < active && active <= to {
        active.saturating_sub(1)
    } else if to <= active && active < from {
        active.saturating_add(1)
    } else {
        active
    }
}

fn mk_leaf<P>(id: DockLeafId, tabs: Vec<P>, active_tab: usize) -> DockNode<P> {
    DockNode::Leaf {
        id,
        tabs,
        active_tab,
    }
}
fn mk_split<P>(
    id: u64,
    axis: SplitAxis,
    ratio_bp: u16,
    first: DockNode<P>,
    second: DockNode<P>,
) -> DockNode<P> {
    DockNode::Split {
        id,
        axis,
        ratio_bp,
        first: Box::new(first),
        second: Box::new(second),
    }
}
fn fold_tree<P>(n: &DockNode<P>, count_tabs: bool) -> usize {
    match n {
        Leaf { tabs, .. } if count_tabs => tabs.len(),
        Leaf { .. } => 1,
        Split { first, second, .. } => {
            fold_tree(first, count_tabs).saturating_add(fold_tree(second, count_tabs))
        }
    }
}
fn first_leaf<P>(n: &DockNode<P>) -> Option<DockLeafId> {
    match n {
        Leaf { id, .. } => Some(*id),
        Split { first, second, .. } => first_leaf(first).or_else(|| first_leaf(second)),
    }
}
fn find_leaf<P>(n: &DockNode<P>, t: DockLeafId) -> Option<&DockNode<P>> {
    match n {
        Leaf { id, .. } if *id == t => Some(n),
        Leaf { .. } => None,
        Split { first, second, .. } => find_leaf(first, t).or_else(|| find_leaf(second, t)),
    }
}
fn find_leaf_mut<P>(n: &mut DockNode<P>, t: DockLeafId) -> Option<&mut DockNode<P>> {
    match n {
        Leaf { id, .. } if *id == t => Some(n),
        Leaf { .. } => None,
        Split { first, second, .. } => {
            if find_leaf(first, t).is_some() {
                find_leaf_mut(first, t)
            } else {
                find_leaf_mut(second, t)
            }
        }
    }
}
fn find_pane<P: Eq>(n: &DockNode<P>, t: &P) -> Option<(DockLeafId, usize)> {
    match n {
        Leaf { id, tabs, .. } => tabs.iter().position(|p| p == t).map(|i| (*id, i)),
        Split { first, second, .. } => find_pane(first, t).or_else(|| find_pane(second, t)),
    }
}
fn split_node<P>(
    node: DockNode<P>,
    t: DockLeafId,
    sid: u64,
    axis: SplitAxis,
    bp: u16,
    first_new: bool,
    nw: DockNode<P>,
) -> (DockNode<P>, bool) {
    match node {
        Leaf { id, .. } if id == t => {
            let (a, b) = if first_new { (nw, node) } else { (node, nw) };
            (mk_split(sid, axis, bp, a, b), true)
        }
        Leaf { .. } => (node, false),
        Split {
            id,
            axis: sa,
            ratio_bp: sr,
            first,
            second,
        } => {
            let (f, s, ok) = if find_leaf(&first, t).is_some() {
                let (nf, ok) = split_node(*first, t, sid, axis, bp, first_new, nw);
                (nf, *second, ok)
            } else {
                let (ns, ok) = split_node(*second, t, sid, axis, bp, first_new, nw);
                (*first, ns, ok)
            };
            (mk_split(id, sa, sr, f, s), ok)
        }
    }
}
fn remove_and_collapse<P: Eq>(node: DockNode<P>, t: &P) -> (Option<DockNode<P>>, bool) {
    match node {
        Leaf {
            id,
            mut tabs,
            mut active_tab,
        } => {
            let mut removed = false;
            if let Some(pos) = tabs.iter().position(|p| p == t) {
                let _ = tabs.remove(pos);
                removed = true;
                active_tab = clamp_active_after_remove(active_tab, pos, tabs.len());
            }
            (
                (!tabs.is_empty()).then_some(mk_leaf(id, tabs, active_tab)),
                removed,
            )
        }
        Split {
            id,
            axis,
            ratio_bp,
            first,
            second,
        } => {
            let (nf, r1) = remove_and_collapse(*first, t);
            let (ns, r2) = remove_and_collapse(*second, t);
            let out = match (nf, ns) {
                (None, None) => None,
                (Some(o), None) | (None, Some(o)) => Some(o),
                (Some(f), Some(s)) => Some(mk_split(id, axis, ratio_bp, f, s)),
            };
            (out, r1 || r2)
        }
    }
}
fn update_ratio<P>(n: &mut DockNode<P>, t: u64, bp: u16) -> bool {
    match n {
        Leaf { .. } => false,
        Split {
            id,
            ratio_bp,
            first,
            second,
            ..
        } => {
            if *id == t {
                let c = *ratio_bp != bp;
                *ratio_bp = bp;
                return c;
            }
            update_ratio(first, t, bp) || update_ratio(second, t, bp)
        }
    }
}
