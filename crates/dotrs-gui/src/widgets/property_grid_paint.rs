//! `PropertyGrid` の行フラット化・列幅／スクロール幾何計算・仮想カリング描画。

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write as _;

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::ui::painter::Painter;
use crate::ui::theme::Theme;
use crate::ui::types::{BorderSpec, rect_contains_point};
use crate::widgets::color_picker_core::paint_checkerboard_rect;
use crate::widgets::property_grid_core::{
    InlineEditState, PropertyChange, PropertyEntry, PropertyGridState, PropertyValue,
};

pub(super) const fn rpx(x: i32, y: i32, w: u32, h: u32) -> RectPx {
    RectPx::new(x, y, w, h)
}

const fn ppx(x: i32, y: i32) -> PointPx {
    PointPx::new(x, y)
}

fn clip_txt(p: &mut Painter<'_>, r: RectPx, ty: i32, s: &str, fg: ColorBgra8) {
    p.with_clip(r, |tp| tp.text(ppx(r.x, ty), s, fg));
}

/// 固定小数点整数値を FPU 不使用で 10 進文字列へフォーマットします。
pub fn format_fixed_point_i64(raw_value: i64, decimals: u8) -> String {
    let dec = decimals.min(9);
    let mut out = String::new();
    if dec == 0 {
        let _ = write!(out, "{raw_value}");
        return out;
    }
    let (scale, abs) = (10_u64.pow(u32::from(dec)), raw_value.unsigned_abs());
    if raw_value < 0 {
        out.push('-');
    }
    let _ = write!(
        out,
        "{}.{:0w$}",
        abs / scale,
        abs % scale,
        w = usize::from(dec)
    );
    out
}

pub(super) enum FlatRow<'a> {
    Category {
        name_key: &'a str,
        display_label: &'a str,
        collapsed: bool,
    },
    Property {
        entry_index: usize,
    },
}

#[derive(Default)]
pub(crate) struct GridStepOut {
    pub(crate) change: Option<PropertyChange>,
    pub(crate) toggled_category: Option<(String, bool)>,
    pub(crate) splitter_resized: Option<u32>,
    pub(crate) total_visible_rows: usize,
    pub(crate) visible_rendered_rows: usize,
    pub(crate) state_dirty: bool,
    pub(crate) req_focus: bool,
    pub(crate) req_repaint: bool,
    pub(crate) resize_cursor: bool,
}

pub(super) struct GridGeom {
    pub(super) inner: RectPx,
    pub(super) content_w: u32,
    pub(super) col_w: u32,
    pub(super) min_w: u32,
    pub(super) max_w: u32,
    pub(super) split_x: i32,
    pub(super) row_h: i32,
    pub(super) max_scroll_y: i32,
    pub(super) sb_rect: Option<RectPx>,
    pub(super) thumb_rect: Option<RectPx>,
    pub(super) thumb_travel: i64,
}

pub(super) fn flatten_rows<'a>(
    entries: &'a [PropertyEntry],
    st: &PropertyGridState,
) -> Vec<FlatRow<'a>> {
    let mut groups: Vec<(&'a str, Vec<usize>)> = Vec::new();
    for (idx, e) in entries.iter().enumerate() {
        let key = e.category.as_str();
        if let Some((_, list)) = groups.iter_mut().find(|(k, _)| *k == key) {
            list.push(idx);
        } else {
            groups.push((key, alloc::vec![idx]));
        }
    }
    let mut rows = Vec::with_capacity(groups.len().saturating_add(entries.len()));
    for (key, list) in groups {
        let collapsed = st.is_category_collapsed(key);
        let display_label = if key.is_empty() { "General" } else { key };
        rows.push(FlatRow::Category {
            name_key: key,
            display_label,
            collapsed,
        });
        if !collapsed {
            rows.extend(
                list.into_iter()
                    .map(|entry_index| FlatRow::Property { entry_index }),
            );
        }
    }
    rows
}

