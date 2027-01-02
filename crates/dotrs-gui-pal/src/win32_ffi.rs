//! Windows 向け `kernel32.dll` のみの動的ロード基盤（禁止 DLL 静的リンク 0 件）。

use alloc::vec::Vec;
use core::ffi::c_void;

use crate::bare_metal::validate_bgra_buffer;
use crate::error::{PalError, PalErrorKind, PalResult};
use crate::event::KeyCode;
use crate::types::{CursorIcon, DPI_SCALE_100_Q8_8, DirtyRectPx};

pub(crate) const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
pub(crate) const GMEM_MOVEABLE: u32 = 0x0002;
pub(crate) const CF_UNICODETEXT: u32 = 13;
pub(crate) const CS_HREDRAW: u32 = 0x0002;
pub(crate) const CS_VREDRAW: u32 = 0x0001;
pub(crate) const CS_OWNDC: u32 = 0x0020;
pub(crate) const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
pub(crate) const WS_THICKFRAME: u32 = 0x0004_0000;
pub(crate) const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
pub(crate) const WS_VISIBLE: u32 = 0x1000_0000;
pub(crate) const WS_POPUP: u32 = 0x8000_0000;
pub(crate) const WS_CAPTION: u32 = 0x00C0_0000;
pub(crate) const WS_SYSMENU: u32 = 0x0008_0000;
pub(crate) const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
pub(crate) const CW_USEDEFAULT: i32 = -2_147_483_648;
pub(crate) const GWLP_USERDATA: i32 = -21;
pub(crate) const PM_REMOVE: u32 = 0x0001;
pub(crate) const QS_ALLINPUT: u32 = 0x04FF;
pub(crate) const SWP_NOZORDER: u32 = 0x0004;
pub(crate) const SWP_NOACTIVATE: u32 = 0x0010;
pub(crate) const SRCCOPY: u32 = 0x00CC_0020;
pub(crate) const DIB_RGB_COLORS: u32 = 0;
pub(crate) const CFS_POINT: u32 = 0x0002;
pub(crate) const DPI_AWARE_PER_MONITOR_V2: isize = -4;
pub(crate) const WM_MOVE: u32 = 0x0003;
pub(crate) const WM_SIZE: u32 = 0x0005;
pub(crate) const WM_SETFOCUS: u32 = 0x0007;
pub(crate) const WM_KILLFOCUS: u32 = 0x0008;
pub(crate) const WM_PAINT: u32 = 0x000F;
pub(crate) const WM_CLOSE: u32 = 0x0010;
pub(crate) const WM_SETCURSOR: u32 = 0x0020;
pub(crate) const WM_KEYDOWN: u32 = 0x0100;
pub(crate) const WM_KEYUP: u32 = 0x0101;
pub(crate) const WM_CHAR: u32 = 0x0102;
pub(crate) const WM_SYSKEYDOWN: u32 = 0x0104;
pub(crate) const WM_SYSKEYUP: u32 = 0x0105;
pub(crate) const WM_MOUSEMOVE: u32 = 0x0200;
pub(crate) const WM_LBUTTONDOWN: u32 = 0x0201;
pub(crate) const WM_LBUTTONUP: u32 = 0x0202;
pub(crate) const WM_RBUTTONDOWN: u32 = 0x0204;
pub(crate) const WM_RBUTTONUP: u32 = 0x0205;
pub(crate) const WM_MBUTTONDOWN: u32 = 0x0207;
pub(crate) const WM_MBUTTONUP: u32 = 0x0208;
pub(crate) const WM_MOUSEWHEEL: u32 = 0x020A;
pub(crate) const WM_XBUTTONDOWN: u32 = 0x020B;
pub(crate) const WM_XBUTTONUP: u32 = 0x020C;
pub(crate) const WM_MOUSEHWHEEL: u32 = 0x020E;
pub(crate) const WM_DPICHANGED: u32 = 0x02E0;

