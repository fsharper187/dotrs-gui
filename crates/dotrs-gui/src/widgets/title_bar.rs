//! 単体利用可能なタイトルバー `TitleBar` およびキャプションボタン群 `CaptionButtons`。

use dotrs_gui_pal::{CursorIcon, WindowState};

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::resources::FontSlotId;
use crate::ui::context::{ControlCtx, Ui};
use crate::ui::painter::Painter;
use crate::ui::types::{
    ControlId, IntoControlKey, Sense, UiCmd, derive_scoped_id, resolve_control_id,
};
use crate::widgets::label::{LabelAlignH, render_text_in_rect};

pub use crate::widgets::window_frame::CaptionButtonMask;

const TAG_MIN: u64 = 0x5442_4D49_4E30_0001;
const TAG_MAX: u64 = 0x5442_4D41_5830_0002;
const TAG_CLS: u64 = 0x5442_434C_5330_0003;
const TAG_BAR: u64 = 0x5442_4241_5230_0004;
const CLOSE_HOVER_BG: ColorBgra8 = ColorBgra8::from_rgb(0xE8, 0x11, 0x23);

/// `CaptionButtons::show` の 1 フレーム応答。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CaptionButtonsResponse {
    pub rect: RectPx,
    pub minimize_clicked: bool,
    pub maximize_clicked: bool,
    pub close_clicked: bool,
}

/// 右上 `[−] [□] [×]` の標準キャプションボタン群ビルダー。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptionButtons {
    key_raw: u64,
    key_stable: bool,
    mask: CaptionButtonMask,
    button_width_logical: i32,
    height_logical: i32,
    auto_wire_window: bool,
}

impl CaptionButtons {
    pub fn new<K: IntoControlKey>(key: K) -> Self {
        let (key_raw, key_stable) = key.into_control_key();
        Self {
            key_raw,
            key_stable,
            mask: CaptionButtonMask::ALL,
            button_width_logical: 46,
            height_logical: 30,
            auto_wire_window: true,
        }
    }

    pub const fn mask(mut self, mask: CaptionButtonMask) -> Self {
        self.mask = mask;
        self
    }

    pub const fn button_width(mut self, width_logical: i32) -> Self {
        self.button_width_logical = if width_logical < 16 {
            16
        } else {
            width_logical
        };
        self
    }

    pub const fn height(mut self, height_logical: i32) -> Self {
        self.height_logical = if height_logical < 16 {
            16
        } else {
            height_logical
        };
        self
    }

    pub const fn auto_wire_window(mut self, wire: bool) -> Self {
        self.auto_wire_window = wire;
        self
    }

    /// 指定矩形の右端基準（または配置領域）にキャプションボタン群を描画・処理します。
    pub fn show<C: UiCmd>(self, ui: &mut Ui<C>) -> CaptionButtonsResponse {
        let avail = ui.avail_rect();
        let bw = ui.scale_px(self.button_width_logical).max(16) as u32;
        let bh = ui.scale_px(self.height_logical).max(16) as u32;
        let total_w = bw.saturating_mul(self.mask.count()).min(avail.width);
        let rect = RectPx::new(
            avail
                .x
                .saturating_add(avail.width.saturating_sub(total_w) as i32),
            avail.y,
            total_w,
            bh.min(avail.height),
        );
        self.show_at_rect(ui, rect)
    }

