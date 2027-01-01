//! 背景塗り・角丸・枠線・パディング・子要素クリップを備えた基本コンテナパネル。

use crate::color::{ColorBgra8, RectPx};
use crate::ui::context::Ui;
use crate::ui::types::{BorderSpec, SizeSpec, UiCmd};

/// `Panel::show` が返す配置矩形情報と子クロージャの戻り値。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelResponse<R> {
    pub rect_px: RectPx,
    pub inner_rect_px: RectPx,
    pub inner: R,
}

/// 背景塗り・角丸・枠線・内側パディング・クリップを提供する標準コンテナ。
///
/// 子クロージャより先に背景を描画することで、不透明背景時の背面オクルージョンカリングを有効化する。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Panel {
    size: SizeSpec,
    fill_override: Option<Option<ColorBgra8>>,
    border_override: Option<Option<(u16, ColorBgra8)>>,
    corner_radius_override: Option<u16>,
    pad_x_logical: i32,
    pad_y_logical: i32,
    clip_children: bool,
}

impl Default for Panel {
    fn default() -> Self {
        Self::new()
    }
}

impl Panel {
    /// 既定テーマ配色・パディング 8 論理 px・子クリップ有効でパネルを生成する。
    pub const fn new() -> Self {
        Self {
            size: SizeSpec::Fill,
            fill_override: None,
            border_override: None,
            corner_radius_override: None,
            pad_x_logical: 8,
            pad_y_logical: 8,
            clip_children: true,
        }
    }

    /// 要求サイズを指定する。
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = size;
        self
    }

    /// 背景塗り色を上書きする。
    pub const fn fill(mut self, color: ColorBgra8) -> Self {
        self.fill_override = Some(Some(color));
        self
    }

    /// 背景塗りを無効化する。
    pub const fn no_fill(mut self) -> Self {
        self.fill_override = Some(None);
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

    /// 角丸半径（96 DPI 基準論理 px）を上書きする。
    pub const fn corner_radius(mut self, radius_logical_px: u16) -> Self {
        self.corner_radius_override = Some(radius_logical_px);
        self
    }

    /// 上下左右共通の内側パディング（論理 px）を設定する。
    pub const fn padding(mut self, padding_logical_px: i32) -> Self {
        self.pad_x_logical = padding_logical_px;
        self.pad_y_logical = padding_logical_px;
        self
    }

    /// 水平・垂直それぞれの内側パディング（論理 px）を設定する。
    pub const fn padding_xy(mut self, pad_x: i32, pad_y: i32) -> Self {
        self.pad_x_logical = pad_x;
        self.pad_y_logical = pad_y;
        self
    }

    /// 子要素を内側矩形でクリップするかを設定する。
    pub const fn clip_children(mut self, clip: bool) -> Self {
        self.clip_children = clip;
        self
    }

    /// パネルを配置し、背景描画後に内側領域で `add_contents` を実行する。
    pub fn show<C: UiCmd, R, F: FnOnce(&mut Ui<C>) -> R>(
        self,
        ui: &mut Ui<C>,
        add_contents: F,
    ) -> PanelResponse<R> {
        let rect_px = ui.allocate_space(self.size);
        let theme = *ui.theme();

        let fill_color = match self.fill_override {
            None => theme.panel_bg,
            Some(None) => ColorBgra8::TRANSPARENT,
            Some(Some(color)) => color,
        };

        let border_spec = match self.border_override {
            None => {
                let bw = ui
                    .scale_px(theme.border_width_logical as i32)
                    .clamp(1, u16::MAX as i32) as u16;
                BorderSpec::px(bw, theme.border)
            }
            Some(None) => BorderSpec::NONE,
            Some(Some((thickness_px, color))) => BorderSpec::px(thickness_px, color),
        };

        let radius_logical = self
            .corner_radius_override
            .unwrap_or(theme.corner_radius_logical);
        let radius_px = if radius_logical == 0 {
            0
        } else {
            ui.scale_px(radius_logical as i32).clamp(0, u16::MAX as i32) as u16
        };

        // 子要素より先に背景を発行し、不透明時のオクルージョンカリングを有効化する。
        ui.paint(|painter| {
            if radius_px > 0 {
                painter.rounded_rect(rect_px, radius_px, fill_color, border_spec);
            } else {
                if !fill_color.is_transparent() {
                    painter.fill_rect(rect_px, fill_color);
                }
                if border_spec.width_px > 0 && !border_spec.color.is_transparent() {
                    painter.border_rect(rect_px, border_spec.width_px as u32, border_spec.color);
                }
            }
        });

        let pad_x_px = ui.scale_px(self.pad_x_logical.max(0)).max(0) as u32;
        let pad_y_px = ui.scale_px(self.pad_y_logical.max(0)).max(0) as u32;
        let inner_rect_px = RectPx::new(
            rect_px
                .x
                .saturating_add(pad_x_px.min(rect_px.width / 2) as i32),
            rect_px
                .y
                .saturating_add(pad_y_px.min(rect_px.height / 2) as i32),
            rect_px.width.saturating_sub(pad_x_px.saturating_mul(2)),
            rect_px.height.saturating_sub(pad_y_px.saturating_mul(2)),
        );

        let inner = ui.scope_rect(inner_rect_px, self.clip_children, add_contents);

        PanelResponse {
            rect_px,
            inner_rect_px,
            inner,
        }
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 既定設定の `Panel` を配置して子要素を構築するショートハンド。
    pub fn panel<R, F: FnOnce(&mut Ui<C>) -> R>(&mut self, add_contents: F) -> PanelResponse<R> {
        Panel::new().show(self, add_contents)
    }
}
