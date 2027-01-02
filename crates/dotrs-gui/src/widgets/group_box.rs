//! 見出し付き切り欠き枠・透過背景対応・子孫カスケード Disable を備えた `GroupBox`。

use crate::color::{ColorBgra8, RectPx};
use crate::resources::FontSlotId;
use crate::ui::context::Ui;
use crate::ui::insets::Insets;
use crate::ui::painter::Painter;
use crate::ui::types::{Sense, SizeSpec, UiCmd, resolve_control_id};
use crate::widgets::label::{LabelAlignH, LabelText, default_text_key, render_text_in_rect};

const DEFAULT_PAD_LOGICAL: i32 = 8;
const TITLE_INDENT_LOGICAL: i32 = 10;
const TITLE_GAP_PAD_LOGICAL: i32 = 4;

/// `GroupBox::show` が返す各領域矩形と子クロージャの戻り値。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupBoxResponse<R> {
    pub outer_rect_px: RectPx,
    pub frame_rect_px: RectPx,
    pub inner_rect_px: RectPx,
    pub inner: R,
}

struct GroupBoxGeometry {
    frame_rect: RectPx,
    inner_rect: RectPx,
    title_rect: RectPx,
    gap_left: i32,
    gap_right: i32,
    has_title: bool,
    clamped_title_w: i32,
}

/// 見出しテキスト付きの枠線で関連コントロールをまとめ、一括無効化を提供するコンテナ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupBox<T> {
    title: T,
    size: SizeSpec,
    fill_color: Option<ColorBgra8>,
    border_override: Option<Option<(u16, ColorBgra8)>>,
    pad_insets: Insets,
    enabled: bool,
    clip_children: bool,
    font_slot: FontSlotId,
    ppem_px: u16,
}

impl<T> GroupBox<T> {
    /// 見出し文字列を指定して `GroupBox` を生成する。
    pub const fn new(title: T) -> Self {
        Self {
            title,
            size: SizeSpec::Fill,
            fill_color: None,
            border_override: None,
            pad_insets: Insets::all(DEFAULT_PAD_LOGICAL),
            enabled: true,
            clip_children: true,
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
        }
    }