    pub(crate) fn show_at_rect<C: UiCmd>(
        self,
        ui: &mut Ui<C>,
        rect: RectPx,
    ) -> CaptionButtonsResponse {
        let cnt = self.mask.count();
        if cnt == 0 || rect.is_empty() {
            return CaptionButtonsResponse {
                rect,
                ..CaptionButtonsResponse::default()
            };
        }
        let base_id = resolve_control_id(
            ui.scope_salt,
            crate::widgets::label::RawControlKey(self.key_raw, self.key_stable),
        );
        let bw = (rect.width / cnt).max(1);
        let resizable = ui.is_window_resizable();
        let maximized = ui.window_state() == WindowState::Maximized;
        let mut cur_x = rect.x;
        let mut resp = CaptionButtonsResponse {
            rect,
            ..CaptionButtonsResponse::default()
        };

        if self.mask.contains(CaptionButtonMask::MINIMIZE) {
            let r = RectPx::new(cur_x, rect.y, bw, rect.height);
            cur_x = cur_x.saturating_add(bw as i32);
            let id = derive_scoped_id(base_id.0, TAG_MIN);
            let clicked = draw_caption_btn(ui, id, r, true, 0, false);
            if clicked {
                resp.minimize_clicked = true;
                if self.auto_wire_window {
                    ui.set_window_state(WindowState::Minimized);
                }
            }
        }
        if self.mask.contains(CaptionButtonMask::MAXIMIZE) {
            let r = RectPx::new(cur_x, rect.y, bw, rect.height);
            cur_x = cur_x.saturating_add(bw as i32);
            let id = derive_scoped_id(base_id.0, TAG_MAX);
            let clicked = draw_caption_btn(ui, id, r, resizable, 1, maximized);
            if clicked && resizable {
                resp.maximize_clicked = true;
                if self.auto_wire_window {
                    let next = if maximized {
                        WindowState::Normal
                    } else {
                        WindowState::Maximized
                    };
                    ui.set_window_state(next);
                }
            }
        }
        if self.mask.contains(CaptionButtonMask::CLOSE) {
            let rem_w = rect.right().saturating_sub(i64::from(cur_x)).max(0) as u32;
            let r = RectPx::new(cur_x, rect.y, rem_w, rect.height);
            let id = derive_scoped_id(base_id.0, TAG_CLS);
            let clicked = draw_caption_btn(ui, id, r, true, 2, false);
            if clicked {
                resp.close_clicked = true;
                if self.auto_wire_window {
                    let wid = ui.window_id();
                    ui.request_user_close_window(wid);
                }
            }
        }
        resp
    }
}

fn draw_caption_btn<C: UiCmd>(
    ui: &mut Ui<C>,
    id: ControlId,
    rect: RectPx,
    enabled: bool,
    kind: u8,
    maximized: bool,
) -> bool {
    let sense = if enabled {
        Sense::HOVER | Sense::CLICK
    } else {
        Sense::NONE
    };
    ui.control_at_rect(id, rect, sense, enabled, |ctx, painter| {
        paint_caption_btn(ctx, painter, rect, enabled, kind, maximized);
    })
    .clicked
}

fn paint_caption_btn<C: UiCmd>(
    ctx: &mut ControlCtx<'_, C>,
    p: &mut Painter<'_>,
    r: RectPx,
    enabled: bool,
    kind: u8,
    maximized: bool,
) {
    let theme = *ctx.theme();
    let hov = enabled && ctx.is_hovered();
    let act = enabled && ctx.is_active();
    if hov || act {
        ctx.set_cursor(CursorIcon::Hand);
    }
    let is_close = kind == 2;
    let bg = if is_close && act {
        ColorBgra8::from_rgb(0xC4, 0x2B, 0x1C)
    } else if is_close && hov {
        CLOSE_HOVER_BG
    } else if act {
        theme.surface_active
    } else if hov {
        theme.surface_hover
    } else {
        ColorBgra8::TRANSPARENT
    };
    if !bg.is_transparent() {
        p.fill_rect(r, bg);
    }
    let fg = if !enabled {
        theme.fg_disabled
    } else if is_close && (hov || act) {
        ColorBgra8::WHITE
    } else {
        theme.fg
    };
    let cx = r.x.saturating_add((r.width / 2) as i32);
    let cy = r.y.saturating_add((r.height / 2) as i32);
    let sz = (r.width.min(r.height) / 6).clamp(3, 6) as i32;
    let thick = ctx.scale_px(1).max(1) as u32;
    match kind {
        0 => {
            p.fill_rect(
                RectPx::new(cx.saturating_sub(sz), cy, (sz * 2).max(1) as u32, thick),
                fg,
            );
        }
        1 => {
            let side = (sz * 2).max(4) as u32;
            if maximized {
                let back = RectPx::new(
                    cx.saturating_sub(sz).saturating_add(2),
                    cy.saturating_sub(sz).saturating_sub(2),
                    side.saturating_sub(2),
                    side.saturating_sub(2),
                );
                let front = RectPx::new(
                    cx.saturating_sub(sz),
                    cy.saturating_sub(sz),
                    side.saturating_sub(2),
                    side.saturating_sub(2),
                );
                p.border_rect(back, thick, fg);
                p.fill_rect(
                    front,
                    if bg.is_transparent() {
                        theme.panel_bg
                    } else {
                        bg
                    },
                );
                p.border_rect(front, thick, fg);
            } else {
                p.border_rect(
                    RectPx::new(cx.saturating_sub(sz), cy.saturating_sub(sz), side, side),
                    thick,
                    fg,
                );
            }
        }
        _ => {
            let lw = ctx.scale_px(1).max(1) as u32;
            let (x0, y0) = (cx.saturating_sub(sz), cy.saturating_sub(sz));
            let (x1, y1) = (cx.saturating_add(sz), cy.saturating_add(sz));
            p.line(PointPx::new(x0, y0), PointPx::new(x1, y1), lw, fg);
            p.line(PointPx::new(x1, y0), PointPx::new(x0, y1), lw, fg);
        }
    }
}

