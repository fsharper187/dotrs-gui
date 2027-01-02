//! Win32 2 層クローム（`Frameless` スナップ維持 / `NativeOs`）・状態・寸法・アイコン制御。

use alloc::vec::Vec;
use core::cell::Cell;
use core::ffi::c_void;

use crate::error::PalResult;
use crate::event::PalEvent;
use crate::types::{PalWindowId, WindowDescriptor, WindowKind, WindowVisibility};
use crate::win32_ffi::{self as ffi, Rect};
use crate::win32_ffi_ext::{self as ext, MonitorInfo};
use crate::win32_window::{SharedSink, Win32Pal, WindowCtx, stale_err_pub};
use crate::window_ext::{WindowChromeMode, WindowState};

#[derive(Clone, Copy)]
struct FullscreenBackup {
    prev_state: WindowState,
    prev_style: u32,
    prev_rect: Rect,
}

/// ウィンドウごとの `v1.1.0` 拡張状態（`WindowCtx` に格納）。
pub(crate) struct Win32WindowExt {
    pub(crate) is_main: bool,
    pub(crate) visible: Cell<bool>,
    pub(crate) chrome_mode: Cell<WindowChromeMode>,
    pub(crate) state: Cell<WindowState>,
    pub(crate) resizable: Cell<bool>,
    pub(crate) resize_border_px: Cell<u32>,
    pub(crate) min_size_px: Cell<Option<(u32, u32)>>,
    pub(crate) max_size_px: Cell<Option<(u32, u32)>>,
    pub(crate) always_on_top: Cell<bool>,
    pub(crate) cursor_hidden: Cell<bool>,
    pub(crate) ime_composing: Cell<bool>,
    pub(crate) owned_hicon: Cell<*mut c_void>,
    saved_fs: Cell<Option<FullscreenBackup>>,
}

impl Win32WindowExt {
    pub(crate) fn from_desc(desc: &WindowDescriptor<'_>) -> Self {
        Self {
            is_main: matches!(desc.kind, WindowKind::MainWindow),
            visible: Cell::new(matches!(desc.visibility, WindowVisibility::Visible)),
            chrome_mode: Cell::new(desc.chrome_mode),
            state: Cell::new(WindowState::Normal),
            resizable: Cell::new(desc.resizable),
            resize_border_px: Cell::new(desc.resize_border_px.max(2)),
            min_size_px: Cell::new(desc.min_size_px),
            max_size_px: Cell::new(desc.max_size_px),
            always_on_top: Cell::new(desc.always_on_top),
            cursor_hidden: Cell::new(false),
            ime_composing: Cell::new(false),
            owned_hicon: Cell::new(core::ptr::null_mut()),
            saved_fs: Cell::new(None),
        }
    }
}

pub(crate) fn desired_window_style(is_main: bool, resizable: bool, visible: bool) -> u32 {
    let mut s = if is_main {
        let base = ext::WS_OVERLAPPED | ffi::WS_CAPTION | ffi::WS_SYSMENU | ext::WS_MINIMIZEBOX;
        if resizable {
            base | ffi::WS_MAXIMIZEBOX | ffi::WS_THICKFRAME
        } else {
            base
        }
    } else {
        let base = ffi::WS_POPUP | ffi::WS_CAPTION | ffi::WS_SYSMENU;
        if resizable {
            base | ffi::WS_THICKFRAME
        } else {
            base
        }
    };
    if visible {
        s |= ffi::WS_VISIBLE;
    }
    s
}

pub(crate) fn monitor_info_for_hwnd(sink: &SharedSink, hwnd: *mut c_void) -> Option<MonitorInfo> {
    let u = sink.ext.user32.as_ref()?;
    let mfn = u.monitor_from_window?;
    let gfn = u.get_monitor_info_w?;
    let hmon = unsafe { mfn(hwnd, ext::MONITOR_DEFAULTTONEAREST) };
    if hmon.is_null() {
        return None;
    }
    let mut mi = MonitorInfo::zeroed();
    if unsafe { gfn(hmon, &mut mi) } == 0 {
        return None;
    }
    Some(mi)
}

