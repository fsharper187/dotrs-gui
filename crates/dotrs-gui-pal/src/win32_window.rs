//! Windows 動的ロードベースの実機 `HWND`・HiDPI・入力・Top-Down DIB 転送実装。

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::Cell;
use core::ffi::c_void;
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use dotrs::System::Threading::Mutex;

use crate::error::{PalError, PalErrorKind, PalResult};
use crate::event::{KeyMod, MouseButton, PalEvent};
use crate::types::{
    CursorIcon, DPI_SCALE_100_Q8_8, DirtyRectPx, PalWindowId, RawSurfaceToken, WindowDescriptor,
    WindowKind, WindowSizePx, WindowVisibility,
};
use crate::win32_ffi as ffi;

static CLASS_SEQ: AtomicU32 = AtomicU32::new(1);
static CURRENT_GET_WINDOW_LONG: AtomicUsize = AtomicUsize::new(0);
static CURRENT_DEF_WND_PROC: AtomicUsize = AtomicUsize::new(0);

const fn stale_err() -> PalError {
    PalError::from_static(
        PalErrorKind::StaleWindowId,
        "指定ウィンドウは既に破棄されているか無効です",
    )
}

fn win_err(kind: PalErrorKind, msg: &'static str) -> PalError {
    PalError::from_static(kind, msg).with_code(unsafe { ffi::GetLastError() } as i32)
}

struct SharedSink {
    events: Mutex<VecDeque<PalEvent>>,
    def_window_proc_w: ffi::PfnDefWindowProcW,
    set_window_pos: ffi::PfnSetWindowPos,
    get_key_state: ffi::PfnGetKeyState,
    set_capture: ffi::PfnSetCapture,
    release_capture: ffi::PfnReleaseCapture,
    set_cursor: ffi::PfnSetCursor,
    validate_rect: Option<ffi::PfnValidateRect>,
}

impl SharedSink {
    fn push(&self, ev: PalEvent) {
        self.events.lock().push_back(ev);
    }

    fn current_modifiers(&self) -> KeyMod {
        const MAP: [(i32, u8); 5] = [
            (0x10, KeyMod::SHIFT.0),
            (0x11, KeyMod::CTRL.0),
            (0x12, KeyMod::ALT.0),
            (0x5B, KeyMod::SUPER.0),
            (0x5C, KeyMod::SUPER.0),
        ];
        let mut bits = 0u8;
        for (vk, flag) in MAP {
            if unsafe { ((self.get_key_state)(vk) as u16 & 0x8000) != 0 } {
                bits |= flag;
            }
        }
        KeyMod(bits)
    }
}

struct WindowCtx {
    sink: *const SharedSink,
    id: PalWindowId,
    high_surrogate: Cell<Option<u16>>,
    mouse_mask: Cell<u8>,
    dpi_scale_q8_8: Cell<u16>,
    cursor: Cell<*mut c_void>,
}

struct Win32WindowSlot {
    generation: u32,
    alive: bool,
    owner: Option<PalWindowId>,
    hwnd: *mut c_void,
    ctx_ptr: *mut WindowCtx,
}

unsafe extern "system" fn wnd_proc(
    hwnd: *mut c_void,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let raw_get = CURRENT_GET_WINDOW_LONG.load(Ordering::Acquire);
    if raw_get == 0 {
        return 0;
    }
    let get_long: ffi::PfnGetWindowLongPtrW = unsafe { core::mem::transmute(raw_get) };
    let user_data = unsafe { get_long(hwnd, ffi::GWLP_USERDATA) };
    if user_data == 0 {
        let raw_def = CURRENT_DEF_WND_PROC.load(Ordering::Acquire);
        if raw_def == 0 {
            return 0;
        }
        let def_proc: ffi::PfnDefWindowProcW = unsafe { core::mem::transmute(raw_def) };
        return unsafe { def_proc(hwnd, msg, wparam, lparam) };
    }
    let ctx = unsafe { &*(user_data as *const WindowCtx) };
    let sink = unsafe { &*ctx.sink };
    handle_message(ctx, sink, hwnd, msg, wparam, lparam)
}

