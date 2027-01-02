//! Linux 動的ロード・匿名共有メモリ・イベント待機・evdev キー変換の共通基盤。

use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::ffi::c_void;

use crate::error::{PalError, PalErrorKind, PalResult};
use crate::event::{KeyCode, KeyMod, MouseButton, PalEvent};
use crate::types::{DirtyRectPx, PalWindowId};

const RTLD_LOCAL: i32 = 0;
const RTLD_NOW: i32 = 2;

const MFD_CLOEXEC: u32 = 0x0001;
const PROT_READ: i32 = 0x0001;
const PROT_WRITE: i32 = 0x0002;
const MAP_SHARED: i32 = 0x0001;
const MAP_FAILED: *mut c_void = usize::MAX as *mut c_void;

const POLLIN: i16 = 0x0001;

const MAX_ENV_LEN: usize = 4096;

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

#[link(name = "c")]
unsafe extern "C" {
    fn dlopen(filename: *const u8, flags: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const u8) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> i32;
    fn getenv(name: *const u8) -> *const u8;
    fn free(ptr: *mut c_void);
    fn memfd_create(name: *const u8, flags: u32) -> i32;
    fn ftruncate(fd: i32, length: i64) -> i32;
    fn mmap(
        addr: *mut c_void,
        len: usize,
        prot: i32,
        flags: i32,
        fd: i32,
        offset: i64,
    ) -> *mut c_void;
    fn munmap(addr: *mut c_void, len: usize) -> i32;
    fn close(fd: i32) -> i32;
    fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
}

/// 動的共有ライブラリ（`.so`）の RAII ラッパーです。
pub(crate) struct SharedLib {
    handle: *mut c_void,
}

// 共有ライブラリハンドルはロード後のシンボル参照と破棄を一元管理する。
unsafe impl Send for SharedLib {}
unsafe impl Sync for SharedLib {}

impl SharedLib {
    /// 指定された SONAME またはパスを `RTLD_NOW | RTLD_LOCAL` で開きます。
    pub(crate) fn try_open(soname: &str) -> PalResult<Self> {
        if soname.is_empty() || soname.as_bytes().contains(&0) {
            return Err(PalError::from_static(
                PalErrorKind::LoaderNotFound,
                "共有ライブラリの指定名が不正です",
            ));
        }
        let mut c_name = Vec::with_capacity(soname.len().saturating_add(1));
        c_name.extend_from_slice(soname.as_bytes());
        c_name.push(0);
        let handle = unsafe { dlopen(c_name.as_ptr(), RTLD_NOW | RTLD_LOCAL) };
        if handle.is_null() {
            return Err(PalError::from_static(
                PalErrorKind::LoaderNotFound,
                "共有ライブラリを読み込めませんでした",
            ));
        }
        Ok(Self { handle })
    }

    /// NUL 終端シンボル名から必須シンボルアドレスを解決します。
    pub(crate) fn try_sym_ptr(&self, symbol_nul: &[u8]) -> PalResult<*mut c_void> {
        let ptr = self.opt_sym_ptr(symbol_nul);
        if ptr.is_null() {
            return Err(PalError::from_static(
                PalErrorKind::SymbolNotFound,
                "必須シンボルが見つかりませんでした",
            ));
        }
        Ok(ptr)
    }

    /// NUL 終端シンボル名から任意シンボルアドレスを解決します（未存在時は NULL）。
    pub(crate) fn opt_sym_ptr(&self, symbol_nul: &[u8]) -> *mut c_void {
        if symbol_nul.is_empty() || symbol_nul.last() != Some(&0) || self.handle.is_null() {
            return core::ptr::null_mut();
        }
        unsafe { dlsym(self.handle, symbol_nul.as_ptr()) }
    }
}

impl Drop for SharedLib {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                let _ = dlclose(self.handle);
            }
            self.handle = core::ptr::null_mut();
        }
    }
}

/// `memfd_create` による匿名共有メモリバッファの RAII ラッパーです。
pub(crate) struct AnonShmBuffer {
    fd: i32,
    ptr: *mut u8,
    size_bytes: usize,
}

