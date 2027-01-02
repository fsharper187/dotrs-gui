//! 仮想リストおよび `ListBox` が共有する非ジェネリック仮想スクロール・選択コア。

use dotrs_gui_pal::{CursorIcon, KeyCode, KeyMod};

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::resources::FontSlotId;
use crate::ui::layout::scale_logical_to_px;
use crate::ui::painter::Painter;
use crate::ui::theme::Theme;
use crate::ui::types::{BorderSpec, ControlResponse, rect_contains_point};
use crate::ui::widget_bridge::FontCellMetrics;
use crate::widgets::virtual_list_input::{handle_virtual_list_input, hit_row};

/// リストコントロールの選択モード。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ListSelectionMode {
    #[default]
    None,
    Single,
    Multiple,
}

/// テーマから事前合成済みの完全不透明（`a == 255`）行描画パレット。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RowPalette {
    pub(crate) base_bg: ColorBgra8,
    pub(crate) stripe_bg: ColorBgra8,
    pub(crate) hover_bg: ColorBgra8,
    pub(crate) selected_bg: ColorBgra8,
    pad_x_px: u32,
    bar_w_px: u32,
    pub(crate) theme: Theme,
}

impl RowPalette {
    pub(crate) const fn from_theme(t: &Theme, enabled: bool, dpi: u16) -> Self {
        let base_bg = if enabled {
            t.surface
        } else {
            t.surface_disabled
        };
        let tint = ColorBgra8::from_rgba_straight(128, 136, 152, 18);
        let px = scale_logical_to_px(8, dpi);
        let bw = scale_logical_to_px(3, dpi);
        Self {
            base_bg,
            stripe_bg: ColorBgra8::blend_over_premul(tint, base_bg),
            hover_bg: ColorBgra8::blend_over_premul(t.surface_hover, base_bg),
            selected_bg: ColorBgra8::blend_over_premul(t.selection_bg, base_bg),
            pad_x_px: if px > 2 { px as u32 } else { 2 },
            bar_w_px: if bw > 2 { bw as u32 } else { 2 },
            theme: *t,
        }
    }
}

/// 可視行にのみ構築される非ジェネリック行描画コンテキスト。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VirtualRowCtx {
    pub index: usize,
    pub rect_px: RectPx,
    pub selected: bool,
    pub focused_row: bool,
    pub hovered: bool,
    pub enabled: bool,
    pub striped_alt: bool,
    pub font_slot: FontSlotId,
    pub ppem_px: u16,
    palette: RowPalette,
}

impl VirtualRowCtx {
    /// 左右パディングを控除したテキスト配置矩形を返します。
    pub fn content_rect_px(&self) -> RectPx {
        let ins = self.palette.pad_x_px.min(self.rect_px.width / 2);
        let w = self.rect_px.width.saturating_sub(ins.saturating_mul(2));
        RectPx::new(
            self.rect_px.x.saturating_add(ins as i32),
            self.rect_px.y,
            w,
            self.rect_px.height,
        )
    }

    /// 選択・ホバー・交互ストライプ背景およびフォーカス枠を描画します。
    pub fn paint_background(&self, painter: &mut Painter<'_>) {
        if self.rect_px.is_empty() {
            return;
        }
        let t = &self.palette.theme;
        if self.selected {
            painter.fill_rect(self.rect_px, self.palette.selected_bg);
            let bw = self.palette.bar_w_px.min(self.rect_px.width);
            if bw > 0 {
                let col = if self.enabled {
                    t.accent
                } else {
                    t.border_strong
                };
                painter.fill_rect(
                    RectPx::new(self.rect_px.x, self.rect_px.y, bw, self.rect_px.height),
                    col,
                );
            }
        } else if self.hovered && self.enabled {
            painter.fill_rect(self.rect_px, self.palette.hover_bg);
        } else if self.striped_alt {
            painter.fill_rect(self.rect_px, self.palette.stripe_bg);
        }
        if self.focused_row {
            painter.border_rect(self.rect_px, 1, t.focus_ring);
        }
    }

    /// 標準前景色でクリップ付き垂直中央揃えテキストを描画します。
    pub fn paint_text(&self, painter: &mut Painter<'_>, text: &str) {
        self.paint_text_colored(painter, text, self.palette.theme.fg);
    }