fn handle_message(
    ctx: &WindowCtx,
    sink: &SharedSink,
    hwnd: *mut c_void,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    match msg {
        ffi::WM_CLOSE => {
            sink.push(PalEvent::CloseRequested { window: ctx.id });
            0
        }
        ffi::WM_SIZE => {
            sink.push(PalEvent::Resized {
                window: ctx.id,
                width_px: (lparam as usize & 0xFFFF) as u32,
                height_px: ((lparam as usize >> 16) & 0xFFFF) as u32,
            });
            0
        }
        ffi::WM_MOVE => {
            let (x_px, y_px) = ffi::unpack_signed_xy(lparam);
            sink.push(PalEvent::Moved {
                window: ctx.id,
                x_px,
                y_px,
            });
            0
        }
        ffi::WM_DPICHANGED => {
            let scale = ffi::dpi_to_q8_8((wparam & 0xFFFF) as u32);
            ctx.dpi_scale_q8_8.set(scale);
            let rect_ptr = lparam as *const ffi::Rect;
            if !rect_ptr.is_null() {
                let r = unsafe { *rect_ptr };
                let sw = r.right.saturating_sub(r.left).max(0) as u32;
                let sh = r.bottom.saturating_sub(r.top).max(0) as u32;
                let flags = ffi::SWP_NOZORDER | ffi::SWP_NOACTIVATE;
                unsafe {
                    let _ = (sink.set_window_pos)(
                        hwnd,
                        core::ptr::null_mut(),
                        r.left,
                        r.top,
                        sw as i32,
                        sh as i32,
                        flags,
                    );
                }
                sink.push(PalEvent::DpiChanged {
                    window: ctx.id,
                    dpi_scale_q8_8: scale,
                    suggested_x: r.left,
                    suggested_y: r.top,
                    suggested_w: sw,
                    suggested_h: sh,
                });
            }
            0
        }
        ffi::WM_SETFOCUS | ffi::WM_KILLFOCUS => {
            if msg == ffi::WM_KILLFOCUS {
                ctx.high_surrogate.set(None);
            }
            sink.push(PalEvent::Focused {
                window: ctx.id,
                focused: msg == ffi::WM_SETFOCUS,
            });
            0
        }
        ffi::WM_PAINT => {
            if let Some(validate) = sink.validate_rect {
                unsafe {
                    let _ = validate(hwnd, core::ptr::null());
                }
            }
            sink.push(PalEvent::RedrawRequested { window: ctx.id });
            0
        }
        ffi::WM_SETCURSOR => {
            if (lparam as usize & 0xFFFF) == 1 && !ctx.cursor.get().is_null() {
                unsafe {
                    let _ = (sink.set_cursor)(ctx.cursor.get());
                }
                return 1;
            }
            unsafe { (sink.def_window_proc_w)(hwnd, msg, wparam, lparam) }
        }
        ffi::WM_KEYDOWN | ffi::WM_SYSKEYDOWN => {
            sink.push(PalEvent::KeyDown {
                window: ctx.id,
                key: ffi::map_vk_to_keycode(wparam as u16),
                modifiers: sink.current_modifiers(),
                repeat: (lparam as usize & (1usize << 30)) != 0,
            });
            0
        }
        ffi::WM_KEYUP | ffi::WM_SYSKEYUP => {
            sink.push(PalEvent::KeyUp {
                window: ctx.id,
                key: ffi::map_vk_to_keycode(wparam as u16),
                modifiers: sink.current_modifiers(),
            });
            0
        }
        ffi::WM_CHAR => {
            handle_wm_char(ctx, sink, (wparam & 0xFFFF) as u16);
            0
        }
        ffi::WM_MOUSEMOVE => {
            let (x_px, y_px) = ffi::unpack_signed_xy(lparam);
            sink.push(PalEvent::MouseMove {
                window: ctx.id,
                x_px,
                y_px,
                modifiers: sink.current_modifiers(),
            });
            0
        }
        ffi::WM_LBUTTONDOWN
        | ffi::WM_LBUTTONUP
        | ffi::WM_RBUTTONDOWN
        | ffi::WM_RBUTTONUP
        | ffi::WM_MBUTTONDOWN
        | ffi::WM_MBUTTONUP => {
            let (btn, bit, down) = match msg {
                ffi::WM_LBUTTONDOWN => (MouseButton::Left, 0x01, true),
                ffi::WM_LBUTTONUP => (MouseButton::Left, 0x01, false),
                ffi::WM_RBUTTONDOWN => (MouseButton::Right, 0x02, true),
                ffi::WM_RBUTTONUP => (MouseButton::Right, 0x02, false),
                ffi::WM_MBUTTONDOWN => (MouseButton::Middle, 0x04, true),
                _ => (MouseButton::Middle, 0x04, false),
            };
            emit_mouse(ctx, sink, down.then_some(hwnd), btn, bit, lparam)
        }
        ffi::WM_XBUTTONDOWN | ffi::WM_XBUTTONUP => {
            let (btn, bit) = if ((wparam >> 16) & 0xFFFF) == 2 {
                (MouseButton::X2, 0x10)
            } else {
                (MouseButton::X1, 0x08)
            };
            let cap = (msg == ffi::WM_XBUTTONDOWN).then_some(hwnd);
            let _ = emit_mouse(ctx, sink, cap, btn, bit, lparam);
            1
        }
        ffi::WM_MOUSEWHEEL | ffi::WM_MOUSEHWHEEL => {
            let delta = (((wparam >> 16) & 0xFFFF) as u16 as i16 as i32).saturating_mul(256) / 120;
            let (delta_x_q8, delta_y_q8) = if msg == ffi::WM_MOUSEWHEEL {
                (0, delta)
            } else {
                (delta, 0)
            };
            sink.push(PalEvent::MouseWheel {
                window: ctx.id,
                delta_x_q8,
                delta_y_q8,
                modifiers: sink.current_modifiers(),
            });
            0
        }
        _ => unsafe { (sink.def_window_proc_w)(hwnd, msg, wparam, lparam) },
    }
}

