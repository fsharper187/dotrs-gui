//! PAL 入力・ウィンドウイベント定義（純整数・FPU ゼロ）。

use alloc::string::String;
use alloc::vec::Vec;

use crate::types::PalWindowId;
use crate::window_ext::WindowState;

/// 修飾キーのビットフラグです。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct KeyMod(pub u8);

impl KeyMod {
    pub const NONE: Self = Self(0);
    pub const SHIFT: Self = Self(1 << 0);
    pub const CTRL: Self = Self(1 << 1);
    pub const ALT: Self = Self(1 << 2);
    pub const SUPER: Self = Self(1 << 3);

    /// 指定フラグをすべて含む場合に `true` を返します。
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }
}

/// マウスボタン識別子です。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    X1,
    X2,
}

/// OS 非依存の論理キーコードです。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyCode {
    Escape,
    Enter,
    Tab,
    Backspace,
    Delete,
    Insert,
    Space,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    Minus,
    Equal,
    BracketLeft,
    BracketRight,
    Backslash,
    Semicolon,
    Quote,
    Backquote,
    Comma,
    Period,
    Slash,
    ShiftLeft,
    ShiftRight,
    CtrlLeft,
    CtrlRight,
    AltLeft,
    AltRight,
    SuperLeft,
    SuperRight,
    Numpad0,
    Numpad1,
    Numpad2,
    Numpad3,
    Numpad4,
    Numpad5,
    Numpad6,
    Numpad7,
    Numpad8,
    Numpad9,
    NumpadAdd,
    NumpadSubtract,
    NumpadMultiply,
    NumpadDivide,
    NumpadDecimal,
    NumpadEnter,
    PrintScreen,
    Pause,
    CapsLock,
    NumLock,
    ScrollLock,
    Unknown(u16),
}

/// PAL から上位層へ配信されるイベントです。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PalEvent {
    CloseRequested {
        window: PalWindowId,
    },
    Resized {
        window: PalWindowId,
        width_px: u32,
        height_px: u32,
    },
    Moved {
        window: PalWindowId,
        x_px: i32,
        y_px: i32,
    },
    DpiChanged {
        window: PalWindowId,
        dpi_scale_q8_8: u16,
        suggested_x: i32,
        suggested_y: i32,
        suggested_w: u32,
        suggested_h: u32,
    },
    Focused {
        window: PalWindowId,
        focused: bool,
    },
    RedrawRequested {
        window: PalWindowId,
    },
    KeyDown {
        window: PalWindowId,
        key: KeyCode,
        modifiers: KeyMod,
        repeat: bool,
    },
    KeyUp {
        window: PalWindowId,
        key: KeyCode,
        modifiers: KeyMod,
    },
    TextInput {
        window: PalWindowId,
        ch: char,
    },
    MouseMove {
        window: PalWindowId,
        x_px: i32,
        y_px: i32,
        modifiers: KeyMod,
    },
    MouseDown {
        window: PalWindowId,
        button: MouseButton,
        x_px: i32,
        y_px: i32,
        modifiers: KeyMod,
    },
    MouseUp {
        window: PalWindowId,
        button: MouseButton,
        x_px: i32,
        y_px: i32,
        modifiers: KeyMod,
    },
    MouseWheel {
        window: PalWindowId,
        delta_x_q8: i32,
        delta_y_q8: i32,
        modifiers: KeyMod,
    },
    WindowStateChanged {
        window: PalWindowId,
        state: WindowState,
    },
    FilesDropped {
        window: PalWindowId,
        paths: Vec<String>,
        x_px: i32,
        y_px: i32,
    },
    ImePreedit {
        window: PalWindowId,
        text: String,
        target_byte_range: Option<(u32, u32)>,
        cursor_byte: u32,
    },
}