    /// 要求サイズを指定する。
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = size;
        self
    }

    /// フレーム内部の背景塗り色を指定する。
    pub const fn fill(mut self, color: ColorBgra8) -> Self {
        self.fill_color = Some(color);
        self
    }

    /// 背景塗りを無効化する（透過背景）。
    pub const fn no_fill(mut self) -> Self {
        self.fill_color = None;
        self
    }

    /// 枠線幅（物理 px）と枠線色を上書きする。
    pub const fn border(mut self, thickness_px: u16, color: ColorBgra8) -> Self {
        self.border_override = Some(Some((thickness_px, color)));
        self
    }

    /// 枠線描画を無効化する。
    pub const fn no_border(mut self) -> Self {
        self.border_override = Some(None);
        self
    }

    /// 上下左右共通の内側パディング（論理 px）を設定する。
    pub const fn padding(mut self, padding_logical_px: i32) -> Self {
        self.pad_insets = Insets::all(padding_logical_px);
        self
    }

    /// 水平・垂直それぞれの内側パディング（論理 px）を設定する。
    pub const fn padding_xy(mut self, pad_x: i32, pad_y: i32) -> Self {
        self.pad_insets = Insets::xy(pad_x, pad_y);
        self
    }

    /// 4 辺個別の内側パディング（`Insets` / `Padding` / タプル等）を設定する。
    pub fn padding_insets(mut self, padding: impl Into<Insets>) -> Self {
        self.pad_insets = padding.into();
        self
    }

    /// グループ全体の操作可否を設定する（`false` で子孫コントロールも一括無効化）。
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// 子要素を内側矩形でクリップするかを設定する。
    pub const fn clip_children(mut self, clip: bool) -> Self {
        self.clip_children = clip;
        self
    }

    /// 見出し描画フォントスロットを指定する。
    pub const fn font(mut self, font_slot: FontSlotId) -> Self {
        self.font_slot = font_slot;
        self
    }

    /// 見出しフォントサイズ（物理 ppem、`0` は既定ストライク）を指定する。
    pub const fn ppem(mut self, ppem_px: u16) -> Self {
        self.ppem_px = ppem_px;
        self
    }

    /// `GroupBox` を描画し、内部領域で `add_contents` をスコープ実行する。
    pub fn show<C: UiCmd, R, F: FnOnce(&mut Ui<C>) -> R>(
        self,
        ui: &mut Ui<C>,
        add_contents: F,
    ) -> GroupBoxResponse<R>
    where
        T: LabelText,
    {
        let outer_rect_px = ui.allocate_space(self.size);
        let theme = *ui.theme();
        let is_enabled = self.enabled && !ui.disabled;

        let (border_t, border_color) = match self.border_override {
            None => {
                let bw = ui
                    .scale_px(theme.border_width_logical as i32)
                    .clamp(1, u16::MAX as i32) as u32;
                (bw, theme.border)
            }
            Some(None) => (0, ColorBgra8::TRANSPARENT),
            Some(Some((thickness_px, color))) => {
                let col = if is_enabled { color } else { theme.border };
                (thickness_px as u32, col)
            }
        };

        let metrics = ui.font_cell_metrics(self.font_slot, self.ppem_px);
        let line_h = metrics.line_height_px as i32;
        let (has_title, title_w_u32) = self.title.with_str(|s| {
            if s.is_empty() {
                (false, 0)
            } else {
                (true, ui.measure_text_px(self.font_slot, self.ppem_px, s).0)
            }
        });

        let pad_px = self.pad_insets.to_px(ui.dpi_scale_q8_8());
        let indent_px = ui.scale_px(TITLE_INDENT_LOGICAL).max(0);
        let gap_pad_px = ui.scale_px(TITLE_GAP_PAD_LOGICAL).max(0);

        let geom = compute_group_box_geometry(
            outer_rect_px,
            has_title,
            title_w_u32,
            line_h,
            border_t,
            pad_px,
            indent_px,
            gap_pad_px,
        );

        let fill_color = self.fill_color;
        ui.paint(|painter| {
            if let Some(bg) = fill_color {
                painter.fill_rect(geom.frame_rect, bg);
            }
            if border_t > 0 && !border_color.is_transparent() && !geom.frame_rect.is_empty() {
                if geom.has_title {
                    paint_cutout_border(
                        painter,
                        geom.frame_rect,
                        border_t,
                        border_color,
                        geom.gap_left,
                        geom.gap_right,
                    );
                } else {
                    painter.border_rect(geom.frame_rect, border_t, border_color);
                }
            }
        });

        if geom.has_title && geom.clamped_title_w > 0 && !geom.title_rect.is_empty() {
            let title_fg = if is_enabled {
                theme.fg
            } else {
                theme.fg_disabled
            };
            let title_key = default_text_key(b"DG:GBX", &self.title);
            let title_id = resolve_control_id(ui.scope_salt, title_key);
            let font_slot = self.font_slot;
            let ppem_px = self.ppem_px;
            let title_ref = &self.title;
            let title_rect = geom.title_rect;
            ui.control_at_rect(title_id, title_rect, Sense::NONE, false, |ctx, painter| {
                title_ref.with_str(|s| {
                    render_text_in_rect(
                        ctx,
                        painter,
                        title_rect,
                        font_slot,
                        ppem_px,
                        s,
                        title_fg,
                        LabelAlignH::Left,
                        false,
                    );
                });
            });
        }

        let prev_disabled = ui.disabled;
        if !self.enabled {
            ui.disabled = true;
        }
        let inner = ui.scope_rect(geom.inner_rect, self.clip_children, add_contents);
        ui.disabled = prev_disabled;

        GroupBoxResponse {
            outer_rect_px,
            frame_rect_px: geom.frame_rect,
            inner_rect_px: geom.inner_rect,
            inner,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_group_box_geometry(
    outer: RectPx,
    has_title: bool,
    title_w_u32: u32,
    line_h: i32,
    border_t: u32,
    pad_px: (u32, u32, u32, u32),
    indent_px: i32,
    gap_pad_px: i32,
) -> GroupBoxGeometry {
    let bt_i = border_t.min(i32::MAX as u32) as i32;
    let (pl_u, pt_u, pr_u, pb_u) = pad_px;
    let (pl, pt, pr, pb) = (
        pl_u.min(i32::MAX as u32) as i32,
        pt_u.min(i32::MAX as u32) as i32,
        pr_u.min(i32::MAX as u32) as i32,
        pb_u.min(i32::MAX as u32) as i32,
    );

    if !has_title {
        let off_l = bt_i.saturating_add(pl).max(0) as u32;
        let off_r = bt_i.saturating_add(pr).max(0) as u32;
        let off_t = bt_i.saturating_add(pt).max(0) as u32;
        let off_b = bt_i.saturating_add(pb).max(0) as u32;
        let inner_rect = RectPx::new(
            outer.x.saturating_add(off_l.min(outer.width) as i32),
            outer.y.saturating_add(off_t.min(outer.height) as i32),
            outer.width.saturating_sub(off_l.saturating_add(off_r)),
            outer.height.saturating_sub(off_t.saturating_add(off_b)),
        );
        return GroupBoxGeometry {
            frame_rect: outer,
            inner_rect,
            title_rect: RectPx::new(0, 0, 0, 0),
            gap_left: 0,
            gap_right: 0,
            has_title: false,
            clamped_title_w: 0,
        };
    }

    let top_inset = (line_h.max(0) / 2).min(outer.height.min(i32::MAX as u32) as i32);
    let frame_rect = RectPx::new(
        outer.x,
        outer.y.saturating_add(top_inset),
        outer.width,
        outer.height.saturating_sub(top_inset.max(0) as u32),
    );

    let fw_i = frame_rect.width.min(i32::MAX as u32) as i32;
    let fh_i = frame_rect.height.min(i32::MAX as u32) as i32;
    let frame_right_i = frame_rect.right().clamp(i32::MIN as i64, i32::MAX as i64) as i32;
    let frame_bottom_i = frame_rect.bottom().clamp(i32::MIN as i64, i32::MAX as i64) as i32;

    let max_title_w = fw_i.saturating_sub(indent_px.saturating_mul(2)).max(0);
    let clamped_title_w = (title_w_u32.min(i32::MAX as u32) as i32)
        .min(max_title_w)
        .max(0);

    let clamped_bt = bt_i.min(fw_i / 2).min(fh_i / 2).max(0);
    let gap_min = frame_rect.x.saturating_add(clamped_bt);
    let gap_max = frame_right_i.saturating_sub(clamped_bt).max(gap_min);

    let raw_gap_left = frame_rect
        .x
        .saturating_add(indent_px)
        .saturating_sub(gap_pad_px);
    let raw_gap_right = raw_gap_left
        .saturating_add(clamped_title_w)
        .saturating_add(gap_pad_px.saturating_mul(2));
    let gap_left = raw_gap_left.clamp(gap_min, gap_max);
    let gap_right = raw_gap_right.clamp(gap_left, gap_max);

    let title_x = frame_rect.x.saturating_add(indent_px);
    let title_rect = RectPx::new(
        title_x,
        outer.y,
        clamped_title_w as u32,
        line_h.max(0) as u32,
    );

    let inner_top = outer
        .y
        .saturating_add(line_h.max(0))
        .max(frame_rect.y.saturating_add(bt_i))
        .saturating_add(pt);
    let inner_left = frame_rect.x.saturating_add(bt_i).saturating_add(pl);
    let inner_right = frame_right_i.saturating_sub(bt_i).saturating_sub(pr);
    let inner_bottom = frame_bottom_i.saturating_sub(bt_i).saturating_sub(pb);
    let inner_w = i64::from(inner_right)
        .saturating_sub(i64::from(inner_left))
        .max(0) as u32;
    let inner_h = i64::from(inner_bottom)
        .saturating_sub(i64::from(inner_top))
        .max(0) as u32;
    let inner_rect = RectPx::new(inner_left, inner_top, inner_w, inner_h);

    GroupBoxGeometry {
        frame_rect,
        inner_rect,
        title_rect,
        gap_left,
        gap_right,
        has_title: true,
        clamped_title_w,
    }
}

/// 角重複 0 px の純整数 5 セグメント `fill_rect` で見出し切り欠き枠を描画する。
fn paint_cutout_border(
    painter: &mut Painter<'_>,
    frame: RectPx,
    border_t: u32,
    color: ColorBgra8,
    gap_left: i32,
    gap_right: i32,
) {
    let bt = border_t.min(frame.width / 2).min(frame.height / 2);
    if bt == 0 {
        return;
    }
    let bt_i = bt as i32;
    let fx = frame.x;
    let fy = frame.y;
    let fr = frame.right().clamp(i32::MIN as i64, i32::MAX as i64) as i32;
    let fb = frame.bottom().clamp(i32::MIN as i64, i32::MAX as i64) as i32;

    // 1. 上辺左セグメント
    let top_l_w = i64::from(gap_left)
        .saturating_sub(i64::from(fx))
        .clamp(0, i64::from(frame.width)) as u32;
    if top_l_w > 0 {
        painter.fill_rect(RectPx::new(fx, fy, top_l_w, bt), color);
    }

    // 2. 上辺右セグメント
    let top_r_w = i64::from(fr)
        .saturating_sub(i64::from(gap_right))
        .clamp(0, i64::from(frame.width)) as u32;
    if top_r_w > 0 {
        painter.fill_rect(RectPx::new(gap_right, fy, top_r_w, bt), color);
    }

    // 3. 下辺セグメント
    let bot_y = fb.saturating_sub(bt_i);
    painter.fill_rect(RectPx::new(fx, bot_y, frame.width, bt), color);

    // 4 & 5. 左辺・右辺セグメント（上辺・下辺の間のみで角重複 0 px）
    let side_h = frame.height.saturating_sub(bt.saturating_mul(2));
    if side_h > 0 {
        let side_y = fy.saturating_add(bt_i);
        painter.fill_rect(RectPx::new(fx, side_y, bt, side_h), color);
        let right_x = fr.saturating_sub(bt_i);
        painter.fill_rect(RectPx::new(right_x, side_y, bt, side_h), color);
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 既定設定の `GroupBox` を配置して子要素を構築するショートハンド。
    pub fn group_box<T: LabelText, R, F: FnOnce(&mut Ui<C>) -> R>(
        &mut self,
        title: T,
        add_contents: F,
    ) -> GroupBoxResponse<R> {
        GroupBox::new(title).show(self, add_contents)
    }
}