impl AnonShmBuffer {
    /// 指定バイト数の読み書き可能な匿名共有メモリ領域を確保します。
    pub(crate) fn try_allocate(size_bytes: usize) -> PalResult<Self> {
        if size_bytes == 0 {
            return Err(PalError::invalid_input(
                "共有メモリサイズは 1 バイト以上である必要があります",
            ));
        }
        let len_i64 = i64::try_from(size_bytes).map_err(|_| {
            PalError::from_static(
                PalErrorKind::OutOfBounds,
                "共有メモリサイズが表現範囲を超えました",
            )
        })?;
        let fd = unsafe { memfd_create(b"dotrs-gui-shm\0".as_ptr(), MFD_CLOEXEC) };
        if fd < 0 {
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "memfd_create に失敗しました",
            ));
        }
        let trunc_rc = unsafe { ftruncate(fd, len_i64) };
        if trunc_rc < 0 {
            close_fd(fd);
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "共有メモリのサイズ確定に失敗しました",
            ));
        }
        let mapped = unsafe {
            mmap(
                core::ptr::null_mut(),
                size_bytes,
                PROT_READ | PROT_WRITE,
                MAP_SHARED,
                fd,
                0,
            )
        };
        if mapped.is_null() || mapped == MAP_FAILED {
            close_fd(fd);
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "共有メモリのマッピングに失敗しました",
            ));
        }
        Ok(Self {
            fd,
            ptr: mapped.cast::<u8>(),
            size_bytes,
        })
    }

    /// 内部ファイルディスクリプタを返します。
    pub(crate) const fn fd(&self) -> i32 {
        self.fd
    }

    /// 指定オフセットへ境界検証付きでバイト列をコピーします。
    pub(crate) fn try_copy_row(&mut self, dst_offset: usize, src: &[u8]) -> PalResult<()> {
        let end = dst_offset.checked_add(src.len()).ok_or_else(|| {
            PalError::from_static(
                PalErrorKind::OutOfBounds,
                "共有メモリ書き込み終端が桁あふれしました",
            )
        })?;
        if end > self.size_bytes {
            return Err(PalError::from_static(
                PalErrorKind::OutOfBounds,
                "共有メモリ書き込み範囲が領域外です",
            ));
        }
        if !src.is_empty() {
            unsafe {
                core::ptr::copy_nonoverlapping(src.as_ptr(), self.ptr.add(dst_offset), src.len());
            }
        }
        Ok(())
    }
}

impl Drop for AnonShmBuffer {
    fn drop(&mut self) {
        if !self.ptr.is_null() && self.size_bytes > 0 {
            unsafe {
                let _ = munmap(self.ptr.cast::<c_void>(), self.size_bytes);
            }
            self.ptr = core::ptr::null_mut();
        }
        if self.fd >= 0 {
            close_fd(self.fd);
            self.fd = -1;
        }
    }
}

/// ファイルディスクリプタを安全に閉じます。
pub(crate) fn close_fd(fd: i32) {
    if fd >= 0 {
        unsafe {
            let _ = close(fd);
        }
    }
}

/// `libc` が割り当てたポインタを解放します。
pub(crate) fn free_c_ptr(ptr: *mut c_void) {
    if !ptr.is_null() {
        unsafe {
            free(ptr);
        }
    }
}

/// NUL 終端環境変数名から非空のバイト列スライスを取得します。
pub(crate) fn getenv_non_empty(name_nul: &[u8]) -> Option<&'static [u8]> {
    if name_nul.is_empty() || name_nul.last() != Some(&0) {
        return None;
    }
    let ptr = unsafe { getenv(name_nul.as_ptr()) };
    if ptr.is_null() {
        return None;
    }
    let mut len = 0usize;
    while len < MAX_ENV_LEN {
        let byte = unsafe { *ptr.add(len) };
        if byte == 0 {
            break;
        }
        len = len.saturating_add(1);
    }
    if len == 0 {
        return None;
    }
    Some(unsafe { core::slice::from_raw_parts(ptr, len) })
}