#[link(name = "kernel32")]
unsafe extern "system" {
    pub(crate) fn LoadLibraryExW(
        lp_lib_file_name: *const u16,
        h_file: *mut c_void,
        dw_flags: u32,
    ) -> *mut c_void;
    pub(crate) fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *mut c_void;
    pub(crate) fn FreeLibrary(h_lib_module: *mut c_void) -> i32;
    pub(crate) fn GetModuleHandleW(lp_module_name: *const u16) -> *mut c_void;
    pub(crate) fn GetLastError() -> u32;
    pub(crate) fn GlobalAlloc(u_flags: u32, dw_bytes: usize) -> *mut c_void;
    pub(crate) fn GlobalLock(h_mem: *mut c_void) -> *mut c_void;
    pub(crate) fn GlobalUnlock(h_mem: *mut c_void) -> i32;
    pub(crate) fn GlobalFree(h_mem: *mut c_void) -> *mut c_void;
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Point {
    pub(crate) x: i32,
    pub(crate) y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Rect {
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) right: i32,
    pub(crate) bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Msg {
    pub(crate) hwnd: *mut c_void,
    pub(crate) message: u32,
    pub(crate) wparam: usize,
    pub(crate) lparam: isize,
    pub(crate) time: u32,
    pub(crate) pt: Point,
}

impl Msg {
    pub(crate) const fn zeroed() -> Self {
        Self {
            hwnd: core::ptr::null_mut(),
            message: 0,
            wparam: 0,
            lparam: 0,
            time: 0,
            pt: Point { x: 0, y: 0 },
        }
    }
}

#[repr(C)]
#[allow(non_snake_case)]
pub(crate) struct WndClassExW {
    pub(crate) cbSize: u32,
    pub(crate) style: u32,
    pub(crate) lpfnWndProc: PfnWndProc,
    pub(crate) cbClsExtra: i32,
    pub(crate) cbWndExtra: i32,
    pub(crate) hInstance: *mut c_void,
    pub(crate) hIcon: *mut c_void,
    pub(crate) hCursor: *mut c_void,
    pub(crate) hbrBackground: *mut c_void,
    pub(crate) lpszMenuName: *const u16,
    pub(crate) lpszClassName: *const u16,
    pub(crate) hIconSm: *mut c_void,
}

#[repr(C)]
#[allow(non_snake_case)]
pub(crate) struct BitmapInfoHeader {
    pub(crate) biSize: u32,
    pub(crate) biWidth: i32,
    pub(crate) biHeight: i32,
    pub(crate) biPlanes: u16,
    pub(crate) biBitCount: u16,
    pub(crate) biCompression: u32,
    pub(crate) biSizeImage: u32,
    pub(crate) biXPelsPerMeter: i32,
    pub(crate) biYPelsPerMeter: i32,
    pub(crate) biClrUsed: u32,
    pub(crate) biClrImportant: u32,
}

#[repr(C)]
#[allow(non_snake_case)]
pub(crate) struct BitmapInfo {
    pub(crate) bmiHeader: BitmapInfoHeader,
    pub(crate) bmiColors: [u32; 1],
}

#[repr(C)]
#[allow(non_snake_case)]
pub(crate) struct CompositionForm {
    pub(crate) dwStyle: u32,
    pub(crate) ptCurrentPos: Point,
    pub(crate) rcArea: Rect,
}

pub(crate) type PfnWndProc = unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize;
pub(crate) type PfnRegisterClassExW = unsafe extern "system" fn(*const WndClassExW) -> u16;
pub(crate) type PfnUnregisterClassW = unsafe extern "system" fn(*const u16, *mut c_void) -> i32;
pub(crate) type PfnCreateWindowExW = unsafe extern "system" fn(
    u32,
    *const u16,
    *const u16,
    u32,
    i32,
    i32,
    i32,
    i32,
    *mut c_void,
    *mut c_void,
    *mut c_void,
    *mut c_void,
) -> *mut c_void;
pub(crate) type PfnDestroyWindow = unsafe extern "system" fn(*mut c_void) -> i32;
pub(crate) type PfnDefWindowProcW =
    unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize;
pub(crate) type PfnShowWindow = unsafe extern "system" fn(*mut c_void, i32) -> i32;
pub(crate) type PfnSetWindowPos =
    unsafe extern "system" fn(*mut c_void, *mut c_void, i32, i32, i32, i32, u32) -> i32;
pub(crate) type PfnGetClientRect = unsafe extern "system" fn(*mut c_void, *mut Rect) -> i32;
pub(crate) type PfnAdjustWindowRectEx = unsafe extern "system" fn(*mut Rect, u32, i32, u32) -> i32;
pub(crate) type PfnPeekMessageW =
    unsafe extern "system" fn(*mut Msg, *mut c_void, u32, u32, u32) -> i32;
pub(crate) type PfnTranslateMessage = unsafe extern "system" fn(*const Msg) -> i32;
pub(crate) type PfnDispatchMessageW = unsafe extern "system" fn(*const Msg) -> isize;
pub(crate) type PfnMsgWaitForMultipleObjectsEx =
    unsafe extern "system" fn(u32, *const *mut c_void, u32, u32, u32) -> u32;
pub(crate) type PfnGetDC = unsafe extern "system" fn(*mut c_void) -> *mut c_void;
pub(crate) type PfnReleaseDC = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
pub(crate) type PfnSetWindowLongPtrW = unsafe extern "system" fn(*mut c_void, i32, isize) -> isize;
pub(crate) type PfnGetWindowLongPtrW = unsafe extern "system" fn(*mut c_void, i32) -> isize;
pub(crate) type PfnGetKeyState = unsafe extern "system" fn(i32) -> i16;
pub(crate) type PfnSetCapture = unsafe extern "system" fn(*mut c_void) -> *mut c_void;
pub(crate) type PfnReleaseCapture = unsafe extern "system" fn() -> i32;
pub(crate) type PfnLoadCursorW = unsafe extern "system" fn(*mut c_void, *const u16) -> *mut c_void;
pub(crate) type PfnSetCursor = unsafe extern "system" fn(*mut c_void) -> *mut c_void;
pub(crate) type PfnOpenClipboard = unsafe extern "system" fn(*mut c_void) -> i32;
pub(crate) type PfnCloseClipboard = unsafe extern "system" fn() -> i32;
pub(crate) type PfnEmptyClipboard = unsafe extern "system" fn() -> i32;
pub(crate) type PfnGetClipboardData = unsafe extern "system" fn(u32) -> *mut c_void;
pub(crate) type PfnSetClipboardData = unsafe extern "system" fn(u32, *mut c_void) -> *mut c_void;
pub(crate) type PfnValidateRect = unsafe extern "system" fn(*mut c_void, *const Rect) -> i32;
pub(crate) type PfnSetProcessDpiAwarenessContext = unsafe extern "system" fn(isize) -> i32;
pub(crate) type PfnGetDpiForWindow = unsafe extern "system" fn(*mut c_void) -> u32;
pub(crate) type PfnAdjustWindowRectExForDpi =
    unsafe extern "system" fn(*mut Rect, u32, i32, u32, u32) -> i32;

pub(crate) type PfnStretchDIBits = unsafe extern "system" fn(
    *mut c_void,
    i32,
    i32,
    i32,
    i32,
    i32,
    i32,
    i32,
    i32,
    *const c_void,
    *const BitmapInfo,
    u32,
    u32,
) -> i32;

pub(crate) type PfnImmGetContext = unsafe extern "system" fn(*mut c_void) -> *mut c_void;
pub(crate) type PfnImmSetCompositionWindow =
    unsafe extern "system" fn(*mut c_void, *const CompositionForm) -> i32;
pub(crate) type PfnImmReleaseContext = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;

/// `LoadLibraryExW` で System32 から安全に動的ロードされた DLL の RAII ラッパーです。
pub(crate) struct SystemDll {
    handle: *mut c_void,
}

unsafe impl Send for SystemDll {}
unsafe impl Sync for SystemDll {}

impl SystemDll {
    pub(crate) fn load_system32(dll_name: &str) -> PalResult<Self> {
        let wide = to_wide_nul(dll_name);
        let handle = unsafe {
            LoadLibraryExW(
                wide.as_ptr(),
                core::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if handle.is_null() {
            let err = unsafe { GetLastError() } as i32;
            return Err(PalError::from_static(
                PalErrorKind::LoaderNotFound,
                "System32 DLL ロードに失敗しました",
            )
            .with_code(err));
        }
        Ok(Self { handle })
    }

    pub(crate) fn sym_opt<T>(&self, name_with_nul: &[u8]) -> Option<T> {
        if name_with_nul.is_empty() || name_with_nul.last() != Some(&0) {
            return None;
        }
        let ptr = unsafe { GetProcAddress(self.handle, name_with_nul.as_ptr()) };
        if ptr.is_null() {
            return None;
        }
        // SAFETY: 呼び出し元がシンボル名に一致する正確な関数ポインタ型 T を指定する。
        Some(unsafe { core::mem::transmute_copy::<*mut c_void, T>(&ptr) })
    }

    pub(crate) fn sym_req<T>(&self, name_with_nul: &[u8]) -> PalResult<T> {
        self.sym_opt(name_with_nul).ok_or_else(|| {
            PalError::from_static(
                PalErrorKind::SymbolNotFound,
                "必須 Win32 シンボルを解決できませんでした",
            )
        })
    }
}

impl Drop for SystemDll {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                let _ = FreeLibrary(self.handle);
            }
            self.handle = core::ptr::null_mut();
        }
    }
}

pub(crate) struct User32Fns {
    pub(crate) _dll: SystemDll,
    pub(crate) register_class_ex_w: PfnRegisterClassExW,
    pub(crate) unregister_class_w: PfnUnregisterClassW,
    pub(crate) create_window_ex_w: PfnCreateWindowExW,
    pub(crate) destroy_window: PfnDestroyWindow,
    pub(crate) def_window_proc_w: PfnDefWindowProcW,
    pub(crate) _show_window: PfnShowWindow,
    pub(crate) set_window_pos: PfnSetWindowPos,
    pub(crate) get_client_rect: PfnGetClientRect,
    pub(crate) adjust_window_rect_ex: PfnAdjustWindowRectEx,
    pub(crate) peek_message_w: PfnPeekMessageW,
    pub(crate) translate_message: PfnTranslateMessage,
    pub(crate) dispatch_message_w: PfnDispatchMessageW,
    pub(crate) msg_wait_for_multiple_objects_ex: PfnMsgWaitForMultipleObjectsEx,
    pub(crate) get_dc: PfnGetDC,
    pub(crate) release_dc: PfnReleaseDC,
    pub(crate) set_window_long_ptr_w: PfnSetWindowLongPtrW,
    pub(crate) get_window_long_ptr_w: PfnGetWindowLongPtrW,
    pub(crate) get_key_state: PfnGetKeyState,
    pub(crate) set_capture: PfnSetCapture,
    pub(crate) release_capture: PfnReleaseCapture,
    pub(crate) load_cursor_w: PfnLoadCursorW,
    pub(crate) set_cursor: PfnSetCursor,
    pub(crate) open_clipboard: PfnOpenClipboard,
    pub(crate) close_clipboard: PfnCloseClipboard,
    pub(crate) empty_clipboard: PfnEmptyClipboard,
    pub(crate) get_clipboard_data: PfnGetClipboardData,
    pub(crate) set_clipboard_data: PfnSetClipboardData,
    pub(crate) validate_rect: Option<PfnValidateRect>,
    pub(crate) set_process_dpi_awareness_context: Option<PfnSetProcessDpiAwarenessContext>,
    pub(crate) get_dpi_for_window: Option<PfnGetDpiForWindow>,
    pub(crate) adjust_window_rect_ex_for_dpi: Option<PfnAdjustWindowRectExForDpi>,
}

pub(crate) struct Gdi32Fns {
    pub(crate) _dll: SystemDll,
    pub(crate) stretch_di_bits: PfnStretchDIBits,
}

pub(crate) struct Imm32Fns {
    pub(crate) _dll: SystemDll,
    pub(crate) get_context: PfnImmGetContext,
    pub(crate) set_composition_window: PfnImmSetCompositionWindow,
    pub(crate) release_context: PfnImmReleaseContext,
}

pub(crate) struct Win32Apis {
    pub(crate) user32: User32Fns,
    pub(crate) gdi32: Gdi32Fns,
    pub(crate) imm32: Option<Imm32Fns>,
}

impl Win32Apis {
    pub(crate) fn load() -> PalResult<Self> {
        let u = SystemDll::load_system32("user32.dll")?;
        let user32 = User32Fns {
            register_class_ex_w: u.sym_req(b"RegisterClassExW\0")?,
            unregister_class_w: u.sym_req(b"UnregisterClassW\0")?,
            create_window_ex_w: u.sym_req(b"CreateWindowExW\0")?,
            destroy_window: u.sym_req(b"DestroyWindow\0")?,
            def_window_proc_w: u.sym_req(b"DefWindowProcW\0")?,
            _show_window: u.sym_req(b"ShowWindow\0")?,
            set_window_pos: u.sym_req(b"SetWindowPos\0")?,
            get_client_rect: u.sym_req(b"GetClientRect\0")?,
            adjust_window_rect_ex: u.sym_req(b"AdjustWindowRectEx\0")?,
            peek_message_w: u.sym_req(b"PeekMessageW\0")?,
            translate_message: u.sym_req(b"TranslateMessage\0")?,
            dispatch_message_w: u.sym_req(b"DispatchMessageW\0")?,
            msg_wait_for_multiple_objects_ex: u.sym_req(b"MsgWaitForMultipleObjectsEx\0")?,
            get_dc: u.sym_req(b"GetDC\0")?,
            release_dc: u.sym_req(b"ReleaseDC\0")?,
            set_window_long_ptr_w: u.sym_req(b"SetWindowLongPtrW\0")?,
            get_window_long_ptr_w: u.sym_req(b"GetWindowLongPtrW\0")?,
            get_key_state: u.sym_req(b"GetKeyState\0")?,
            set_capture: u.sym_req(b"SetCapture\0")?,
            release_capture: u.sym_req(b"ReleaseCapture\0")?,
            load_cursor_w: u.sym_req(b"LoadCursorW\0")?,
            set_cursor: u.sym_req(b"SetCursor\0")?,
            open_clipboard: u.sym_req(b"OpenClipboard\0")?,
            close_clipboard: u.sym_req(b"CloseClipboard\0")?,
            empty_clipboard: u.sym_req(b"EmptyClipboard\0")?,
            get_clipboard_data: u.sym_req(b"GetClipboardData\0")?,
            set_clipboard_data: u.sym_req(b"SetClipboardData\0")?,
            validate_rect: u.sym_opt(b"ValidateRect\0"),
            set_process_dpi_awareness_context: u.sym_opt(b"SetProcessDpiAwarenessContext\0"),
            get_dpi_for_window: u.sym_opt(b"GetDpiForWindow\0"),
            adjust_window_rect_ex_for_dpi: u.sym_opt(b"AdjustWindowRectExForDpi\0"),
            _dll: u,
        };

        let g = SystemDll::load_system32("gdi32.dll")?;
        let gdi32 = Gdi32Fns {
            stretch_di_bits: g.sym_req(b"StretchDIBits\0")?,
            _dll: g,
        };

        let imm32 = SystemDll::load_system32("imm32.dll").ok().and_then(|dll| {
            let get_context = dll.sym_opt(b"ImmGetContext\0")?;
            let set_composition_window = dll.sym_opt(b"ImmSetCompositionWindow\0")?;
            let release_context = dll.sym_opt(b"ImmReleaseContext\0")?;
            Some(Imm32Fns {
                _dll: dll,
                get_context,
                set_composition_window,
                release_context,
            })
        });

        Ok(Self {
            user32,
            gdi32,
            imm32,
        })
    }
}

pub(crate) fn to_wide_nul(s: &str) -> Vec<u16> {
    let mut out: Vec<u16> = s.encode_utf16().collect();
    out.push(0);
    out
}

pub(crate) const fn unpack_signed_xy(lparam: isize) -> (i32, i32) {
    let x = (lparam as usize & 0xFFFF) as u16 as i16 as i32;
    let y = ((lparam as usize >> 16) & 0xFFFF) as u16 as i16 as i32;
    (x, y)
}

pub(crate) const fn dpi_to_q8_8(dpi: u32) -> u16 {
    if dpi == 0 {
        return DPI_SCALE_100_Q8_8;
    }
    let scaled = dpi.saturating_mul(256).saturating_add(48) / 96;
    if scaled > u16::MAX as u32 {
        u16::MAX
    } else if scaled == 0 {
        DPI_SCALE_100_Q8_8
    } else {
        scaled as u16
    }
}

pub(crate) fn map_vk_to_keycode(vk: u16) -> KeyCode {
    const DIGITS: [KeyCode; 10] = [
        KeyCode::Digit0,
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ];
    const LETTERS: [KeyCode; 26] = [
        KeyCode::A,
        KeyCode::B,
        KeyCode::C,
        KeyCode::D,
        KeyCode::E,
        KeyCode::F,
        KeyCode::G,
        KeyCode::H,
        KeyCode::I,
        KeyCode::J,
        KeyCode::K,
        KeyCode::L,
        KeyCode::M,
        KeyCode::N,
        KeyCode::O,
        KeyCode::P,
        KeyCode::Q,
        KeyCode::R,
        KeyCode::S,
        KeyCode::T,
        KeyCode::U,
        KeyCode::V,
        KeyCode::W,
        KeyCode::X,
        KeyCode::Y,
        KeyCode::Z,
    ];
    const FKEYS: [KeyCode; 12] = [
        KeyCode::F1,
        KeyCode::F2,
        KeyCode::F3,
        KeyCode::F4,
        KeyCode::F5,
        KeyCode::F6,
        KeyCode::F7,
        KeyCode::F8,
        KeyCode::F9,
        KeyCode::F10,
        KeyCode::F11,
        KeyCode::F12,
    ];
    match vk {
        0x08 => KeyCode::Backspace,
        0x09 => KeyCode::Tab,
        0x0D => KeyCode::Enter,
        0x1B => KeyCode::Escape,
        0x20 => KeyCode::Space,
        0x21 => KeyCode::PageUp,
        0x22 => KeyCode::PageDown,
        0x23 => KeyCode::End,
        0x24 => KeyCode::Home,
        0x25 => KeyCode::Left,
        0x26 => KeyCode::Up,
        0x27 => KeyCode::Right,
        0x28 => KeyCode::Down,
        0x2D => KeyCode::Insert,
        0x2E => KeyCode::Delete,
        0x30..=0x39 => DIGITS
            .get((vk - 0x30) as usize)
            .copied()
            .unwrap_or(KeyCode::Unknown(vk)),
        0x41..=0x5A => LETTERS
            .get((vk - 0x41) as usize)
            .copied()
            .unwrap_or(KeyCode::Unknown(vk)),
        0x70..=0x7B => FKEYS
            .get((vk - 0x70) as usize)
            .copied()
            .unwrap_or(KeyCode::Unknown(vk)),
        other => KeyCode::Unknown(other),
    }
}

pub(crate) const fn cursor_resource_id(icon: CursorIcon) -> usize {
    match icon {
        CursorIcon::Arrow => 32512,
        CursorIcon::IBeam => 32513,
        CursorIcon::Crosshair => 32515,
        CursorIcon::ResizeNWSE => 32642,
        CursorIcon::ResizeNESW => 32643,
        CursorIcon::ResizeEW => 32644,
        CursorIcon::ResizeNS => 32645,
        CursorIcon::NotAllowed => 32648,
        CursorIcon::Hand => 32649,
        CursorIcon::Hidden => 0,
    }
}

pub(crate) fn clipboard_read_text(user32: &User32Fns) -> PalResult<Option<alloc::string::String>> {
    if unsafe { (user32.open_clipboard)(core::ptr::null_mut()) } == 0 {
        return Ok(None);
    }
    let mut out = None;
    let handle = unsafe { (user32.get_clipboard_data)(CF_UNICODETEXT) };
    if !handle.is_null() {
        let ptr = unsafe { GlobalLock(handle) } as *const u16;
        if !ptr.is_null() {
            let mut units = Vec::new();
            let mut idx = 0usize;
            loop {
                let ch = unsafe { *ptr.add(idx) };
                if ch == 0 {
                    break;
                }
                units.push(ch);
                idx = idx.saturating_add(1);
            }
            unsafe {
                let _ = GlobalUnlock(handle);
            }
            out = Some(alloc::string::String::from_utf16_lossy(&units));
        }
    }
    unsafe {
        let _ = (user32.close_clipboard)();
    }
    Ok(out)
}

pub(crate) fn clipboard_write_text(user32: &User32Fns, text: &str) -> PalResult<()> {
    if unsafe { (user32.open_clipboard)(core::ptr::null_mut()) } == 0 {
        return Err(PalError::from_static(
            PalErrorKind::OsError,
            "OpenClipboard に失敗しました",
        ));
    }
    let wide = to_wide_nul(text);
    let Some(bytes) = wide.len().checked_mul(2) else {
        unsafe {
            let _ = (user32.close_clipboard)();
        }
        return Err(PalError::from_static(
            PalErrorKind::OutOfBounds,
            "クリップボード長が桁あふれしました",
        ));
    };
    let hmem = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) };
    if hmem.is_null() {
        unsafe {
            let _ = (user32.close_clipboard)();
        }
        return Err(PalError::from_static(
            PalErrorKind::OsError,
            "GlobalAlloc に失敗しました",
        ));
    }
    let dst = unsafe { GlobalLock(hmem) } as *mut u16;
    if dst.is_null() {
        unsafe {
            let _ = GlobalFree(hmem);
            let _ = (user32.close_clipboard)();
        }
        return Err(PalError::from_static(
            PalErrorKind::OsError,
            "GlobalLock に失敗しました",
        ));
    }
    unsafe {
        core::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
        let _ = GlobalUnlock(hmem);
        let _ = (user32.empty_clipboard)();
        let res = (user32.set_clipboard_data)(CF_UNICODETEXT, hmem);
        if res.is_null() {
            let _ = GlobalFree(hmem);
            let _ = (user32.close_clipboard)();
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "SetClipboardData に失敗しました",
            ));
        }
        let _ = (user32.close_clipboard)();
    }
    Ok(())
}