pub(crate) fn handle_chrome_message(
    ctx: &WindowCtx,
    sink: &SharedSink,
    hwnd: *mut c_void,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> Option<isize> {
    match msg {
        ext::WM_NCCALCSIZE => {
            if wparam != 0
                && ctx.ext.is_main
                && ctx.ext.chrome_mode.get() == WindowChromeMode::Frameless
            {
                let is_zoomed = sink
                    .ext
                    .user32
                    .as_ref()
                    .and_then(|u| u.is_zoomed)
                    .is_some_and(|f| unsafe { f(hwnd) } != 0);
                if is_zoomed
                    && ctx.ext.state.get() != WindowState::Fullscreen
                    && let Some(mi) = monitor_info_for_hwnd(sink, hwnd)
                    && let Some(params) = unsafe { (lparam as *mut ext::NcCalcSizeParams).as_mut() }
                    && let Some(r0) = params.rgrc.get_mut(0)
                {
                    *r0 = mi.rcWork;
                }
                return Some(0);
            }
            None
        }
        ext::WM_NCHITTEST => {
            if !ctx.ext.is_main
                || ctx.ext.chrome_mode.get() != WindowChromeMode::Frameless
                || !ctx.ext.resizable.get()
                || ctx.ext.state.get() != WindowState::Normal
            {
                return None;
            }
            let u = sink.ext.user32.as_ref()?;
            let gwr = u.get_window_rect?;
            let mut wr = Rect::default();
            if unsafe { gwr(hwnd, &mut wr) } == 0 {
                return Some(ext::HTCLIENT);
            }
            let (sx, sy) = ffi::unpack_signed_xy(lparam);
            let border = scale_border_px(ctx.ext.resize_border_px.get(), ctx.dpi_scale_q8_8.get());
            Some(hit_test_border_8(wr, sx, sy, border))
        }
        ext::WM_GETMINMAXINFO => {
            let mmi = unsafe { (lparam as *mut ext::MinMaxInfo).as_mut() }?;
            if let Some((mw, mh)) = ctx.ext.min_size_px.get() {
                mmi.ptMinTrackSize.x = mw.min(i32::MAX as u32) as i32;
                mmi.ptMinTrackSize.y = mh.min(i32::MAX as u32) as i32;
            }
            if let Some((xw, xh)) = ctx.ext.max_size_px.get() {
                mmi.ptMaxTrackSize.x = xw.min(i32::MAX as u32) as i32;
                mmi.ptMaxTrackSize.y = xh.min(i32::MAX as u32) as i32;
            }
            Some(0)
        }
        ffi::WM_SETCURSOR => {
            if (lparam as usize & 0xFFFF) == 1 && ctx.ext.cursor_hidden.get() {
                unsafe {
                    let _ = (sink.set_cursor)(core::ptr::null_mut());
                }
                return Some(1);
            }
            None
        }
        ffi::WM_SIZE => {
            if ctx.ext.state.get() != WindowState::Fullscreen {
                let next_state = match wparam {
                    1 => WindowState::Minimized,
                    2 => WindowState::Maximized,
                    _ => WindowState::Normal,
                };
                if ctx.ext.state.get() != next_state {
                    ctx.ext.state.set(next_state);
                    sink.push(PalEvent::WindowStateChanged {
                        window: ctx.id,
                        state: next_state,
                    });
                }
            }
            None
        }
        _ => None,
    }
}

fn scale_border_px(logical: u32, dpi_q8_8: u16) -> i32 {
    let scaled = ((logical as u64)
        .saturating_mul(dpi_q8_8 as u64)
        .saturating_add(128))
        >> 8;
    scaled.clamp(2, 32) as i32
}

const fn hit_test_border_8(wr: Rect, sx: i32, sy: i32, b: i32) -> isize {
    let left = sx < wr.left.saturating_add(b);
    let right = sx >= wr.right.saturating_sub(b);
    let top = sy < wr.top.saturating_add(b);
    let bottom = sy >= wr.bottom.saturating_sub(b);
    match (left, right, top, bottom) {
        (true, _, true, _) => ext::HTTOPLEFT,
        (_, true, true, _) => ext::HTTOPRIGHT,
        (true, _, _, true) => ext::HTBOTTOMLEFT,
        (_, true, _, true) => ext::HTBOTTOMRIGHT,
        (true, _, _, _) => ext::HTLEFT,
        (_, true, _, _) => ext::HTRIGHT,
        (_, _, true, _) => ext::HTTOP,
        (_, _, _, true) => ext::HTBOTTOM,
        _ => ext::HTCLIENT,
    }
}

pub(crate) fn on_window_created(pal: &mut Win32Pal, id: PalWindowId, desc: &WindowDescriptor<'_>) {
    if let Some((hwnd, ctx_ptr)) = pal.slot_hwnd_ctx(id) {
        if let Some(shell) = pal.sink.ext.shell32.as_ref() {
            unsafe { (shell.drag_accept_files)(hwnd, 1) };
        }
        if desc.chrome_mode == WindowChromeMode::Frameless {
            unsafe {
                let _ = (pal.apis.user32.set_window_pos)(
                    hwnd,
                    core::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    ext::SWP_FRAMECHANGED
                        | ext::SWP_NOMOVE
                        | ext::SWP_NOSIZE
                        | ffi::SWP_NOZORDER
                        | ffi::SWP_NOACTIVATE,
                );
            }
        }
        if desc.always_on_top {
            let _ = pal.try_set_window_always_on_top(id, true);
        }
        if desc.center_on_screen {
            let _ = pal.try_center_window_on_screen(id);
        }
        if desc.initial_state != WindowState::Normal {
            let _ = pal.try_set_window_state(id, desc.initial_state);
        }
        let _ = ctx_ptr;
    }
}

pub(crate) fn destroy_owned_hicon(sink: &SharedSink, ctx_ptr: *mut WindowCtx) {
    if ctx_ptr.is_null() {
        return;
    }
    let old = unsafe { (*ctx_ptr).ext.owned_hicon.replace(core::ptr::null_mut()) };
    if !old.is_null()
        && let Some(destroy_icon) = sink.ext.user32.as_ref().and_then(|u| u.destroy_icon)
    {
        unsafe {
            let _ = destroy_icon(old);
        }
    }
}

pub(crate) fn build_argb_dib_resource(w: u32, h: u32, pixels_bgra8: &[u8]) -> Option<Vec<u8>> {
    let row_bytes = (w as usize).checked_mul(4)?;
    let color_bytes = row_bytes.checked_mul(h as usize)?;
    if pixels_bgra8.len() != color_bytes {
        return None;
    }
    let mask_row_bytes = ((w as usize).saturating_add(31) / 32).checked_mul(4)?;
    let mask_bytes = mask_row_bytes.checked_mul(h as usize)?;
    let total = 40usize.checked_add(color_bytes)?.checked_add(mask_bytes)?;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h.saturating_mul(2) as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(color_bytes as u32).to_le_bytes());
    out.extend_from_slice(&[0u8; 16]);
    for y in (0..h as usize).rev() {
        let start = y.checked_mul(row_bytes)?;
        let end = start.checked_add(row_bytes)?;
        out.extend_from_slice(pixels_bgra8.get(start..end)?);
    }
    out.resize(total, 0);
    Some(out)
}