/// 指定 FD が読み取り可能になるまで最大 `timeout_micros` 待機します。
pub(crate) fn wait_fd_readable(fd: i32, timeout_micros: u64) -> bool {
    if fd < 0 {
        return false;
    }
    let timeout_ms: i32 = if timeout_micros == 0 {
        0
    } else {
        let ms = timeout_micros.saturating_add(999) / 1000;
        let max_ms = i32::MAX as u64;
        if ms > max_ms { i32::MAX } else { ms as i32 }
    };
    let mut pfd = PollFd {
        fd,
        events: POLLIN,
        revents: 0,
    };
    let rc = unsafe { poll(&mut pfd, 1, timeout_ms) };
    rc > 0 && (pfd.revents & POLLIN) != 0
}

/// 文字列から NUL バイトを除外した NUL 終端 C バイト列を生成します。
pub(crate) fn to_c_bytes(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len().saturating_add(1));
    out.extend(s.as_bytes().iter().copied().filter(|&b| b != 0));
    out.push(0);
    out
}

/// Linux 入力ボタンコード（`BTN_LEFT` 等）を `MouseButton` へ変換します。
pub(crate) const fn map_evdev_mouse_button(code: u32) -> Option<MouseButton> {
    match code {
        0x110 => Some(MouseButton::Left),
        0x111 => Some(MouseButton::Right),
        0x112 => Some(MouseButton::Middle),
        0x113 => Some(MouseButton::X1),
        0x114 => Some(MouseButton::X2),
        _ => None,
    }
}

/// クリップ済み Dirty 矩形群を BGRA8 ソースから匿名共有メモリへコピーします。
#[allow(clippy::too_many_arguments)]
pub(crate) fn copy_bgra_dirty_to_shm(
    shm: &mut AnonShmBuffer,
    full_bgra8: &[u8],
    full_w: u32,
    full_h: u32,
    src_stride: usize,
    win_w: u32,
    win_h: u32,
    dirty_rects: &[DirtyRectPx],
) -> PalResult<Vec<DirtyRectPx>> {
    let (clip_w, clip_h) = (win_w.min(full_w), win_h.min(full_h));
    let dst_stride = (win_w as usize)
        .checked_mul(4)
        .ok_or_else(|| PalError::from_static(PalErrorKind::OutOfBounds, "ストライド桁あふれ"))?;
    let mut damaged = Vec::new();
    for rect in dirty_rects {
        let Some(c) = rect.clip_to(clip_w, clip_h) else {
            continue;
        };
        let copy_bytes = (c.width as usize)
            .checked_mul(4)
            .ok_or_else(|| PalError::from_static(PalErrorKind::OutOfBounds, "行長桁あふれ"))?;
        let x_bytes = (c.x as usize)
            .checked_mul(4)
            .ok_or_else(|| PalError::from_static(PalErrorKind::OutOfBounds, "X 桁あふれ"))?;
        for row in 0..c.height {
            let y = c.y.saturating_add(row) as usize;
            let s0 = y
                .checked_mul(src_stride)
                .and_then(|v| v.checked_add(x_bytes))
                .ok_or_else(|| {
                    PalError::from_static(PalErrorKind::OutOfBounds, "ソース位置桁あふれ")
                })?;
            let s1 = s0.checked_add(copy_bytes).ok_or_else(|| {
                PalError::from_static(PalErrorKind::OutOfBounds, "ソース終端桁あふれ")
            })?;
            let d0 = y
                .checked_mul(dst_stride)
                .and_then(|v| v.checked_add(x_bytes))
                .ok_or_else(|| {
                    PalError::from_static(PalErrorKind::OutOfBounds, "転送先桁あふれ")
                })?;
            let Some(src_row) = full_bgra8.get(s0..s1) else {
                return Err(PalError::from_static(
                    PalErrorKind::OutOfBounds,
                    "コピー範囲外",
                ));
            };
            shm.try_copy_row(d0, src_row)?;
        }
        damaged.push(c);
    }
    Ok(damaged)
}

