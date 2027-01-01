//! Win32 向け `CF_UNICODETEXT` クリップボードおよび `imm32.dll` 任意動的ロード IME 実装。

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_void;

use crate::clip_ime::{ImeCursorRectPx, PalClipImeState};
use crate::error::{PalError, PalErrorKind, PalResult};
use crate::types::PalWindowId;
use crate::win32_ffi::{
    CF_UNICODETEXT, CFS_POINT, CompositionForm, GMEM_MOVEABLE, GlobalAlloc, GlobalFree, GlobalLock,
    GlobalUnlock, PfnCloseClipboard, PfnEmptyClipboard, PfnGetClipboardData, PfnImmGetContext,
    PfnImmReleaseContext, PfnImmSetCompositionWindow, PfnOpenClipboard, PfnSetClipboardData, Point,
    Rect, SystemDll,
};

const CFS_EXCLUDE: u32 = 0x0080;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalSize(h_mem: *mut c_void) -> usize;
}

#[repr(C)]
struct CandidateForm {
    dw_index: u32,
    dw_style: u32,
    pt_current_pos: Point,
    rc_area: Rect,
}

type PfnImmSetCandidateWindow = unsafe extern "system" fn(*mut c_void, *const CandidateForm) -> i32;

struct User32Clipboard {
    _dll: SystemDll,
    open_clipboard: PfnOpenClipboard,
    close_clipboard: PfnCloseClipboard,
    empty_clipboard: PfnEmptyClipboard,
    get_clipboard_data: PfnGetClipboardData,
    set_clipboard_data: PfnSetClipboardData,
}

impl User32Clipboard {
    fn load() -> PalResult<Self> {
        let dll = SystemDll::load_system32("user32.dll")?;
        let open_clipboard = dll.sym_req(b"OpenClipboard\0")?;
        let close_clipboard = dll.sym_req(b"CloseClipboard\0")?;
        let empty_clipboard = dll.sym_req(b"EmptyClipboard\0")?;
        let get_clipboard_data = dll.sym_req(b"GetClipboardData\0")?;
        let set_clipboard_data = dll.sym_req(b"SetClipboardData\0")?;
        Ok(Self {
            _dll: dll,
            open_clipboard,
            close_clipboard,
            empty_clipboard,
            get_clipboard_data,
            set_clipboard_data,
        })
    }
}

struct Win32Imm32Dynamic {
    _dll: SystemDll,
    get_context: PfnImmGetContext,
    set_composition_window: PfnImmSetCompositionWindow,
    set_candidate_window: Option<PfnImmSetCandidateWindow>,
    release_context: PfnImmReleaseContext,
}

impl Win32Imm32Dynamic {
    fn try_load() -> Option<Self> {
        let dll = SystemDll::load_system32("imm32.dll").ok()?;
        let get_context = dll.sym_opt(b"ImmGetContext\0")?;
        let set_composition_window = dll.sym_opt(b"ImmSetCompositionWindow\0")?;
        let set_candidate_window = dll.sym_opt(b"ImmSetCandidateWindow\0");
        let release_context = dll.sym_opt(b"ImmReleaseContext\0")?;
        Some(Self {
            _dll: dll,
            get_context,
            set_composition_window,
            set_candidate_window,
            release_context,
        })
    }
}

struct ClipboardOpenGuard {
    close_clipboard: PfnCloseClipboard,
}

impl Drop for ClipboardOpenGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.close_clipboard)();
        }
    }
}

struct GlobalLockGuard {
    h_mem: *mut c_void,
    ptr: *mut c_void,
}

impl GlobalLockGuard {
    fn lock(h_mem: *mut c_void) -> Option<Self> {
        let ptr = unsafe { GlobalLock(h_mem) };
        if ptr.is_null() {
            None
        } else {
            Some(Self { h_mem, ptr })
        }
    }

    const fn ptr(&self) -> *mut c_void {
        self.ptr
    }
}

impl Drop for GlobalLockGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = GlobalUnlock(self.h_mem);
        }
    }
}

