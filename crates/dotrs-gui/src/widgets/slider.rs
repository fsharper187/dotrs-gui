//! `&Signal<i32>` 直結・純整数演算・ドラッグ追従・キーボード操作対応のスライダー。

use alloc::format;
use core::ops::RangeInclusive;

use dotrs_gui_pal::{CursorIcon, KeyCode, KeyMod};

use crate::color::RectPx;
use crate::reactive::Signal;
use crate::resources::FontSlotId;
use crate::ui::context::Ui;
use crate::ui::types::{BorderSpec, ControlResponse, Sense, SizeSpec, UiCmd};
use crate::widgets::label::{LabelAlignH, render_text_in_rect};

const TRACK_HEIGHT_LOGICAL: i32 = 6;
const THUMB_WIDTH_LOGICAL: i32 = 14;
const THUMB_HEIGHT_LOGICAL: i32 = 18;
const VALUE_GAP_LOGICAL: i32 = 8;

/// 浮動小数点ゼロ・桁あふれゼロの整数範囲スライダー。
#[derive(Clone, Debug)]
pub struct Slider<'a> {
    value: &'a Signal<i32>,
    range: RangeInclusive<i32>,
    step: i32,
    enabled: bool,
    show_value: bool,
    font_slot: FontSlotId,
    ppem_px: u16,
    size: Option<SizeSpec>,
}

impl<'a> Slider<'a> {
    /// 値シグナルと整数範囲を指定してスライダーを生成する。
    pub const fn new(value: &'a Signal<i32>, range: RangeInclusive<i32>) -> Self {
        Self {
            value,
            range,
            step: 1,
            enabled: true,
            show_value: false,
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
            size: None,
        }
    }

    /// ステップ増分を指定する（`1` 未満は内部で `1` にクランプ）。
    pub const fn step(mut self, step: i32) -> Self {
        self.step = step;
        self
    }

    /// 操作可否を設定する。
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// 右端に現在整数値を描画するかを指定する。
    pub const fn show_value(mut self, show: bool) -> Self {
        self.show_value = show;
        self
    }

    /// 値表示に使用するフォントスロットを指定する。
    pub const fn font(mut self, font_slot: FontSlotId) -> Self {
        self.font_slot = font_slot;
        self
    }

    /// 値表示フォントサイズ（物理 ppem、`0` は既定ストライク）を指定する。
    pub const fn ppem(mut self, ppem_px: u16) -> Self {
        self.ppem_px = ppem_px;
        self
    }

