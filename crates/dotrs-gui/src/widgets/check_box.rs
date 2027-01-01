//! `&Signal<bool>` に直結し、クリックおよび `Space` キーでトグルするチェックボックス。

use dotrs_gui_pal::{CursorIcon, KeyCode, KeyMod};

use crate::color::{PointPx, RectPx};
use crate::reactive::Signal;
use crate::resources::FontSlotId;
use crate::ui::context::Ui;
use crate::ui::layout::unscale_px_to_logical;
use crate::ui::types::{BorderSpec, ControlResponse, Sense, SizeSpec, UiCmd};
use crate::widgets::label::{LabelAlignH, LabelText, render_text_in_rect};

const BOX_SIZE_LOGICAL: i32 = 16;
const GAP_LOGICAL: i32 = 6;
const CHECK_STROKE_LOGICAL: i32 = 2;

/// 真偽値シグナルを直接操作する標準チェックボックス。
#[derive(Clone, Copy, Debug)]
pub struct CheckBox<'a, T> {
    label: T,
    checked: &'a Signal<bool>,
    enabled: bool,
    font_slot: FontSlotId,
    ppem_px: u16,
    size: Option<SizeSpec>,
}

impl<'a, T> CheckBox<'a, T> {
    /// ラベルと真偽値シグナルを指定してチェックボックスを生成する。
    pub const fn new(label: T, checked: &'a Signal<bool>) -> Self {
        Self {
            label,
            checked,
            enabled: true,
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
            size: None,
        }
    }

    /// 操作可否を設定する。
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// ラベル描画フォントスロットを指定する。
    pub const fn font(mut self, font_slot: FontSlotId) -> Self {
        self.font_slot = font_slot;
        self
    }

    /// ラベルフォントサイズ（物理 ppem、`0` は既定ストライク）を指定する。
    pub const fn ppem(mut self, ppem_px: u16) -> Self {
        self.ppem_px = ppem_px;
        self
    }