/// Win32 クリップボード（`user32.dll` 動的解決）と IME（`imm32.dll` 任意動的解決）の保持器。
pub(crate) struct Win32ClipIme {
    user32: Option<User32Clipboard>,
    user32_attempted: bool,
    imm32: Option<Win32Imm32Dynamic>,
    imm32_attempted: bool,
    window_hwnds: Vec<(PalWindowId, usize)>,
}

impl Win32ClipIme {
    /// 遅延ロード状態で初期化します（失敗しません）。
    pub(crate) const fn new() -> Self {
        Self {
            user32: None,
            user32_attempted: false,
            imm32: None,
            imm32_attempted: false,
            window_hwnds: Vec::new(),
        }
    }

    /// ウィンドウ識別子に対応する `HWND` を記録します。
    pub(crate) fn record_window_hwnd(&mut self, window: PalWindowId, hwnd: usize) {
        if let Some((_, stored)) = self.window_hwnds.iter_mut().find(|(id, _)| *id == window) {
            *stored = hwnd;
        } else {
            self.window_hwnds.push((window, hwnd));
        }
    }

    /// 破棄済みウィンドウの `HWND` 記録を除去します。
    pub(crate) fn retain_alive<F>(&mut self, mut is_alive: F)
    where
        F: FnMut(PalWindowId) -> bool,
    {
        self.window_hwnds.retain(|(id, _)| is_alive(*id));
    }

    /// クリップボード所有権用の有効な `HWND` を返します（未作成時は `0`）。
    pub(crate) fn owner_hwnd(&self) -> usize {
        self.window_hwnds.first().map_or(0, |(_, hwnd)| *hwnd)
    }

    fn ensure_user32(&mut self) -> PalResult<&User32Clipboard> {
        if !self.user32_attempted {
            self.user32_attempted = true;
            self.user32 = User32Clipboard::load().ok();
        }
        self.user32.as_ref().ok_or_else(|| {
            PalError::from_static(
                PalErrorKind::LoaderNotFound,
                "user32.dll のクリップボード API をロードできませんでした",
            )
        })
    }

    fn ensure_imm32(&mut self) -> Option<&Win32Imm32Dynamic> {
        if !self.imm32_attempted {
            self.imm32_attempted = true;
            self.imm32 = Win32Imm32Dynamic::try_load();
        }
        self.imm32.as_ref()
    }