fn emit_mouse(
    ctx: &WindowCtx,
    sink: &SharedSink,
    capture_hwnd: Option<*mut c_void>,
    button: MouseButton,
    bit: u8,
    lparam: isize,
) -> isize {
    let (x_px, y_px) = ffi::unpack_signed_xy(lparam);
    let modifiers = sink.current_modifiers();
    if let Some(hwnd) = capture_hwnd {
        let prev = ctx.mouse_mask.get();
        ctx.mouse_mask.set(prev | bit);
        if prev == 0 {
            unsafe {
                let _ = (sink.set_capture)(hwnd);
            }
        }
        sink.push(PalEvent::MouseDown {
            window: ctx.id,
            button,
            x_px,
            y_px,
            modifiers,
        });
    } else {
        let next = ctx.mouse_mask.get() & !bit;
        ctx.mouse_mask.set(next);
        if next == 0 {
            unsafe {
                let _ = (sink.release_capture)();
            }
        }
        sink.push(PalEvent::MouseUp {
            window: ctx.id,
            button,
            x_px,
            y_px,
            modifiers,
        });
    }
    0
}

fn handle_wm_char(ctx: &WindowCtx, sink: &SharedSink, unit: u16) {
    if (0xD800..=0xDBFF).contains(&unit) {
        ctx.high_surrogate.set(Some(unit));
        return;
    }
    if (0xDC00..=0xDFFF).contains(&unit) {
        if let Some(high) = ctx.high_surrogate.take() {
            let scalar = 0x1_0000u32.saturating_add(
                ((high as u32).saturating_sub(0xD800) << 10) | (unit as u32).saturating_sub(0xDC00),
            );
            if let Some(ch) = char::from_u32(scalar) {
                sink.push(PalEvent::TextInput { window: ctx.id, ch });
            }
        }
        return;
    }
    ctx.high_surrogate.set(None);
    if let Some(ch) = char::from_u32(unit as u32) {
        sink.push(PalEvent::TextInput { window: ctx.id, ch });
    }
}