    /// 要求サイズを明示指定する。
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = Some(size);
        self
    }

    /// スライダーをレイアウト・入力処理・描画する。
    pub fn show<C: UiCmd>(self, ui: &mut Ui<C>) -> ControlResponse {
        let min = *self.range.start();
        let max = *self.range.end();
        let step = self.step.max(1);
        let value_sig = self.value;
        let enabled = self.enabled;
        let show_value = self.show_value;
        let font_slot = self.font_slot;
        let ppem_px = self.ppem_px;
        let size = self
            .size
            .unwrap_or_else(|| SizeSpec::fill_width(ui.theme().control_height_logical.max(20)));
        let sense = Sense::HOVER | Sense::CLICK | Sense::DRAG | Sense::KEY_FOCUS;

        ui.control_enabled(value_sig, size, sense, enabled, |ctx, painter| {
            let is_enabled = enabled && !ctx.is_disabled();
            let rect = ctx.rect();
            let theme = *ctx.theme();
            let mut cur_val = value_sig.get();
            let clamped_cur = if min >= max {
                min
            } else {
                cur_val.clamp(min, max)
            };

            let (track_area, value_area) = if show_value {
                let min_text = format!("{min}");
                let max_text = format!("{max}");
                let w_min = ctx.measure_text_px(font_slot, ppem_px, &min_text).0;
                let w_max = ctx.measure_text_px(font_slot, ppem_px, &max_text).0;
                let val_w = w_min.max(w_max).min(rect.width / 2);
                let gap = ctx.scale_px(VALUE_GAP_LOGICAL).max(0) as u32;
                let reserve = val_w.saturating_add(gap).min(rect.width);
                let tr_w = rect.width.saturating_sub(reserve);
                let vx = rect
                    .x
                    .saturating_add(tr_w.saturating_add(gap).min(rect.width) as i32);
                (
                    RectPx::new(rect.x, rect.y, tr_w, rect.height),
                    Some(RectPx::new(vx, rect.y, val_w, rect.height)),
                )
            } else {
                (rect, None)
            };

            let track_w = track_area.width.min(i32::MAX as u32) as i32;
            let thumb_w = ctx.scale_px(THUMB_WIDTH_LOGICAL).max(4).min(track_w.max(0));
            let thumb_h = ctx
                .scale_px(THUMB_HEIGHT_LOGICAL)
                .max(4)
                .min(track_area.height.min(i32::MAX as u32) as i32);
            let usable_w = track_w.saturating_sub(thumb_w).max(0);

            if is_enabled {
                if ctx.is_hovered() || ctx.is_active() {
                    ctx.set_cursor(CursorIcon::Hand);
                }

                let mut next_val = cur_val;
                if min < max && (ctx.pointer_pressed() || ctx.is_active()) {
                    let ptr_opt = if ctx.pointer_pressed() {
                        ctx.pointer_press_pos_px().or_else(|| ctx.pointer_pos_px())
                    } else {
                        ctx.pointer_pos_px()
                    };
                    if let Some(ptr) = ptr_opt {
                        next_val =
                            ptr_to_value(ptr.x, track_area.x, thumb_w, usable_w, min, max, step);
                    }
                }

                if min < max && ctx.has_focus() {
                    let big_step = step.saturating_mul(10);
                    ctx.for_each_key_down(|key, mods| {
                        if mods.contains(KeyMod::CTRL) || mods.contains(KeyMod::ALT) {
                            return;
                        }
                        let base = next_val.clamp(min, max);
                        next_val = match key {
                            KeyCode::Left | KeyCode::Down => {
                                base.saturating_sub(step).clamp(min, max)
                            }
                            KeyCode::Right | KeyCode::Up => {
                                base.saturating_add(step).clamp(min, max)
                            }
                            KeyCode::PageDown => base.saturating_sub(big_step).clamp(min, max),
                            KeyCode::PageUp => base.saturating_add(big_step).clamp(min, max),
                            KeyCode::Home => min,
                            KeyCode::End => max,
                            _ => next_val,
                        };
                    });
                }

                if next_val != cur_val {
                    value_sig.set(next_val);
                    cur_val = next_val;
                    ctx.request_repaint();
                }
            }

            let draw_val = if min >= max {
                min
            } else {
                cur_val.clamp(min, max)
            };
            let offset_px = value_to_offset(draw_val, min, max, usable_w);
            let rail_h = ctx
                .scale_px(TRACK_HEIGHT_LOGICAL)
                .max(2)
                .min(track_area.height.min(i32::MAX as u32) as i32) as u32;
            let rail_y = track_area
                .y
                .saturating_add((track_area.height.saturating_sub(rail_h) / 2) as i32);
            let rail_rect = RectPx::new(track_area.x, rail_y, track_area.width, rail_h);
            let rail_radius = (rail_h / 2).min(u16::MAX as u32) as u16;
            let bw = ctx
                .scale_px(theme.border_width_logical as i32)
                .clamp(1, u16::MAX as i32) as u16;

            let (rail_bg, active_fill, thumb_fill, thumb_border, fg) = if !is_enabled {
                (
                    theme.surface_disabled,
                    theme.border,
                    theme.surface_disabled,
                    BorderSpec::px(bw, theme.border),
                    theme.fg_disabled,
                )
            } else {
                let accent = if ctx.is_active() {
                    theme.accent_pressed
                } else if ctx.is_hovered() {
                    theme.accent_hover
                } else {
                    theme.accent
                };
                let t_fill = if ctx.is_active() {
                    theme.surface_active
                } else if ctx.is_hovered() {
                    theme.surface_hover
                } else {
                    theme.surface
                };
                let t_border = if ctx.has_focus() {
                    BorderSpec::px(bw.max(2), theme.focus_ring)
                } else if ctx.is_active() || ctx.is_hovered() {
                    BorderSpec::px(bw.max(1), accent)
                } else {
                    BorderSpec::px(bw, theme.border_strong)
                };
                (theme.surface, accent, t_fill, t_border, theme.fg)
            };

            if !rail_rect.is_empty() {
                painter.rounded_rect(
                    rail_rect,
                    rail_radius,
                    rail_bg,
                    BorderSpec::px(bw, theme.border),
                );
                let active_w = (offset_px.saturating_add(thumb_w / 2)).max(0) as u32;
                let clamped_active_w = active_w.min(rail_rect.width);
                if clamped_active_w > 0 {
                    let active_rect =
                        RectPx::new(rail_rect.x, rail_rect.y, clamped_active_w, rail_rect.height);
                    painter.rounded_rect(active_rect, rail_radius, active_fill, BorderSpec::NONE);
                }
            }

            if thumb_w > 0 && thumb_h > 0 {
                let thumb_u32_w = thumb_w as u32;
                let thumb_u32_h = thumb_h as u32;
                let thumb_x = track_area.x.saturating_add(offset_px);
                let thumb_y = track_area
                    .y
                    .saturating_add((track_area.height.saturating_sub(thumb_u32_h) / 2) as i32);
                let thumb_rect = RectPx::new(thumb_x, thumb_y, thumb_u32_w, thumb_u32_h);
                let thumb_radius = (thumb_u32_w.min(thumb_u32_h) / 3).min(u16::MAX as u32) as u16;
                painter.rounded_rect(thumb_rect, thumb_radius, thumb_fill, thumb_border);
            }

            if let Some(val_rect) = value_area {
                let text = format!("{}", if min >= max { clamped_cur } else { draw_val });
                render_text_in_rect(
                    ctx,
                    painter,
                    val_rect,
                    font_slot,
                    ppem_px,
                    &text,
                    fg,
                    LabelAlignH::Right,
                    false,
                );
            }
        })
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 既定設定の `Slider` を配置するショートハンド。
    pub fn slider(&mut self, value: &Signal<i32>, range: RangeInclusive<i32>) -> ControlResponse {
        Slider::new(value, range).show(self)
    }
}

