//! PAL 共通のウィンドウ・矩形・サーフェス・バックエンド型（純整数・FPU ゼロ）。

use crate::window_ext::{WindowChromeMode, WindowState};

/// 100%（96 DPI）を表す Q8.8 固定小数点スケール値です。
pub const DPI_SCALE_100_Q8_8: u16 = 256;

/// 世代番号付きウィンドウ識別子です。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct PalWindowId {
    pub index: u32,
    pub generation: u32,
}

impl PalWindowId {
    /// スロット番号と世代番号から識別子を構成します。
    pub const fn from_parts(index: u32, generation: u32) -> Self {
        Self { index, generation }
    }
}

/// ウィンドウ種別です。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WindowKind {
    MainWindow,
    ToolWindow { owner: PalWindowId },
}

/// ウィンドウ生成時の初期表示状態です。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WindowVisibility {
    Visible,
    Hidden,
}

/// ウィンドウ生成記述子です。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowDescriptor<'a> {
    pub title: &'a str,
    pub x_px: Option<i32>,
    pub y_px: Option<i32>,
    pub width_px: u32,
    pub height_px: u32,
    pub resizable: bool,
    pub kind: WindowKind,
    pub visibility: WindowVisibility,
    pub chrome_mode: WindowChromeMode,
    pub center_on_screen: bool,
    pub min_size_px: Option<(u32, u32)>,
    pub max_size_px: Option<(u32, u32)>,
    pub always_on_top: bool,
    pub initial_state: WindowState,
    pub resize_border_px: u32,
}

impl<'a> WindowDescriptor<'a> {
    /// 既定設定（表示・リサイズ可・`Frameless`・メインウィンドウ・位置自動）で記述子を構築します。
    pub const fn new(title: &'a str, width_px: u32, height_px: u32) -> Self {
        Self {
            title,
            x_px: None,
            y_px: None,
            width_px,
            height_px,
            resizable: true,
            kind: WindowKind::MainWindow,
            visibility: WindowVisibility::Visible,
            chrome_mode: WindowChromeMode::Frameless,
            center_on_screen: false,
            min_size_px: None,
            max_size_px: None,
            always_on_top: false,
            initial_state: WindowState::Normal,
            resize_border_px: 6,
        }
    }

    /// 初期位置（物理ピクセル座標）を指定します。
    pub const fn with_position(self, x_px: i32, y_px: i32) -> Self {
        Self {
            x_px: Some(x_px),
            y_px: Some(y_px),
            ..self
        }
    }

    /// リサイズ可否を指定します。
    pub const fn with_resizable(self, resizable: bool) -> Self {
        Self { resizable, ..self }
    }

    /// ウィンドウ種別を指定します。
    pub const fn with_kind(self, kind: WindowKind) -> Self {
        Self { kind, ..self }
    }

    /// 初期表示状態を指定します。
    pub const fn with_visibility(self, visibility: WindowVisibility) -> Self {
        Self { visibility, ..self }
    }

    /// 外枠クロームモードを指定します。
    pub const fn with_chrome_mode(self, chrome_mode: WindowChromeMode) -> Self {
        Self {
            chrome_mode,
            ..self
        }
    }

    /// 初期表示時にモニター作業領域の中央へ配置するかを指定します。
    pub const fn with_center_on_screen(self, center_on_screen: bool) -> Self {
        Self {
            center_on_screen,
            ..self
        }
    }

    /// 最小クライアントサイズ（物理ピクセル）を指定します。
    pub const fn with_min_size(self, min_w_px: u32, min_h_px: u32) -> Self {
        Self {
            min_size_px: Some((min_w_px, min_h_px)),
            ..self
        }
    }

    /// 最大クライアントサイズ（物理ピクセル）を指定します。
    pub const fn with_max_size(self, max_w_px: u32, max_h_px: u32) -> Self {
        Self {
            max_size_px: Some((max_w_px, max_h_px)),
            ..self
        }
    }