    /// 要求サイズを明示指定する。
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = Some(size);
        self
    }

    /// チェックボックスをレイアウト・入力処理・描画する。
    pub fn show<C: UiCmd>(self, ui: &mut Ui<C>) -> ControlResponse
    where
        T: LabelText,
    {
        let size = self.size.unwrap_or_else(|| {
            compute_check_box_size(ui, &self.label, self.font_slot, self.ppem_px)
        });
        let checked_sig = self.checked;
        let label = self.label;
        let enabled = self.enabled;
        let font_slot = self.font_slot;
        let ppem_px = self.ppem_px;
        let sense = Sense::HOVER | Sense::CLICK | Sense::KEY_FOCUS;

        ui.control_enabled(checked_sig, size, sense, enabled, |ctx, painter| {
            let is_enabled = enabled && !ctx.is_disabled();
            if is_enabled {
                if ctx.is_hovered() || ctx.is_active() {
                    ctx.set_cursor(CursorIcon::Hand);
                }
                let toggled = ctx.clicked()
                    || (ctx.has_focus() && ctx.key_pressed_with_mods(KeyMod::NONE, KeyCode::Space));
                if toggled {
                    let next = !checked_sig.get();
                    checked_sig.set(next);
                    ctx.request_repaint();
                }
            }

            let is_checked = checked_sig.get();
            let theme = *ctx.theme();
            let rect = ctx.rect();
            let box_px = ctx
                .scale_px(BOX_SIZE_LOGICAL)
                .max(1)
                .min(rect.height.min(rect.width).min(i32::MAX as u32) as i32);
            let box_u32 = box_px.max(0) as u32;
            let box_y = rect
                .y
                .saturating_add((rect.height.saturating_sub(box_u32) / 2) as i32);
            let box_rect = RectPx::new(rect.x, box_y, box_u32, box_u32);
            let bw = ctx
                .scale_px(theme.border_width_logical as i32)
                .clamp(1, u16::MAX as i32) as u16;
            let radius = (box_u32 / 5).min(u16::MAX as u32) as u16;

            let (fill, border, mark_color, fg) = if !is_enabled {
                let bg = theme.surface_disabled;
                (
                    bg,
                    BorderSpec::px(bw, theme.border),
                    theme.fg_disabled,
                    theme.fg_disabled,
                )
            } else if is_checked {
                let accent = if ctx.is_active() {
                    theme.accent_pressed
                } else if ctx.is_hovered() {
                    theme.accent_hover
                } else {
                    theme.accent
                };
                let bd = if ctx.has_focus() {
                    BorderSpec::px(bw.max(2), theme.focus_ring)
                } else {
                    BorderSpec::px(bw, accent)
                };
                (accent, bd, theme.fg_on_accent, theme.fg)
            } else {
                let bg = if ctx.is_active() {
                    theme.surface_active
                } else if ctx.is_hovered() {
                    theme.surface_hover
                } else {
                    theme.surface
                };
                let bd = if ctx.has_focus() {
                    BorderSpec::px(bw.max(2), theme.focus_ring)
                } else if ctx.is_hovered() {
                    BorderSpec::px(bw, theme.border_strong)
                } else {
                    BorderSpec::px(bw, theme.border)
                };
                (bg, bd, theme.fg_on_accent, theme.fg)
            };

            if !box_rect.is_empty() {
                painter.rounded_rect(box_rect, radius, fill, border);
                if is_checked && box_px >= 6 {
                    let stroke = ctx.scale_px(CHECK_STROKE_LOGICAL).max(2) as u32;
                    let p0 = PointPx::new(
                        box_rect.x.saturating_add((box_px * 22) / 100),
                        box_rect.y.saturating_add((box_px * 52) / 100),
                    );
                    let p1 = PointPx::new(
                        box_rect.x.saturating_add((box_px * 44) / 100),
                        box_rect.y.saturating_add((box_px * 74) / 100),
                    );
                    let p2 = PointPx::new(
                        box_rect.x.saturating_add((box_px * 80) / 100),
                        box_rect.y.saturating_add((box_px * 28) / 100),
                    );
                    painter.line(p0, p1, stroke, mark_color);
                    painter.line(p1, p2, stroke, mark_color);
                }
            }

            let gap_px = ctx.scale_px(GAP_LOGICAL).max(0) as u32;
            let text_off = box_u32.saturating_add(gap_px);
            let text_rect = RectPx::new(
                rect.x.saturating_add(text_off.min(rect.width) as i32),
                rect.y,
                rect.width.saturating_sub(text_off),
                rect.height,
            );
            label.with_str(|s| {
                render_text_in_rect(
                    ctx,
                    painter,
                    text_rect,
                    font_slot,
                    ppem_px,
                    s,
                    fg,
                    LabelAlignH::Left,
                    false,
                );
            });
        })
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 既定設定の `CheckBox` を配置するショートハンド。
    pub fn check_box<T: LabelText>(&mut self, label: T, checked: &Signal<bool>) -> ControlResponse {
        CheckBox::new(label, checked).show(self)
    }
}

fn compute_check_box_size<C: UiCmd, T: LabelText>(
    ui: &Ui<C>,
    label: &T,
    font_slot: FontSlotId,
    ppem_px: u16,
) -> SizeSpec {
    let dpi = ui.dpi_scale_q8_8();
    let box_px = ui.scale_px(BOX_SIZE_LOGICAL).max(1) as u32;
    let gap_px = ui.scale_px(GAP_LOGICAL).max(0) as u32;
    let metrics = ui.font_cell_metrics(font_slot, ppem_px);
    let (tw, th) = label.with_str(|s| ui.measure_text_px(font_slot, ppem_px, s));
    let w_px = if tw > 0 {
        box_px.saturating_add(gap_px).saturating_add(tw)
    } else {
        box_px
    };
    let h_px = box_px.max(th).max(metrics.line_height_px as u32);
    SizeSpec::fixed(
        unscale_px_to_logical(w_px.min(i32::MAX as u32) as i32, dpi).max(1),
        unscale_px_to_logical(h_px.min(i32::MAX as u32) as i32, dpi).max(1),
    )
}
