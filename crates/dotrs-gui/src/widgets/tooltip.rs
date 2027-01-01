//! 任意コントロールに連携し、ホバー継続後に `LayerId::Overlay` へヒント枠を描画するツールチップ。

use crate::color::RectPx;
use crate::resources::FontSlotId;
use crate::ui::context::Ui;
use crate::ui::popup_overlay::{TooltipDelay, place_tooltip_rect};
use crate::ui::types::{
    ControlId, ControlResponse, IntoControlKey, Sense, UiCmd, resolve_control_id,
};
use crate::widgets::label::{
    LabelAlignH, LabelText, fnv1a_64_extend, fnv1a_64_tagged, render_text_in_rect, scoped_hash_id,
};

const DEFAULT_GAP_Y_LOGICAL: i32 = 6;
const PAD_X_LOGICAL: i32 = 6;
const PAD_Y_LOGICAL: i32 = 4;
const LINE_GAP_LOGICAL: i32 = 2;

/// ホバー継続判定と画面端クランプを備えた複数行対応ツールチップビルダー。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tooltip<T> {
    text: T,
    delay: TooltipDelay,
    font_slot: FontSlotId,
    ppem_px: u16,
    gap_y_logical: i32,
}

impl<T: LabelText> Tooltip<T> {
    /// 既定遅延（400ms）・`Tier0Font`・下部ギャップ 6 論理 px でツールチップを生成する。
    pub fn new(text: T) -> Self {
        Self {
            text,
            delay: TooltipDelay::default(),
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
            gap_y_logical: DEFAULT_GAP_Y_LOGICAL,
        }
    }

    /// 表示までのホバー継続遅延を指定する。
    pub const fn delay(mut self, delay: TooltipDelay) -> Self {
        self.delay = delay;
        self
    }

    /// ホバー直後に即時表示する（遅延閾値 0）。
    pub const fn immediate(mut self) -> Self {
        self.delay = TooltipDelay::Immediate;
        self
    }

    /// 表示までのホバー継続フレーム数を指定する。
    pub const fn delay_frames(mut self, frames: u32) -> Self {
        self.delay = TooltipDelay::Frames(frames);
        self
    }

    /// 表示までのホバー継続マイクロ秒数を指定する。
    pub const fn delay_micros(mut self, micros: u64) -> Self {
        self.delay = TooltipDelay::Micros(micros);
        self
    }

    /// 描画に使用するフォントスロットを指定する。
    pub const fn font(mut self, font_slot: FontSlotId) -> Self {
        self.font_slot = font_slot;
        self
    }

    /// フォントサイズ（物理 ppem、`0` は既定ストライク）を指定する。
    pub const fn ppem(mut self, ppem_px: u16) -> Self {
        self.ppem_px = ppem_px;
        self
    }

    /// 対象矩形とヒント枠の垂直ギャップ（論理 px）を指定する。
    pub const fn gap_y(mut self, gap_logical_px: i32) -> Self {
        self.gap_y_logical = gap_logical_px;
        self
    }

    /// `ControlResponse` に連携してホバー継続判定・`LayerId::Overlay` 描画を行う。
    ///
    /// ヒント枠を実際に描画したフレームでは配置済み物理矩形を返す。
    pub fn show_for<C: UiCmd>(self, ui: &mut Ui<C>, target: &ControlResponse) -> Option<RectPx> {
        self.show_if_hovered(ui, target.id, target.rect, target.hovered)
    }

