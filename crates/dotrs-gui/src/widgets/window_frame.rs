//! 2 層ウィンドウの上位枠レイヤー `WindowFrame`（`OsDefault` / `Minimal` / `DotrsSlim` / `Windows`）。

use dotrs_gui_pal::{PalBackendKind, WindowChromeMode, WindowState};

use crate::color::RectPx;
use crate::ui::context::Ui;
use crate::ui::types::{Sense, UiCmd, resolve_control_id};
use crate::widgets::title_bar::{CaptionButtons, CaptionButtonsResponse, TitleBar};

/// キャプションボタンの表示ビットマスクです。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CaptionButtonMask(u8);

impl CaptionButtonMask {
    pub const NONE: Self = Self(0);
    pub const MINIMIZE: Self = Self(1 << 0);
    pub const MAXIMIZE: Self = Self(1 << 1);
    pub const CLOSE: Self = Self(1 << 2);
    pub const ALL: Self = Self(0b111);

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub const fn count(self) -> u32 {
        self.0.count_ones()
    }
}

impl Default for CaptionButtonMask {
    fn default() -> Self {
        Self::ALL
    }
}

impl core::ops::BitOr for CaptionButtonMask {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

const FRAME_KEY: &str = "__dotrs_gui_window_frame__";
const CLOSE_CORNER_KEY: &str = "__dotrs_gui_window_frame_close_corner__";

/// `WindowFrame` の外枠・タイトルバーデザインプリセットです。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WindowFrameStyle {
    /// OS / バックエンドに応じた標準枠を自動選択します。
    #[default]
    OsDefault,
    /// タイトルバーなし＋通常時 1px 外枠線のみの極小フレームです。
    Minimal,
    /// 24 論理 px の極薄一体型バーを備えたスリムフレームです。
    DotrsSlim,
    /// 30 論理 px の標準タイトルバー・アイコン・3 ボタンを備えた Windows 標準フレームです。
    Windows,
}

/// `WindowFrame::show` / `show_with_header` のフレーム応答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowFrameResponse<R> {
    pub outer_rect_px: RectPx,
    pub title_bar_rect_px: Option<RectPx>,
    pub content_rect_px: RectPx,
    pub effective_style: Option<WindowFrameStyle>,
    pub buttons: Option<CaptionButtonsResponse>,
    pub inner: R,
}

/// 非ジェネリック：現在の土台状態から実効 `WindowFrameStyle` を解決します。
pub(crate) fn resolve_effective_frame_style(
    requested: WindowFrameStyle,
    chrome_mode: WindowChromeMode,
    state: WindowState,
    backend_kind: PalBackendKind,
    keep_in_fullscreen: bool,
) -> Option<WindowFrameStyle> {
    if chrome_mode == WindowChromeMode::NativeOs {
        return None;
    }
    if state == WindowState::Fullscreen && !keep_in_fullscreen {
        return None;
    }
    let eff = match requested {
        WindowFrameStyle::OsDefault => match backend_kind {
            PalBackendKind::Win32 | PalBackendKind::Headless => WindowFrameStyle::Windows,
            PalBackendKind::Wayland | PalBackendKind::Xcb => WindowFrameStyle::DotrsSlim,
            PalBackendKind::UefiGop | PalBackendKind::BareMetal => WindowFrameStyle::Minimal,
        },
        explicit => explicit,
    };
    Some(eff)
}

/// 非ジェネリック：外枠 1px を考慮したタイトルバー／本文矩形を分割します。
fn compute_frame_rects(
    outer: RectPx,
    border_px: u32,
    bar_height_px: u32,
) -> (Option<RectPx>, RectPx) {
    let bx = border_px.min(outer.width / 2);
    let by = border_px.min(outer.height / 2);
    let inner_x = outer.x.saturating_add(bx as i32);
    let inner_y = outer.y.saturating_add(by as i32);
    let inner_w = outer.width.saturating_sub(bx.saturating_mul(2));
    let inner_h = outer.height.saturating_sub(by.saturating_mul(2));
    if bar_height_px == 0 {
        return (None, RectPx::new(inner_x, inner_y, inner_w, inner_h));
    }
    let bh = bar_height_px.min(inner_h);
    let bar = RectPx::new(inner_x, inner_y, inner_w, bh);
    let content = RectPx::new(
        inner_x,
        inner_y.saturating_add(bh as i32),
        inner_w,
        inner_h.saturating_sub(bh),
    );
    (Some(bar), content)
}

/// `Frameless` 土台上に重ねて描く標準ウィンドウ外枠＋タイトルバーウィジェットです。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowFrame<'a> {
    title: &'a str,
    style: WindowFrameStyle,
    buttons: CaptionButtonMask,
    show_icon: bool,
    double_click_maximize: bool,
    keep_in_fullscreen: bool,
    auto_hide_close_corner: bool,
}

impl<'a> WindowFrame<'a> {
    /// 既定（`OsDefault` スタイル）で `WindowFrame` を構築します。
    pub const fn new(title: &'a str) -> Self {
        Self {
            title,
            style: WindowFrameStyle::OsDefault,
            buttons: CaptionButtonMask::ALL,
            show_icon: true,
            double_click_maximize: true,
            keep_in_fullscreen: false,
            auto_hide_close_corner: false,
        }
    }

