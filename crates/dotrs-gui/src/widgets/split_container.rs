//! 水平・垂直の純整数ドラッグ分割コンテナ（論理ピクセル・Basis Points 両対応）。

use dotrs_gui_pal::{CursorIcon, KeyCode, KeyMod};

use crate::color::{PointPx, RectPx};
use crate::reactive::Signal;
use crate::ui::context::Ui;
use crate::ui::input_state::UiMemory;
use crate::ui::layout::{scale_logical_to_px, unscale_px_to_logical};
use crate::ui::types::{
    ControlId, ControlResponse, IntoControlKey, Sense, SizeSpec, UiCmd, derive_scoped_id,
    resolve_control_id,
};
use crate::widgets::window_chrome::clamp_i32_safe;

const DEFAULT_MIN_PANE: i32 = 48;
const DEFAULT_SPLITTER_THICKNESS: i32 = 6;
const MIN_SPLITTER_THICKNESS: i32 = 2;
const DEFAULT_RATIO_BP: u16 = 5_000;
const MAX_RATIO_BP: u16 = 10_000;
const KEY_STEP_LOGICAL: i32 = 8;
const KEY_STEP_RATIO_BP: i32 = 200;

/// 分割コンテナの分割軸。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SplitAxis {
    #[default]
    Horizontal,
    Vertical,
}

/// `SplitContainer::show` が返す各領域矩形とリサイズ有無。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitContainerResponse {
    pub splitter_response: ControlResponse,
    pub first_rect: RectPx,
    pub splitter_rect: RectPx,
    pub second_rect: RectPx,
    pub resized: bool,
}

#[derive(Clone, Copy)]
enum SplitBinding<'a> {
    FirstLogical(&'a Signal<i32>),
    RatioBp(&'a Signal<u16>),
}

#[derive(Clone, Copy, Default)]
struct SplitterDragState {
    dragging: bool,
    origin_ptr_axis_px: i32,
    origin_first_px: i32,
    initial_logical: Option<i32>,
}

fn sync_st(m: &mut UiMemory, id: ControlId, set: Option<SplitterDragState>) -> SplitterDragState {
    m.bridge
        .with_state_mut(id, SplitterDragState::default, |s| {
            if let Some(v) = set {
                *s = v;
            }
            *s
        })
}

/// 論理ピクセル固定幅または比率 Basis Points でペインを分割するコンテナ。
#[derive(Clone, Copy)]
pub struct SplitContainer<'a> {
    axis: SplitAxis,
    binding: SplitBinding<'a>,
    min_first_logical: i32,
    min_second_logical: i32,
    splitter_thickness_logical: i32,
    default_first_logical: Option<i32>,
    default_ratio_bp: u16,
    size: SizeSpec,
    enabled: bool,
}

