//! コマンド・`Trigger`・`AsyncAction` に直結し、非同期実行中の自動無効化を備えた標準ボタン。

use dotrs_gui_pal::{CursorIcon, KeyCode, KeyMod};

use crate::color::{ColorBgra8, RectPx};
use crate::resources::FontSlotId;
use crate::ui::context::Ui;
use crate::ui::layout::unscale_px_to_logical;
use crate::ui::types::{
    BorderSpec, ControlResponse, IntoControlKey, IntoUiAction, Sense, SizeSpec, UiCmd,
};
use crate::widgets::label::{
    LabelAlignH, LabelText, RawControlKey, default_text_key, render_text_in_rect,
};

const DEFAULT_PAD_X_LOGICAL: i32 = 12;
const DEFAULT_PAD_Y_LOGICAL: i32 = 4;

/// 統合アクション発火と `AsyncAction` 実行中二重押し防止を備えたプッシュボタン。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Button<T, A> {
    label: T,
    action: A,
    enabled: bool,
    font_slot: FontSlotId,
    ppem_px: u16,
    fill_override: Option<ColorBgra8>,
    min_width_logical: i32,
    size: Option<SizeSpec>,
    explicit_key: Option<RawControlKey>,
}

impl<T, A> Button<T, A> {
    /// ラベルと統合アクションを指定してボタンを生成する。
    pub const fn new(label: T, action: A) -> Self {
        Self {
            label,
            action,
            enabled: true,
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
            fill_override: None,
            min_width_logical: 0,
            size: None,
            explicit_key: None,
        }
    }

    /// 操作可否を設定する（`&AsyncAction` 実行中は指定値にかかわらず無効化される）。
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

    /// 通常時の背景色を上書きする。
    pub const fn fill(mut self, color: ColorBgra8) -> Self {
        self.fill_override = Some(color);
        self
    }

    /// ボタンの最小幅（論理 px）を指定する。
    pub const fn min_width(mut self, min_width_logical_px: i32) -> Self {
        self.min_width_logical = min_width_logical_px;
        self
    }

    /// 要求サイズを明示指定する。
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = Some(size);
        self
    }

    /// コントロール識別キーを明示指定する。
    pub fn key<K: IntoControlKey>(mut self, key: K) -> Self {
        let (raw, is_stable) = key.into_control_key();
        self.explicit_key = Some(RawControlKey(raw, is_stable));
        self
    }

    /// ボタンをレイアウト・入力処理・描画する。
    pub fn show<'a, C: UiCmd>(self, ui: &mut Ui<C>) -> ControlResponse
    where
        T: LabelText,
        A: IntoUiAction<'a, C>,
    {
        let action_disabled = self.action.is_action_disabled();
        let effective_enabled = self.enabled && !action_disabled;
        let key = self
            .explicit_key
            .unwrap_or_else(|| default_text_key(b"DG:BTN", &self.label));

        let size = self.size.unwrap_or_else(|| {
            compute_button_size(
                ui,
                &self.label,
                self.font_slot,
                self.ppem_px,
                self.min_width_logical,
            )
        });

        let label = self.label;
        let action = self.action;
        let font_slot = self.font_slot;
        let ppem_px = self.ppem_px;
        let fill_override = self.fill_override;
        let sense = Sense::HOVER | Sense::CLICK | Sense::KEY_FOCUS;

        ui.control_enabled(key, size, sense, effective_enabled, |ctx, painter| {
            let theme = *ctx.theme();
            let rect = ctx.rect();
            let base_bw = ctx
                .scale_px(theme.border_width_logical as i32)
                .clamp(1, u16::MAX as i32) as u16;
            let radius_px = if theme.corner_radius_logical == 0 {
                0
            } else {
                ctx.scale_px(theme.corner_radius_logical as i32)
                    .clamp(0, u16::MAX as i32) as u16
            };

            let (bg, border, fg) = if !effective_enabled || ctx.is_disabled() {
                (
                    theme.surface_disabled,
                    BorderSpec::px(base_bw, theme.border),
                    theme.fg_disabled,
                )
            } else {
                if ctx.is_hovered() || ctx.is_active() {
                    ctx.set_cursor(CursorIcon::Hand);
                }
                let bg = if ctx.is_active() {
                    theme.surface_active
                } else if ctx.is_hovered() {
                    theme.surface_hover
                } else {
                    fill_override.unwrap_or(theme.surface)
                };
                let border = if ctx.has_focus() {
                    BorderSpec::px(base_bw.max(2), theme.focus_ring)
                } else if ctx.is_hovered() {
                    BorderSpec::px(base_bw, theme.border_strong)
                } else {
                    BorderSpec::px(base_bw, theme.border)
                };
                (bg, border, theme.fg)
            };

            if radius_px > 0 {
                painter.rounded_rect(rect, radius_px, bg, border);
            } else {
                painter.fill_rect(rect, bg);
                painter.border_rect(rect, border.width_px as u32, border.color);
            }

            let pad_x = ctx.scale_px(4).max(0) as u32;
            let text_rect = RectPx::new(
                rect.x.saturating_add(pad_x.min(rect.width / 2) as i32),
                rect.y,
                rect.width.saturating_sub(pad_x.saturating_mul(2)),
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
                    LabelAlignH::Center,
                    false,
                );
            });

            if effective_enabled && !ctx.is_disabled() {
                let key_activated = ctx.has_focus()
                    && (ctx.key_pressed_with_mods(KeyMod::NONE, KeyCode::Space)
                        || ctx.key_pressed_with_mods(KeyMod::NONE, KeyCode::Enter));
                if ctx.clicked() || key_activated {
                    ctx.trigger(action);
                }
            }
        })
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 既定設定の `Button` を配置するショートハンド。
    pub fn button<'a, T: LabelText, A: IntoUiAction<'a, C>>(
        &mut self,
        label: T,
        action: A,
    ) -> ControlResponse {
        Button::new(label, action).show(self)
    }
}

fn compute_button_size<C: UiCmd, T: LabelText>(
    ui: &Ui<C>,
    label: &T,
    font_slot: FontSlotId,
    ppem_px: u16,
    min_width_logical: i32,
) -> SizeSpec {
    let dpi = ui.dpi_scale_q8_8();
    let pad_x = ui.scale_px(DEFAULT_PAD_X_LOGICAL).max(1) as u32;
    let pad_y = ui.scale_px(DEFAULT_PAD_Y_LOGICAL).max(1) as u32;
    let min_w = ui.scale_px(min_width_logical.max(0)).max(0) as u32;
    let min_h = ui.scale_px(ui.theme().control_height_logical.max(1)).max(1) as u32;
    let metrics = ui.font_cell_metrics(font_slot, ppem_px);
    let (tw, th) = label.with_str(|s| ui.measure_text_px(font_slot, ppem_px, s));
    let w_px = tw.saturating_add(pad_x.saturating_mul(2)).max(min_w);
    let h_px = th
        .max(metrics.line_height_px as u32)
        .saturating_add(pad_y.saturating_mul(2))
        .max(min_h);
    SizeSpec::fixed(
        unscale_px_to_logical(w_px.min(i32::MAX as u32) as i32, dpi).max(1),
        unscale_px_to_logical(h_px.min(i32::MAX as u32) as i32, dpi).max(1),
    )
}