pub(super) fn compute_geom(
    rect: RectPx,
    row_h: i32,
    min_c: u32,
    n: usize,
    st: &PropertyGridState,
) -> GridGeom {
    let inner = if rect.width > 2 && rect.height > 2 {
        rpx(rect.x + 1, rect.y + 1, rect.width - 2, rect.height - 2)
    } else {
        rpx(rect.x, rect.y, 0, 0)
    };
    let tot_h = (n as i32).saturating_mul(row_h);
    let max_scroll_y = tot_h.saturating_sub(inner.height as i32).max(0);
    let sb_w = if max_scroll_y > 0 && inner.width > 64 {
        10u32
    } else {
        0
    };
    let content_w = inner.width.saturating_sub(sb_w);
    let min_w = min_c.min(content_w / 2).max(36);
    let max_w = content_w.saturating_sub(min_w).max(min_w);
    let col_w = st.name_column_width_px().clamp(min_w, max_w);
    let split_x = inner.x.saturating_add(col_w as i32);
    let (sb_rect, thumb_rect, thumb_travel) = if sb_w > 0 && inner.height > 0 {
        let sr = rpx(
            inner.x.saturating_add(content_w as i32),
            inner.y,
            sb_w,
            inner.height,
        );
        let tr = u64::from(inner.height);
        let th = (tr.saturating_mul(tr) / (tot_h as u64).max(tr)).clamp(16u64.min(tr), tr);
        let tv = tr.saturating_sub(th);
        let ty = if tv > 0 {
            (st.scroll_y_px().clamp(0, max_scroll_y) as u64).saturating_mul(tv)
                / max_scroll_y as u64
        } else {
            0
        };
        (
            Some(sr),
            Some(rpx(sr.x, sr.y.saturating_add(ty as i32), sb_w, th as u32)),
            tv as i64,
        )
    } else {
        (None, None, 0)
    };
    GridGeom {
        inner,
        content_w,
        col_w,
        min_w,
        max_w,
        split_x,
        row_h,
        max_scroll_y,
        sb_rect,
        thumb_rect,
        thumb_travel,
    }
}

pub(super) fn btn_w_for(val_w: u32) -> u32 {
    20u32.min(val_w / 3).max(14)
}

pub(super) fn swatch_rect(vr: RectPx, row_h: i32) -> RectPx {
    let sz = row_h.saturating_sub(6).clamp(10, 16) as u32;
    rpx(
        vr.x.saturating_add(4),
        vr.y.saturating_add((row_h.saturating_sub(sz as i32)) / 2),
        sz,
        sz,
    )
}

pub(super) fn val_rect_for(g: &GridGeom, ridx: usize, sy: i32) -> RectPx {
    let ry = g
        .inner
        .y
        .saturating_add((ridx as i32).saturating_mul(g.row_h))
        .saturating_sub(sy);
    rpx(
        g.split_x.saturating_add(1),
        ry,
        g.content_w.saturating_sub(g.col_w.saturating_add(1)),
        g.row_h as u32,
    )
}

pub(super) fn row_index_at(g: &GridGeom, y: i32, sy: i32) -> usize {
    (y.saturating_sub(g.inner.y).saturating_add(sy).max(0) / g.row_h) as usize
}