impl<'a> SplitContainer<'a> {
    pub const fn with_first_logical(axis: SplitAxis, first_size_logical: &'a Signal<i32>) -> Self {
        Self {
            axis,
            binding: SplitBinding::FirstLogical(first_size_logical),
            min_first_logical: DEFAULT_MIN_PANE,
            min_second_logical: DEFAULT_MIN_PANE,
            splitter_thickness_logical: DEFAULT_SPLITTER_THICKNESS,
            default_first_logical: None,
            default_ratio_bp: DEFAULT_RATIO_BP,
            size: SizeSpec::FILL,
            enabled: true,
        }
    }
    pub const fn with_ratio_bp(axis: SplitAxis, ratio_bp: &'a Signal<u16>) -> Self {
        Self {
            axis,
            binding: SplitBinding::RatioBp(ratio_bp),
            min_first_logical: DEFAULT_MIN_PANE,
            min_second_logical: DEFAULT_MIN_PANE,
            splitter_thickness_logical: DEFAULT_SPLITTER_THICKNESS,
            default_first_logical: None,
            default_ratio_bp: DEFAULT_RATIO_BP,
            size: SizeSpec::FILL,
            enabled: true,
        }
    }
    pub const fn min_sizes_logical(mut self, min_first: i32, min_second: i32) -> Self {
        self.min_first_logical = if min_first < 0 { 0 } else { min_first };
        self.min_second_logical = if min_second < 0 { 0 } else { min_second };
        self
    }
    pub const fn splitter_thickness_logical(mut self, t: i32) -> Self {
        self.splitter_thickness_logical = if t < MIN_SPLITTER_THICKNESS {
            MIN_SPLITTER_THICKNESS
        } else {
            t
        };
        self
    }
    pub const fn default_first_logical(mut self, d: i32) -> Self {
        self.default_first_logical = Some(d);
        self
    }
    pub const fn default_ratio_bp(mut self, bp: u16) -> Self {
        self.default_ratio_bp = if bp > MAX_RATIO_BP { MAX_RATIO_BP } else { bp };
        self
    }
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = size;
        self
    }
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn show<C: UiCmd, K: IntoControlKey, F1, F2>(
        self,
        ui: &mut Ui<C>,
        key: K,
        build_first: F1,
        build_second: F2,
    ) -> SplitContainerResponse
    where
        F1: FnOnce(&mut Ui<C>),
        F2: FnOnce(&mut Ui<C>),
    {
        let split_id = resolve_control_id(ui.scope_salt, key);
        let (splitter_response, first_rect, splitter_rect, second_rect, resized) =
            self.run_bar(ui, split_id);
        ui.with_id(derive_scoped_id(split_id.0, 0), |c| {
            c.scope_rect(first_rect, true, build_first)
        });
        ui.with_id(derive_scoped_id(split_id.0, 1), |c| {
            c.scope_rect(second_rect, true, build_second)
        });
        SplitContainerResponse {
            splitter_response,
            first_rect,
            splitter_rect,
            second_rect,
            resized,
        }
    }

    fn run_bar<C: UiCmd>(
        &self,
        ui: &mut Ui<C>,
        split_id: ControlId,
    ) -> (ControlResponse, RectPx, RectPx, RectPx, bool) {
        let (outer, dpi) = (ui.allocate_space(self.size), ui.dpi_scale_q8_8());
        let is_h = self.axis == SplitAxis::Horizontal;
        let total = (if is_h { outer.width } else { outer.height }).min(i32::MAX as u32) as i32;
        let sp_px = clamp_i32_safe(
            scale_logical_to_px(self.splitter_thickness_logical, dpi),
            0,
            total,
        );
        let avail = total.saturating_sub(sp_px);
        let (mf, ms) = (
            scale_logical_to_px(self.min_first_logical, dpi).max(0),
            scale_logical_to_px(self.min_second_logical, dpi).max(0),
        );
        let (lo, hi) = if mf.saturating_add(ms) <= avail {
            (mf, avail.saturating_sub(ms))
        } else {
            let p = ((avail as i64).saturating_mul(mf as i64)
                / (mf.saturating_add(ms).max(1) as i64)) as i32;
            (p, p)
        };
        let init = match self.binding {
            SplitBinding::FirstLogical(s) => {
                clamp_i32_safe(scale_logical_to_px(s.get(), dpi), lo, hi)
            }
            SplitBinding::RatioBp(s) => ratio_to_px(s.get(), avail, lo, hi),
        };
        let (_, init_sr, _) = split_rects(outer, self.axis, init, sp_px, avail);
        let (mut final_px, mut resized) = (init, false);
        let mut st = sync_st(ui.memory, split_id, None);
        let sense = Sense::HOVER | Sense::CLICK | Sense::DRAG | Sense::KEY_FOCUS;
        let resp = ui.control_at_rect(split_id, init_sr, sense, self.enabled, |ctx, p| {
            let en = self.enabled && !ctx.is_disabled();
            if let SplitBinding::FirstLogical(sig) = self.binding
                && st.initial_logical.is_none()
            {
                st.initial_logical = Some(sig.get());
            }
            let mut cur = init;
            if en {
                if ctx.pointer_pressed()
                    && let Some(pos) = ctx.pointer_press_pos_px().or_else(|| ctx.pointer_pos_px())
                {
                    st.dragging = true;
                    st.origin_ptr_axis_px = if is_h { pos.x } else { pos.y };
                    st.origin_first_px = cur;
                }
                if st.dragging
                    && (ctx.is_active() || ctx.drag_released())
                    && let Some(pos) = ctx.pointer_pos_px()
                {
                    let pa = if is_h { pos.x } else { pos.y };
                    cur = clamp_i32_safe(
                        st.origin_first_px
                            .saturating_add(pa.saturating_sub(st.origin_ptr_axis_px)),
                        lo,
                        hi,
                    );
                    resized |= write_px(self.binding, cur, avail, dpi);
                }
                if ctx.drag_released() || !ctx.is_active() {
                    st.dragging = false;
                }
                if ctx.double_clicked() {
                    let dl = self.default_first_logical.or(st.initial_logical);
                    cur = match self.binding {
                        SplitBinding::FirstLogical(s) => clamp_i32_safe(
                            scale_logical_to_px(dl.unwrap_or_else(|| s.get()), dpi),
                            lo,
                            hi,
                        ),
                        SplitBinding::RatioBp(_) => {
                            ratio_to_px(self.default_ratio_bp, avail, lo, hi)
                        }
                    };
                    resized |=
                        write_reset(self.binding, dl, self.default_ratio_bp, cur, avail, dpi);
                    st.dragging = false;
                }
                if ctx.has_focus() {
                    let dir = key_step(&ctx.memory.frame.keys, self.axis);
                    if dir != 0
                        && let Some(np) = apply_key(self.binding, dir, cur, avail, dpi, lo, hi)
                    {
                        cur = np;
                        resized = true;
                    }
                }
                if resized {
                    ctx.request_repaint();
                }
                if ctx.is_hovered() || ctx.is_active() || st.dragging {
                    ctx.set_cursor(if is_h {
                        CursorIcon::ResizeEW
                    } else {
                        CursorIcon::ResizeNS
                    });
                }
            } else {
                st.dragging = false;
            }
            final_px = cur;
            let (_, dr, _) = split_rects(outer, self.axis, cur, sp_px, avail);
            if !dr.is_empty() {
                let th = ctx.theme();
                let bg = if !en {
                    th.border
                } else if ctx.is_active() {
                    th.accent
                } else if ctx.is_hovered() {
                    th.accent_hover
                } else {
                    th.surface
                };
                p.fill_rect(dr, bg);
                p.border_rect(
                    dr,
                    1,
                    if en && ctx.has_focus() {
                        th.focus_ring
                    } else {
                        th.border
                    },
                );
                let grip = if !en {
                    th.fg_disabled
                } else if ctx.is_active() || ctx.is_hovered() {
                    th.fg_on_accent
                } else {
                    th.border_strong
                };
                let (cx, cy, h) = (
                    dr.x.saturating_add((dr.width / 2) as i32),
                    dr.y.saturating_add((dr.height / 2) as i32),
                    scale_logical_to_px(12, dpi).max(6),
                );
                if is_h {
                    p.line(
                        PointPx::new(cx, cy.saturating_sub(h)),
                        PointPx::new(cx, cy.saturating_add(h)),
                        1,
                        grip,
                    );
                } else {
                    p.line(
                        PointPx::new(cx.saturating_sub(h), cy),
                        PointPx::new(cx.saturating_add(h), cy),
                        1,
                        grip,
                    );
                }
            }
        });
        sync_st(ui.memory, split_id, Some(st));
        let (r1, sr, r2) = split_rects(outer, self.axis, final_px, sp_px, avail);
        (resp, r1, sr, r2, resized)
    }
}

