//! 掴み位置保持ドラッグとトラックページ送りに対応した垂直／水平スクロールバー。

use dotrs_gui_pal::{CursorIcon, KeyCode, KeyMod};

use crate::color::RectPx;
use crate::reactive::Signal;
use crate::ui::context::Ui;
use crate::ui::types::{BorderSpec, ControlResponse, IntoControlKey, Sense, SizeSpec, UiCmd};
use crate::widgets::label::{RawControlKey, fnv1a_64_extend, fnv1a_64_tagged, scoped_hash_id};

const DEFAULT_THICKNESS_LOGICAL: i32 = 14;
const MIN_THUMB_LOGICAL: i32 = 20;
const DEFAULT_LINE_STEP_LOGICAL: i32 = 24;

/// スクロールバーの配置軸。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollBarAxis {
    Vertical,
    Horizontal,
}

#[derive(Default)]
struct ScrollDragState {
    grab_offset_px: Option<i32>,
}

/// 垂直・水平両対応の標準スクロールバー。
#[derive(Clone, Debug)]
pub struct ScrollBar<'a> {
    axis: ScrollBarAxis,
    offset_px: &'a Signal<i32>,
    content_len_px: i32,
    viewport_len_px: i32,
    line_step_logical: i32,
    enabled: bool,
    size: Option<SizeSpec>,
    explicit_key: Option<RawControlKey>,
}

impl<'a> ScrollBar<'a> {
    /// 垂直スクロールバーを生成する。
    pub const fn vertical(
        offset_px: &'a Signal<i32>,
        content_len_px: i32,
        viewport_len_px: i32,
    ) -> Self {
        Self::new(
            ScrollBarAxis::Vertical,
            offset_px,
            content_len_px,
            viewport_len_px,
        )
    }

    /// 水平スクロールバーを生成する。
    pub const fn horizontal(
        offset_px: &'a Signal<i32>,
        content_len_px: i32,
        viewport_len_px: i32,
    ) -> Self {
        Self::new(
            ScrollBarAxis::Horizontal,
            offset_px,
            content_len_px,
            viewport_len_px,
        )
    }

    /// 軸を指定してスクロールバーを生成する。
    pub const fn new(
        axis: ScrollBarAxis,
        offset_px: &'a Signal<i32>,
        content_len_px: i32,
        viewport_len_px: i32,
    ) -> Self {
        Self {
            axis,
            offset_px,
            content_len_px,
            viewport_len_px,
            line_step_logical: DEFAULT_LINE_STEP_LOGICAL,
            enabled: true,
            size: None,
            explicit_key: None,
        }
    }

    /// キー操作時の 1 ステップ量（論理 px）を指定する。
    pub const fn line_step(mut self, step_px: i32) -> Self {
        self.line_step_logical = step_px;
        self
    }

    /// 操作可否を設定する。
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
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

