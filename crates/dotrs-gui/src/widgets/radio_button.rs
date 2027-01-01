//! 同一 `&Signal<T>` を共有する複数選択肢でも ID が衝突しないラジオボタン。

use dotrs_gui_pal::{CursorIcon, KeyCode, KeyMod};

use crate::color::RectPx;
use crate::reactive::Signal;
use crate::resources::FontSlotId;
use crate::ui::context::Ui;
use crate::ui::layout::unscale_px_to_logical;
use crate::ui::types::{BorderSpec, ControlResponse, IntoControlKey, Sense, SizeSpec, UiCmd};
use crate::widgets::label::{
    LabelAlignH, LabelText, RawControlKey, fnv1a_64_extend, fnv1a_64_tagged, render_text_in_rect,
    scoped_hash_id,
};

const CIRCLE_SIZE_LOGICAL: i32 = 16;
const GAP_LOGICAL: i32 = 6;

/// 任意の値型 `T` を保持する `&Signal<T>` に直結する単一選択ラジオボタン。
#[derive(Clone, Debug)]
pub struct RadioButton<'a, T, L> {
    label: L,
    signal: &'a Signal<T>,
    value: T,
    enabled: bool,
    font_slot: FontSlotId,
    ppem_px: u16,
    size: Option<SizeSpec>,
    explicit_key: Option<RawControlKey>,
}

impl<'a, T, L> RadioButton<'a, T, L> {
    /// ラベル・共有シグナル・選択時の値を指定してラジオボタンを生成する。
    pub const fn new(label: L, signal: &'a Signal<T>, value: T) -> Self {
        Self {
            label,
            signal,
            value,
            enabled: true,
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
            size: None,
            explicit_key: None,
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

    /// コントロール識別キーを明示指定する。
    pub fn key<K: IntoControlKey>(mut self, key: K) -> Self {
        let (raw, is_stable) = key.into_control_key();
        self.explicit_key = Some(RawControlKey(raw, is_stable));
        self
    }

    /// ラジオボタンをレイアウト・入力処理・描画する。
    pub fn show<C: UiCmd>(self, ui: &mut Ui<C>) -> ControlResponse
    where
        T: Clone + PartialEq + Send + Sync + 'static,
        L: LabelText,
    {
        let key = match self.explicit_key {
            Some(k) => k,
            None => {
                // 同一シグナル共有時の衝突を防ぐため、SignalId とラベルを決定論的合成し一意化する。
                let mut h = fnv1a_64_tagged(b"DG:RADIO", &self.signal.id().raw().to_le_bytes());
                if let Some(label_sig_id) = self.label.signal_key_id() {
                    h = fnv1a_64_extend(h, &label_sig_id.to_le_bytes());
                } else {
                    h = self.label.with_str(|s| fnv1a_64_extend(h, s.as_bytes()));
                }
                let unique = ui.unique_control_id(scoped_hash_id(h));
                RawControlKey(unique.0, true)
            }
        };

        let size = self.size.unwrap_or_else(|| {
            compute_radio_button_size(ui, &self.label, self.font_slot, self.ppem_px)
        });

        let signal = self.signal;
        let value = self.value;
        let label = self.label;
        let enabled = self.enabled;
        let font_slot = self.font_slot;
        let ppem_px = self.ppem_px;
        let sense = Sense::HOVER | Sense::CLICK | Sense::KEY_FOCUS;

        ui.control_enabled(key, size, sense, enabled, |ctx, painter| {
            let is_enabled = enabled && !ctx.is_disabled();
            let mut selected = signal.with(|current| *current == value);

            if is_enabled {
                if ctx.is_hovered() || ctx.is_active() {
                    ctx.set_cursor(CursorIcon::Hand);
                }
                let activated = ctx.clicked()
                    || (ctx.has_focus()
                        && (ctx.key_pressed_with_mods(KeyMod::NONE, KeyCode::Space)
                            || ctx.key_pressed_with_mods(KeyMod::NONE, KeyCode::Enter)));
                if activated && !selected {
                    signal.set(value.clone());
                    selected = true;
                    ctx.request_repaint();
                }
            }

            let theme = *ctx.theme();
            let rect = ctx.rect();
            let box_px = ctx
                .scale_px(CIRCLE_SIZE_LOGICAL)
                .max(1)
                .min(rect.height.min(rect.width).min(i32::MAX as u32) as i32);
            let box_u32 = box_px.max(0) as u32;
            let box_y = rect
                .y
                .saturating_add((rect.height.saturating_sub(box_u32) / 2) as i32);
            let circle_rect = RectPx::new(rect.x, box_y, box_u32, box_u32);
            let bw = ctx
                .scale_px(theme.border_width_logical as i32)
                .clamp(1, u16::MAX as i32) as u16;
            let outer_radius = (box_u32 / 2).min(u16::MAX as u32) as u16;

            let (outer_fill, outer_border, dot_color, fg) = if !is_enabled {
                (
                    theme.surface_disabled,
                    BorderSpec::px(bw, theme.border),
                    theme.fg_disabled,
                    theme.fg_disabled,
                )
            } else {
                let bg = if ctx.is_active() {
                    theme.surface_active
                } else if ctx.is_hovered() {
                    theme.surface_hover
                } else {
                    theme.surface
                };
                let border = if ctx.has_focus() {
                    BorderSpec::px(bw.max(2), theme.focus_ring)
                } else if selected {
                    BorderSpec::px(bw.max(1), theme.accent)
                } else if ctx.is_hovered() {
                    BorderSpec::px(bw, theme.border_strong)
                } else {
                    BorderSpec::px(bw, theme.border)
                };
                let dot = if ctx.is_active() {
                    theme.accent_pressed
                } else if ctx.is_hovered() {
                    theme.accent_hover
                } else {
                    theme.accent
                };
                (bg, border, dot, theme.fg)
            };

            if !circle_rect.is_empty() {
                painter.rounded_rect(circle_rect, outer_radius, outer_fill, outer_border);
                if selected && box_u32 >= 6 {
                    let inset = (box_u32 / 4).max(2);
                    let dot_size = box_u32.saturating_sub(inset.saturating_mul(2));
                    if dot_size > 0 {
                        let dot_rect = RectPx::new(
                            circle_rect.x.saturating_add(inset as i32),
                            circle_rect.y.saturating_add(inset as i32),
                            dot_size,
                            dot_size,
                        );
                        let dot_radius = (dot_size / 2).min(u16::MAX as u32) as u16;
                        painter.rounded_rect(dot_rect, dot_radius, dot_color, BorderSpec::NONE);
                    }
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
    /// 既定設定の `RadioButton` を配置するショートハンド。
    pub fn radio_button<T, L>(&mut self, label: L, signal: &Signal<T>, value: T) -> ControlResponse
    where
        T: Clone + PartialEq + Send + Sync + 'static,
        L: LabelText,
    {
        RadioButton::new(label, signal, value).show(self)
    }
}

fn compute_radio_button_size<C: UiCmd, L: LabelText>(
    ui: &Ui<C>,
    label: &L,
    font_slot: FontSlotId,
    ppem_px: u16,
) -> SizeSpec {
    let dpi = ui.dpi_scale_q8_8();
    let box_px = ui.scale_px(CIRCLE_SIZE_LOGICAL).max(1) as u32;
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
