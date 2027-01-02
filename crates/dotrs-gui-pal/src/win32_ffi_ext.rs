//! Win32 `v1.1.0` 追加動的ロードテーブル（`user32` / `shell32` / `imm32`）および拡張キー変換。

use core::ffi::c_void;

use crate::event::KeyCode;
use crate::win32_ffi::{self as ffi, Point, Rect, SystemDll};

pub(crate) const WS_OVERLAPPED: u32 = 0x0000_0000;
pub(crate) const WS_MINIMIZEBOX: u32 = 0x0002_0000;
pub(crate) const GWL_STYLE: i32 = -16;
pub(crate) const SWP_NOSIZE: u32 = 0x0001;
pub(crate) const SWP_NOMOVE: u32 = 0x0002;
pub(crate) const SWP_FRAMECHANGED: u32 = 0x0020;
pub(crate) const HWND_TOPMOST: isize = -1;
pub(crate) const HWND_NOTOPMOST: isize = -2;
pub(crate) const SW_SHOWNORMAL: i32 = 1;
pub(crate) const SW_SHOWMINIMIZED: i32 = 2;
pub(crate) const SW_SHOWMAXIMIZED: i32 = 3;
pub(crate) const SW_RESTORE: i32 = 9;
pub(crate) const MONITOR_DEFAULTTONEAREST: u32 = 2;
pub(crate) const GA_ROOT: u32 = 2;
pub(crate) const WM_NCCALCSIZE: u32 = 0x0083;
pub(crate) const WM_NCHITTEST: u32 = 0x0084;
pub(crate) const WM_GETMINMAXINFO: u32 = 0x0024;
pub(crate) const WM_NCLBUTTONDOWN: u32 = 0x00A1;
pub(crate) const WM_SETICON: u32 = 0x0080;
pub(crate) const WM_DROPFILES: u32 = 0x0233;
pub(crate) const WM_IME_STARTCOMPOSITION: u32 = 0x010D;
pub(crate) const WM_IME_ENDCOMPOSITION: u32 = 0x010E;
pub(crate) const WM_IME_COMPOSITION: u32 = 0x010F;
pub(crate) const WM_IME_NOTIFY: u32 = 0x0282;
pub(crate) const ICON_SMALL: usize = 0;
pub(crate) const ICON_BIG: usize = 1;
pub(crate) const HTCLIENT: isize = 1;
pub(crate) const HTCAPTION: isize = 2;
pub(crate) const HTLEFT: isize = 10;
pub(crate) const HTRIGHT: isize = 11;
pub(crate) const HTTOP: isize = 12;
pub(crate) const HTTOPLEFT: isize = 13;
pub(crate) const HTTOPRIGHT: isize = 14;
pub(crate) const HTBOTTOM: isize = 15;
pub(crate) const HTBOTTOMLEFT: isize = 16;
pub(crate) const HTBOTTOMRIGHT: isize = 17;
pub(crate) const VK_PROCESSKEY: usize = 0xE5;
pub(crate) const GCS_COMPATTR: u32 = 0x0010;
pub(crate) const GCS_COMPSTR: u32 = 0x0008;
pub(crate) const GCS_CURSORPOS: u32 = 0x0080;
pub(crate) const GCS_RESULTSTR: u32 = 0x0800;
pub(crate) const ATTR_TARGET_CONVERTED: u8 = 0x01;
pub(crate) const ATTR_TARGET_NOTCONVERTED: u8 = 0x03;
pub(crate) const MAPVK_VSC_TO_VK_EX: u32 = 3;

#[repr(C)]
#[allow(non_snake_case)]
#[derive(Clone, Copy)]
pub(crate) struct MonitorInfo {
    pub(crate) cbSize: u32,
    pub(crate) rcMonitor: Rect,
    pub(crate) rcWork: Rect,
    pub(crate) dwFlags: u32,
}

impl MonitorInfo {
    pub(crate) const fn zeroed() -> Self {
        Self {
            cbSize: core::mem::size_of::<Self>() as u32,
            rcMonitor: Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            rcWork: Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            dwFlags: 0,
        }
    }
}

#[repr(C)]
#[allow(non_snake_case)]
pub(crate) struct NcCalcSizeParams {
    pub(crate) rgrc: [Rect; 3],
    pub(crate) lppos: *mut c_void,
}

#[repr(C)]
#[allow(non_snake_case)]
pub(crate) struct MinMaxInfo {
    pub(crate) ptReserved: Point,
    pub(crate) ptMaxSize: Point,
    pub(crate) ptMaxPosition: Point,
    pub(crate) ptMinTrackSize: Point,
    pub(crate) ptMaxTrackSize: Point,
}

