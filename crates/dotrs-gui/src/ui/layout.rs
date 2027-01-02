use alloc::vec::Vec;

use dotrs_gui_pal::CursorIcon;

use crate::color::{PointPx, RectPx};
use crate::reactive::Signal;
use crate::ui::context::Ui;
use crate::ui::types::{
    AnchorFlags, ControlId, Sense, SizeSpec, UiCmd, derive_scoped_id, resolve_control_id,
};

const TAG_SPLIT_L: u64 = 0x504C_4C31;
const TAG_SPLIT_R: u64 = 0x504C_5232;
const TAG_SPLIT_T: u64 = 0x504C_5433;
const TAG_SPLIT_B: u64 = 0x504C_4234;

/// Q8.8 固定小数点 DPI スケールで論理ピクセルを物理ピクセルへ符号対称丸め変換します。
pub const fn scale_logical_to_px(logical: i32, dpi_scale_q8_8: u16) -> i32 {
    let prod = (logical as i64) * (dpi_scale_q8_8 as i64);
    if prod >= 0 {
        ((prod + 128) >> 8) as i32
    } else {
        -(((-prod + 128) >> 8) as i32)
    }
}

/// 物理ピクセルを Q8.8 固定小数点 DPI スケールの論理ピクセルへ符号対称丸め逆変換します。
pub const fn unscale_px_to_logical(physical_px: i32, dpi_scale_q8_8: u16) -> i32 {
    if dpi_scale_q8_8 == 0 {
        return physical_px;
    }
    let scale = dpi_scale_q8_8 as i64;
    let half = scale / 2;
    let prod = (physical_px as i64) * 256;
    if prod >= 0 {
        ((prod + half) / scale) as i32
    } else {
        -(((-prod + half) / scale) as i32)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LayoutDir {
    Vertical,
    Horizontal,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct LayoutNode {
    pub(crate) avail_rect: RectPx,
    pub(crate) clip_rect: RectPx,
    origin_x: i64,
    origin_y: i64,
    dir: LayoutDir,
    gap_px: u32,
    placed_count: u32,
    precomputed_cell: Option<RectPx>,
    content_max_x: i64,
    content_max_y: i64,
    unbounded_y: bool,
}

impl LayoutNode {
    pub(crate) fn new(avail: RectPx, clip: RectPx, dir: LayoutDir, gap_px: u32) -> Self {
        Self {
            avail_rect: avail,
            clip_rect: clip,
            origin_x: avail.x as i64,
            origin_y: avail.y as i64,
            dir,
            gap_px,
            placed_count: 0,
            precomputed_cell: None,
            content_max_x: avail.x as i64,
            content_max_y: avail.y as i64,
            unbounded_y: false,
        }
    }

    fn from_cell(cell: RectPx, clip: RectPx) -> Self {
        let mut n = Self::new(cell, clip, LayoutDir::Vertical, 0);
        n.precomputed_cell = Some(cell);
        n
    }

    pub(crate) fn from_dock_cell(cell: RectPx, clip: RectPx) -> Self {
        Self::from_cell(cell, clip)
    }

    fn scrolled(vp: RectPx, clip: RectPx, off: PointPx) -> Self {
        let avail = RectPx::new(
            vp.x.saturating_sub(off.x),
            vp.y.saturating_sub(off.y),
            vp.width,
            vp.height,
        );
        let mut n = Self::new(avail, clip, LayoutDir::Vertical, 0);
        n.unbounded_y = true;
        n
    }

    fn content_size_px(&self) -> (u32, u32) {
        let w = self
            .content_max_x
            .saturating_sub(self.origin_x)
            .clamp(0, u32::MAX as i64) as u32;
        let h = self
            .content_max_y
            .saturating_sub(self.origin_y)
            .clamp(0, u32::MAX as i64) as u32;
        (w, h)
    }

    pub(crate) fn take_precomputed_cell_mut(&mut self) -> Option<RectPx> {
        self.precomputed_cell.take()
    }

    pub(crate) fn track_rect(&mut self, rect: RectPx) {
        self.content_max_x = self.content_max_x.max(rect.right());
        self.content_max_y = self.content_max_y.max(rect.bottom());
    }
}

#[derive(Clone, Debug)]
pub(crate) struct LayoutStack {
    nodes: Vec<LayoutNode>,
}

impl LayoutStack {
    pub(crate) fn new(root: RectPx) -> Self {
        let mut nodes = Vec::with_capacity(8);
        nodes.push(LayoutNode::new(root, root, LayoutDir::Vertical, 0));
        Self { nodes }
    }

    pub(crate) fn current_mut(&mut self) -> Option<&mut LayoutNode> {
        self.nodes.last_mut()
    }

    pub(crate) fn push(&mut self, node: LayoutNode) {
        self.nodes.push(node);
    }

    pub(crate) fn pop(&mut self) -> Option<LayoutNode> {
        if self.nodes.len() > 1 {
            self.nodes.pop()
        } else {
            None
        }
    }

    pub(crate) fn avail_rect(&self) -> RectPx {
        self.nodes.last().map(|n| n.avail_rect).unwrap_or_default()
    }

    pub(crate) fn clip_rect(&self) -> RectPx {
        self.nodes.last().map(|n| n.clip_rect).unwrap_or_default()
    }

    pub(crate) fn has_precomputed_cell(&self) -> bool {
        self.nodes
            .last()
            .is_some_and(|n| n.precomputed_cell.is_some())
    }

    pub(crate) fn take_precomputed_cell(&mut self) -> Option<RectPx> {
        self.nodes
            .last_mut()
            .and_then(|n| n.precomputed_cell.take())
    }

    pub(crate) fn allocate_rect(&mut self, size: SizeSpec, dpi: u16) -> RectPx {
        let Some(node) = self.nodes.last_mut() else {
            return RectPx::default();
        };
        if let Some(cell) = node.precomputed_cell.take() {
            node.track_rect(cell);
            node.placed_count = node.placed_count.saturating_add(1);
            return cell;
        }
        if node.placed_count > 0 && node.gap_px > 0 {
            match node.dir {
                LayoutDir::Vertical => {
                    if node.unbounded_y {
                        node.avail_rect.y = node.avail_rect.y.saturating_add(node.gap_px as i32);
                    } else {
                        let s = node.gap_px.min(node.avail_rect.height);
                        node.avail_rect.y = node.avail_rect.y.saturating_add(s as i32);
                        node.avail_rect.height = node.avail_rect.height.saturating_sub(s);
                    }
                }
                LayoutDir::Horizontal => {
                    let s = node.gap_px.min(node.avail_rect.width);
                    node.avail_rect.x = node.avail_rect.x.saturating_add(s as i32);
                    node.avail_rect.width = node.avail_rect.width.saturating_sub(s);
                }
            }
        }
        let rect = allocate_axis(&mut node.avail_rect, node.dir, size, dpi, node.unbounded_y);
        node.placed_count = node.placed_count.saturating_add(1);
        node.track_rect(rect);
        rect
    }
}

fn scale_u32(logical: i32, dpi: u16) -> u32 {
    scale_logical_to_px(logical.max(0), dpi).max(0) as u32
}

fn allocate_axis(
    avail: &mut RectPx,
    dir: LayoutDir,
    size: SizeSpec,
    dpi: u16,
    unbounded_y: bool,
) -> RectPx {
    let horiz = dir == LayoutDir::Horizontal;
    let (w, h) = match size {
        SizeSpec::Fixed {
            w_logical,
            h_logical,
        } => (scale_u32(w_logical, dpi), scale_u32(h_logical, dpi)),
        SizeSpec::Fill => (avail.width, avail.height),
        SizeSpec::FillWidth(hl) => (avail.width, scale_u32(hl, dpi)),
        SizeSpec::FillHeight(wl) => (scale_u32(wl, dpi), avail.height),
        SizeSpec::Flex {
            cross_logical: Some(cl),
            ..
        } if horiz => (avail.width, scale_u32(cl, dpi)),
        SizeSpec::Flex {
            cross_logical: Some(cl),
            ..
        } => (scale_u32(cl, dpi), avail.height),
        SizeSpec::Flex {
            cross_logical: None,
            ..
        } => (avail.width, avail.height),
    };
    let rect = RectPx::new(avail.x, avail.y, w, h);
    if horiz {
        let c = w.min(avail.width);
        avail.x = avail.x.saturating_add(c as i32);
        avail.width = avail.width.saturating_sub(c);
    } else if unbounded_y {
        avail.y = avail.y.saturating_add(h.min(i32::MAX as u32) as i32);
    } else {
        let c = h.min(avail.height);
        avail.y = avail.y.saturating_add(c as i32);
        avail.height = avail.height.saturating_sub(c);
    }
    rect
}

pub(crate) fn inset_rect(r: RectPx, pad_px: u32) -> RectPx {
    let d = pad_px.saturating_mul(2);
    RectPx::new(
        r.x.saturating_add(pad_px.min(r.width / 2) as i32),
        r.y.saturating_add(pad_px.min(r.height / 2) as i32),
        r.width.saturating_sub(d),
        r.height.saturating_sub(d),
    )
}

pub(crate) fn carve_dock_side(avail: &mut RectPx, size_px: u32, side: u8) -> RectPx {
    match side {
        0 => {
            let h = size_px.min(avail.height);
            let c = RectPx::new(avail.x, avail.y, avail.width, h);
            avail.y = avail.y.saturating_add(h as i32);
            avail.height = avail.height.saturating_sub(h);
            c
        }
        1 => {
            let h = size_px.min(avail.height);
            let rem = avail.height.saturating_sub(h);
            let c = RectPx::new(avail.x, avail.y.saturating_add(rem as i32), avail.width, h);
            avail.height = rem;
            c
        }
        2 => {
            let w = size_px.min(avail.width);
            let c = RectPx::new(avail.x, avail.y, w, avail.height);
            avail.x = avail.x.saturating_add(w as i32);
            avail.width = avail.width.saturating_sub(w);
            c
        }
        3 => {
            let w = size_px.min(avail.width);
            let rem = avail.width.saturating_sub(w);
            let c = RectPx::new(avail.x.saturating_add(rem as i32), avail.y, w, avail.height);
            avail.width = rem;
            c
        }
        _ => {
            let c = *avail;
            avail.width = 0;
            avail.height = 0;
            c
        }
    }
}

pub(crate) fn compute_anchored_rect(
    parent: RectPx,
    base: (i32, i32),
    r: (i32, i32, i32, i32),
    flags: AnchorFlags,
    dpi: u16,
) -> RectPx {
    let dw = (parent.width as i64).saturating_sub(scale_logical_to_px(base.0, dpi) as i64);
    let dh = (parent.height as i64).saturating_sub(scale_logical_to_px(base.1, dpi) as i64);
    let (x, w) = anchor_axis(
        parent.x as i64,
        scale_logical_to_px(r.0, dpi) as i64,
        scale_logical_to_px(r.2.max(0), dpi) as i64,
        dw,
        flags.contains(AnchorFlags::LEFT),
        flags.contains(AnchorFlags::RIGHT),
    );
    let (y, h) = anchor_axis(
        parent.y as i64,
        scale_logical_to_px(r.1, dpi) as i64,
        scale_logical_to_px(r.3.max(0), dpi) as i64,
        dh,
        flags.contains(AnchorFlags::TOP),
        flags.contains(AnchorFlags::BOTTOM),
    );
    RectPx::new(
        x.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
        y.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
        w.clamp(0, u32::MAX as i64) as u32,
        h.clamp(0, u32::MAX as i64) as u32,
    )
}

fn anchor_axis(org: i64, off: i64, sz: i64, d: i64, ps: bool, pe: bool) -> (i64, i64) {
    match (ps, pe) {
        (true, true) => (org.saturating_add(off), sz.saturating_add(d).max(0)),
        (false, true) => (org.saturating_add(off).saturating_add(d), sz.max(0)),
        (true, false) => (org.saturating_add(off), sz.max(0)),
        (false, false) => (org.saturating_add(off).saturating_add(d / 2), sz.max(0)),
    }
}

/// 累積重み境界差分で `gap == 0` 時に 1px の隙間も重複も出さない比例配分を行います。
pub(crate) fn distribute_flex_spans(
    start_px: i32,
    total_px: u32,
    gap_px: u32,
    horiz: bool,
    specs: &[SizeSpec],
    dpi: u16,
    out: &mut Vec<(i32, u32)>,
) {
    out.clear();
    if specs.is_empty() {
        return;
    }
    let gap_total = gap_px.saturating_mul(specs.len().saturating_sub(1) as u32);
    let (mut fixed_sum, mut total_w) = (0u32, 0u64);
    for s in specs {
        let (f, w) = classify_flex(*s, horiz, dpi);
        fixed_sum = fixed_sum.saturating_add(f);
        total_w = total_w.saturating_add(w);
    }
    let rem = total_px.saturating_sub(gap_total).saturating_sub(fixed_sum);
    let (mut acc, mut cur) = (0u64, start_px);
    for (i, s) in specs.iter().enumerate() {
        if i > 0 {
            cur = cur.saturating_add(gap_px as i32);
        }
        let (f, w) = classify_flex(*s, horiz, dpi);
        let span = if w > 0 && total_w > 0 {
            let p = (acc.saturating_mul(rem as u64) / total_w) as u32;
            acc = acc.saturating_add(w);
            let n = (acc.saturating_mul(rem as u64) / total_w) as u32;
            n.saturating_sub(p)
        } else {
            f
        };
        out.push((cur, span));
        cur = cur.saturating_add(span as i32);
    }
}

fn classify_flex(spec: SizeSpec, horiz: bool, dpi: u16) -> (u32, u64) {
    match spec {
        SizeSpec::Fixed {
            w_logical,
            h_logical,
        } => (scale_u32(if horiz { w_logical } else { h_logical }, dpi), 0),
        SizeSpec::Fill => (0, 1),
        SizeSpec::FillWidth(hl) => {
            if horiz {
                (0, 1)
            } else {
                (scale_u32(hl, dpi), 0)
            }
        }
        SizeSpec::FillHeight(wl) => {
            if horiz {
                (scale_u32(wl, dpi), 0)
            } else {
                (0, 1)
            }
        }
        SizeSpec::Flex { weight, .. } => (0, weight.max(1) as u64),
    }
}

impl<'m, C: UiCmd> Ui<'m, C> {
    pub fn padding(&mut self, pad_logical: i32, f: impl FnOnce(&mut Ui<C>)) {
        let inner = inset_rect(
            self.layout.avail_rect(),
            scale_u32(pad_logical, self.dpi_scale_q8_8),
        );
        let clip = inner
            .intersect(&self.layout.clip_rect())
            .unwrap_or_default();
        self.layout
            .push(LayoutNode::new(inner, clip, LayoutDir::Vertical, 0));
        f(self);
        self.layout.pop();
    }

    fn dock_side(&mut self, side: u8, logical: i32, f: impl FnOnce(&mut Ui<C>)) {
        let sz = scale_u32(logical, self.dpi_scale_q8_8);
        let c = self
            .layout
            .current_mut()
            .map(|n| carve_dock_side(&mut n.avail_rect, sz, side))
            .unwrap_or_default();
        self.run_sub_rect(c, LayoutDir::Vertical, 0, f);
    }

    pub fn dock_top(&mut self, h_logical: i32, f: impl FnOnce(&mut Ui<C>)) {
        self.dock_side(0, h_logical, f);
    }
    pub fn dock_bottom(&mut self, h_logical: i32, f: impl FnOnce(&mut Ui<C>)) {
        self.dock_side(1, h_logical, f);
    }
    pub fn dock_left(&mut self, w_logical: i32, f: impl FnOnce(&mut Ui<C>)) {
        self.dock_side(2, w_logical, f);
    }
    pub fn dock_right(&mut self, w_logical: i32, f: impl FnOnce(&mut Ui<C>)) {
        self.dock_side(3, w_logical, f);
    }
    pub fn dock_fill(&mut self, f: impl FnOnce(&mut Ui<C>)) {
        self.dock_side(4, 0, f);
    }

    pub fn dock_left_resizable(
        &mut self,
        width_logical: &Signal<i32>,
        min_l: i32,
        max_l: i32,
        f: impl FnOnce(&mut Ui<C>),
    ) {
        self.dock_resizable_impl(width_logical, min_l, max_l, 2, f);
    }
    pub fn dock_right_resizable(
        &mut self,
        width_logical: &Signal<i32>,
        min_l: i32,
        max_l: i32,
        f: impl FnOnce(&mut Ui<C>),
    ) {
        self.dock_resizable_impl(width_logical, min_l, max_l, 3, f);
    }
    pub fn dock_top_resizable(
        &mut self,
        height_logical: &Signal<i32>,
        min_l: i32,
        max_l: i32,
        f: impl FnOnce(&mut Ui<C>),
    ) {
        self.dock_resizable_impl(height_logical, min_l, max_l, 0, f);
    }
    pub fn dock_bottom_resizable(
        &mut self,
        height_logical: &Signal<i32>,
        min_l: i32,
        max_l: i32,
        f: impl FnOnce(&mut Ui<C>),
    ) {
        self.dock_resizable_impl(height_logical, min_l, max_l, 1, f);
    }

    fn dock_resizable_impl(
        &mut self,
        sig: &Signal<i32>,
        min_l: i32,
        max_l: i32,
        side: u8,
        f: impl FnOnce(&mut Ui<C>),
    ) {
        let (lo, hi) = (min_l.min(max_l), min_l.max(max_l));
        let cur_l = sig.get().clamp(lo, hi);
        let cur_px = scale_u32(cur_l, self.dpi_scale_q8_8);
        let split_px = scale_u32(
            self.theme.splitter_thickness_logical.max(1),
            self.dpi_scale_q8_8,
        )
        .max(1);
        let Some(node) = self.layout.current_mut() else {
            return;
        };
        let pane_rect = carve_dock_side(&mut node.avail_rect, cur_px, side);
        let split_rect = carve_dock_side(&mut node.avail_rect, split_px, side);
        let (tag, cursor, horiz, sign) = match side {
            2 => (TAG_SPLIT_L, CursorIcon::ResizeEW, true, 1i64),
            3 => (TAG_SPLIT_R, CursorIcon::ResizeEW, true, -1i64),
            0 => (TAG_SPLIT_T, CursorIcon::ResizeNS, false, 1i64),
            _ => (TAG_SPLIT_B, CursorIcon::ResizeNS, false, -1i64),
        };
        self.run_sub_rect(pane_rect, LayoutDir::Vertical, 0, f);
        let split_id = derive_scoped_id(sig.id().raw(), tag);
        let resp = self.control_at_rect(
            split_id,
            split_rect,
            Sense::HOVER | Sense::DRAG,
            true,
            |ctx, p| {
                if ctx.is_hovered() || ctx.is_active() {
                    ctx.set_cursor(cursor);
                }
                let c = if ctx.is_active() {
                    ctx.theme().accent
                } else if ctx.is_hovered() {
                    ctx.theme().border_strong
                } else {
                    ctx.theme().border
                };
                p.fill_rect(ctx.rect(), c);
            },
        );
        if resp.dragged {
            let d = (if horiz {
                resp.drag_delta_px.x
            } else {
                resp.drag_delta_px.y
            } as i64)
                .saturating_mul(sign);
            if d != 0 {
                let npx = (cur_px as i64).saturating_add(d).clamp(0, i32::MAX as i64) as i32;
                let nl = unscale_px_to_logical(npx, self.dpi_scale_q8_8).clamp(lo, hi);
                if nl != cur_l {
                    sig.set(nl);
                    self.needs_repaint = true;
                }
            }
        }
    }

    pub fn anchored(
        &mut self,
        base: (i32, i32),
        rect_l: (i32, i32, i32, i32),
        flags: AnchorFlags,
        f: impl FnOnce(&mut Ui<C>),
    ) {
        let r = compute_anchored_rect(
            self.layout.avail_rect(),
            base,
            rect_l,
            flags,
            self.dpi_scale_q8_8,
        );
        self.run_sub_rect(r, LayoutDir::Vertical, 0, f);
    }

    pub fn row(&mut self, gap_logical: i32, f: impl FnOnce(&mut Ui<C>)) {
        self.run_sub_rect(
            self.layout.avail_rect(),
            LayoutDir::Horizontal,
            scale_u32(gap_logical, self.dpi_scale_q8_8),
            f,
        );
    }

    pub fn col(&mut self, gap_logical: i32, f: impl FnOnce(&mut Ui<C>)) {
        self.run_sub_rect(
            self.layout.avail_rect(),
            LayoutDir::Vertical,
            scale_u32(gap_logical, self.dpi_scale_q8_8),
            f,
        );
    }

    fn flex_impl(
        &mut self,
        horiz: bool,
        gap_l: i32,
        specs: &[SizeSpec],
        mut build: impl FnMut(usize, &mut Ui<C>),
    ) {
        let gap_px = scale_u32(gap_l, self.dpi_scale_q8_8);
        let (parent, pclip) = (self.layout.avail_rect(), self.layout.clip_rect());
        let mut spans = Vec::with_capacity(specs.len());
        let (st, tot) = if horiz {
            (parent.x, parent.width)
        } else {
            (parent.y, parent.height)
        };
        distribute_flex_spans(
            st,
            tot,
            gap_px,
            horiz,
            specs,
            self.dpi_scale_q8_8,
            &mut spans,
        );
        for (idx, (pos, sz)) in spans.into_iter().enumerate() {
            let cell = if horiz {
                RectPx::new(pos, parent.y, sz, parent.height)
            } else {
                RectPx::new(parent.x, pos, parent.width, sz)
            };
            let clip = cell.intersect(&pclip).unwrap_or_default();
            self.layout.push(LayoutNode::from_cell(cell, clip));
            build(idx, self);
            self.layout.pop();
            if let Some(cur) = self.layout.current_mut() {
                cur.track_rect(cell);
            }
        }
    }

    pub fn row_flex(
        &mut self,
        gap_logical: i32,
        specs: &[SizeSpec],
        build_cell: impl FnMut(usize, &mut Ui<C>),
    ) {
        self.flex_impl(true, gap_logical, specs, build_cell);
    }

    pub fn col_flex(
        &mut self,
        gap_logical: i32,
        specs: &[SizeSpec],
        build_cell: impl FnMut(usize, &mut Ui<C>),
    ) {
        self.flex_impl(false, gap_logical, specs, build_cell);
    }

    pub fn scroll_area<K: crate::ui::types::IntoControlKey>(
        &mut self,
        key: K,
        size: SizeSpec,
        f: impl FnOnce(&mut Ui<C>),
    ) -> PointPx {
        let id = resolve_control_id(self.scope_salt, key);
        let init = self.memory.scroll_offset(id);
        self.run_scroll_area(id, init, size, f)
    }

    pub fn scroll_area_with_signal(
        &mut self,
        scroll_px: &Signal<PointPx>,
        size: SizeSpec,
        f: impl FnOnce(&mut Ui<C>),
    ) -> PointPx {
        let id = resolve_control_id(self.scope_salt, scroll_px);
        let init = scroll_px.get();
        let fin = self.run_scroll_area(id, init, size, f);
        if fin != init {
            scroll_px.set(fin);
        }
        fin
    }

    fn run_scroll_area(
        &mut self,
        id: ControlId,
        init: PointPx,
        size: SizeSpec,
        f: impl FnOnce(&mut Ui<C>),
    ) -> PointPx {
        let vp = self.layout.allocate_rect(size, self.dpi_scale_q8_8);
        let pclip = self.layout.clip_rect();
        let clip = vp.intersect(&pclip).unwrap_or_default();
        let cur = self.memory.prepare_scroll(id, init, vp, pclip);
        self.memory.register_hit(
            self.current_layer,
            id,
            vp,
            pclip,
            Sense::SCROLL,
            !self.disabled,
        );
        self.layout.push(LayoutNode::scrolled(vp, clip, cur));
        f(self);
        let cnt = self
            .layout
            .pop()
            .map(|n| n.content_size_px())
            .unwrap_or((0, 0));
        let fin = self.memory.finish_scroll(id, cur, vp, cnt);
        if fin != init {
            self.needs_repaint = true;
        }
        fin
    }
}

pub(crate) fn wheel_q8_to_px(delta_q8: i32, dpi_q8_8: u16) -> i32 {
    if delta_q8 == 0 {
        return 0;
    }
    let per_notch = scale_logical_to_px(40, dpi_q8_8).max(1) as i64;
    let prod = (delta_q8 as i64).saturating_mul(per_notch);
    let mag = (prod.unsigned_abs().saturating_add(128)) >> 8;
    let s = if prod >= 0 {
        mag.min(i32::MAX as u64) as i32
    } else {
        -((mag.min(i32::MAX as u64)) as i32)
    };
    if s == 0 {
        if delta_q8 > 0 { 1 } else { -1 }
    } else {
        s
    }
}