/// `evdev` キーイベント（および押下時の印字可能 ASCII 文字）をキューへ積みます。
pub(crate) fn push_evdev_key_events(
    events: &mut VecDeque<PalEvent>,
    window: PalWindowId,
    evdev: u32,
    is_down: bool,
    modifiers: KeyMod,
) {
    let (key, text_ch) = map_evdev_keycode(evdev, modifiers.contains(KeyMod::SHIFT));
    if is_down {
        events.push_back(PalEvent::KeyDown {
            window,
            key,
            modifiers,
            repeat: false,
        });
        if let Some(ch) = text_ch
            && !modifiers.contains(KeyMod::CTRL)
            && !modifiers.contains(KeyMod::ALT)
        {
            events.push_back(PalEvent::TextInput { window, ch });
        }
    } else {
        events.push_back(PalEvent::KeyUp {
            window,
            key,
            modifiers,
        });
    }
}

/// evdev キーコードが修飾キーに対応するビットフラグを返します。
pub(crate) const fn evdev_modifier_bit(evdev: u32) -> u8 {
    match evdev {
        42 | 54 => KeyMod::SHIFT.0,
        29 | 97 => KeyMod::CTRL.0,
        56 | 100 => KeyMod::ALT.0,
        125 | 126 => KeyMod::SUPER.0,
        _ => 0,
    }
}

const fn pick_char(shift: bool, lo: char, hi: char) -> Option<char> {
    if shift { Some(hi) } else { Some(lo) }
}