/// `TitleBar::show` / `show_with_slot` の 1 フレーム応答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TitleBarResponse<R> {
    pub rect: RectPx,
    pub drag_move_started: bool,
    pub double_click_toggled_maximize: bool,
    pub buttons: CaptionButtonsResponse,
    pub slot_inner: R,
}

/// 左アイコン・タイトル・中央カスタムスロット・右上ボタン群を備えたタイトルバー。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TitleBar<'a> {
    key_raw: u64,
    key_stable: bool,
    title: &'a str,
    height_logical: i32,
    button_width_logical: i32,
    show_icon: bool,
    buttons: CaptionButtonMask,
    double_click_maximize: bool,
    auto_wire_window: bool,
}

impl<'a> TitleBar<'a> {
    pub fn new<K: IntoControlKey>(key: K, title: &'a str) -> Self {
        let (key_raw, key_stable) = key.into_control_key();
        Self {
            key_raw,
            key_stable,
            title,
            height_logical: 30,
            button_width_logical: 46,
            show_icon: true,
            buttons: CaptionButtonMask::ALL,
            double_click_maximize: true,
            auto_wire_window: true,
        }
    }

    pub const fn height(mut self, height_logical: i32) -> Self {
        self.height_logical = if height_logical < 16 {
            16
        } else {
            height_logical
        };
        self
    }

    pub const fn button_width(mut self, width_logical: i32) -> Self {
        self.button_width_logical = if width_logical < 16 {
            16
        } else {
            width_logical
        };
        self
    }

    pub const fn show_icon(mut self, show: bool) -> Self {
        self.show_icon = show;
        self
    }

    pub const fn buttons(mut self, mask: CaptionButtonMask) -> Self {
        self.buttons = mask;
        self
    }

    pub const fn double_click_maximize(mut self, enabled: bool) -> Self {
        self.double_click_maximize = enabled;
        self
    }

    pub const fn auto_wire_window(mut self, wire: bool) -> Self {
        self.auto_wire_window = wire;
        self
    }

    /// 中央スロットなしでタイトルバーを描画・処理します。
    pub fn show<C: UiCmd>(self, ui: &mut Ui<C>) -> TitleBarResponse<()> {
        self.show_with_slot(ui, |_| {})
    }

    /// 中央カスタムスロット付きでタイトルバーを描画・処理します。
    pub fn show_with_slot<C: UiCmd, R>(
        self,
        ui: &mut Ui<C>,
        build_slot: impl FnOnce(&mut Ui<C>) -> R,
    ) -> TitleBarResponse<R> {
        let bar_h = ui.scale_px(self.height_logical).max(16) as u32;
        let avail = ui.avail_rect();
        let rect = RectPx::new(avail.x, avail.y, avail.width, bar_h.min(avail.height));
        self.show_at_rect(ui, rect, build_slot)
    }