    pub const fn style(mut self, style: WindowFrameStyle) -> Self {
        self.style = style;
        self
    }

    pub const fn buttons(mut self, mask: CaptionButtonMask) -> Self {
        self.buttons = mask;
        self
    }

    pub const fn show_icon(mut self, show: bool) -> Self {
        self.show_icon = show;
        self
    }

    pub const fn double_click_maximize(mut self, enabled: bool) -> Self {
        self.double_click_maximize = enabled;
        self
    }

    pub const fn keep_in_fullscreen(mut self, keep: bool) -> Self {
        self.keep_in_fullscreen = keep;
        self
    }

    pub const fn auto_hide_close_corner(mut self, enable: bool) -> Self {
        self.auto_hide_close_corner = enable;
        self
    }

    /// ウィンドウ枠と本文領域をレイアウト・描画します。
    pub fn show<C: UiCmd, R>(
        self,
        ui: &mut Ui<C>,
        build_body: impl FnOnce(&mut Ui<C>) -> R,
    ) -> WindowFrameResponse<R> {
        self.show_with_header(ui, |_| {}, build_body)
    }

    /// タイトルバー中央スロットと本文領域を指定して描画します。
    pub fn show_with_header<C: UiCmd, R>(
        self,
        ui: &mut Ui<C>,
        build_header: impl FnOnce(&mut Ui<C>),
        build_body: impl FnOnce(&mut Ui<C>) -> R,
    ) -> WindowFrameResponse<R> {
        let outer = ui.avail_rect();
        let state = ui.window_state();
        let effective_style = resolve_effective_frame_style(
            self.style,
            ui.window_chrome_mode(),
            state,
            ui.pal_backend_kind(),
            self.keep_in_fullscreen,
        );
        let Some(eff) = effective_style else {
            let inner = ui.scope_rect(outer, true, build_body);
            return WindowFrameResponse {
                outer_rect_px: outer,
                title_bar_rect_px: None,
                content_rect_px: outer,
                effective_style: None,
                buttons: None,
                inner,
            };
        };

        let draw_border = state == WindowState::Normal;
        let border_px = if draw_border {
            ui.scale_px(1).max(1) as u32
        } else {
            0
        };
        let (bar_h_logical, btn_w_logical, show_icon) = match eff {
            WindowFrameStyle::Minimal => (0, 28, false),
            WindowFrameStyle::DotrsSlim => (24, 36, false),
            WindowFrameStyle::Windows | WindowFrameStyle::OsDefault => (30, 46, self.show_icon),
        };
        let bar_h_px = if bar_h_logical > 0 {
            ui.scale_px(bar_h_logical).max(16) as u32
        } else {
            0
        };
        let (bar_rect_opt, content_rect) = compute_frame_rects(outer, border_px, bar_h_px);

        let buttons = bar_rect_opt.map(|bar_rect| {
            TitleBar::new(FRAME_KEY, self.title)
                .height(bar_h_logical)
                .button_width(btn_w_logical)
                .show_icon(show_icon)
                .buttons(self.buttons)
                .double_click_maximize(self.double_click_maximize)
                .show_at_rect(ui, bar_rect, build_header)
                .buttons
        });

        let inner = ui.scope_rect(content_rect, true, build_body);

        let mut corner_buttons = None;
        if eff == WindowFrameStyle::Minimal && self.auto_hide_close_corner {
            let c_sz = ui.scale_px(24).max(16) as u32;
            let corner_rect = RectPx::new(
                content_rect
                    .right()
                    .saturating_sub(i64::from(c_sz))
                    .clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                content_rect.y,
                c_sz.min(content_rect.width),
                c_sz.min(content_rect.height),
            );
            let hovered = ui.pointer_pos_px().is_some_and(|(px, py)| {
                crate::ui::types::rect_contains_point(
                    corner_rect,
                    crate::color::PointPx::new(px, py),
                )
            });
            if hovered {
                let cid = resolve_control_id(ui.scope_salt, CLOSE_CORNER_KEY);
                ui.with_overlay_rect(corner_rect, |ov| {
                    let resp = CaptionButtons::new(cid)
                        .mask(CaptionButtonMask::CLOSE)
                        .button_width(24)
                        .height(24)
                        .show_at_rect(ov, corner_rect);
                    corner_buttons = Some(resp);
                });
            } else {
                let cid = resolve_control_id(ui.scope_salt, CLOSE_CORNER_KEY);
                let _ = ui.control_at_rect(cid, corner_rect, Sense::HOVER, true, |_, _| {});
            }
        }

        if border_px > 0 && !outer.is_empty() {
            let theme = *ui.theme();
            let b_color = if ui.is_window_focused() {
                theme.accent
            } else {
                theme.border
            };
            ui.paint(|p| {
                p.border_rect(outer, border_px, b_color);
            });
        }

        WindowFrameResponse {
            outer_rect_px: outer,
            title_bar_rect_px: bar_rect_opt,
            content_rect_px: content_rect,
            effective_style: Some(eff),
            buttons: buttons.or(corner_buttons),
            inner,
        }
    }
}