/// 動的ロード済み Win32 API 群を用いたマルチウィンドウ PAL 実装です。
pub(crate) struct Win32Pal {
    apis: ffi::Win32Apis,
    hinstance: *mut c_void,
    class_name_w: Vec<u16>,
    slots: Vec<Win32WindowSlot>,
    sink: Box<SharedSink>,
}

// ウィンドウ操作は呼び出し側で直列管理され、内部イベントキューは Mutex 保護される。
unsafe impl Send for Win32Pal {}

impl Win32Pal {
    pub(crate) fn try_create() -> PalResult<Self> {
        let apis = ffi::Win32Apis::load()?;
        if let Some(set_dpi) = apis.user32.set_process_dpi_awareness_context {
            unsafe {
                let _ = set_dpi(ffi::DPI_AWARE_PER_MONITOR_V2);
            }
        }
        CURRENT_GET_WINDOW_LONG.store(
            apis.user32.get_window_long_ptr_w as usize,
            Ordering::Release,
        );
        CURRENT_DEF_WND_PROC.store(apis.user32.def_window_proc_w as usize, Ordering::Release);

        let hinstance = unsafe { ffi::GetModuleHandleW(core::ptr::null()) };
        if hinstance.is_null() {
            return Err(win_err(
                PalErrorKind::WindowCreationFailed,
                "GetModuleHandleW(null) に失敗しました",
            ));
        }

        let seq = CLASS_SEQ.fetch_add(1, Ordering::Relaxed);
        let class_name_w = ffi::to_wide_nul(&format!("DotrsGuiWindowClass_{seq}"));
        let wc = ffi::WndClassExW {
            cbSize: core::mem::size_of::<ffi::WndClassExW>() as u32,
            style: ffi::CS_HREDRAW | ffi::CS_VREDRAW | ffi::CS_OWNDC,
            lpfnWndProc: wnd_proc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: core::ptr::null_mut(),
            hCursor: core::ptr::null_mut(),
            hbrBackground: core::ptr::null_mut(),
            lpszMenuName: core::ptr::null(),
            lpszClassName: class_name_w.as_ptr(),
            hIconSm: core::ptr::null_mut(),
        };
        if unsafe { (apis.user32.register_class_ex_w)(&wc) } == 0 {
            return Err(win_err(
                PalErrorKind::WindowCreationFailed,
                "RegisterClassExW に失敗しました",
            ));
        }

        let sink = Box::new(SharedSink {
            events: Mutex::new(VecDeque::new()),
            def_window_proc_w: apis.user32.def_window_proc_w,
            set_window_pos: apis.user32.set_window_pos,
            get_key_state: apis.user32.get_key_state,
            set_capture: apis.user32.set_capture,
            release_capture: apis.user32.release_capture,
            set_cursor: apis.user32.set_cursor,
            validate_rect: apis.user32.validate_rect,
        });
        Ok(Self {
            apis,
            hinstance,
            class_name_w,
            slots: Vec::new(),
            sink,
        })
    }