pub(crate) type PfnGetWindowRect = unsafe extern "system" fn(*mut c_void, *mut Rect) -> i32;
pub(crate) type PfnClientToScreen = unsafe extern "system" fn(*mut c_void, *mut Point) -> i32;
pub(crate) type PfnScreenToClient = unsafe extern "system" fn(*mut c_void, *mut Point) -> i32;
pub(crate) type PfnWindowFromPoint = unsafe extern "system" fn(Point) -> *mut c_void;
pub(crate) type PfnGetAncestor = unsafe extern "system" fn(*mut c_void, u32) -> *mut c_void;
pub(crate) type PfnIsFlag = unsafe extern "system" fn(*mut c_void) -> i32;
pub(crate) type PfnSetWindowTextW = unsafe extern "system" fn(*mut c_void, *const u16) -> i32;
pub(crate) type PfnSendMessageW =
    unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize;
pub(crate) type PfnMonitorFromWindow = unsafe extern "system" fn(*mut c_void, u32) -> *mut c_void;
pub(crate) type PfnGetMonitorInfoW =
    unsafe extern "system" fn(*mut c_void, *mut MonitorInfo) -> i32;
pub(crate) type PfnMapVirtualKeyW = unsafe extern "system" fn(u32, u32) -> u32;
pub(crate) type PfnCreateIconFromResourceEx =
    unsafe extern "system" fn(*const u8, u32, i32, u32, i32, i32, u32) -> *mut c_void;
pub(crate) type PfnDestroyIcon = unsafe extern "system" fn(*mut c_void) -> i32;
pub(crate) type PfnDragAcceptFiles = unsafe extern "system" fn(*mut c_void, i32);
pub(crate) type PfnDragQueryFileW =
    unsafe extern "system" fn(*mut c_void, u32, *mut u16, u32) -> u32;
pub(crate) type PfnDragQueryPoint = unsafe extern "system" fn(*mut c_void, *mut Point) -> i32;
pub(crate) type PfnDragFinish = unsafe extern "system" fn(*mut c_void);
pub(crate) type PfnImmGetCompositionStringW =
    unsafe extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> i32;

pub(crate) struct User32Ext {
    _dll: SystemDll,
    pub(crate) show_window: Option<ffi::PfnShowWindow>,
    pub(crate) get_window_rect: Option<PfnGetWindowRect>,
    pub(crate) client_to_screen: Option<PfnClientToScreen>,
    pub(crate) screen_to_client: Option<PfnScreenToClient>,
    pub(crate) window_from_point: Option<PfnWindowFromPoint>,
    pub(crate) get_ancestor: Option<PfnGetAncestor>,
    pub(crate) is_zoomed: Option<PfnIsFlag>,
    pub(crate) is_window_visible: Option<PfnIsFlag>,
    pub(crate) set_window_text_w: Option<PfnSetWindowTextW>,
    pub(crate) send_message_w: Option<PfnSendMessageW>,
    pub(crate) monitor_from_window: Option<PfnMonitorFromWindow>,
    pub(crate) get_monitor_info_w: Option<PfnGetMonitorInfoW>,
    pub(crate) map_virtual_key_w: Option<PfnMapVirtualKeyW>,
    pub(crate) create_icon_from_resource_ex: Option<PfnCreateIconFromResourceEx>,
    pub(crate) destroy_icon: Option<PfnDestroyIcon>,
}

pub(crate) struct Shell32Fns {
    _dll: SystemDll,
    pub(crate) drag_accept_files: PfnDragAcceptFiles,
    pub(crate) drag_query_file_w: PfnDragQueryFileW,
    pub(crate) drag_query_point: PfnDragQueryPoint,
    pub(crate) drag_finish: PfnDragFinish,
}

pub(crate) struct Imm32Ext {
    _dll: SystemDll,
    pub(crate) get_context: ffi::PfnImmGetContext,
    pub(crate) release_context: ffi::PfnImmReleaseContext,
    pub(crate) get_composition_string_w: PfnImmGetCompositionStringW,
}

pub(crate) struct Win32ApisExt {
    pub(crate) user32: Option<User32Ext>,
    pub(crate) shell32: Option<Shell32Fns>,
    pub(crate) imm32: Option<Imm32Ext>,
}