    /// 指定前景色（無効行は Disabled 色）でクリップ付き垂直中央揃えテキストを描画します。
    pub fn paint_text_colored(&self, painter: &mut Painter<'_>, text: &str, fg: ColorBgra8) {
        let c = self.content_rect_px();
        let eff = if self.enabled {
            fg
        } else {
            self.palette.theme.fg_disabled
        };
        if c.is_empty() || text.is_empty() || eff.is_transparent() {
            return;
        }
        let dy = (c.height as i64).saturating_sub(16) / 2;
        let ty = (c.y as i64)
            .saturating_add(dy)
            .clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        painter.with_clip(c, |p| p.text(PointPx::new(c.x, ty), text, eff));
    }
}

/// 標準テキスト行（`ListBox` 用）を非ジェネリックに描画します。
pub(crate) fn paint_standard_list_row(
    row_ctx: &VirtualRowCtx,
    label: &str,
    row_enabled: bool,
    painter: &mut Painter<'_>,
) {
    let mut ctx = *row_ctx;
    ctx.enabled = row_ctx.enabled && row_enabled;
    ctx.paint_background(painter);
    ctx.paint_text(painter, label);
}

/// 非ジェネリック選択バックエンド抽象。
pub(crate) trait VirtualSelectionBackend {
    fn mode(&self) -> ListSelectionMode;
    fn all_items_enabled(&self) -> bool;
    fn is_item_enabled(&self, index: usize) -> bool;
    fn is_selected(&self, index: usize) -> bool;
    fn primary_selected(&self) -> Option<usize>;
    fn select_single(&mut self, index: usize) -> bool;
    fn toggle_multi(&mut self, index: usize) -> bool;
    fn select_range_multi(&mut self, anchor: usize, target: usize, additive: bool) -> bool;
    fn select_all_multi(&mut self, total_items: usize) -> bool;
}

/// 永続保持する仮想リスト状態。
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct VirtualListPersistState {
    pub(crate) scroll_offset_px: i32,
    pub(crate) focus_index: usize,
    pub(crate) anchor_index: Option<usize>,
    pub(crate) has_synced_focus: bool,
    pub(crate) dragging_scrollbar: bool,
    pub(crate) pressed_in_scrollbar: bool,
    pub(crate) drag_grab_offset_px: i32,
}

/// フォーカス中に収集したキー押下 1 件。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ListKeyPress {
    pub(crate) key: KeyCode,
    pub(crate) mods: KeyMod,
}

/// `ControlCtx` から値コピー抽出した非ジェネリック入力スナップショット。
pub(crate) struct VirtualListInput<'a> {
    pub(crate) resp: ControlResponse,
    pub(crate) dpi: u16,
    pub(crate) metrics: FontCellMetrics,
    pub(crate) palette: RowPalette,
    pub(crate) press_pos_px: Option<PointPx>,
    pub(crate) ptr_pos_px: Option<PointPx>,
    pub(crate) modifiers: KeyMod,
    pub(crate) keys: &'a [ListKeyPress],
}

/// 仮想リスト 1 フレーム分の共通設定。
#[derive(Clone, Copy, Debug)]
pub(crate) struct VirtualListConfig {
    pub(crate) total_items: usize,
    pub(crate) row_height_logical: u32,
    pub(crate) striped: bool,
}

/// `execute_virtual_list_core` の出力結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct VirtualListCoreOutput {
    pub(crate) first_visible_index: usize,
    pub(crate) visible_rendered_count: usize,
    pub(crate) scroll_offset_px: i32,
    pub(crate) selected_index: Option<usize>,
    pub(crate) selection_changed: bool,
    pub(crate) activated_index: Option<usize>,
    pub(crate) request_focus: bool,
    pub(crate) request_repaint: bool,
    pub(crate) cursor: Option<CursorIcon>,
}

fn thumb_geom(
    ty: i32,
    th: i32,
    total_h: i64,
    scroll: i32,
    max_s: i32,
    dpi: u16,
) -> (i32, i32, i32) {
    let min_h = scale_logical_to_px(18, dpi).max(1).min(th);
    let th64 = th as i64;
    let h = (th64.saturating_mul(th64) / total_h.max(1)).clamp(min_h as i64, th64) as i32;
    let avail = th.saturating_sub(h).max(0);
    let off = if max_s > 0 && avail > 0 {
        ((avail as i64).saturating_mul(scroll as i64) / (max_s as i64)) as i32
    } else {
        0
    };
    (ty.saturating_add(off), h, avail)
}