    /// 最前面固定（TopMost）を指定します。
    pub const fn with_always_on_top(self, always_on_top: bool) -> Self {
        Self {
            always_on_top,
            ..self
        }
    }

    /// 初期ウィンドウ状態を指定します。
    pub const fn with_initial_state(self, initial_state: WindowState) -> Self {
        Self {
            initial_state,
            ..self
        }
    }

    /// `Frameless` かつリサイズ可能時の外周ヒット幅（論理 px）を指定します。
    pub const fn with_resize_border_px(self, resize_border_px: u32) -> Self {
        Self {
            resize_border_px,
            ..self
        }
    }
}

/// クライアント領域の物理サイズと DPI スケールです。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct WindowSizePx {
    pub width_px: u32,
    pub height_px: u32,
    pub dpi_scale_q8_8: u16,
}

/// 転送対象の Dirty 矩形（物理ピクセル座標）です。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct DirtyRectPx {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl DirtyRectPx {
    /// 矩形を構築します。
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// 幅または高さが `0` であれば `true` を返します。
    pub const fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// 指定境界 `0..max_w` × `0..max_h` にクリップし、空矩形なら `None` を返します。
    pub const fn clip_to(&self, max_w: u32, max_h: u32) -> Option<DirtyRectPx> {
        if self.is_empty() || self.x >= max_w || self.y >= max_h {
            return None;
        }
        let end_x = self.x.saturating_add(self.width);
        let end_y = self.y.saturating_add(self.height);
        let clamped_x = if end_x < max_w { end_x } else { max_w };
        let clamped_y = if end_y < max_h { end_y } else { max_h };
        let width = clamped_x.saturating_sub(self.x);
        let height = clamped_y.saturating_sub(self.y);
        if width == 0 || height == 0 {
            None
        } else {
            Some(DirtyRectPx {
                x: self.x,
                y: self.y,
                width,
                height,
            })
        }
    }
}

/// 外部 GPU 層（`dotrs-gpu`）へ受け渡す不透明サーフェストークンです。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RawSurfaceToken {
    Win32 {
        hinstance: usize,
        hwnd: usize,
    },
    Xcb {
        connection: usize,
        window: u32,
    },
    Wayland {
        display: usize,
        surface: usize,
    },
    Headless,
    BareMetal {
        display_id: u32,
        framebuffer_token: u64,
    },
}

/// 標準マウスカーソル形状です。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum CursorIcon {
    #[default]
    Arrow,
    IBeam,
    Crosshair,
    Hand,
    ResizeNS,
    ResizeEW,
    ResizeNWSE,
    ResizeNESW,
    NotAllowed,
    Hidden,
}

/// 現在稼働中の PAL バックエンド種別です。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PalBackendKind {
    Win32,
    Wayland,
    Xcb,
    Headless,
    UefiGop,
    BareMetal,
}

/// PAL バックエンド選択方針です。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PalBackendPreference {
    Auto,
    Wayland,
    Xcb,
    Headless,
}

/// PAL 初期化オプションです。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PalCreateOptions<'a> {
    pub preference: PalBackendPreference,
    pub wayland_soname_override: Option<&'a str>,
    pub xcb_soname_override: Option<&'a str>,
}

impl<'a> PalCreateOptions<'a> {
    /// 指定された選択方針で既定オプションを構築します。
    pub const fn new(preference: PalBackendPreference) -> Self {
        Self {
            preference,
            wayland_soname_override: None,
            xcb_soname_override: None,
        }
    }

    /// Wayland 動的ライブラリの SONAME またはパスを上書きします。
    pub const fn with_wayland_soname(mut self, soname: &'a str) -> Self {
        self.wayland_soname_override = Some(soname);
        self
    }

    /// XCB 動的ライブラリの SONAME またはパスを上書きします。
    pub const fn with_xcb_soname(mut self, soname: &'a str) -> Self {
        self.xcb_soname_override = Some(soname);
        self
    }
}