impl Win32Pal {
    pub(crate) fn file_drop_quota(&self) -> crate::window_ext::FileDropQuota {
        self.sink.drop_quota.get()
    }

    pub(crate) fn set_file_drop_quota(&mut self, quota: crate::window_ext::FileDropQuota) {
        self.sink.drop_quota.set(quota);
    }

    pub(crate) fn slot_hwnd_ctx(&self, id: PalWindowId) -> Option<(*mut c_void, *mut WindowCtx)> {
        self.slot(id).map(|s| (s.hwnd, s.ctx_ptr))
    }

    pub(crate) fn find_window_by_hwnd(&self, hwnd: *mut c_void) -> Option<PalWindowId> {
        self.slots.iter().enumerate().find_map(|(i, s)| {
            (s.alive && s.hwnd == hwnd)
                .then(|| u32::try_from(i).ok())
                .flatten()
                .map(|idx| PalWindowId::from_parts(idx, s.generation))
        })
    }

    pub(crate) fn alive_window_ids_top_down(&self) -> Vec<PalWindowId> {
        self.slots
            .iter()
            .enumerate()
            .rev()
            .filter_map(|(i, s)| {
                s.alive
                    .then(|| u32::try_from(i).ok())
                    .flatten()
                    .map(|idx| PalWindowId::from_parts(idx, s.generation))
            })
            .collect()
    }