    /// スクロールバーをレイアウト・入力処理・描画する。
    pub fn show<C: UiCmd>(self, ui: &mut Ui<C>) -> ControlResponse {
        let axis = self.axis;
        let offset_sig = self.offset_px;
        let content_len = self.content_len_px.max(0);
        let viewport_len = self.viewport_len_px.max(0);
        let line_step_logical = self.line_step_logical.max(1);
        let enabled = self.enabled;

        let key = match self.explicit_key {
            Some(k) => k,
            None => {
                let axis_byte = match axis {
                    ScrollBarAxis::Vertical => 1u8,
                    ScrollBarAxis::Horizontal => 2u8,
                };
                let h = fnv1a_64_extend(
                    fnv1a_64_tagged(b"DG:SCROLL", &offset_sig.id().raw().to_le_bytes()),
                    &[axis_byte],
                );
                let unique = ui.unique_control_id(scoped_hash_id(h));
                RawControlKey(unique.0, true)
            }
        };

        let size = self.size.unwrap_or(match axis {
            ScrollBarAxis::Vertical => SizeSpec::fill_height(DEFAULT_THICKNESS_LOGICAL),
            ScrollBarAxis::Horizontal => SizeSpec::fill_width(DEFAULT_THICKNESS_LOGICAL),
        });
        let sense = Sense::HOVER | Sense::CLICK | Sense::DRAG | Sense::SCROLL | Sense::KEY_FOCUS;

        ui.control_enabled(key, size, sense, enabled, |ctx, painter| {
            let rect = ctx.rect();
            if rect.is_empty() {
                ctx.with_state_default(|state: &mut ScrollDragState| {
                    state.grab_offset_px = None;
                });
                return;
            }
            let is_vert = axis == ScrollBarAxis::Vertical;
            let track_origin = if is_vert { rect.y } else { rect.x };
            let track_len =
                (if is_vert { rect.height } else { rect.width }).min(i32::MAX as u32) as i32;
            if track_len <= 0 {
                return;
            }

            let max_scroll = content_len.saturating_sub(viewport_len).max(0);
            let mut cur_offset = offset_sig.get().clamp(0, max_scroll);
            let min_thumb = ctx.scale_px(MIN_THUMB_LOGICAL).max(1).min(track_len);
            let (thumb_len, travel, thumb_pos) =
                compute_thumb_geometry(track_len, content_len, viewport_len, cur_offset, min_thumb);

            let is_enabled = enabled && !ctx.is_disabled();
            if is_enabled && max_scroll > 0 {
                let mut next_offset = cur_offset;
                let line_step = ctx.scale_px(line_step_logical).max(1);
                let page_step = viewport_len.max(1);

                let ptr_pressed = ctx.pointer_pressed();
                let is_active = ctx.is_active();
                let press_pos = ctx.pointer_press_pos_px().or_else(|| ctx.pointer_pos_px());
                let cur_pos = ctx.pointer_pos_px();

                ctx.with_state_default(|state: &mut ScrollDragState| {
                    if ptr_pressed {
                        if let Some(pos) = press_pos {
                            let ptr_axis = if is_vert { pos.y } else { pos.x };
                            let rel = ptr_axis.saturating_sub(track_origin);
                            if rel >= thumb_pos && rel < thumb_pos.saturating_add(thumb_len) {
                                // サム内クリック時は相対掴み位置を保持してジャンプを防ぐ。
                                state.grab_offset_px = Some(rel.saturating_sub(thumb_pos));
                            } else if rel < thumb_pos {
                                state.grab_offset_px = None;
                                next_offset = cur_offset.saturating_sub(page_step).max(0);
                            } else {
                                state.grab_offset_px = None;
                                next_offset = cur_offset.saturating_add(page_step).min(max_scroll);
                            }
                        }
                    } else if is_active
                        && let Some(grab) = state.grab_offset_px
                        && let Some(pos) = cur_pos
                        && travel > 0
                    {
                        let ptr_axis = if is_vert { pos.y } else { pos.x };
                        let new_thumb_pos = ptr_axis
                            .saturating_sub(track_origin)
                            .saturating_sub(grab)
                            .clamp(0, travel);
                        let num = (new_thumb_pos as u64)
                            .saturating_mul(max_scroll as u64)
                            .saturating_add((travel as u64) / 2);
                        next_offset = (num / (travel as u64)).min(max_scroll as u64) as i32;
                    } else if !is_active {
                        state.grab_offset_px = None;
                    }
                });

                if ctx.is_hovered() || is_active {
                    ctx.set_cursor(CursorIcon::Hand);
                }

                let wheel = ctx.scroll_delta_px();
                let wheel_delta = if is_vert {
                    wheel.y
                } else if wheel.x != 0 {
                    wheel.x
                } else {
                    wheel.y
                };
                if wheel_delta != 0 {
                    next_offset = next_offset.saturating_add(wheel_delta).clamp(0, max_scroll);
                }

                if ctx.has_focus() {
                    ctx.for_each_key_down(|key, mods| {
                        if mods.contains(KeyMod::CTRL) || mods.contains(KeyMod::ALT) {
                            return;
                        }
                        next_offset = match key {
                            KeyCode::Up if is_vert => {
                                next_offset.saturating_sub(line_step).clamp(0, max_scroll)
                            }
                            KeyCode::Down if is_vert => {
                                next_offset.saturating_add(line_step).clamp(0, max_scroll)
                            }
                            KeyCode::Left if !is_vert => {
                                next_offset.saturating_sub(line_step).clamp(0, max_scroll)
                            }
                            KeyCode::Right if !is_vert => {
                                next_offset.saturating_add(line_step).clamp(0, max_scroll)
                            }
                            KeyCode::PageUp => {
                                next_offset.saturating_sub(page_step).clamp(0, max_scroll)
                            }
                            KeyCode::PageDown => {
                                next_offset.saturating_add(page_step).clamp(0, max_scroll)
                            }
                            KeyCode::Home => 0,
                            KeyCode::End => max_scroll,
                            _ => next_offset,
                        };
                    });
                }

                if next_offset != cur_offset {
                    offset_sig.set(next_offset);
                    cur_offset = next_offset;
                    ctx.request_repaint();
                }
            } else {
                ctx.with_state_default(|state: &mut ScrollDragState| {
                    state.grab_offset_px = None;
                });
            }

            let (_, _, draw_thumb_pos) =
                compute_thumb_geometry(track_len, content_len, viewport_len, cur_offset, min_thumb);
            let theme = *ctx.theme();
            let bw = ctx
                .scale_px(theme.border_width_logical as i32)
                .clamp(1, u16::MAX as i32) as u16;
            let track_border = if is_enabled && ctx.has_focus() {
                BorderSpec::px(bw, theme.focus_ring)
            } else {
                BorderSpec::px(bw, theme.border)
            };
            painter.fill_rect(rect, theme.panel_bg);
            painter.border_rect(rect, track_border.width_px as u32, track_border.color);

            let pad = ctx.scale_px(2).max(1) as u32;
            let thumb_rect = if is_vert {
                let inner_w = rect.width.saturating_sub(pad.saturating_mul(2));
                RectPx::new(
                    rect.x.saturating_add(pad.min(rect.width / 2) as i32),
                    rect.y.saturating_add(draw_thumb_pos),
                    inner_w,
                    thumb_len.max(0) as u32,
                )
            } else {
                let inner_h = rect.height.saturating_sub(pad.saturating_mul(2));
                RectPx::new(
                    rect.x.saturating_add(draw_thumb_pos),
                    rect.y.saturating_add(pad.min(rect.height / 2) as i32),
                    thumb_len.max(0) as u32,
                    inner_h,
                )
            };

            if !thumb_rect.is_empty() {
                let thumb_fill = if !is_enabled || max_scroll == 0 {
                    theme.surface_disabled
                } else if ctx.is_active() {
                    theme.accent
                } else if ctx.is_hovered() {
                    theme.border_strong
                } else {
                    theme.surface_active
                };
                let thumb_radius =
                    (thumb_rect.width.min(thumb_rect.height) / 2).min(u16::MAX as u32) as u16;
                painter.rounded_rect(thumb_rect, thumb_radius, thumb_fill, BorderSpec::NONE);
            }
        })
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 既定設定の垂直 `ScrollBar` を配置するショートハンド。
    pub fn scroll_bar_vertical(
        &mut self,
        offset_px: &Signal<i32>,
        content_len_px: i32,
        viewport_len_px: i32,
    ) -> ControlResponse {
        ScrollBar::vertical(offset_px, content_len_px, viewport_len_px).show(self)
    }

    /// 既定設定の水平 `ScrollBar` を配置するショートハンド。
    pub fn scroll_bar_horizontal(
        &mut self,
        offset_px: &Signal<i32>,
        content_len_px: i32,
        viewport_len_px: i32,
    ) -> ControlResponse {
        ScrollBar::horizontal(offset_px, content_len_px, viewport_len_px).show(self)
    }
}

/// サム長・可動距離・現在サム位置を純整数演算で求める。
fn compute_thumb_geometry(
    track_len: i32,
    content_len: i32,
    viewport_len: i32,
    cur_offset: i32,
    min_thumb: i32,
) -> (i32, i32, i32) {
    let max_scroll = content_len.saturating_sub(viewport_len).max(0);
    if max_scroll == 0 || track_len <= 0 {
        return (track_len.max(0), 0, 0);
    }
    let content = content_len.max(1) as u64;
    let viewport = viewport_len.max(1) as u64;
    let prop = ((track_len as u64).saturating_mul(viewport) / content).min(track_len as u64) as i32;
    let thumb_len = prop.clamp(min_thumb.min(track_len), track_len);
    let travel = track_len.saturating_sub(thumb_len).max(0);
    let thumb_pos = if travel > 0 {
        let off = cur_offset.clamp(0, max_scroll) as u64;
        let num = off
            .saturating_mul(travel as u64)
            .saturating_add((max_scroll as u64) / 2);
        (num / (max_scroll as u64)).min(travel as u64) as i32
    } else {
        0
    };
    (thumb_len, travel, thumb_pos)
}