    pub(crate) fn try_create_window(
        &mut self,
        desc: &WindowDescriptor<'_>,
    ) -> PalResult<PalWindowId> {
        if desc.width_px == 0 || desc.height_px == 0 {
            return Err(PalError::invalid_input("ウィンドウ寸法は 1 以上が必要です"));
        }
        let (owner, owner_hwnd, mut style, ex_style) = match desc.kind {
            WindowKind::MainWindow => {
                let s = if desc.resizable {
                    ffi::WS_OVERLAPPEDWINDOW
                } else {
                    ffi::WS_OVERLAPPEDWINDOW & !(ffi::WS_THICKFRAME | ffi::WS_MAXIMIZEBOX)
                };
                (None, core::ptr::null_mut(), s, 0u32)
            }
            WindowKind::ToolWindow { owner } => {
                let parent = self.slot(owner).ok_or_else(|| {
                    PalError::from_static(
                        PalErrorKind::OwnerNotFound,
                        "ToolWindow の親ウィンドウが存在しません",
                    )
                })?;
                let s = ffi::WS_POPUP
                    | ffi::WS_CAPTION
                    | ffi::WS_SYSMENU
                    | if desc.resizable {
                        ffi::WS_THICKFRAME
                    } else {
                        0
                    };
                (Some(owner), parent.hwnd, s, ffi::WS_EX_TOOLWINDOW)
            }
        };
        if matches!(desc.visibility, WindowVisibility::Visible) {
            style |= ffi::WS_VISIBLE;
        }

        let mut rect = ffi::Rect {
            left: 0,
            top: 0,
            right: desc.width_px.min(i32::MAX as u32) as i32,
            bottom: desc.height_px.min(i32::MAX as u32) as i32,
        };
        if let Some(adj) = self.apis.user32.adjust_window_rect_ex_for_dpi {
            unsafe {
                let _ = adj(&mut rect, style, 0, ex_style, 96);
            }
        } else {
            unsafe {
                let _ = (self.apis.user32.adjust_window_rect_ex)(&mut rect, style, 0, ex_style);
            }
        }
        let title_w = ffi::to_wide_nul(desc.title);
        let hwnd = unsafe {
            (self.apis.user32.create_window_ex_w)(
                ex_style,
                self.class_name_w.as_ptr(),
                title_w.as_ptr(),
                style,
                desc.x_px.unwrap_or(ffi::CW_USEDEFAULT),
                desc.y_px.unwrap_or(ffi::CW_USEDEFAULT),
                rect.right.saturating_sub(rect.left).max(1),
                rect.bottom.saturating_sub(rect.top).max(1),
                owner_hwnd,
                core::ptr::null_mut(),
                self.hinstance,
                core::ptr::null_mut(),
            )
        };
        if hwnd.is_null() {
            return Err(win_err(
                PalErrorKind::WindowCreationFailed,
                "CreateWindowExW に失敗しました",
            ));
        }

        let (index, generation, reused) =
            if let Some((idx, s)) = self.slots.iter().enumerate().find(|(_, s)| !s.alive) {
                (idx, s.generation, true)
            } else {
                (self.slots.len(), 1, false)
            };
        let Ok(index_u32) = u32::try_from(index) else {
            unsafe {
                let _ = (self.apis.user32.destroy_window)(hwnd);
            }
            return Err(PalError::from_static(
                PalErrorKind::OutOfBounds,
                "ウィンドウ数が上限を超えました",
            ));
        };
        let dpi_q8_8 = self
            .apis
            .user32
            .get_dpi_for_window
            .map_or(DPI_SCALE_100_Q8_8, |f| ffi::dpi_to_q8_8(unsafe { f(hwnd) }));
        let cursor = unsafe {
            (self.apis.user32.load_cursor_w)(core::ptr::null_mut(), 32512usize as *const u16)
        };
        let id = PalWindowId::from_parts(index_u32, generation);
        let ctx_ptr = Box::into_raw(Box::new(WindowCtx {
            sink: core::ptr::from_ref(self.sink.as_ref()),
            id,
            high_surrogate: Cell::new(None),
            mouse_mask: Cell::new(0),
            dpi_scale_q8_8: Cell::new(dpi_q8_8),
            cursor: Cell::new(cursor),
        }));
        unsafe {
            let _ = (self.apis.user32.set_window_long_ptr_w)(
                hwnd,
                ffi::GWLP_USERDATA,
                ctx_ptr as isize,
            );
        }

        let entry = Win32WindowSlot {
            generation,
            alive: true,
            owner,
            hwnd,
            ctx_ptr,
        };
        if reused {
            if let Some(slot) = self.slots.get_mut(index) {
                *slot = entry;
            }
        } else {
            self.slots.push(entry);
        }
        Ok(id)
    }