struct DcGuard {
    release_dc: PfnReleaseDC,
    hwnd: *mut c_void,
    hdc: *mut c_void,
}

impl Drop for DcGuard {
    fn drop(&mut self) {
        if !self.hdc.is_null() {
            unsafe {
                let _ = (self.release_dc)(self.hwnd, self.hdc);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn present_dib_rects(
    apis: &Win32Apis,
    hwnd: *mut c_void,
    clip_w: u32,
    clip_h: u32,
    full_bgra8: &[u8],
    full_width_px: u32,
    full_height_px: u32,
    stride_bytes: u32,
    dirty_rects: &[DirtyRectPx],
) -> PalResult<()> {
    let stride = validate_bgra_buffer(full_bgra8, full_width_px, full_height_px, stride_bytes)?;
    if clip_w == 0 || clip_h == 0 || dirty_rects.is_empty() {
        return Ok(());
    }
    let hdc = unsafe { (apis.user32.get_dc)(hwnd) };
    if hdc.is_null() {
        let err = unsafe { GetLastError() } as i32;
        return Err(
            PalError::from_static(PalErrorKind::OsError, "GetDC に失敗しました").with_code(err),
        );
    }
    let _dc = DcGuard {
        release_dc: apis.user32.release_dc,
        hwnd,
        hdc,
    };
    let bi_width = (stride_bytes / 4).min(i32::MAX as u32) as i32;
    for rect in dirty_rects {
        let Some(clipped) = rect.clip_to(clip_w, clip_h) else {
            continue;
        };
        let start = (clipped.y as usize).checked_mul(stride).ok_or_else(|| {
            PalError::from_static(PalErrorKind::OutOfBounds, "DIB 先頭位置が桁あふれしました")
        })?;
        let span = (clipped.height as usize)
            .checked_mul(stride)
            .ok_or_else(|| {
                PalError::from_static(PalErrorKind::OutOfBounds, "DIB 長さが桁あふれしました")
            })?;
        let end = start.checked_add(span).ok_or_else(|| {
            PalError::from_static(PalErrorKind::OutOfBounds, "DIB 終端が桁あふれしました")
        })?;
        let Some(band) = full_bgra8.get(start..end) else {
            return Err(PalError::from_static(
                PalErrorKind::OutOfBounds,
                "DIB 転送範囲がバッファ外です",
            ));
        };
        let bmi = BitmapInfo {
            bmiHeader: BitmapInfoHeader {
                biSize: core::mem::size_of::<BitmapInfoHeader>() as u32,
                biWidth: bi_width,
                biHeight: -(clipped.height.min(i32::MAX as u32) as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [0],
        };
        unsafe {
            let _ = (apis.gdi32.stretch_di_bits)(
                hdc,
                clipped.x as i32,
                clipped.y as i32,
                clipped.width as i32,
                clipped.height as i32,
                clipped.x as i32,
                0,
                clipped.width as i32,
                clipped.height as i32,
                band.as_ptr() as *const c_void,
                &bmi,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }
    Ok(())
}

pub(crate) fn ime_set_cursor_rect(
    apis: &Win32Apis,
    hwnd: *mut c_void,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
) {
    let Some(imm) = apis.imm32.as_ref() else {
        return;
    };
    let himc = unsafe { (imm.get_context)(hwnd) };
    if himc.is_null() {
        return;
    }
    let form = CompositionForm {
        dwStyle: CFS_POINT,
        ptCurrentPos: Point { x, y },
        rcArea: Rect {
            left: x,
            top: y,
            right: x.saturating_add(w.min(i32::MAX as u32) as i32),
            bottom: y.saturating_add(h.min(i32::MAX as u32) as i32),
        },
    };
    unsafe {
        let _ = (imm.set_composition_window)(himc, &form);
        let _ = (imm.release_context)(hwnd, himc);
    }
}