/// 仮想スクロール・入力判定・可視行カリング描画を一括実行する非ジェネリック本体。
pub(crate) fn execute_virtual_list_core(
    inp: &VirtualListInput<'_>,
    cfg: VirtualListConfig,
    init_scroll: i32,
    p: &mut VirtualListPersistState,
    sel: &mut dyn VirtualSelectionBackend,
    painter: &mut Painter<'_>,
    render_row: &mut dyn FnMut(&VirtualRowCtx, &mut Painter<'_>),
) -> VirtualListCoreOutput {
    let (r, t, en) = (inp.resp, &inp.palette.theme, !inp.resp.disabled);
    let bc = match (en, r.has_focus, r.hovered) {
        (false, _, _) => t.border,
        (true, true, _) => t.focus_ring,
        (true, false, true) => t.border_strong,
        _ => t.border,
    };
    let (iw, ih) = (
        (r.rect.width as i32).saturating_sub(2),
        (r.rect.height as i32).saturating_sub(2),
    );
    if !r.rect.is_empty() {
        painter.fill_rect(r.rect, inp.palette.base_bg);
        painter.border_rect(r.rect, 1, bc);
    }
    let mut out = VirtualListCoreOutput {
        first_visible_index: 0,
        visible_rendered_count: 0,
        scroll_offset_px: init_scroll.max(0),
        selected_index: sel.primary_selected(),
        selection_changed: false,
        activated_index: None,
        request_focus: false,
        request_repaint: false,
        cursor: None,
    };
    if iw <= 0 || ih <= 0 {
        if !r.active || r.drag_released {
            (p.dragging_scrollbar, p.pressed_in_scrollbar) = (false, false);
        }
        return out;
    }
    let (dpi, total) = (inp.dpi, cfg.total_items);
    let inner = RectPx::new(
        r.rect.x.saturating_add(1),
        r.rect.y.saturating_add(1),
        iw as u32,
        ih as u32,
    );
    let min_rh = (inp.metrics.line_height_px as i32)
        .saturating_add(4)
        .max(12);
    let rh =
        scale_logical_to_px(cfg.row_height_logical.min(i32::MAX as u32) as i32, dpi).max(min_rh);
    let total_h = (total as i64).saturating_mul(rh as i64);
    let max_s = total_h.saturating_sub(ih as i64).clamp(0, i32::MAX as i64) as i32;
    let mut scroll = init_scroll.clamp(0, max_s);
    let sb_w = scale_logical_to_px(t.scrollbar_thickness_logical.max(12), dpi).max(8);
    let needs_sb = max_s > 0 && iw > sb_w.saturating_mul(2);
    let rows_w = if needs_sb {
        iw.saturating_sub(sb_w)
    } else {
        iw
    };
    let rows_r = RectPx::new(inner.x, inner.y, rows_w as u32, inner.height);
    let sb_r = RectPx::new(
        inner.x.saturating_add(rows_w),
        inner.y,
        sb_w as u32,
        inner.height,
    );

    if total > 0 {
        if !p.has_synced_focus {
            if let Some(s) = out.selected_index
                && s < total
            {
                (p.focus_index, p.anchor_index) = (s, Some(s));
            }
            p.has_synced_focus = true;
        }
        p.focus_index = p.focus_index.min(total.saturating_sub(1));
        if p.anchor_index.is_some_and(|a| a >= total) {
            p.anchor_index = None;
        }
    } else {
        (p.focus_index, p.anchor_index, p.has_synced_focus) = (0, None, false);
    }

    let mut was_sb = p.dragging_scrollbar || p.pressed_in_scrollbar;
    if !r.active || !en || !needs_sb {
        (p.dragging_scrollbar, p.pressed_in_scrollbar) = (false, false);
    }
    if en && needs_sb {
        let (ty, th, avail) = thumb_geom(sb_r.y, ih, total_h, scroll, max_s, dpi);
        let tr = RectPx::new(sb_r.x, ty, sb_r.width, th.max(0) as u32);
        if r.drag_started
            && let Some(pt) = inp.press_pos_px.or(inp.ptr_pos_px)
            && rect_contains_point(sb_r, pt)
        {
            (was_sb, p.pressed_in_scrollbar, out.request_focus) = (true, true, true);
            if rect_contains_point(tr, pt) {
                (p.dragging_scrollbar, p.drag_grab_offset_px) = (true, pt.y.saturating_sub(ty));
            } else {
                p.dragging_scrollbar = false;
                let pg = ih.saturating_sub(rh).max(rh);
                scroll = if pt.y < ty {
                    scroll.saturating_sub(pg)
                } else {
                    scroll.saturating_add(pg)
                }
                .clamp(0, max_s);
                out.request_repaint = true;
            }
        }
        if p.dragging_scrollbar
            && r.active
            && avail > 0
            && let Some(pt) = inp.ptr_pos_px
        {
            was_sb = true;
            let top =
                pt.y.saturating_sub(p.drag_grab_offset_px)
                    .saturating_sub(sb_r.y)
                    .clamp(0, avail);
            if top != ty.saturating_sub(sb_r.y) {
                scroll = (((top as i64).saturating_mul(max_s as i64) + (avail as i64) / 2)
                    / (avail as i64))
                    .clamp(0, max_s as i64) as i32;
                out.request_repaint = true;
            }
        }
    }
    if r.drag_released {
        (p.dragging_scrollbar, p.pressed_in_scrollbar) = (false, false);
    }
    if en && r.hovered && r.scroll_delta_px.y != 0 {
        let ns = scroll.saturating_add(r.scroll_delta_px.y).clamp(0, max_s);
        if ns != scroll {
            (scroll, out.request_repaint) = (ns, true);
        }
    }
    if en && total > 0 {
        handle_virtual_list_input(
            inp,
            rows_r,
            (rh, total, max_s, was_sb),
            &mut scroll,
            p,
            sel,
            &mut out,
        );
    }
    if scroll != p.scroll_offset_px {
        out.request_repaint = true;
    }
    p.scroll_offset_px = scroll;

    let hov_pt = r.hovered.then_some(inp.ptr_pos_px).flatten();
    let hov_row = (en && !p.dragging_scrollbar && total > 0)
        .then_some(hov_pt)
        .flatten()
        .and_then(|pt| hit_row(pt, rows_r, scroll, rh, total));
    let (fv, ev) = if total == 0 {
        (0, 0)
    } else {
        let rh64 = rh as i64;
        let f = ((scroll as i64) / rh64).clamp(0, total as i64) as usize;
        (
            f,
            ((scroll as i64)
                .saturating_add(ih as i64)
                .saturating_add(rh64 - 1)
                / rh64)
                .clamp(f as i64, total as i64) as usize,
        )
    };
    let show_f = en && r.has_focus && sel.mode() != ListSelectionMode::None;
    painter.with_clip(rows_r, |pn| {
        for idx in fv..ev {
            let ry = inner
                .y
                .saturating_add(((idx as i64).saturating_mul(rh as i64) - scroll as i64) as i32);
            let ctx = VirtualRowCtx {
                index: idx,
                rect_px: RectPx::new(rows_r.x, ry, rows_r.width, rh as u32),
                selected: sel.is_selected(idx),
                focused_row: show_f && idx == p.focus_index,
                hovered: hov_row == Some(idx),
                enabled: en && sel.is_item_enabled(idx),
                striped_alt: cfg.striped && (idx & 1 == 1),
                font_slot: inp.metrics.resolved_slot,
                ppem_px: inp.metrics.ppem_px,
                palette: inp.palette,
            };
            render_row(&ctx, pn);
        }
    });
    let hov_sb = needs_sb && hov_pt.is_some_and(|pt| rect_contains_point(sb_r, pt));
    if needs_sb {
        painter.fill_rect(sb_r, t.panel_bg);
        painter.line(
            PointPx::new(sb_r.x, sb_r.y),
            PointPx::new(sb_r.x, sb_r.bottom().saturating_sub(1) as i32),
            1,
            t.border,
        );
        let (ty, th, _) = thumb_geom(sb_r.y, ih, total_h, scroll, max_s, dpi);
        let pad = scale_logical_to_px(2, dpi).max(1) as u32;
        let tw = sb_r.width.saturating_sub(pad.saturating_mul(2)).max(2);
        let col = match (en, p.dragging_scrollbar, hov_sb) {
            (false, _, _) => t.border,
            (true, true, _) => t.accent,
            (true, false, true) => t.border_strong,
            _ => t.surface_active,
        };
        let tr = RectPx::new(
            sb_r.x.saturating_add(pad.min(sb_r.width / 2) as i32),
            ty,
            tw,
            th.max(0) as u32,
        );
        if !tr.is_empty() {
            painter.rounded_rect(
                tr,
                (tw.min(tr.height) / 2).min(u16::MAX as u32) as u16,
                col,
                BorderSpec::NONE,
            );
        }
    }
    (
        out.first_visible_index,
        out.visible_rendered_count,
        out.scroll_offset_px,
        out.selected_index,
    ) = (fv, ev.saturating_sub(fv), scroll, sel.primary_selected());
    out.cursor = (en
        && (p.dragging_scrollbar || hov_sb || hov_row.is_some_and(|i| sel.is_item_enabled(i))))
    .then_some(CursorIcon::Hand);
    out
}