    pub(crate) fn try_destroy_window(&mut self, window: PalWindowId) -> PalResult<()> {
        if !self.is_window_alive(window) {
            return Err(stale_err());
        }
        let mut targets = Vec::new();
        targets.push(window);
        let mut cursor = 0usize;
        while let Some(parent) = targets.get(cursor).copied() {
            cursor = cursor.saturating_add(1);
            for (idx, slot) in self.slots.iter().enumerate() {
                if slot.alive && slot.owner == Some(parent) {
                    if let Ok(ci) = u32::try_from(idx) {
                        targets.push(PalWindowId::from_parts(ci, slot.generation));
                    }
                }
            }
        }
        for target in targets.into_iter().rev() {
            self.destroy_slot_by_id(target);
        }
        Ok(())
    }

    pub(crate) fn is_window_alive(&self, window: PalWindowId) -> bool {
        self.slot(window).is_some()
    }

    pub(crate) fn try_window_size(&self, window: PalWindowId) -> PalResult<WindowSizePx> {
        let slot = self.slot(window).ok_or_else(stale_err)?;
        let mut rc = ffi::Rect::default();
        if unsafe { (self.apis.user32.get_client_rect)(slot.hwnd, &mut rc) } == 0 {
            return Err(win_err(
                PalErrorKind::OsError,
                "GetClientRect に失敗しました",
            ));
        }
        let dpi_scale_q8_8 = if !slot.ctx_ptr.is_null() {
            unsafe { (*slot.ctx_ptr).dpi_scale_q8_8.get() }
        } else {
            DPI_SCALE_100_Q8_8
        };
        Ok(WindowSizePx {
            width_px: rc.right.saturating_sub(rc.left).max(0) as u32,
            height_px: rc.bottom.saturating_sub(rc.top).max(0) as u32,
            dpi_scale_q8_8,
        })
    }

    pub(crate) fn try_raw_surface_token(&self, window: PalWindowId) -> PalResult<RawSurfaceToken> {
        let slot = self.slot(window).ok_or_else(stale_err)?;
        Ok(RawSurfaceToken::Win32 {
            hinstance: self.hinstance as usize,
            hwnd: slot.hwnd as usize,
        })
    }

    pub(crate) fn try_present_dirty_rects(
        &mut self,
        window: PalWindowId,
        full_bgra8: &[u8],
        full_width_px: u32,
        full_height_px: u32,
        stride_bytes: u32,
        dirty_rects: &[DirtyRectPx],
    ) -> PalResult<()> {
        let hwnd = self.slot(window).ok_or_else(stale_err)?.hwnd;
        let sz = self.try_window_size(window)?;
        ffi::present_dib_rects(
            &self.apis,
            hwnd,
            sz.width_px.min(full_width_px),
            sz.height_px.min(full_height_px),
            full_bgra8,
            full_width_px,
            full_height_px,
            stride_bytes,
            dirty_rects,
        )
    }

    pub(crate) fn try_poll_event(&mut self) -> PalResult<Option<PalEvent>> {
        let mut msg = ffi::Msg::zeroed();
        while unsafe {
            (self.apis.user32.peek_message_w)(&mut msg, core::ptr::null_mut(), 0, 0, ffi::PM_REMOVE)
        } != 0
        {
            unsafe {
                let _ = (self.apis.user32.translate_message)(&msg);
                let _ = (self.apis.user32.dispatch_message_w)(&msg);
            }
        }
        Ok(self.sink.events.lock().pop_front())
    }