/// Linux `evdev` キーコードを `KeyCode` と基本印字可能 ASCII 文字へ変換します。
pub(crate) const fn map_evdev_keycode(evdev: u32, shift: bool) -> (KeyCode, Option<char>) {
    match evdev {
        1 => (KeyCode::Escape, None),
        2 => (KeyCode::Digit1, pick_char(shift, '1', '!')),
        3 => (KeyCode::Digit2, pick_char(shift, '2', '@')),
        4 => (KeyCode::Digit3, pick_char(shift, '3', '#')),
        5 => (KeyCode::Digit4, pick_char(shift, '4', '$')),
        6 => (KeyCode::Digit5, pick_char(shift, '5', '%')),
        7 => (KeyCode::Digit6, pick_char(shift, '6', '^')),
        8 => (KeyCode::Digit7, pick_char(shift, '7', '&')),
        9 => (KeyCode::Digit8, pick_char(shift, '8', '*')),
        10 => (KeyCode::Digit9, pick_char(shift, '9', '(')),
        11 => (KeyCode::Digit0, pick_char(shift, '0', ')')),
        12 => (KeyCode::Minus, pick_char(shift, '-', '_')),
        13 => (KeyCode::Equal, pick_char(shift, '=', '+')),
        14 => (KeyCode::Backspace, None),
        15 => (KeyCode::Tab, None),
        16 => (KeyCode::Q, pick_char(shift, 'q', 'Q')),
        17 => (KeyCode::W, pick_char(shift, 'w', 'W')),
        18 => (KeyCode::E, pick_char(shift, 'e', 'E')),
        19 => (KeyCode::R, pick_char(shift, 'r', 'R')),
        20 => (KeyCode::T, pick_char(shift, 't', 'T')),
        21 => (KeyCode::Y, pick_char(shift, 'y', 'Y')),
        22 => (KeyCode::U, pick_char(shift, 'u', 'U')),
        23 => (KeyCode::I, pick_char(shift, 'i', 'I')),
        24 => (KeyCode::O, pick_char(shift, 'o', 'O')),
        25 => (KeyCode::P, pick_char(shift, 'p', 'P')),
        26 => (KeyCode::BracketLeft, pick_char(shift, '[', '{')),
        27 => (KeyCode::BracketRight, pick_char(shift, ']', '}')),
        28 => (KeyCode::Enter, None),
        29 => (KeyCode::CtrlLeft, None),
        30 => (KeyCode::A, pick_char(shift, 'a', 'A')),
        31 => (KeyCode::S, pick_char(shift, 's', 'S')),
        32 => (KeyCode::D, pick_char(shift, 'd', 'D')),
        33 => (KeyCode::F, pick_char(shift, 'f', 'F')),
        34 => (KeyCode::G, pick_char(shift, 'g', 'G')),
        35 => (KeyCode::H, pick_char(shift, 'h', 'H')),
        36 => (KeyCode::J, pick_char(shift, 'j', 'J')),
        37 => (KeyCode::K, pick_char(shift, 'k', 'K')),
        38 => (KeyCode::L, pick_char(shift, 'l', 'L')),
        39 => (KeyCode::Semicolon, pick_char(shift, ';', ':')),
        40 => (KeyCode::Quote, pick_char(shift, '\'', '"')),
        41 => (KeyCode::Backquote, pick_char(shift, '`', '~')),
        42 => (KeyCode::ShiftLeft, None),
        43 => (KeyCode::Backslash, pick_char(shift, '\\', '|')),
        44 => (KeyCode::Z, pick_char(shift, 'z', 'Z')),
        45 => (KeyCode::X, pick_char(shift, 'x', 'X')),
        46 => (KeyCode::C, pick_char(shift, 'c', 'C')),
        47 => (KeyCode::V, pick_char(shift, 'v', 'V')),
        48 => (KeyCode::B, pick_char(shift, 'b', 'B')),
        49 => (KeyCode::N, pick_char(shift, 'n', 'N')),
        50 => (KeyCode::M, pick_char(shift, 'm', 'M')),
        51 => (KeyCode::Comma, pick_char(shift, ',', '<')),
        52 => (KeyCode::Period, pick_char(shift, '.', '>')),
        53 => (KeyCode::Slash, pick_char(shift, '/', '?')),
        54 => (KeyCode::ShiftRight, None),
        55 => (KeyCode::NumpadMultiply, None),
        56 => (KeyCode::AltLeft, None),
        57 => (KeyCode::Space, Some(' ')),
        58 => (KeyCode::CapsLock, None),
        59 => (KeyCode::F1, None),
        60 => (KeyCode::F2, None),
        61 => (KeyCode::F3, None),
        62 => (KeyCode::F4, None),
        63 => (KeyCode::F5, None),
        64 => (KeyCode::F6, None),
        65 => (KeyCode::F7, None),
        66 => (KeyCode::F8, None),
        67 => (KeyCode::F9, None),
        68 => (KeyCode::F10, None),
        69 => (KeyCode::NumLock, None),
        70 => (KeyCode::ScrollLock, None),
        71 => (KeyCode::Numpad7, None),
        72 => (KeyCode::Numpad8, None),
        73 => (KeyCode::Numpad9, None),
        74 => (KeyCode::NumpadSubtract, None),
        75 => (KeyCode::Numpad4, None),
        76 => (KeyCode::Numpad5, None),
        77 => (KeyCode::Numpad6, None),
        78 => (KeyCode::NumpadAdd, None),
        79 => (KeyCode::Numpad1, None),
        80 => (KeyCode::Numpad2, None),
        81 => (KeyCode::Numpad3, None),
        82 => (KeyCode::Numpad0, None),
        83 => (KeyCode::NumpadDecimal, None),
        87 => (KeyCode::F11, None),
        88 => (KeyCode::F12, None),
        96 => (KeyCode::NumpadEnter, None),
        97 => (KeyCode::CtrlRight, None),
        98 => (KeyCode::NumpadDivide, None),
        99 => (KeyCode::PrintScreen, None),
        100 => (KeyCode::AltRight, None),
        102 => (KeyCode::Home, None),
        103 => (KeyCode::Up, None),
        104 => (KeyCode::PageUp, None),
        105 => (KeyCode::Left, None),
        106 => (KeyCode::Right, None),
        107 => (KeyCode::End, None),
        108 => (KeyCode::Down, None),
        109 => (KeyCode::PageDown, None),
        110 => (KeyCode::Insert, None),
        111 => (KeyCode::Delete, None),
        119 => (KeyCode::Pause, None),
        125 => (KeyCode::SuperLeft, None),
        126 => (KeyCode::SuperRight, None),
        _ => (KeyCode::Unknown(evdev as u16), None),
    }
}