    /// 明示的な対象 ID・対象矩形・ホバー状態を指定してホバー継続判定・描画を行う。
    ///
    /// 非ホバー時にタイマを確実にリセットするため、文字列空判定より先に毎フレーム判定する。
    pub fn show_if_hovered<C: UiCmd>(
        self,
        ui: &mut Ui<C>,
        target_id: ControlId,
        target_rect: RectPx,
        is_hovered: bool,
    ) -> Option<RectPx> {
        let timer_id = scoped_hash_id(fnv1a_64_tagged(b"DG:TIP", &target_id.0.to_le_bytes()));
        let ready = ui.check_hover_delay(timer_id, is_hovered, self.delay);
        if !ready {
            return None;
        }

        let delay_font = self.font_slot;
        let ppem_px = self.ppem_px;
        let gap_y_logical = self.gap_y_logical;
        let text = self.text;

        text.with_str(|raw| {
            if raw.is_empty() {
                return None;
            }
            let (max_line_w, line_count) = measure_multiline_px(ui, delay_font, ppem_px, raw);
            let metrics = ui.font_cell_metrics(delay_font, ppem_px);
            let line_h = (metrics.line_height_px as u32).max(1);
            let line_gap = ui.scale_px(LINE_GAP_LOGICAL).max(0) as u32;
            let pad_x = ui.scale_px(PAD_X_LOGICAL).max(1) as u32;
            let pad_y = ui.scale_px(PAD_Y_LOGICAL).max(1) as u32;
            let gap_y = ui.scale_px(gap_y_logical.max(0)).max(0);

            let box_w = max_line_w.saturating_add(pad_x.saturating_mul(2));
            let text_h = line_count
                .saturating_mul(line_h)
                .saturating_add(line_count.saturating_sub(1).saturating_mul(line_gap));
            let box_h = text_h.saturating_add(pad_y.saturating_mul(2));

            let tip_rect = place_tooltip_rect(
                target_rect,
                ui.pointer_pos_px(),
                (
                    box_w.min(i32::MAX as u32) as i32,
                    box_h.min(i32::MAX as u32) as i32,
                ),
                gap_y,
                ui.viewport_rect(),
            );
            if tip_rect.is_empty() {
                return None;
            }

            let overlay_id = scoped_hash_id(fnv1a_64_extend(timer_id.0, b"O"));
            ui.with_overlay_rect(tip_rect, |overlay_ui| {
                overlay_ui.control_at_rect(overlay_id, tip_rect, Sense::NONE, true, |ctx, p| {
                    let theme = *ctx.theme();
                    let bw = ctx.scale_px(theme.border_width_logical as i32).max(1) as u32;
                    p.fill_rect(tip_rect, theme.popup_bg);
                    p.border_rect(tip_rect, bw, theme.border_strong);

                    let inner = inset_xy(tip_rect, pad_x, pad_y);
                    if inner.is_empty() {
                        return;
                    }
                    let stride = line_h.saturating_add(line_gap).min(i32::MAX as u32) as i32;
                    p.with_clip(inner, |clipped| {
                        let mut cur_y = inner.y;
                        for raw_line in raw.split('\n') {
                            let line = raw_line.trim_end_matches('\r');
                            if !line.is_empty() {
                                let line_rect = RectPx::new(inner.x, cur_y, inner.width, line_h);
                                render_text_in_rect(
                                    ctx,
                                    clipped,
                                    line_rect,
                                    delay_font,
                                    ppem_px,
                                    line,
                                    theme.fg,
                                    LabelAlignH::Left,
                                    false,
                                );
                            }
                            cur_y = cur_y.saturating_add(stride);
                        }
                    });
                });
            });

            Some(tip_rect)
        })
    }
}

impl ControlResponse {
    /// 既定遅延で対象コントロールにツールチップを関連付ける。
    pub fn tooltip<C: UiCmd, T: LabelText>(&self, ui: &mut Ui<C>, text: T) -> Option<RectPx> {
        Tooltip::new(text).show_for(ui, self)
    }

    /// 遅延条件を指定して対象コントロールにツールチップを関連付ける。
    pub fn tooltip_with_delay<C: UiCmd, T: LabelText>(
        &self,
        ui: &mut Ui<C>,
        text: T,
        delay: TooltipDelay,
    ) -> Option<RectPx> {
        Tooltip::new(text).delay(delay).show_for(ui, self)
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 既定遅延で指定 `ControlResponse` のツールチップを描画するショートハンド。
    pub fn tooltip_for<T: LabelText>(
        &mut self,
        target: &ControlResponse,
        text: T,
    ) -> Option<RectPx> {
        Tooltip::new(text).show_for(self, target)
    }

    /// 遅延条件を指定して `ControlResponse` のツールチップを描画するショートハンド。
    pub fn tooltip_for_with_delay<T: LabelText>(
        &mut self,
        target: &ControlResponse,
        text: T,
        delay: TooltipDelay,
    ) -> Option<RectPx> {
        Tooltip::new(text).delay(delay).show_for(self, target)
    }

    /// キー・矩形・ホバー状態を明示指定してツールチップを描画するショートハンド。
    pub fn tooltip_if_hovered<K: IntoControlKey, T: LabelText>(
        &mut self,
        key: K,
        target_rect: RectPx,
        is_hovered: bool,
        delay: TooltipDelay,
        text: T,
    ) -> Option<RectPx> {
        let target_id = resolve_control_id(self.scope_salt, key);
        Tooltip::new(text)
            .delay(delay)
            .show_if_hovered(self, target_id, target_rect, is_hovered)
    }
}

fn measure_multiline_px<C: UiCmd>(
    ui: &Ui<C>,
    font_slot: FontSlotId,
    ppem_px: u16,
    text: &str,
) -> (u32, u32) {
    let mut max_w = 0u32;
    let mut count = 0u32;
    for raw_line in text.split('\n') {
        let line = raw_line.trim_end_matches('\r');
        let (lw, _) = ui.measure_text_px(font_slot, ppem_px, line);
        max_w = max_w.max(lw);
        count = count.saturating_add(1);
    }
    (max_w, count.max(1))
}

fn inset_xy(rect: RectPx, pad_x: u32, pad_y: u32) -> RectPx {
    let dx = pad_x.min(rect.width / 2) as i32;
    let dy = pad_y.min(rect.height / 2) as i32;
    RectPx::new(
        rect.x.saturating_add(dx),
        rect.y.saturating_add(dy),
        rect.width.saturating_sub(pad_x.saturating_mul(2)),
        rect.height.saturating_sub(pad_y.saturating_mul(2)),
    )
}