    pub(crate) fn try_window_chrome_mode(
        &self,
        window: PalWindowId,
    ) -> PalResult<WindowChromeMode> {
        let (_, ctx) = self.slot_hwnd_ctx(window).ok_or_else(stale_err_pub)?;
        Ok(unsafe { (*ctx).ext.chrome_mode.get() })
    }

    pub(crate) fn try_set_window_chrome_mode(
        &mut self,
        window: PalWindowId,
        mode: WindowChromeMode,
    ) -> PalResult<()> {
        let (hwnd, ctx) = self.slot_hwnd_ctx(window).ok_or_else(stale_err_pub)?;
        unsafe { (*ctx).ext.chrome_mode.set(mode) };
        unsafe {
            let _ = (self.apis.user32.set_window_pos)(
                hwnd,
                core::ptr::null_mut(),
                0,
                0,
                0,
                0,
                ext::SWP_FRAMECHANGED
                    | ext::SWP_NOMOVE
                    | ext::SWP_NOSIZE
                    | ffi::SWP_NOZORDER
                    | ffi::SWP_NOACTIVATE,
            );
        }
        Ok(())
    }

    pub(crate) fn try_window_state(&self, window: PalWindowId) -> PalResult<WindowState> {
        let (_, ctx) = self.slot_hwnd_ctx(window).ok_or_else(stale_err_pub)?;
        Ok(unsafe { (*ctx).ext.state.get() })
    }

    pub(crate) fn try_set_window_state(
        &mut self,
        window: PalWindowId,
        state: WindowState,
    ) -> PalResult<()> {
        let (hwnd, ctx) = self.slot_hwnd_ctx(window).ok_or_else(stale_err_pub)?;
        let cur = unsafe { (*ctx).ext.state.get() };
        if cur == state {
            return Ok(());
        }
        let u = self.sink.ext.user32.as_ref();
        let show_fn = u.and_then(|x| x.show_window);
        let vis = unsafe { (*ctx).ext.visible.get() };
        if state == WindowState::Fullscreen {
            let prev_style =
                unsafe { (self.apis.user32.get_window_long_ptr_w)(hwnd, ext::GWL_STYLE) } as u32;
            let mut prev_rect = Rect::default();
            if let Some(gwr) = u.and_then(|x| x.get_window_rect) {
                unsafe {
                    let _ = gwr(hwnd, &mut prev_rect);
                }
            }
            unsafe {
                (*ctx).ext.saved_fs.set(Some(FullscreenBackup {
                    prev_state: cur,
                    prev_style,
                    prev_rect,
                }));
                let popup_style = ffi::WS_POPUP | if vis { ffi::WS_VISIBLE } else { 0 };
                let _ = (self.apis.user32.set_window_long_ptr_w)(
                    hwnd,
                    ext::GWL_STYLE,
                    popup_style as isize,
                );
                if let Some(mi) = monitor_info_for_hwnd(&self.sink, hwnd) {
                    let r = mi.rcMonitor;
                    let flags = ext::SWP_FRAMECHANGED | ffi::SWP_NOZORDER | ffi::SWP_NOACTIVATE;
                    let _ = (self.apis.user32.set_window_pos)(
                        hwnd,
                        core::ptr::null_mut(),
                        r.left,
                        r.top,
                        r.right.saturating_sub(r.left).max(1),
                        r.bottom.saturating_sub(r.top).max(1),
                        flags,
                    );
                }
                (*ctx).ext.state.set(WindowState::Fullscreen);
            }
            self.sink.push(PalEvent::WindowStateChanged {
                window,
                state: WindowState::Fullscreen,
            });
            return Ok(());
        }
        if cur == WindowState::Fullscreen {
            let backup = unsafe { (*ctx).ext.saved_fs.take() };
            let target_style = backup.map_or_else(
                || unsafe {
                    desired_window_style((*ctx).ext.is_main, (*ctx).ext.resizable.get(), vis)
                },
                |b| {
                    if vis {
                        b.prev_style | ffi::WS_VISIBLE
                    } else {
                        b.prev_style & !ffi::WS_VISIBLE
                    }
                },
            );
            unsafe {
                let _ = (self.apis.user32.set_window_long_ptr_w)(
                    hwnd,
                    ext::GWL_STYLE,
                    target_style as isize,
                );
                if let Some(b) = backup {
                    let _ = (self.apis.user32.set_window_pos)(
                        hwnd,
                        core::ptr::null_mut(),
                        b.prev_rect.left,
                        b.prev_rect.top,
                        b.prev_rect.right.saturating_sub(b.prev_rect.left).max(1),
                        b.prev_rect.bottom.saturating_sub(b.prev_rect.top).max(1),
                        ext::SWP_FRAMECHANGED | ffi::SWP_NOZORDER | ffi::SWP_NOACTIVATE,
                    );
                }
            }
            let effective_state = if state == WindowState::Normal
                && let Some(b) = backup
                && b.prev_state == WindowState::Maximized
            {
                WindowState::Maximized
            } else {
                state
            };
            if vis && let Some(sw) = show_fn {
                let cmd = match effective_state {
                    WindowState::Normal => ext::SW_RESTORE,
                    WindowState::Minimized => ext::SW_SHOWMINIMIZED,
                    WindowState::Maximized => ext::SW_SHOWMAXIMIZED,
                    WindowState::Fullscreen => ext::SW_SHOWNORMAL,
                };
                unsafe {
                    let _ = sw(hwnd, cmd);
                }
            }
            unsafe { (*ctx).ext.state.set(effective_state) };
            self.sink.push(PalEvent::WindowStateChanged {
                window,
                state: effective_state,
            });
            return Ok(());
        }
        if vis && let Some(sw) = show_fn {
            let cmd = match state {
                WindowState::Normal => ext::SW_RESTORE,
                WindowState::Minimized => ext::SW_SHOWMINIMIZED,
                WindowState::Maximized => ext::SW_SHOWMAXIMIZED,
                WindowState::Fullscreen => ext::SW_SHOWNORMAL,
            };
            unsafe {
                let _ = sw(hwnd, cmd);
            }
        }
        unsafe { (*ctx).ext.state.set(state) };
        self.sink
            .push(PalEvent::WindowStateChanged { window, state });
        Ok(())
    }