fn ratio_to_px(bp: u16, avail: i32, lo: i32, hi: i32) -> i32 {
    let raw = ((avail as i64)
        .saturating_mul(bp.min(MAX_RATIO_BP) as i64)
        .saturating_add(5_000)
        / 10_000) as i32;
    clamp_i32_safe(raw, lo, hi)
}
fn px_to_bp(px: i32, avail: i32) -> u16 {
    if avail <= 0 {
        return DEFAULT_RATIO_BP;
    }
    let a = avail as i64;
    (((px as i64).saturating_mul(MAX_RATIO_BP as i64) + a / 2) / a).clamp(0, MAX_RATIO_BP as i64)
        as u16
}
fn set_i32(s: &Signal<i32>, v: i32) -> bool {
    let c = v != s.get();
    if c {
        s.set(v);
    }
    c
}
fn set_u16(s: &Signal<u16>, v: u16) -> bool {
    let c = v != s.get();
    if c {
        s.set(v);
    }
    c
}

fn write_px(b: SplitBinding<'_>, px: i32, avail: i32, dpi: u16) -> bool {
    match b {
        SplitBinding::FirstLogical(s) => set_i32(s, unscale_px_to_logical(px, dpi).max(0)),
        SplitBinding::RatioBp(s) if avail > 0 => set_u16(s, px_to_bp(px, avail)),
        SplitBinding::RatioBp(_) => false,
    }
}
fn write_reset(
    b: SplitBinding<'_>,
    dl: Option<i32>,
    dbp: u16,
    rpx: i32,
    avail: i32,
    dpi: u16,
) -> bool {
    match b {
        SplitBinding::FirstLogical(s) => set_i32(
            s,
            match dl {
                Some(d) if scale_logical_to_px(d, dpi) == rpx => d.max(0),
                _ => unscale_px_to_logical(rpx, dpi).max(0),
            },
        ),
        SplitBinding::RatioBp(s) => {
            let db = dbp.min(MAX_RATIO_BP);
            set_u16(
                s,
                if avail <= 0 || ratio_to_px(db, avail, 0, avail) == rpx {
                    db
                } else {
                    px_to_bp(rpx, avail)
                },
            )
        }
    }
}
fn key_step(keys: &[(KeyCode, KeyMod, bool)], axis: SplitAxis) -> i32 {
    let mut dir = 0i32;
    for &(k, m, c) in keys {
        if c || m.contains(KeyMod::CTRL) || m.contains(KeyMod::ALT) {
            continue;
        }
        dir = match (axis, k) {
            (SplitAxis::Horizontal, KeyCode::Left) | (SplitAxis::Vertical, KeyCode::Up) => -1,
            (SplitAxis::Horizontal, KeyCode::Right) | (SplitAxis::Vertical, KeyCode::Down) => 1,
            _ => dir,
        };
    }
    dir
}
fn apply_key(
    b: SplitBinding<'_>,
    dir: i32,
    cur: i32,
    avail: i32,
    dpi: u16,
    lo: i32,
    hi: i32,
) -> Option<i32> {
    match b {
        SplitBinding::FirstLogical(s) => {
            let np = clamp_i32_safe(
                cur.saturating_add(
                    scale_logical_to_px(KEY_STEP_LOGICAL, dpi)
                        .max(1)
                        .saturating_mul(dir),
                ),
                lo,
                hi,
            );
            set_i32(s, unscale_px_to_logical(np, dpi).max(0)).then_some(np)
        }
        SplitBinding::RatioBp(s) => {
            let bp = clamp_i32_safe(
                (s.get() as i32).saturating_add(KEY_STEP_RATIO_BP.saturating_mul(dir)),
                0,
                MAX_RATIO_BP as i32,
            ) as u16;
            let np = ratio_to_px(bp, avail, lo, hi);
            set_u16(s, px_to_bp(np, avail)).then_some(np)
        }
    }
}
fn split_rects(
    outer: RectPx,
    axis: SplitAxis,
    first: i32,
    sp: i32,
    avail: i32,
) -> (RectPx, RectPx, RectPx) {
    let (f, sp, s, ox, oy) = (
        first.max(0),
        sp.max(0),
        avail.saturating_sub(first.max(0)).max(0),
        outer.x,
        outer.y,
    );
    match axis {
        SplitAxis::Horizontal => (
            RectPx::new(ox, oy, f as u32, outer.height),
            RectPx::new(ox.saturating_add(f), oy, sp as u32, outer.height),
            RectPx::new(
                ox.saturating_add(f).saturating_add(sp),
                oy,
                s as u32,
                outer.height,
            ),
        ),
        SplitAxis::Vertical => (
            RectPx::new(ox, oy, outer.width, f as u32),
            RectPx::new(ox, oy.saturating_add(f), outer.width, sp as u32),
            RectPx::new(
                ox,
                oy.saturating_add(f).saturating_add(sp),
                outer.width,
                s as u32,
            ),
        ),
    }
}

impl<C: UiCmd> Ui<'_, C> {
    pub fn split_horizontal<F1, F2>(
        &mut self,
        left: &Signal<i32>,
        f1: F1,
        f2: F2,
    ) -> SplitContainerResponse
    where
        F1: FnOnce(&mut Ui<C>),
        F2: FnOnce(&mut Ui<C>),
    {
        SplitContainer::with_first_logical(SplitAxis::Horizontal, left).show(self, left, f1, f2)
    }
    pub fn split_vertical<F1, F2>(
        &mut self,
        top: &Signal<i32>,
        f1: F1,
        f2: F2,
    ) -> SplitContainerResponse
    where
        F1: FnOnce(&mut Ui<C>),
        F2: FnOnce(&mut Ui<C>),
    {
        SplitContainer::with_first_logical(SplitAxis::Vertical, top).show(self, top, f1, f2)
    }
    pub fn split_container<'a, K: IntoControlKey, F1, F2>(
        &mut self,
        key: K,
        c: SplitContainer<'a>,
        f1: F1,
        f2: F2,
    ) -> SplitContainerResponse
    where
        F1: FnOnce(&mut Ui<C>),
        F2: FnOnce(&mut Ui<C>),
    {
        c.show(self, key, f1, f2)
    }
}
