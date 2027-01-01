//! 整数値および `&Signal<i32>` に対応した純整数計算の進捗バー。

use alloc::format;
use alloc::string::String;
use core::ops::RangeInclusive;

use crate::color::{ColorBgra8, RectPx};
use crate::reactive::Signal;
use crate::resources::FontSlotId;
use crate::ui::context::Ui;
use crate::ui::types::{BorderSpec, ControlResponse, Sense, SizeSpec, UiCmd};
use crate::widgets::label::{LabelAlignH, RawControlKey, fnv1a_64_tagged, render_text_in_rect};

const DEFAULT_HEIGHT_LOGICAL: i32 = 20;

/// 進捗値を整数 `i32` として供給する抽象トレイト。
pub trait ProgressValue {
    /// 現在の進捗値を返す。
    fn progress_i32(&self) -> i32;

    /// リアクティブ値の場合は安定した識別子を返す。
    fn signal_key_id(&self) -> Option<u64> {
        None
    }
}

impl ProgressValue for i32 {
    fn progress_i32(&self) -> i32 {
        *self
    }
}

impl ProgressValue for &Signal<i32> {
    fn progress_i32(&self) -> i32 {
        self.get()
    }

    fn signal_key_id(&self) -> Option<u64> {
        Some(self.id().raw())
    }
}

/// 浮動小数点ゼロ・退化範囲安全の標準プログレスバー。
#[derive(Clone, Debug)]
pub struct ProgressBar<V> {
    value: V,
    range: RangeInclusive<i32>,
    show_percentage: bool,
    caption: Option<String>,
    fill_color: Option<ColorBgra8>,
    font_slot: FontSlotId,
    ppem_px: u16,
    size: Option<SizeSpec>,
}

impl<V> ProgressBar<V> {
    /// 進捗値と整数範囲を指定してプログレスバーを生成する。
    pub const fn new(value: V, range: RangeInclusive<i32>) -> Self {
        Self {
            value,
            range,
            show_percentage: false,
            caption: None,
            fill_color: None,
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
            size: None,
        }
    }

    /// 中央に `"0%"`〜`"100%"` をオーバーレイ表示するかを指定する。
    pub const fn show_percentage(mut self, show: bool) -> Self {
        self.show_percentage = show;
        self
    }

    /// 中央にオーバーレイ表示するカスタム文字列を指定する。
    pub fn caption(mut self, text: String) -> Self {
        self.caption = Some(text);
        self
    }

    /// 進捗バー充填色を上書きする。
    pub const fn fill_color(mut self, color: ColorBgra8) -> Self {
        self.fill_color = Some(color);
        self
    }

    /// オーバーレイ文字列のフォントスロットを指定する。
    pub const fn font(mut self, font_slot: FontSlotId) -> Self {
        self.font_slot = font_slot;
        self
    }

    /// オーバーレイ文字列のフォントサイズ（物理 ppem、`0` は既定ストライク）を指定する。
    pub const fn ppem(mut self, ppem_px: u16) -> Self {
        self.ppem_px = ppem_px;
        self
    }

