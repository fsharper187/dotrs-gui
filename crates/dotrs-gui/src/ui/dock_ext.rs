//! WinForms 流の 4 辺 `Margin` ＋直下コントロール自動伸長付き `DockStyle` レイアウト。

use crate::color::RectPx;
use crate::ui::context::Ui;
use crate::ui::insets::{Insets, apply_insets_px};
use crate::ui::layout::{LayoutDir, LayoutNode, carve_dock_side, scale_logical_to_px};
use crate::ui::types::UiCmd;

/// `Ui::dock` のドッキング辺と主軸厚み（論理 px）指定です。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DockStyle {
    Top(i32),
    Bottom(i32),
    Left(i32),
    Right(i32),
    Fill,
}

/// 非ジェネリック：4 辺パディング適用後の内側矩形とクリップ矩形を返します。
fn compute_insets_rect_px(
    avail: RectPx,
    parent_clip: RectPx,
    insets: Insets,
    dpi_q8_8: u16,
) -> (RectPx, RectPx) {
    let inner = apply_insets_px(avail, insets, dpi_q8_8);
    let clip = inner.intersect(&parent_clip).unwrap_or_default();
    (inner, clip)
}

/// 非ジェネリック：ドッキング辺をマージン込みで切り出し、マージン控除後の内側矩形を返します。
fn split_dock_with_margin_px(
    avail: &mut RectPx,
    parent_clip: RectPx,
    style: DockStyle,
    margin: Insets,
    dpi_q8_8: u16,
) -> (RectPx, RectPx, RectPx) {
    let (ml, mt, mr, mb) = margin.to_px(dpi_q8_8);
    let (side, outer_span) = match style {
        DockStyle::Top(h) => {
            let sz = scale_logical_to_px(h.max(0), dpi_q8_8).max(0) as u32;
            (0u8, sz.saturating_add(mt).saturating_add(mb))
        }
        DockStyle::Bottom(h) => {
            let sz = scale_logical_to_px(h.max(0), dpi_q8_8).max(0) as u32;
            (1u8, sz.saturating_add(mt).saturating_add(mb))
        }
        DockStyle::Left(w) => {
            let sz = scale_logical_to_px(w.max(0), dpi_q8_8).max(0) as u32;
            (2u8, sz.saturating_add(ml).saturating_add(mr))
        }
        DockStyle::Right(w) => {
            let sz = scale_logical_to_px(w.max(0), dpi_q8_8).max(0) as u32;
            (3u8, sz.saturating_add(ml).saturating_add(mr))
        }
        DockStyle::Fill => (4u8, 0),
    };
    let outer = carve_dock_side(avail, outer_span, side);
    let inner = apply_insets_px(outer, margin, dpi_q8_8);
    let clip = inner.intersect(&parent_clip).unwrap_or_default();
    (outer, inner, clip)
}

impl<'m, C: UiCmd> Ui<'m, C> {
    /// 現在の `avail_rect`（セルがある場合はセル）に 4 辺個別パディングを適用した子スコープを実行します。
    pub fn pad<R>(&mut self, padding: impl Into<Insets>, f: impl FnOnce(&mut Self) -> R) -> R {
        let base = self
            .layout
            .take_precomputed_cell()
            .unwrap_or_else(|| self.layout.avail_rect());
        let (inner, clip) = compute_insets_rect_px(
            base,
            self.layout.clip_rect(),
            padding.into(),
            self.dpi_scale_q8_8,
        );
        self.layout
            .push(LayoutNode::new(inner, clip, LayoutDir::Vertical, 0));
        let out = f(self);
        self.layout.pop();
        if let Some(cur) = self.layout.current_mut() {
            cur.track_rect(base);
        }
        out
    }

    /// 現在の割当領域（セル優先）から 4 辺個別マージンを控除した子スコープを実行します。
    pub fn margin<R>(&mut self, margin: impl Into<Insets>, f: impl FnOnce(&mut Self) -> R) -> R {
        let base = self
            .layout
            .take_precomputed_cell()
            .unwrap_or_else(|| self.layout.avail_rect());
        let (inner, clip) = compute_insets_rect_px(
            base,
            self.layout.clip_rect(),
            margin.into(),
            self.dpi_scale_q8_8,
        );
        self.layout.push(LayoutNode::from_dock_cell(inner, clip));
        let out = f(self);
        self.layout.pop();
        if let Some(cur) = self.layout.current_mut() {
            cur.track_rect(base);
        }
        out
    }

    /// WinForms 流の辺切り出し＋マージン控除＋直下単一コントロール自動伸長スコープを実行します。
    pub fn dock<R>(
        &mut self,
        style: DockStyle,
        margin: impl Into<Insets>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let margin_insets = margin.into();
        let parent_clip = self.layout.clip_rect();
        let dpi = self.dpi_scale_q8_8;
        let (outer, inner, clip) = self
            .layout
            .current_mut()
            .map(|n| {
                let _ = n.take_precomputed_cell_mut();
                split_dock_with_margin_px(&mut n.avail_rect, parent_clip, style, margin_insets, dpi)
            })
            .unwrap_or_default();
        self.layout.push(LayoutNode::from_dock_cell(inner, clip));
        let out = f(self);
        self.layout.pop();
        if let Some(cur) = self.layout.current_mut() {
            cur.track_rect(outer);
        }
        out
    }
}