    pub(crate) fn show_at_rect<C: UiCmd, R>(
        self,
        ui: &mut Ui<C>,
        rect: RectPx,
        build_slot: impl FnOnce(&mut Ui<C>) -> R,
    ) -> TitleBarResponse<R> {
        let base_id = resolve_control_id(
            ui.scope_salt,
            crate::widgets::label::RawControlKey(self.key_raw, self.key_stable),
        );
        let btn_w = ui.scale_px(self.button_width_logical).max(16) as u32;
        let total_btn_w = btn_w.saturating_mul(self.buttons.count()).min(rect.width);
        let btns_rect = RectPx::new(
            rect.x
                .saturating_add(rect.width.saturating_sub(total_btn_w) as i32),
            rect.y,
            total_btn_w,
            rect.height,
        );
        let drag_rect = RectPx::new(
            rect.x,
            rect.y,
            rect.width.saturating_sub(total_btn_w),
            rect.height,
        );
        let theme = *ui.theme();
        let focused = ui.is_window_focused();
        let bg = if focused {
            theme.panel_bg
        } else {
            theme.surface
        };
        let fg = if focused { theme.fg } else { theme.fg_muted };
        let show_icon = self.show_icon;
        let title_str = self.title;
        let pad_x = ui.scale_px(10).max(4);
        let icon_sz = (rect.height / 2).clamp(10, 18);
        let icon_gap = ui.scale_px(6).max(3);
        let mut text_x = rect.x.saturating_add(pad_x);
        if show_icon && drag_rect.width > icon_sz.saturating_add(pad_x as u32 * 2) {
            text_x = text_x.saturating_add(icon_sz as i32 + icon_gap);
        }
        let text_w = ui.measure_text_px(FontSlotId::TIER0, 0, title_str).0.min(
            drag_rect
                .width
                .saturating_sub(text_x.saturating_sub(rect.x) as u32),
        );

        let bar_id = derive_scoped_id(base_id.0, TAG_BAR);
        let bar_resp = ui.control_at_rect(
            bar_id,
            drag_rect,
            Sense::HOVER | Sense::CLICK | Sense::DRAG,
            true,
            |ctx, p| {
                p.fill_rect(rect, bg);
                p.fill_rect(
                    RectPx::new(
                        rect.x,
                        rect.bottom().saturating_sub(1) as i32,
                        rect.width,
                        1,
                    ),
                    theme.border,
                );
                if show_icon && drag_rect.width > icon_sz.saturating_add(pad_x as u32 * 2) {
                    let ir = RectPx::new(
                        rect.x.saturating_add(pad_x),
                        rect.y
                            .saturating_add(rect.height.saturating_sub(icon_sz) as i32 / 2),
                        icon_sz,
                        icon_sz,
                    );
                    p.fill_rect(
                        ir,
                        if focused {
                            theme.accent
                        } else {
                            theme.border_strong
                        },
                    );
                    p.border_rect(ir, 1, theme.border);
                }
                if !title_str.is_empty() && text_w > 0 {
                    let tr = RectPx::new(text_x, rect.y, text_w, rect.height);
                    render_text_in_rect(
                        ctx,
                        p,
                        tr,
                        FontSlotId::TIER0,
                        0,
                        title_str,
                        fg,
                        LabelAlignH::Left,
                        false,
                    );
                }
            },
        );

        let slot_start_x = text_x.saturating_add(text_w as i32).saturating_add(pad_x);
        let slot_w = drag_rect
            .right()
            .saturating_sub(i64::from(slot_start_x))
            .max(0) as u32;
        let slot_rect = RectPx::new(slot_start_x, rect.y, slot_w, rect.height.saturating_sub(1));
        let slot_inner = ui.scope_rect(slot_rect, true, build_slot);

        let buttons = CaptionButtons::new(base_id)
            .mask(self.buttons)
            .button_width(self.button_width_logical)
            .height(self.height_logical)
            .auto_wire_window(self.auto_wire_window)
            .show_at_rect(ui, btns_rect);

        let (drag_move_started, double_click_toggled_maximize) = (
            bar_resp.dragged && (bar_resp.drag_delta_px.x != 0 || bar_resp.drag_delta_px.y != 0),
            bar_resp.double_clicked && self.double_click_maximize && ui.is_window_resizable(),
        );
        if drag_move_started && self.auto_wire_window {
            ui.begin_window_drag_move();
        }
        if double_click_toggled_maximize && self.auto_wire_window {
            let next = if ui.window_state() == WindowState::Maximized {
                WindowState::Normal
            } else {
                WindowState::Maximized
            };
            ui.set_window_state(next);
        }

        TitleBarResponse {
            rect,
            drag_move_started,
            double_click_toggled_maximize,
            buttons,
            slot_inner,
        }
    }
}