/// 値を `u64` 中間演算でつまみ左端オフセット（px）へ変換する。
fn value_to_offset(val: i32, min: i32, max: i32, usable_w: i32) -> i32 {
    if min >= max || usable_w <= 0 {
        return 0;
    }
    let span = ((max as i64) - (min as i64)) as u64;
    let delta = ((val.clamp(min, max) as i64) - (min as i64)) as u64;
    let usable = usable_w as u64;
    let num = delta.saturating_mul(usable).saturating_add(span / 2);
    (num / span).min(usable) as i32
}

/// ポインタ X 座標を `u64` 中間演算とステップ丸めで整数値へ逆変換する。
fn ptr_to_value(
    ptr_x: i32,
    track_x: i32,
    thumb_w: i32,
    usable_w: i32,
    min: i32,
    max: i32,
    step: i32,
) -> i32 {
    if min >= max || usable_w <= 0 {
        return min;
    }
    let half_thumb = (thumb_w / 2) as i64;
    let rel_px = (ptr_x as i64)
        .saturating_sub(track_x as i64)
        .saturating_sub(half_thumb)
        .clamp(0, usable_w as i64) as u64;
    let usable = usable_w as u64;
    if rel_px == 0 {
        return min;
    }
    if rel_px == usable {
        return max;
    }
    let span = ((max as i64) - (min as i64)) as u64;
    let raw_off = rel_px.saturating_mul(span).saturating_add(usable / 2) / usable;
    let step_u64 = step.max(1) as u64;
    let snapped_off = (raw_off.saturating_add(step_u64 / 2) / step_u64)
        .saturating_mul(step_u64)
        .min(span);
    let value_i64 = (min as i64).saturating_add(snapped_off as i64);
    value_i64.clamp(min as i64, max as i64) as i32
}