    pub(crate) fn try_wait_event_timeout(
        &mut self,
        timeout_micros: u64,
    ) -> PalResult<Option<PalEvent>> {
        if let Some(ev) = self.try_poll_event()? {
            return Ok(Some(ev));
        }
        let ms = if timeout_micros == 0 {
            0
        } else {
            (timeout_micros.saturating_add(999) / 1000).min((u32::MAX - 1) as u64) as u32
        };
        unsafe {
            let _ = (self.apis.user32.msg_wait_for_multiple_objects_ex)(
                0,
                core::ptr::null(),
                ms,
                ffi::QS_ALLINPUT,
                0,
            );
        }
        self.try_poll_event()
    }

    pub(crate) fn try_inject_event(&mut self, event: PalEvent) -> PalResult<()> {
        self.sink.push(event);
        Ok(())
    }

    pub(crate) fn try_clipboard_text(&mut self) -> PalResult<Option<String>> {
        ffi::clipboard_read_text(&self.apis.user32)
    }

    pub(crate) fn try_set_clipboard_text(&mut self, text: &str) -> PalResult<()> {
        ffi::clipboard_write_text(&self.apis.user32, text)
    }

    pub(crate) fn try_set_cursor_icon(
        &mut self,
        window: PalWindowId,
        icon: CursorIcon,
    ) -> PalResult<()> {
        let slot = self.slot(window).ok_or_else(stale_err)?;
        let res = ffi::cursor_resource_id(icon) as *const u16;
        let hc = unsafe { (self.apis.user32.load_cursor_w)(core::ptr::null_mut(), res) };
        if !slot.ctx_ptr.is_null() {
            unsafe { (*slot.ctx_ptr).cursor.set(hc) };
        }
        if !hc.is_null() {
            unsafe {
                let _ = (self.apis.user32.set_cursor)(hc);
            }
        }
        Ok(())
    }

    pub(crate) fn try_set_ime_cursor_rect(
        &mut self,
        window: PalWindowId,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
    ) -> PalResult<()> {
        let slot = self.slot(window).ok_or_else(stale_err)?;
        ffi::ime_set_cursor_rect(&self.apis, slot.hwnd, x, y, w, h);
        Ok(())
    }

    fn destroy_slot_by_id(&mut self, id: PalWindowId) {
        let Ok(idx) = usize::try_from(id.index) else {
            return;
        };
        let Some(slot) = self.slots.get_mut(idx) else {
            return;
        };
        if !slot.alive || slot.generation != id.generation {
            return;
        }
        let hwnd = slot.hwnd;
        let ctx_ptr = slot.ctx_ptr;
        slot.alive = false;
        slot.owner = None;
        slot.hwnd = core::ptr::null_mut();
        slot.ctx_ptr = core::ptr::null_mut();
        let next = slot.generation.wrapping_add(1);
        slot.generation = if next == 0 { 1 } else { next };
        if !hwnd.is_null() {
            unsafe {
                let _ = (self.apis.user32.set_window_long_ptr_w)(hwnd, ffi::GWLP_USERDATA, 0);
                let _ = (self.apis.user32.destroy_window)(hwnd);
            }
        }
        if !ctx_ptr.is_null() {
            unsafe { drop(Box::from_raw(ctx_ptr)) };
        }
    }

    fn slot(&self, id: PalWindowId) -> Option<&Win32WindowSlot> {
        let slot = self.slots.get(usize::try_from(id.index).ok()?)?;
        (slot.alive && slot.generation == id.generation && id.generation != 0).then_some(slot)
    }
}

impl Drop for Win32Pal {
    fn drop(&mut self) {
        let ids: Vec<PalWindowId> = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                s.alive
                    .then(|| u32::try_from(i).ok())
                    .flatten()
                    .map(|idx| PalWindowId::from_parts(idx, s.generation))
            })
            .collect();
        for id in ids.into_iter().rev() {
            self.destroy_slot_by_id(id);
        }
        if !self.hinstance.is_null() && !self.class_name_w.is_empty() {
            unsafe {
                let _ = (self.apis.user32.unregister_class_w)(
                    self.class_name_w.as_ptr(),
                    self.hinstance,
                );
            }
        }
    }
}
