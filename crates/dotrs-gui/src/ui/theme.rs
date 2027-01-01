use crate::color::ColorBgra8;

/// 標準テーマ種別（実行時に動的切替可能）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThemeKind {
    #[default]
    Dark,
    Light,
}

impl ThemeKind {
    /// `Dark` と `Light` を反転させた種別を返します。
    pub const fn toggled(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }
}

/// Premultiplied `ColorBgra8` と 96 DPI 基準論理整数寸法のみで定義された標準テーマ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub kind: ThemeKind,
    pub window_bg: ColorBgra8,
    pub panel_bg: ColorBgra8,
    pub surface: ColorBgra8,
    pub surface_hover: ColorBgra8,
    pub surface_active: ColorBgra8,
    pub surface_disabled: ColorBgra8,
    pub accent: ColorBgra8,
    pub accent_hover: ColorBgra8,
    pub accent_pressed: ColorBgra8,
    pub fg: ColorBgra8,
    pub fg_muted: ColorBgra8,
    pub fg_disabled: ColorBgra8,
    pub fg_on_accent: ColorBgra8,
    pub border: ColorBgra8,
    pub border_strong: ColorBgra8,
    pub focus_ring: ColorBgra8,
    pub selection_bg: ColorBgra8,
    pub popup_bg: ColorBgra8,
    pub overlay_preview_fill: ColorBgra8,
    pub overlay_preview_border: ColorBgra8,
    pub danger: ColorBgra8,
    pub success: ColorBgra8,
    pub corner_radius_logical: u16,
    pub border_width_logical: u16,
    pub control_height_logical: i32,
    pub splitter_thickness_logical: i32,
    pub scrollbar_thickness_logical: i32,
}

impl Default for Theme {
    fn default() -> Self {
        Self::dark()
    }
}

impl Theme {
    /// 標準ダークテーマを返します。
    pub const fn dark() -> Self {
        Self {
            kind: ThemeKind::Dark,
            window_bg: ColorBgra8::from_rgb(24, 26, 31),
            panel_bg: ColorBgra8::from_rgb(31, 34, 41),
            surface: ColorBgra8::from_rgb(42, 46, 56),
            surface_hover: ColorBgra8::from_rgb(53, 58, 70),
            surface_active: ColorBgra8::from_rgb(64, 71, 86),
            surface_disabled: ColorBgra8::from_rgb(35, 38, 46),
            accent: ColorBgra8::from_rgb(0, 122, 204),
            accent_hover: ColorBgra8::from_rgb(28, 145, 224),
            accent_pressed: ColorBgra8::from_rgb(0, 98, 163),
            fg: ColorBgra8::from_rgb(232, 236, 242),
            fg_muted: ColorBgra8::from_rgb(160, 168, 182),
            fg_disabled: ColorBgra8::from_rgb(104, 110, 122),
            fg_on_accent: ColorBgra8::from_rgb(255, 255, 255),
            border: ColorBgra8::from_rgb(62, 68, 81),
            border_strong: ColorBgra8::from_rgb(92, 100, 118),
            focus_ring: ColorBgra8::from_rgb(79, 173, 255),
            selection_bg: ColorBgra8::from_rgba_straight(38, 132, 220, 110),
            popup_bg: ColorBgra8::from_rgb(37, 41, 50),
            overlay_preview_fill: ColorBgra8::from_rgba_straight(0, 122, 204, 72),
            overlay_preview_border: ColorBgra8::from_rgb(64, 169, 255),
            danger: ColorBgra8::from_rgb(220, 76, 76),
            success: ColorBgra8::from_rgb(64, 180, 116),
            corner_radius_logical: 4,
            border_width_logical: 1,
            control_height_logical: 28,
            splitter_thickness_logical: 4,
            scrollbar_thickness_logical: 12,
        }
    }

    /// 標準ライトテーマを返します。
    pub const fn light() -> Self {
        Self {
            kind: ThemeKind::Light,
            window_bg: ColorBgra8::from_rgb(246, 247, 249),
            panel_bg: ColorBgra8::from_rgb(236, 239, 244),
            surface: ColorBgra8::from_rgb(255, 255, 255),
            surface_hover: ColorBgra8::from_rgb(240, 243, 248),
            surface_active: ColorBgra8::from_rgb(226, 232, 240),
            surface_disabled: ColorBgra8::from_rgb(232, 235, 240),
            accent: ColorBgra8::from_rgb(0, 103, 192),
            accent_hover: ColorBgra8::from_rgb(20, 122, 212),
            accent_pressed: ColorBgra8::from_rgb(0, 82, 156),
            fg: ColorBgra8::from_rgb(24, 28, 34),
            fg_muted: ColorBgra8::from_rgb(92, 100, 114),
            fg_disabled: ColorBgra8::from_rgb(152, 160, 172),
            fg_on_accent: ColorBgra8::from_rgb(255, 255, 255),
            border: ColorBgra8::from_rgb(204, 210, 220),
            border_strong: ColorBgra8::from_rgb(154, 164, 180),
            focus_ring: ColorBgra8::from_rgb(0, 103, 192),
            selection_bg: ColorBgra8::from_rgba_straight(0, 103, 192, 68),
            popup_bg: ColorBgra8::from_rgb(252, 253, 255),
            overlay_preview_fill: ColorBgra8::from_rgba_straight(0, 103, 192, 56),
            overlay_preview_border: ColorBgra8::from_rgb(0, 103, 192),
            danger: ColorBgra8::from_rgb(196, 43, 43),
            success: ColorBgra8::from_rgb(22, 138, 72),
            corner_radius_logical: 4,
            border_width_logical: 1,
            control_height_logical: 28,
            splitter_thickness_logical: 4,
            scrollbar_thickness_logical: 12,
        }
    }

    /// 指定された `ThemeKind` に対応する標準テーマを返します。
    pub const fn from_kind(kind: ThemeKind) -> Self {
        match kind {
            ThemeKind::Dark => Self::dark(),
            ThemeKind::Light => Self::light(),
        }
    }
}