pub(super) fn is_on_splitter(
    pos: Option<PointPx>,
    rows: &[FlatRow<'_>],
    g: &GridGeom,
    sy: i32,
) -> bool {
    let Some(pt) = pos else { return false };
    rect_contains_point(g.inner, pt)
        && (i64::from(pt.x) - i64::from(g.split_x)).abs() <= 4
        && matches!(
            rows.get(row_index_at(g, pt.y, sy)),
            Some(FlatRow::Property { .. })
        )
}

struct RowPaint<'a, 'p> {
    p: &'a mut Painter<'p>,
    th: &'a Theme,
    vr: RectPx,
    row_h: i32,
    ty: i32,
    fg: ColorBgra8,
    bw: u32,
}

impl RowPaint<'_, '_> {
    fn btn(&mut self, bx: i32, lbl: &str) {
        let br = rpx(
            bx,
            self.vr.y + 2,
            self.bw.saturating_sub(2),
            self.vr.height.saturating_sub(4),
        );
        self.p.rounded_rect(
            br,
            2,
            self.th.surface_hover,
            BorderSpec::px(1, self.th.border),
        );
        self.p.text_centered(br, lbl, self.fg);
    }
    fn num(&mut self, txt: &str) {
        let tr = rpx(
            self.vr.x + 4,
            self.vr.y,
            self.vr.width.saturating_sub(self.bw * 2 + 8),
            self.vr.height,
        );
        clip_txt(self.p, tr, self.ty, txt, self.fg);
        let (x1, x2) = (
            self.vr.x + self.vr.width.saturating_sub(self.bw * 2) as i32,
            self.vr.x + self.vr.width.saturating_sub(self.bw) as i32,
        );
        self.btn(x1, "-");
        self.btn(x2, "+");
    }
    fn edit(&mut self, x: i32, w: u32, s: &str, ed: Option<&InlineEditState>) {
        let r = rpx(x, self.vr.y, w, self.vr.height);
        let Some(e) = ed else {
            clip_txt(self.p, r, self.ty, s, self.fg);
            return;
        };
        let fr = rpx(
            x - 2,
            self.vr.y + 1,
            w.saturating_add(4),
            self.vr.height.saturating_sub(2),
        );
        self.p.border_rect(fr, 1, self.th.focus_ring);
        let mut d = String::from(e.buffer.as_str());
        d.push('|');
        clip_txt(self.p, r, self.ty, &d, self.fg);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_grid(
    p: &mut Painter<'_>,
    th: &Theme,
    rect: RectPx,
    focus: bool,
    g: &GridGeom,
    rows: &[FlatRow<'_>],
    entries: &[PropertyEntry],
    st: &PropertyGridState,
    eff: bool,
    hot: bool,
) -> usize {
    let bd = if focus && eff {
        th.focus_ring
    } else {
        th.border
    };
    p.fill_rect(rect, th.panel_bg);
    if g.inner.is_empty() {
        p.border_rect(rect, 1, bd);
        return 0;
    }
    let (sy, rh_u, rh_i) = (st.scroll_y_px(), g.row_h as u32, g.row_h);
    let first = (sy.max(0) / rh_i) as usize;
    let vis = (g.inner.height as usize).div_ceil(rh_u as usize) + 2;
    let mut rendered = 0usize;
    p.with_clip(g.inner, |cp| {
        for (ridx, row) in rows.iter().enumerate().skip(first).take(vis) {
            let ry = g
                .inner
                .y
                .saturating_add((ridx as i32).saturating_mul(rh_i))
                .saturating_sub(sy);
            if i64::from(ry) >= g.inner.bottom()
                || i64::from(ry) + i64::from(rh_i) <= i64::from(g.inner.y)
            {
                continue;
            }
            rendered += 1;
            let (rr, ty) = (rpx(g.inner.x, ry, g.content_w, rh_u), ry + (rh_i - 16) / 2);
            match row {
                FlatRow::Category {
                    display_label,
                    collapsed,
                    ..
                } => {
                    cp.fill_rect(rr, th.surface_active);
                    let (ax, ay, col) = (
                        rr.x + 8,
                        ry + rh_i / 2,
                        if eff { th.fg } else { th.fg_disabled },
                    );
                    if *collapsed {
                        cp.fill_triangle(
                            ppx(ax - 2, ay - 4),
                            ppx(ax + 4, ay),
                            ppx(ax - 2, ay + 4),
                            col,
                        );
                    } else {
                        cp.fill_triangle(
                            ppx(ax - 4, ay - 2),
                            ppx(ax + 4, ay - 2),
                            ppx(ax, ay + 4),
                            col,
                        );
                    }
                    clip_txt(
                        cp,
                        rpx(rr.x + 18, ry, rr.width.saturating_sub(22), rh_u),
                        ty,
                        display_label,
                        col,
                    );
                }
                FlatRow::Property { entry_index } => {
                    let Some(e) = entries.get(*entry_index) else {
                        continue;
                    };
                    let sel = st.selected_entry_index() == Some(*entry_index);
                    cp.fill_rect(rr, if sel { th.selection_bg } else { th.surface });
                    let fg = if eff && !e.read_only {
                        th.fg
                    } else {
                        th.fg_disabled
                    };
                    clip_txt(
                        cp,
                        rpx(rr.x + 6, ry, g.col_w.saturating_sub(10), rh_u),
                        ty,
                        &e.name,
                        fg,
                    );
                    let vr = val_rect_for(g, ridx, sy);
                    let ed = st
                        .active_inline_edit
                        .as_ref()
                        .filter(|x| x.entry_index == *entry_index && x.entry_id == e.id);
                    if !vr.is_empty() {
                        let mut rp = RowPaint {
                            p: cp,
                            th,
                            vr,
                            row_h: rh_i,
                            ty,
                            fg,
                            bw: btn_w_for(vr.width),
                        };
                        paint_value(&mut rp, e, ed, eff && !e.read_only);
                    }
                    cp.fill_rect(
                        rpx(g.split_x, ry, 1, rh_u),
                        if hot { th.accent } else { th.border },
                    );
                }
            }
            cp.fill_rect(rpx(rr.x, ry + rh_i - 1, rr.width, 1), th.border);
        }
    });
    if let (Some(sbr), Some(tr)) = (g.sb_rect, g.thumb_rect) {
        p.fill_rect(sbr, th.surface_disabled);
        p.fill_rect(
            rpx(tr.x + 1, tr.y, tr.width.saturating_sub(2), tr.height),
            if eff { th.border_strong } else { th.border },
        );
    }
    p.border_rect(rect, 1, bd);
    rendered
}

fn paint_value(
    rp: &mut RowPaint<'_, '_>,
    entry: &PropertyEntry,
    edit: Option<&InlineEditState>,
    editable: bool,
) {
    let (vr, x4) = (rp.vr, rp.vr.x.saturating_add(4));
    match &entry.value {
        PropertyValue::Bool(v) => {
            let sz = rp.row_h.saturating_sub(8).clamp(10, 14) as u32;
            let bx = rpx(x4, vr.y + (rp.row_h - sz as i32) / 2, sz, sz);
            rp.p.rounded_rect(
                bx,
                2,
                if *v && editable {
                    rp.th.accent
                } else {
                    rp.th.panel_bg
                },
                BorderSpec::px(1, rp.th.border_strong),
            );
            clip_txt(
                rp.p,
                rpx(
                    bx.x + sz as i32 + 6,
                    vr.y,
                    vr.width.saturating_sub(sz + 12),
                    vr.height,
                ),
                rp.ty,
                if *v { "true" } else { "false" },
                rp.fg,
            );
        }
        PropertyValue::Int { value, .. } => {
            let mut s = String::new();
            let _ = write!(s, "{value}");
            rp.num(&s);
        }
        PropertyValue::FixedPoint {
            raw_value,
            decimals,
            ..
        } => {
            rp.num(&format_fixed_point_i64(*raw_value, *decimals));
        }
        PropertyValue::Text(t) => rp.edit(x4, vr.width.saturating_sub(8), t, edit),
        PropertyValue::Choice { selected, options } => {
            rp.btn(vr.x + 2, "<");
            rp.btn(vr.x + vr.width.saturating_sub(rp.bw) as i32, ">");
            let tr = rpx(
                vr.x + rp.bw as i32 + 4,
                vr.y,
                vr.width.saturating_sub(rp.bw * 2 + 8),
                vr.height,
            );
            let lbl = options.get(*selected).map_or("-", String::as_str);
            rp.p.with_clip(tr, |tp| tp.text_centered(tr, lbl, rp.fg));
        }
        PropertyValue::Color(rgba) => {
            let sr = swatch_rect(vr, rp.row_h);
            paint_checkerboard_rect(
                rp.p,
                sr,
                4,
                ColorBgra8::from_rgb(208, 208, 208),
                ColorBgra8::from_rgb(156, 156, 156),
            );
            rp.p.fill_rect(sr, rgba.to_premul_bgra8());
            rp.p.border_rect(sr, 1, rp.th.border_strong);
            rp.edit(
                sr.x + sr.width as i32 + 6,
                vr.width.saturating_sub(sr.width + 14),
                &rgba.to_hex_string(rgba.a < 255),
                edit,
            );
        }
    }
}