    /// 要求サイズを明示指定する。
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = Some(size);
        self
    }

    /// プログレスバーをレイアウト・描画する。
    pub fn show<C: UiCmd>(self, ui: &mut Ui<C>) -> ControlResponse
    where
        V: ProgressValue,
    {
        let min = *self.range.start();
        let max = *self.range.end();
        let val = self.value.progress_i32();
        let key = match self.value.signal_key_id() {
            Some(sig_id) => {
                RawControlKey(fnv1a_64_tagged(b"DG:PROG:S", &sig_id.to_le_bytes()), false)
            }
            None => RawControlKey(fnv1a_64_tagged(b"DG:PROG:V", &val.to_le_bytes()), false),
        };
        let size = self
            .size
            .unwrap_or_else(|| SizeSpec::fill_width(DEFAULT_HEIGHT_LOGICAL));
        let show_percentage = self.show_percentage;
        let caption = self.caption;
        let fill_color_opt = self.fill_color;
        let font_slot = self.font_slot;
        let ppem_px = self.ppem_px;

        ui.control_enabled(key, size, Sense::NONE, true, |ctx, painter| {
            let rect = ctx.rect();
            if rect.is_empty() {
                return;
            }
            let theme = *ctx.theme();
            let bw = ctx
                .scale_px(theme.border_width_logical as i32)
                .clamp(1, u16::MAX as i32) as u16;
            let radius_px = if theme.corner_radius_logical == 0 {
                0
            } else {
                ctx.scale_px(theme.corner_radius_logical as i32)
                    .clamp(0, u16::MAX as i32) as u16
            };

            let track_fill = theme.surface;
            let bar_fill = fill_color_opt.unwrap_or(theme.accent);
            let border = BorderSpec::px(bw, theme.border);
            painter.rounded_rect(rect, radius_px, track_fill, border);

            let bw_u32 = (bw as u32).min(rect.width / 2).min(rect.height / 2);
            let inner_rect = RectPx::new(
                rect.x.saturating_add(bw_u32 as i32),
                rect.y.saturating_add(bw_u32 as i32),
                rect.width.saturating_sub(bw_u32.saturating_mul(2)),
                rect.height.saturating_sub(bw_u32.saturating_mul(2)),
            );

            let (fill_w, pct) = compute_progress_metrics(val, min, max, inner_rect.width);
            let fill_rect = RectPx::new(inner_rect.x, inner_rect.y, fill_w, inner_rect.height);

            if fill_w > 0 && !inner_rect.is_empty() {
                let inner_radius = radius_px.saturating_sub(bw);
                painter.with_clip(fill_rect, |p| {
                    p.rounded_rect(inner_rect, inner_radius, bar_fill, BorderSpec::NONE);
                });
            }

            let overlay_text = match caption {
                Some(text) => Some(text),
                None if show_percentage => Some(format!("{pct}%")),
                None => None,
            };

            if let Some(text) = overlay_text
                && !text.is_empty()
            {
                // 未充填側と充填側で文字色を切り替え、明暗どちらのテーマでも視認性を保つ。
                if fill_w < inner_rect.width {
                    let empty_rect = RectPx::new(
                        inner_rect.x.saturating_add(fill_w as i32),
                        inner_rect.y,
                        inner_rect.width.saturating_sub(fill_w),
                        inner_rect.height,
                    );
                    painter.with_clip(empty_rect, |p| {
                        render_text_in_rect(
                            ctx,
                            p,
                            inner_rect,
                            font_slot,
                            ppem_px,
                            &text,
                            theme.fg,
                            LabelAlignH::Center,
                            false,
                        );
                    });
                }
                if fill_w > 0 {
                    painter.with_clip(fill_rect, |p| {
                        render_text_in_rect(
                            ctx,
                            p,
                            inner_rect,
                            font_slot,
                            ppem_px,
                            &text,
                            theme.fg_on_accent,
                            LabelAlignH::Center,
                            false,
                        );
                    });
                }
            }
        })
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 既定設定の `ProgressBar` を配置するショートハンド。
    pub fn progress_bar<V: ProgressValue>(
        &mut self,
        value: V,
        range: RangeInclusive<i32>,
    ) -> ControlResponse {
        ProgressBar::new(value, range).show(self)
    }
}

/// 退化範囲・桁あふれに安全な純整数進捗幅・百分率計算。
fn compute_progress_metrics(val: i32, min: i32, max: i32, inner_w: u32) -> (u32, u32) {
    if min >= max {
        return if val >= max { (inner_w, 100) } else { (0, 0) };
    }
    let span = ((max as i64) - (min as i64)) as u64;
    let delta = ((val.clamp(min, max) as i64) - (min as i64)) as u64;
    let fill_w = (delta.saturating_mul(inner_w as u64) / span).min(inner_w as u64) as u32;
    let pct = (delta.saturating_mul(100) / span).min(100) as u32;
    (fill_w, pct)
}