    /// UTF-8 文字列を改行変換なしで `CF_UNICODETEXT`（UTF-16LE + NUL）へ書き込みます。
    pub(crate) fn try_write_utf8(&mut self, hwnd: usize, text: &str) -> PalResult<()> {
        let user32 = self.ensure_user32()?;
        let mut utf16: Vec<u16> = text.encode_utf16().collect();
        utf16.push(0);
        let byte_len = utf16.len().checked_mul(2).ok_or_else(|| {
            PalError::from_static(
                PalErrorKind::OutOfBounds,
                "クリップボード書き込みバイト長が桁あふれしました",
            )
        })?;

        let hmem = unsafe { GlobalAlloc(GMEM_MOVEABLE, byte_len) };
        if hmem.is_null() {
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "GlobalAlloc に失敗しました",
            ));
        }

        let Some(lock) = GlobalLockGuard::lock(hmem) else {
            unsafe {
                let _ = GlobalFree(hmem);
            }
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "GlobalLock に失敗しました",
            ));
        };
        unsafe {
            core::ptr::copy_nonoverlapping(
                utf16.as_ptr().cast::<u8>(),
                lock.ptr().cast::<u8>(),
                byte_len,
            );
        }
        drop(lock);

        if unsafe { (user32.open_clipboard)(hwnd as *mut c_void) } == 0 {
            unsafe {
                let _ = GlobalFree(hmem);
            }
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "OpenClipboard に失敗しました",
            ));
        }
        let _open_guard = ClipboardOpenGuard {
            close_clipboard: user32.close_clipboard,
        };

        if unsafe { (user32.empty_clipboard)() } == 0 {
            unsafe {
                let _ = GlobalFree(hmem);
            }
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "EmptyClipboard に失敗しました",
            ));
        }

        let placed = unsafe { (user32.set_clipboard_data)(CF_UNICODETEXT, hmem) };
        if placed.is_null() {
            unsafe {
                let _ = GlobalFree(hmem);
            }
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "SetClipboardData に失敗しました",
            ));
        }
        // 成功時はメモリ所有権が OS に移転するため GlobalFree を呼ばない。
        Ok(())
    }

    /// `CF_UNICODETEXT` から UTF-8 文字列を安全に読み取ります（不正サロゲートは置換）。
    pub(crate) fn try_read_utf8(&mut self, hwnd: usize) -> PalResult<Option<String>> {
        let user32 = self.ensure_user32()?;
        if unsafe { (user32.open_clipboard)(hwnd as *mut c_void) } == 0 {
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "OpenClipboard に失敗しました",
            ));
        }
        let _open_guard = ClipboardOpenGuard {
            close_clipboard: user32.close_clipboard,
        };

        let hdata = unsafe { (user32.get_clipboard_data)(CF_UNICODETEXT) };
        if hdata.is_null() {
            return Ok(None);
        }
        let raw_size = unsafe { GlobalSize(hdata) };
        if raw_size == 0 {
            return Ok(None);
        }
        let bounded_bytes = raw_size.min(PalClipImeState::MAX_CLIPBOARD_BYTES);
        let max_u16_units = bounded_bytes / 2;
        if max_u16_units == 0 {
            return Ok(None);
        }

        let Some(lock) = GlobalLockGuard::lock(hdata) else {
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "GlobalLock に失敗しました",
            ));
        };
        let base = lock.ptr().cast::<u8>();
        let mut units = Vec::new();
        for idx in 0..max_u16_units {
            let Some(offset) = idx.checked_mul(2) else {
                break;
            };
            let pair = unsafe { core::ptr::read_unaligned(base.add(offset).cast::<[u8; 2]>()) };
            let unit = u16::from_le_bytes(pair);
            if unit == 0 {
                break;
            }
            units.push(unit);
        }
        drop(lock);

        let decoded: String = char::decode_utf16(units)
            .map(|r| match r {
                Ok(ch) => ch,
                Err(_) => '\u{FFFD}',
            })
            .collect();
        Ok(Some(decoded))
    }

    /// `imm32.dll` が利用可能な場合のみ IME 変換窓・候補窓の位置を更新します。
    pub(crate) fn set_ime_cursor_rect(
        &mut self,
        hwnd: usize,
        rect: ImeCursorRectPx,
    ) -> PalResult<()> {
        if hwnd == 0 {
            return Ok(());
        }
        let Some(imm) = self.ensure_imm32() else {
            return Ok(());
        };
        let hwnd_ptr = hwnd as *mut c_void;
        let himc = unsafe { (imm.get_context)(hwnd_ptr) };
        if himc.is_null() {
            return Ok(());
        }

        let w = rect.width_px.max(1).min(i32::MAX as u32) as i32;
        let h = rect.height_px.max(1).min(i32::MAX as u32) as i32;
        let right = rect.x_px.saturating_add(w);
        let bottom = rect.y_px.saturating_add(h);

        let comp = CompositionForm {
            dwStyle: CFS_POINT,
            ptCurrentPos: Point {
                x: rect.x_px,
                y: rect.y_px,
            },
            rcArea: Rect {
                left: rect.x_px,
                top: rect.y_px,
                right,
                bottom,
            },
        };
        unsafe {
            let _ = (imm.set_composition_window)(himc, &comp);
            if let Some(set_cand) = imm.set_candidate_window {
                let cand = CandidateForm {
                    dw_index: 0,
                    dw_style: CFS_EXCLUDE,
                    pt_current_pos: Point {
                        x: rect.x_px,
                        y: bottom,
                    },
                    rc_area: Rect {
                        left: rect.x_px,
                        top: rect.y_px,
                        right,
                        bottom,
                    },
                };
                let _ = set_cand(himc, &cand);
            }
            let _ = (imm.release_context)(hwnd_ptr, himc);
        }
        Ok(())
    }
}