impl Win32ApisExt {
    pub(crate) fn load() -> Self {
        let user32 = SystemDll::load_system32("user32.dll")
            .ok()
            .map(|d| User32Ext {
                show_window: d.sym_opt(b"ShowWindow\0"),
                get_window_rect: d.sym_opt(b"GetWindowRect\0"),
                client_to_screen: d.sym_opt(b"ClientToScreen\0"),
                screen_to_client: d.sym_opt(b"ScreenToClient\0"),
                window_from_point: d.sym_opt(b"WindowFromPoint\0"),
                get_ancestor: d.sym_opt(b"GetAncestor\0"),
                is_zoomed: d.sym_opt(b"IsZoomed\0"),
                is_window_visible: d.sym_opt(b"IsWindowVisible\0"),
                set_window_text_w: d.sym_opt(b"SetWindowTextW\0"),
                send_message_w: d.sym_opt(b"SendMessageW\0"),
                monitor_from_window: d.sym_opt(b"MonitorFromWindow\0"),
                get_monitor_info_w: d.sym_opt(b"GetMonitorInfoW\0"),
                map_virtual_key_w: d.sym_opt(b"MapVirtualKeyW\0"),
                create_icon_from_resource_ex: d.sym_opt(b"CreateIconFromResourceEx\0"),
                destroy_icon: d.sym_opt(b"DestroyIcon\0"),
                _dll: d,
            });
        let shell32 = SystemDll::load_system32("shell32.dll").ok().and_then(|d| {
            Some(Shell32Fns {
                drag_accept_files: d.sym_opt(b"DragAcceptFiles\0")?,
                drag_query_file_w: d.sym_opt(b"DragQueryFileW\0")?,
                drag_query_point: d.sym_opt(b"DragQueryPoint\0")?,
                drag_finish: d.sym_opt(b"DragFinish\0")?,
                _dll: d,
            })
        });
        // 注: IME モードを強制変更する API は絶対にロード・呼び出ししない。
        let imm32 = SystemDll::load_system32("imm32.dll").ok().and_then(|d| {
            Some(Imm32Ext {
                get_context: d.sym_opt(b"ImmGetContext\0")?,
                release_context: d.sym_opt(b"ImmReleaseContext\0")?,
                get_composition_string_w: d.sym_opt(b"ImmGetCompositionStringW\0")?,
                _dll: d,
            })
        });
        Self {
            user32,
            shell32,
            imm32,
        }
    }
}

/// 拡張フラグとスキャンコードを考慮して Win32 仮想キーを `KeyCode` へ変換します。
pub(crate) fn map_vk_ext_to_keycode(
    vk: u16,
    lparam: isize,
    map_vk: Option<PfnMapVirtualKeyW>,
) -> KeyCode {
    let extended = ((lparam as usize) & (1usize << 24)) != 0;
    let scancode = (((lparam as usize) >> 16) & 0xFF) as u32;
    match vk {
        0x10 => match map_vk.map(|f| unsafe { f(scancode, MAPVK_VSC_TO_VK_EX) }) {
            Some(0xA1) => KeyCode::ShiftRight,
            _ => KeyCode::ShiftLeft,
        },
        0x11 => {
            if extended {
                KeyCode::CtrlRight
            } else {
                KeyCode::CtrlLeft
            }
        }
        0x12 => {
            if extended {
                KeyCode::AltRight
            } else {
                KeyCode::AltLeft
            }
        }
        0x0D if extended => KeyCode::NumpadEnter,
        0x13 => KeyCode::Pause,
        0x14 => KeyCode::CapsLock,
        0x2C => KeyCode::PrintScreen,
        0x5B => KeyCode::SuperLeft,
        0x5C => KeyCode::SuperRight,
        0x60 => KeyCode::Numpad0,
        0x61 => KeyCode::Numpad1,
        0x62 => KeyCode::Numpad2,
        0x63 => KeyCode::Numpad3,
        0x64 => KeyCode::Numpad4,
        0x65 => KeyCode::Numpad5,
        0x66 => KeyCode::Numpad6,
        0x67 => KeyCode::Numpad7,
        0x68 => KeyCode::Numpad8,
        0x69 => KeyCode::Numpad9,
        0x6A => KeyCode::NumpadMultiply,
        0x6B => KeyCode::NumpadAdd,
        0x6D => KeyCode::NumpadSubtract,
        0x6E => KeyCode::NumpadDecimal,
        0x6F => KeyCode::NumpadDivide,
        0x90 => KeyCode::NumLock,
        0x91 => KeyCode::ScrollLock,
        0xA0 => KeyCode::ShiftLeft,
        0xA1 => KeyCode::ShiftRight,
        0xA2 => KeyCode::CtrlLeft,
        0xA3 => KeyCode::CtrlRight,
        0xA4 => KeyCode::AltLeft,
        0xA5 => KeyCode::AltRight,
        0xBA => KeyCode::Semicolon,
        0xBB => KeyCode::Equal,
        0xBC => KeyCode::Comma,
        0xBD => KeyCode::Minus,
        0xBE => KeyCode::Period,
        0xBF => KeyCode::Slash,
        0xC0 => KeyCode::Backquote,
        0xDB => KeyCode::BracketLeft,
        0xDC => KeyCode::Backslash,
        0xDD => KeyCode::BracketRight,
        0xDE => KeyCode::Quote,
        other => ffi::map_vk_to_keycode(other),
    }
}
