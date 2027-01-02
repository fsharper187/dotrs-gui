//! 内部窓クロームのタイトルバー配置・操作・ボタンヒット判定・純整数ベクタ描画。

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::resources::FontSlotId;
use crate::ui::context::{ControlCtx, Ui};
use crate::ui::painter::Painter;
use crate::ui::types::{ControlId, Sense, UiCmd, rect_contains_point};
use crate::widgets::label::{LabelAlignH, render_text_in_rect};
use crate::widgets::window_chrome::{
    ChromeDragKind, ChromeDragState, ResizeEdge, SLIM_TITLE_HEIGHT_LOGICAL,
    STANDARD_TITLE_HEIGHT_LOGICAL, apply_resize_drag_px, clamp_window_in_bounds,
    compute_edge_strips, cursor_for_resize_edge, derive_chrome_id, hit_test_resize_edge,
    logical_to_px, snap_rect_to_bounds,
};

const TAG_TITLE: u64 = 0x5743_544C_3031;
const EDGE_TAGS: [u64; 3] = [0x5743_454C_3032, 0x5743_4552_3033, 0x5743_4542_3034];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ChromeStyle {
    #[default]
    Standard,
    SlimTool,
}

impl ChromeStyle {
    pub(crate) const fn title_height_logical(self) -> i32 {
        match self {
            Self::Standard => STANDARD_TITLE_HEIGHT_LOGICAL,
            Self::SlimTool => SLIM_TITLE_HEIGHT_LOGICAL,
        }
    }
    pub(crate) fn title_height_px(self, dpi: u16) -> i32 {
        logical_to_px(self.title_height_logical(), dpi).max(16)
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct ChromeButtonsSpec {
    pub(crate) show_collapse: bool,
    pub(crate) is_collapsed: bool,
    pub(crate) show_minimize: bool,
    pub(crate) show_maximize: bool,
    pub(crate) is_maximized: bool,
    pub(crate) show_close: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ChromeButton {
    #[default]
    None,
    Collapse,
    Minimize,
    Maximize,
    Close,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct ChromeLayout {
    pub(crate) outer_rect: RectPx,
    pub(crate) title_rect: RectPx,
    pub(crate) title_text_rect: RectPx,
    pub(crate) body_rect: RectPx,
    pub(crate) collapse_btn: Option<RectPx>,
    pub(crate) minimize_btn: Option<RectPx>,
    pub(crate) maximize_btn: Option<RectPx>,
    pub(crate) close_btn: Option<RectPx>,
}

pub(crate) struct ChromeStepConfig {
    pub(crate) outer: RectPx,
    pub(crate) bounds: RectPx,
    pub(crate) spec: ChromeButtonsSpec,
    pub(crate) title_h: i32,
    pub(crate) bgrip: i32,
    pub(crate) cgrip: i32,
    pub(crate) min_wp: i32,
    pub(crate) min_hp: i32,
    pub(crate) min_grab: i32,
    pub(crate) snap_px: i32,
    pub(crate) is_active: bool,
    pub(crate) occ_ptr: bool,
    pub(crate) occ_press: bool,
    pub(crate) can_move: bool,
    pub(crate) can_resize_title: bool,
    pub(crate) cur_ptr: Option<PointPx>,
    pub(crate) any_press: Option<PointPx>,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct ChromeStepOut {
    pub(crate) clicked_btn: ChromeButton,
    pub(crate) dbl_clicked_title: bool,
    pub(crate) moved_rect: Option<RectPx>,
    pub(crate) resized_rect: Option<RectPx>,
}

/// クローム各部の物理矩形を算出します。
pub(crate) fn compute_chrome_layout(
    outer: RectPx,
    style: ChromeStyle,
    spec: ChromeButtonsSpec,
    dpi: u16,
    is_collapsed: bool,
) -> ChromeLayout {
    if outer.is_empty() {
        return ChromeLayout::default();
    }
    let b = logical_to_px(1, dpi).max(1) as u32;
    let db = b.saturating_mul(2);
    let (ix, iy) = (
        outer.x.saturating_add(b as i32),
        outer.y.saturating_add(b as i32),
    );
    let iw = outer.width.saturating_sub(db);
    let th = (style.title_height_px(dpi).max(1) as u32).min(outer.height);
    let tih = th
        .saturating_sub(db)
        .max(1)
        .min(outer.height.saturating_sub(db).max(1));
    let title_rect = RectPx::new(ix, iy, iw, tih);
    let body_rect = if is_collapsed || outer.height <= th.saturating_add(b) {
        RectPx::default()
    } else {
        RectPx::new(
            ix,
            outer.y.saturating_add(th as i32),
            iw,
            outer.height.saturating_sub(th).saturating_sub(b),
        )
    };
    let bw = logical_to_px(
        match style {
            ChromeStyle::Standard => 22,
            ChromeStyle::SlimTool => 18,
        },
        dpi,
    )
    .max(12) as u32;
    let (mut le, mut re) = (
        title_rect.x,
        title_rect.x.saturating_add(title_rect.width as i32),
    );
    let mut carve_r = |show: bool| -> Option<RectPx> {
        let w = bw.min(re.saturating_sub(le).max(0) as u32);
        (show && w > 0).then(|| {
            re = re.saturating_sub(w as i32);
            RectPx::new(re, title_rect.y, w, title_rect.height)
        })
    };
    let (close_btn, maximize_btn, minimize_btn) = (
        carve_r(spec.show_close),
        carve_r(spec.show_maximize),
        carve_r(spec.show_minimize),
    );
    let cw = bw.min(re.saturating_sub(le).max(0) as u32);
    let collapse_btn = (spec.show_collapse && cw > 0).then(|| {
        let r = RectPx::new(le, title_rect.y, cw, title_rect.height);
        le = le.saturating_add(cw as i32);
        r
    });
    let (tx, ty) = (
        le.saturating_add(logical_to_px(if collapse_btn.is_some() { 2 } else { 6 }, dpi).max(0))
            .min(re),
        title_rect.y,
    );
    let tr = re.saturating_sub(logical_to_px(4, dpi).max(0)).max(tx);
    let title_text_rect = RectPx::new(
        tx,
        ty,
        tr.saturating_sub(tx).max(0) as u32,
        title_rect.height,
    );
    ChromeLayout {
        outer_rect: outer,
        title_rect,
        title_text_rect,
        body_rect,
        collapse_btn,
        minimize_btn,
        maximize_btn,
        close_btn,
    }
}

pub(crate) fn hit_test_chrome_buttons(layout: &ChromeLayout, pos: PointPx) -> ChromeButton {
    let hit = |r: Option<RectPx>| r.is_some_and(|rr| rect_contains_point(rr, pos));
    if hit(layout.close_btn) {
        ChromeButton::Close
    } else if hit(layout.maximize_btn) {
        ChromeButton::Maximize
    } else if hit(layout.minimize_btn) {
        ChromeButton::Minimize
    } else if hit(layout.collapse_btn) {
        ChromeButton::Collapse
    } else {
        ChromeButton::None
    }
}

/// 共通タイトルバーの描画・ボタン押下・移動・上端リサイズを一括実行します。
pub(crate) fn run_chrome_header<C: UiCmd>(
    ui: &mut Ui<C>,
    win_id: ControlId,
    title: &str,
    lay: &ChromeLayout,
    cfg: &ChromeStepConfig,
    drag: &mut ChromeDragState,
) -> ChromeStepOut {
    let mut out = ChromeStepOut::default();
    let tresp = ui.control_at_rect(
        derive_chrome_id(win_id, TAG_TITLE),
        lay.title_rect,
        Sense::HOVER | Sense::CLICK | Sense::DRAG,
        true,
        |ctx, p| {
            let hov = if !cfg.occ_ptr && ctx.is_hovered() {
                cfg.cur_ptr
                    .map(|pt| hit_test_chrome_buttons(lay, pt))
                    .unwrap_or(ChromeButton::None)
            } else {
                ChromeButton::None
            };
            let prs = if drag.source == 1 && ctx.is_active() {
                drag.btn
            } else {
                ChromeButton::None
            };
            if !cfg.occ_ptr && cfg.can_resize_title {
                let e = if drag.source == 1 && drag.kind == ChromeDragKind::Resize {
                    drag.edge
                } else if hov == ChromeButton::None && ctx.is_hovered() {
                    cfg.cur_ptr
                        .map(|pt| hit_test_resize_edge(cfg.outer, pt, cfg.bgrip, cfg.cgrip))
                        .unwrap_or(ResizeEdge::None)
                } else {
                    ResizeEdge::None
                };
                if let Some(icon) = cursor_for_resize_edge(e) {
                    ctx.set_cursor(icon);
                }
            }
            paint_window_chrome(ctx, p, lay, title, cfg.spec, cfg.is_active, hov, prs);
        },
    );
    if tresp.drag_started
        && !cfg.occ_press
        && let Some(pp) = cfg.any_press.or(cfg.cur_ptr)
    {
        let btn = hit_test_chrome_buttons(lay, pp);
        let edge = if btn == ChromeButton::None && cfg.can_resize_title {
            hit_test_resize_edge(cfg.outer, pp, cfg.bgrip, cfg.cgrip)
        } else {
            ResizeEdge::None
        };
        let kind = if btn != ChromeButton::None {
            ChromeDragKind::Button
        } else if edge != ResizeEdge::None {
            ChromeDragKind::Resize
        } else if cfg.can_move {
            ChromeDragKind::Move
        } else {
            ChromeDragKind::None
        };
        *drag = ChromeDragState {
            source: 1,
            kind,
            btn,
            edge,
            origin_rect: cfg.outer,
            origin_ptr: pp,
        };
    }
    if tresp.dragged
        && drag.source == 1
        && let Some(pt) = cfg.cur_ptr
    {
        let dx = pt.x.saturating_sub(drag.origin_ptr.x);
        let dy = pt.y.saturating_sub(drag.origin_ptr.y);
        match drag.kind {
            ChromeDragKind::Move => {
                let o = drag.origin_rect;
                let mv = RectPx::new(
                    o.x.saturating_add(dx),
                    o.y.saturating_add(dy),
                    o.width,
                    o.height,
                );
                let snapped = snap_rect_to_bounds(mv, cfg.bounds, cfg.snap_px);
                out.moved_rect = Some(clamp_window_in_bounds(
                    snapped,
                    cfg.bounds,
                    cfg.title_h,
                    cfg.min_grab,
                ));
            }
            ChromeDragKind::Resize => {
                out.resized_rect = Some(apply_resize_drag_px(
                    drag.origin_rect,
                    drag.edge,
                    dx,
                    dy,
                    cfg.min_wp,
                    cfg.min_hp,
                    Some(cfg.bounds),
                ));
            }
            ChromeDragKind::None | ChromeDragKind::Button => {}
        }
    }
    if tresp.clicked && !cfg.occ_ptr {
        let rel = cfg
            .cur_ptr
            .map_or(ChromeButton::None, |pt| hit_test_chrome_buttons(lay, pt));
        let hit = if drag.btn != ChromeButton::None {
            drag.btn
        } else {
            rel
        };
        if hit == rel {
            out.clicked_btn = hit;
        }
    }
    if tresp.double_clicked
        && !cfg.occ_ptr
        && cfg
            .cur_ptr
            .is_some_and(|pt| hit_test_chrome_buttons(lay, pt) == ChromeButton::None)
    {
        out.dbl_clicked_title = true;
    }
    if drag.source == 1 && (tresp.drag_released || !tresp.active) {
        *drag = ChromeDragState::default();
    }
    out
}

/// 左・右・下の 3 辺リサイズグリップを一括実行します。
pub(crate) fn run_resize_strips<C: UiCmd>(
    ui: &mut Ui<C>,
    win_id: ControlId,
    cfg: &ChromeStepConfig,
    drag: &mut ChromeDragState,
) -> Option<RectPx> {
    let mut out = None;
    for (idx, (tag, sr)) in EDGE_TAGS
        .into_iter()
        .zip(compute_edge_strips(cfg.outer, cfg.title_h, cfg.bgrip))
        .enumerate()
    {
        if sr.is_empty() {
            continue;
        }
        let src = (idx as u8).saturating_add(2);
        let resp = ui.control_at_rect(
            derive_chrome_id(win_id, tag),
            sr,
            Sense::HOVER | Sense::DRAG,
            true,
            |ctx, _| {
                let e = if drag.source == src && ctx.is_active() {
                    drag.edge
                } else if !cfg.occ_ptr && ctx.is_hovered() {
                    cfg.cur_ptr
                        .map(|pt| hit_test_resize_edge(cfg.outer, pt, cfg.bgrip, cfg.cgrip))
                        .unwrap_or(ResizeEdge::None)
                } else {
                    ResizeEdge::None
                };
                if let Some(icon) = cursor_for_resize_edge(e) {
                    ctx.set_cursor(icon);
                }
            },
        );
        if resp.drag_started
            && !cfg.occ_press
            && let Some(pp) = cfg.any_press.or(cfg.cur_ptr)
        {
            let e = hit_test_resize_edge(cfg.outer, pp, cfg.bgrip, cfg.cgrip);
            if e != ResizeEdge::None {
                *drag = ChromeDragState {
                    source: src,
                    kind: ChromeDragKind::Resize,
                    btn: ChromeButton::None,
                    edge: e,
                    origin_rect: cfg.outer,
                    origin_ptr: pp,
                };
            }
        }
        if resp.dragged
            && drag.source == src
            && let Some(pt) = cfg.cur_ptr
        {
            let dx = pt.x.saturating_sub(drag.origin_ptr.x);
            let dy = pt.y.saturating_sub(drag.origin_ptr.y);
            out = Some(apply_resize_drag_px(
                drag.origin_rect,
                drag.edge,
                dx,
                dy,
                cfg.min_wp,
                cfg.min_hp,
                Some(cfg.bounds),
            ));
        }
        if drag.source == src && (resp.drag_released || !resp.active) {
            *drag = ChromeDragState::default();
        }
    }
    out
}

/// 不透明内部窓の背景・外枠・タイトルバー・各種ベクタボタンを描画します。
#[allow(clippy::too_many_arguments)]
fn paint_window_chrome<C: UiCmd>(
    ctx: &ControlCtx<'_, C>,
    p: &mut Painter<'_>,
    layout: &ChromeLayout,
    title: &str,
    spec: ChromeButtonsSpec,
    is_active: bool,
    hov: ChromeButton,
    prs: ChromeButton,
) {
    if layout.outer_rect.is_empty() {
        return;
    }
    let theme = ctx.theme();
    let bpx = logical_to_px(1, ctx.dpi_scale_q8_8()).max(1) as u32;
    p.fill_rect(layout.outer_rect, theme.panel_bg);
    let (bg, fg, bcol) = if is_active {
        (theme.accent, theme.fg_on_accent, theme.accent)
    } else {
        (theme.surface, theme.fg_muted, theme.border_strong)
    };
    p.fill_rect(layout.title_rect, bg);
    if !layout.body_rect.is_empty() {
        let dy = layout
            .title_rect
            .y
            .saturating_add(layout.title_rect.height as i32);
        p.fill_rect(
            RectPx::new(layout.title_rect.x, dy, layout.title_rect.width, bpx),
            bcol,
        );
    }
    p.border_rect(layout.outer_rect, bpx, bcol);
    let btn_bg = |btn: ChromeButton| {
        if prs == btn {
            ColorBgra8::from_rgba_straight(255, 255, 255, 76)
        } else if hov == btn {
            ColorBgra8::from_rgba_straight(255, 255, 255, 42)
        } else {
            ColorBgra8::TRANSPARENT
        }
    };
    if let Some(r) = layout.collapse_btn {
        p.fill_rect(r, btn_bg(ChromeButton::Collapse));
        let (cx, cy) = (
            r.x.saturating_add((r.width / 2) as i32),
            r.y.saturating_add((r.height / 2) as i32),
        );
        let s = (r.width.min(r.height) / 4).clamp(2, 5) as i32;
        let (p0, p1, p2) = if spec.is_collapsed {
            (
                PointPx::new(cx.saturating_sub(s / 2), cy.saturating_sub(s)),
                PointPx::new(cx.saturating_sub(s / 2), cy.saturating_add(s)),
                PointPx::new(cx.saturating_add(s), cy),
            )
        } else {
            (
                PointPx::new(cx.saturating_sub(s), cy.saturating_sub(s / 2)),
                PointPx::new(cx.saturating_add(s), cy.saturating_sub(s / 2)),
                PointPx::new(cx, cy.saturating_add(s)),
            )
        };
        p.fill_triangle(p0, p1, p2, fg);
    }
    if let Some(r) = layout.minimize_btn {
        p.fill_rect(r, btn_bg(ChromeButton::Minimize));
        let w = ((r.width * 2) / 5).max(6);
        let x = r.x.saturating_add((r.width.saturating_sub(w) / 2) as i32);
        let y =
            r.y.saturating_add(((r.height * 2) / 3).min(r.height.saturating_sub(bpx)) as i32);
        p.fill_rect(RectPx::new(x, y, w, bpx), fg);
    }
    if let Some(r) = layout.maximize_btn {
        p.fill_rect(r, btn_bg(ChromeButton::Maximize));
        let s = (r.width.min(r.height) / 2).clamp(6, 12);
        let x = r.x.saturating_add((r.width.saturating_sub(s) / 2) as i32);
        let y = r.y.saturating_add((r.height.saturating_sub(s) / 2) as i32);
        if spec.is_maximized {
            let sub = s.saturating_sub(2);
            p.border_rect(
                RectPx::new(x.saturating_add(2), y.saturating_sub(1), sub, sub),
                bpx,
                fg,
            );
            let fr = RectPx::new(x.saturating_sub(1), y.saturating_add(2), sub, sub);
            p.fill_rect(fr, bg);
            p.border_rect(fr, bpx, fg);
        } else {
            p.border_rect(RectPx::new(x, y, s, s), bpx, fg);
        }
    }
    if let Some(r) = layout.close_btn {
        let (cfg, cbg) = if prs == ChromeButton::Close {
            (
                ColorBgra8::WHITE,
                ColorBgra8::from_premul(
                    ((theme.danger.b as u32 * 80) / 100) as u8,
                    ((theme.danger.g as u32 * 80) / 100) as u8,
                    ((theme.danger.r as u32 * 80) / 100) as u8,
                    theme.danger.a,
                ),
            )
        } else if hov == ChromeButton::Close {
            (ColorBgra8::WHITE, theme.danger)
        } else {
            (fg, ColorBgra8::TRANSPARENT)
        };
        p.fill_rect(r, cbg);
        paint_close_glyph(p, r, cfg, bpx);
    }
    render_text_in_rect(
        ctx,
        p,
        layout.title_text_rect,
        FontSlotId::TIER0,
        0,
        title,
        fg,
        LabelAlignH::Left,
        false,
    );
}

pub(crate) fn paint_close_glyph(p: &mut Painter<'_>, r: RectPx, fg: ColorBgra8, thick: u32) {
    let lw = thick.max(2);
    let h = (r.width.min(r.height) / 4).clamp(3, 5) as i32;
    let cx = r.x.saturating_add((r.width / 2) as i32);
    let cy = r.y.saturating_add((r.height / 2) as i32);
    let (x0, y0) = (cx.saturating_sub(h), cy.saturating_sub(h));
    let (x1, y1) = (cx.saturating_add(h), cy.saturating_add(h));
    p.line(PointPx::new(x0, y0), PointPx::new(x1, y1), lw, fg);
    p.line(PointPx::new(x1, y0), PointPx::new(x0, y1), lw, fg);
}