    pub(crate) fn try_is_window_resizable(&self, window: PalWindowId) -> PalResult<bool> {
        let (_, ctx) = self.slot_hwnd_ctx(window).ok_or_else(stale_err_pub)?;
        Ok(unsafe { (*ctx).ext.resizable.get() })
    }

    pub(crate) fn try_set_window_resizable(
        &mut self,
        window: PalWindowId,
        resizable: bool,
    ) -> PalResult<()> {
        let (hwnd, ctx) = self.slot_hwnd_ctx(window).ok_or_else(stale_err_pub)?;
        unsafe { (*ctx).ext.resizable.set(resizable) };
        if !resizable && unsafe { (*ctx).ext.state.get() } == WindowState::Maximized {
            let _ = self.try_set_window_state(window, WindowState::Normal);
        }
        if unsafe { (*ctx).ext.state.get() } != WindowState::Fullscreen {
            let style = unsafe {
                desired_window_style((*ctx).ext.is_main, resizable, (*ctx).ext.visible.get())
            };
            unsafe {
                let _ =
                    (self.apis.user32.set_window_long_ptr_w)(hwnd, ext::GWL_STYLE, style as isize);
                let _ = (self.apis.user32.set_window_pos)(
                    hwnd,
                    core::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    ext::SWP_FRAMECHANGED
                        | ext::SWP_NOMOVE
                        | ext::SWP_NOSIZE
                        | ffi::SWP_NOZORDER
                        | ffi::SWP_NOACTIVATE,
                );
            }
        }
        Ok(())
    }

    pub(crate) fn try_set_window_min_max_size(
        &mut self,
        window: PalWindowId,
        min_px: Option<(u32, u32)>,
        max_px: Option<(u32, u32)>,
    ) -> PalResult<()> {
        let (_, ctx) = self.slot_hwnd_ctx(window).ok_or_else(stale_err_pub)?;
        unsafe {
            (*ctx).ext.min_size_px.set(min_px);
            (*ctx).ext.max_size_px.set(max_px);
        }
        Ok(())
    }
}
