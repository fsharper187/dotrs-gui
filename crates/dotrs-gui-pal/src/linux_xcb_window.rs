//! XCB 動的ロードマルチウィンドウ実装。

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_void;

use crate::bare_metal::validate_bgra_buffer;
use crate::error::{PalError, PalErrorKind, PalResult};
use crate::event::PalEvent;
use crate::linux_chrome::{LinuxWinMeta, XcbChromeExt};
use crate::linux_dl;
use crate::linux_xcb_events::{self as xcb_ev, XcbWindowSlot};
use crate::linux_xcb_ffi::{self as ffi, XcbFfi};
use crate::types::{
    CursorIcon, DPI_SCALE_100_Q8_8, DirtyRectPx, PalWindowId, RawSurfaceToken, WindowDescriptor,
    WindowKind, WindowSizePx, WindowVisibility,
};
use crate::window_ext::{FileDropQuota, ScreenPointPx, WindowChromeMode, clamp_dropped_paths};

pub(crate) const fn stale_err() -> PalError {
    PalError::from_static(
        PalErrorKind::StaleWindowId,
        "指定ウィンドウは既に破棄されているか無効です",
    )
}

pub(crate) struct XcbAtoms {
    pub(crate) wm_protocols: u32,
    pub(crate) wm_delete_window: u32,
    pub(crate) net_wm_name: u32,
    pub(crate) utf8_string: u32,
    pub(crate) net_wm_window_type: u32,
    pub(crate) net_wm_window_type_utility: u32,
    pub(crate) motif_wm_hints: u32,
    pub(crate) net_wm_state: u32,
    pub(crate) net_wm_state_fullscreen: u32,
    pub(crate) net_wm_state_max_h: u32,
    pub(crate) net_wm_state_max_v: u32,
    pub(crate) net_wm_state_above: u32,
    pub(crate) net_wm_moveresize: u32,
}

/// XCB（`libxcb.so.1` 単体動的ロード）バックエンドです。
pub(crate) struct XcbPal {
    pub(crate) ffi: XcbFfi,
    pub(crate) ext: XcbChromeExt,
    pub(crate) conn: *mut c_void,
    pub(crate) root: u32,
    root_visual: u32,
    root_depth: u8,
    black_pixel: u32,
    pub(crate) atoms: XcbAtoms,
    pub(crate) slots: Vec<XcbWindowSlot>,
    pub(crate) events: VecDeque<PalEvent>,
    scratch_bgra: Vec<u8>,
    clipboard: Option<String>,
    pub(crate) drop_quota: FileDropQuota,
}

impl XcbPal {
    /// `libxcb.so.1` を動的ロードして X11 サーバーへ接続します。
    pub(crate) fn try_create(soname_override: Option<&str>) -> PalResult<Self> {
        if soname_override.is_none() && linux_dl::getenv_non_empty(b"DISPLAY\0").is_none() {
            return Err(PalError::from_static(
                PalErrorKind::LoaderNotFound,
                "DISPLAY が未設定です",
            ));
        }
        let soname = soname_override.unwrap_or(ffi::DEFAULT_XCB_SONAME);
        let xf = XcbFfi::try_load(soname)?;
        let ext = XcbChromeExt::load(soname);
        let mut screen_num: i32 = 0;
        let conn = unsafe { (xf.connect)(core::ptr::null(), &mut screen_num) };
        if conn.is_null() {
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "XCB 接続の確保に失敗しました",
            ));
        }
        let err = unsafe { (xf.connection_has_error)(conn) };
        if err != 0 {
            unsafe { (xf.disconnect)(conn) };
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "X11 サーバーへ接続できませんでした",
            )
            .with_code(err));
        }
        let setup = unsafe { (xf.get_setup)(conn) };
        if setup.is_null() {
            unsafe { (xf.disconnect)(conn) };
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "XCB セットアップ情報取得失敗",
            ));
        }
        let mut iter = unsafe { (xf.setup_roots_iterator)(setup) };
        if screen_num > 0
            && let Some(next_fn) = xf.screen_next
        {
            for _ in 0..screen_num {
                if iter.rem <= 1 {
                    break;
                }
                unsafe { next_fn(&mut iter) };
            }
        }
        if iter.data.is_null() {
            unsafe { (xf.disconnect)(conn) };
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "有効な X11 スクリーンが見つかりません",
            ));
        }
        let screen = unsafe { *iter.data };
        let atoms = XcbAtoms {
            wm_protocols: Self::intern_atom(&xf, conn, b"WM_PROTOCOLS"),
            wm_delete_window: Self::intern_atom(&xf, conn, b"WM_DELETE_WINDOW"),
            net_wm_name: Self::intern_atom(&xf, conn, b"_NET_WM_NAME"),
            utf8_string: Self::intern_atom(&xf, conn, b"UTF8_STRING"),
            net_wm_window_type: Self::intern_atom(&xf, conn, b"_NET_WM_WINDOW_TYPE"),
            net_wm_window_type_utility: Self::intern_atom(
                &xf,
                conn,
                b"_NET_WM_WINDOW_TYPE_UTILITY",
            ),
            motif_wm_hints: Self::intern_atom(&xf, conn, b"_MOTIF_WM_HINTS"),
            net_wm_state: Self::intern_atom(&xf, conn, b"_NET_WM_STATE"),
            net_wm_state_fullscreen: Self::intern_atom(&xf, conn, b"_NET_WM_STATE_FULLSCREEN"),
            net_wm_state_max_h: Self::intern_atom(&xf, conn, b"_NET_WM_STATE_MAXIMIZED_HORZ"),
            net_wm_state_max_v: Self::intern_atom(&xf, conn, b"_NET_WM_STATE_MAXIMIZED_VERT"),
            net_wm_state_above: Self::intern_atom(&xf, conn, b"_NET_WM_STATE_ABOVE"),
            net_wm_moveresize: Self::intern_atom(&xf, conn, b"_NET_WM_MOVERESIZE"),
        };
        Ok(Self {
            ffi: xf,
            ext,
            conn,
            root: screen.root,
            root_visual: screen.root_visual,
            root_depth: screen.root_depth,
            black_pixel: screen.black_pixel,
            atoms,
            slots: Vec::new(),
            events: VecDeque::new(),
            scratch_bgra: Vec::new(),
            clipboard: None,
            drop_quota: FileDropQuota::DEFAULT,
        })
    }

    fn intern_atom(xf: &XcbFfi, conn: *mut c_void, name: &[u8]) -> u32 {
        let Ok(name_len) = u16::try_from(name.len()) else {
            return 0;
        };
        let cookie = unsafe { (xf.intern_atom)(conn, 0, name_len, name.as_ptr()) };
        let reply = unsafe { (xf.intern_atom_reply)(conn, cookie, core::ptr::null_mut()) };
        if reply.is_null() {
            return 0;
        }
        let atom = unsafe { (*reply).atom };
        linux_dl::free_c_ptr(reply.cast());
        atom
    }

    pub(crate) unsafe fn set_prop_u32(&self, xid: u32, prop: u32, ty: u32, data: &[u32]) {
        if prop != 0
            && ty != 0
            && let Ok(len) = u32::try_from(data.len())
        {
            let _ = unsafe {
                (self.ffi.change_property)(
                    self.conn,
                    ffi::XCB_PROP_MODE_REPLACE,
                    xid,
                    prop,
                    ty,
                    32,
                    len,
                    data.as_ptr().cast(),
                )
            };
        }
    }

    pub(crate) unsafe fn set_prop_bytes(&self, xid: u32, prop: u32, ty: u32, data: &[u8]) {
        if prop != 0 && ty != 0 {
            let len = u32::try_from(data.len()).unwrap_or(u32::MAX);
            let _ = unsafe {
                (self.ffi.change_property)(
                    self.conn,
                    ffi::XCB_PROP_MODE_REPLACE,
                    xid,
                    prop,
                    ty,
                    8,
                    len,
                    data.as_ptr().cast(),
                )
            };
        }
    }

    pub(crate) fn try_create_window(
        &mut self,
        desc: &WindowDescriptor<'_>,
    ) -> PalResult<PalWindowId> {
        if desc.width_px == 0 || desc.height_px == 0 {
            return Err(PalError::invalid_input(
                "ウィンドウ寸法は 1 以上である必要があります",
            ));
        }
        let owner = match desc.kind {
            WindowKind::MainWindow => None,
            WindowKind::ToolWindow { owner } => {
                if !self.is_window_alive(owner) {
                    return Err(PalError::from_static(
                        PalErrorKind::OwnerNotFound,
                        "ToolWindow の親ウィンドウが存在しません",
                    ));
                }
                Some(owner)
            }
        };
        let width_u16 = u16::try_from(desc.width_px)
            .map_err(|_| PalError::invalid_input("ウィンドウ幅が X11 上限超過"))?;
        let height_u16 = u16::try_from(desc.height_px)
            .map_err(|_| PalError::invalid_input("ウィンドウ高さが X11 上限超過"))?;
        let x_i16 = desc
            .x_px
            .unwrap_or(0)
            .clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        let y_i16 = desc
            .y_px
            .unwrap_or(0)
            .clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        let owner_xid = owner.and_then(|oid| self.slot(oid)).map(|s| s.xid);

        let xid = unsafe { (self.ffi.generate_id)(self.conn) };
        let gc = unsafe { (self.ffi.generate_id)(self.conn) };
        let mask = ffi::XCB_EVENT_MASK_EXPOSURE
            | ffi::XCB_EVENT_MASK_STRUCTURE_NOTIFY
            | ffi::XCB_EVENT_MASK_KEY_PRESS
            | ffi::XCB_EVENT_MASK_KEY_RELEASE
            | ffi::XCB_EVENT_MASK_BUTTON_PRESS
            | ffi::XCB_EVENT_MASK_BUTTON_RELEASE
            | ffi::XCB_EVENT_MASK_POINTER_MOTION
            | ffi::XCB_EVENT_MASK_FOCUS_CHANGE
            | ffi::XCB_EVENT_MASK_ENTER_WINDOW
            | ffi::XCB_EVENT_MASK_LEAVE_WINDOW;
        let values: [u32; 2] = [self.black_pixel, mask];
        unsafe {
            let _ = (self.ffi.create_window)(
                self.conn,
                self.root_depth,
                xid,
                self.root,
                x_i16,
                y_i16,
                width_u16,
                height_u16,
                0,
                ffi::XCB_WINDOW_CLASS_INPUT_OUTPUT,
                self.root_visual,
                ffi::XCB_CW_BACK_PIXEL | ffi::XCB_CW_EVENT_MASK,
                values.as_ptr(),
            );
            let _ = (self.ffi.create_gc)(self.conn, gc, xid, 0, core::ptr::null());
            if self.atoms.wm_delete_window != 0 {
                self.set_prop_u32(
                    xid,
                    self.atoms.wm_protocols,
                    ffi::XCB_ATOM_ATOM,
                    &[self.atoms.wm_delete_window],
                );
            }
            self.set_prop_bytes(
                xid,
                self.atoms.net_wm_name,
                self.atoms.utf8_string,
                desc.title.as_bytes(),
            );
            self.set_prop_bytes(
                xid,
                ffi::XCB_ATOM_WM_NAME,
                ffi::XCB_ATOM_STRING,
                desc.title.as_bytes(),
            );
            if !desc.resizable {
                let mut hints = [0u32; 18];
                if let Some(p) = hints.get_mut(0) {
                    *p = (1 << 4) | (1 << 5);
                }
                if let Some(p) = hints.get_mut(5) {
                    *p = desc.width_px;
                }
                if let Some(p) = hints.get_mut(6) {
                    *p = desc.height_px;
                }
                if let Some(p) = hints.get_mut(7) {
                    *p = desc.width_px;
                }
                if let Some(p) = hints.get_mut(8) {
                    *p = desc.height_px;
                }
                self.set_prop_u32(
                    xid,
                    ffi::XCB_ATOM_WM_NORMAL_HINTS,
                    ffi::XCB_ATOM_WM_NORMAL_HINTS,
                    &hints,
                );
            }
            if let Some(ox) = owner_xid {
                self.set_prop_u32(
                    xid,
                    ffi::XCB_ATOM_WM_TRANSIENT_FOR,
                    ffi::XCB_ATOM_WINDOW,
                    &[ox],
                );
                if self.atoms.net_wm_window_type_utility != 0 {
                    self.set_prop_u32(
                        xid,
                        self.atoms.net_wm_window_type,
                        ffi::XCB_ATOM_ATOM,
                        &[self.atoms.net_wm_window_type_utility],
                    );
                }
            }
            if desc.chrome_mode == WindowChromeMode::Frameless && self.atoms.motif_wm_hints != 0 {
                self.set_prop_u32(
                    xid,
                    self.atoms.motif_wm_hints,
                    self.atoms.motif_wm_hints,
                    &[2, 0, 0, 0, 0],
                );
            }
            if matches!(desc.visibility, WindowVisibility::Visible) {
                let _ = (self.ffi.map_window)(self.conn, xid);
            }
            let _ = (self.ffi.flush)(self.conn);
        }
        let meta = LinuxWinMeta::new(
            desc.chrome_mode,
            desc.resizable,
            desc.min_size_px,
            desc.max_size_px,
            ScreenPointPx::new(x_i16 as i32, y_i16 as i32),
            desc.always_on_top,
        );
        if let Some((idx, slot)) = self.slots.iter_mut().enumerate().find(|(_, s)| !s.alive) {
            let index = u32::try_from(idx)
                .map_err(|_| PalError::from_static(PalErrorKind::OutOfBounds, "上限超過"))?;
            slot.alive = true;
            slot.owner = owner;
            slot.xid = xid;
            slot.gc = gc;
            slot.width_px = desc.width_px;
            slot.height_px = desc.height_px;
            slot.meta = meta;
            return Ok(PalWindowId::from_parts(index, slot.generation));
        }
        let index = u32::try_from(self.slots.len())
            .map_err(|_| PalError::from_static(PalErrorKind::OutOfBounds, "上限超過"))?;
        self.slots.push(XcbWindowSlot {
            generation: 1,
            alive: true,
            owner,
            xid,
            gc,
            width_px: desc.width_px,
            height_px: desc.height_px,
            meta,
        });
        Ok(PalWindowId::from_parts(index, 1))
    }

    pub(crate) fn try_destroy_window(&mut self, window: PalWindowId) -> PalResult<()> {
        if !self.is_window_alive(window) {
            return Err(stale_err());
        }
        let mut stack = Vec::new();
        stack.push(window);
        while let Some(target) = stack.pop() {
            for idx in 0..self.slots.len() {
                if let Some(s) = self.slots.get(idx)
                    && s.alive
                    && s.owner == Some(target)
                    && let Ok(ci) = u32::try_from(idx)
                {
                    stack.push(PalWindowId::from_parts(ci, s.generation));
                }
            }
            self.destroy_single_slot(target);
        }
        unsafe {
            let _ = (self.ffi.flush)(self.conn);
        }
        Ok(())
    }

    pub(crate) fn is_window_alive(&self, window: PalWindowId) -> bool {
        self.slot(window).is_some()
    }

    pub(crate) fn try_window_size(&self, window: PalWindowId) -> PalResult<WindowSizePx> {
        let Some(s) = self.slot(window) else {
            return Err(stale_err());
        };
        Ok(WindowSizePx {
            width_px: s.width_px,
            height_px: s.height_px,
            dpi_scale_q8_8: DPI_SCALE_100_Q8_8,
        })
    }

    pub(crate) fn try_raw_surface_token(&self, window: PalWindowId) -> PalResult<RawSurfaceToken> {
        let Some(s) = self.slot(window) else {
            return Err(stale_err());
        };
        Ok(RawSurfaceToken::Xcb {
            connection: self.conn as usize,
            window: s.xid,
        })
    }

    pub(crate) fn try_present_dirty_rects(
        &mut self,
        window: PalWindowId,
        full_bgra8: &[u8],
        full_w: u32,
        full_h: u32,
        stride_bytes: u32,
        dirty_rects: &[DirtyRectPx],
    ) -> PalResult<()> {
        let src_stride = validate_bgra_buffer(full_bgra8, full_w, full_h, stride_bytes)?;
        let Some(slot) = self.slot(window) else {
            return Err(stale_err());
        };
        let (xid, gc, clip_w, clip_h) = (
            slot.xid,
            slot.gc,
            slot.width_px.min(full_w),
            slot.height_px.min(full_h),
        );
        xcb_ev::present_dirty_rects_xcb(
            &self.ffi,
            self.conn,
            xid,
            gc,
            self.root_depth,
            clip_w,
            clip_h,
            full_bgra8,
            src_stride,
            dirty_rects,
            &mut self.scratch_bgra,
        )
    }

    pub(crate) fn try_poll_event(&mut self) -> PalResult<Option<PalEvent>> {
        self.pump_events();
        Ok(self.events.pop_front())
    }

    pub(crate) fn try_wait_event_timeout(
        &mut self,
        timeout_micros: u64,
    ) -> PalResult<Option<PalEvent>> {
        self.pump_events();
        if let Some(ev) = self.events.pop_front() {
            return Ok(Some(ev));
        }
        unsafe {
            let _ = (self.ffi.flush)(self.conn);
            if linux_dl::wait_fd_readable((self.ffi.get_file_descriptor)(self.conn), timeout_micros)
            {
                self.pump_events();
            }
        }
        Ok(self.events.pop_front())
    }

    pub(crate) fn try_inject_event(&mut self, event: PalEvent) -> PalResult<()> {
        let ev = match event {
            PalEvent::FilesDropped {
                window,
                paths,
                x_px,
                y_px,
            } => PalEvent::FilesDropped {
                window,
                paths: clamp_dropped_paths(paths, self.drop_quota),
                x_px,
                y_px,
            },
            other => other,
        };
        self.events.push_back(ev);
        Ok(())
    }

    pub(crate) fn slot_mut(&mut self, id: PalWindowId) -> Option<&mut XcbWindowSlot> {
        let s = self.slots.get_mut(usize::try_from(id.index).ok()?)?;
        (s.alive && s.generation == id.generation && id.generation != 0).then_some(s)
    }

    pub(crate) fn try_clipboard_text(&mut self) -> PalResult<Option<String>> {
        Ok(self.clipboard.clone())
    }

    pub(crate) fn try_set_clipboard_text(&mut self, text: &str) -> PalResult<()> {
        self.clipboard = Some(String::from(text));
        Ok(())
    }

    pub(crate) fn try_set_cursor_icon(
        &mut self,
        window: PalWindowId,
        _: CursorIcon,
    ) -> PalResult<()> {
        self.is_window_alive(window)
            .then_some(())
            .ok_or_else(stale_err)
    }

    pub(crate) fn try_set_ime_cursor_rect(
        &mut self,
        window: PalWindowId,
        _: i32,
        _: i32,
        _: u32,
        _: u32,
    ) -> PalResult<()> {
        self.is_window_alive(window)
            .then_some(())
            .ok_or_else(stale_err)
    }

    fn pump_events(&mut self) {
        loop {
            let ev_ptr = unsafe { (self.ffi.poll_for_event)(self.conn) };
            if ev_ptr.is_null() {
                break;
            }
            xcb_ev::handle_raw_event(
                ev_ptr,
                self.atoms.wm_delete_window,
                &mut self.slots,
                &mut self.events,
            );
            linux_dl::free_c_ptr(ev_ptr.cast());
        }
    }

    fn destroy_single_slot(&mut self, id: PalWindowId) {
        let Ok(idx) = usize::try_from(id.index) else {
            return;
        };
        let Some(s) = self.slots.get_mut(idx) else {
            return;
        };
        if !s.alive || s.generation != id.generation || id.generation == 0 {
            return;
        }
        let (xid, gc) = (s.xid, s.gc);
        s.alive = false;
        s.owner = None;
        s.xid = 0;
        s.gc = 0;
        let next = s.generation.wrapping_add(1);
        s.generation = if next == 0 { 1 } else { next };
        unsafe {
            if gc != 0 {
                let _ = (self.ffi.free_gc)(self.conn, gc);
            }
            if xid != 0 {
                let _ = (self.ffi.destroy_window)(self.conn, xid);
            }
        }
    }

    pub(crate) fn slot(&self, id: PalWindowId) -> Option<&XcbWindowSlot> {
        let s = self.slots.get(usize::try_from(id.index).ok()?)?;
        (s.alive && s.generation == id.generation && id.generation != 0).then_some(s)
    }
}

impl Drop for XcbPal {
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
            self.destroy_single_slot(id);
        }
        if !self.conn.is_null() {
            unsafe {
                let _ = (self.ffi.flush)(self.conn);
                (self.ffi.disconnect)(self.conn);
            }
            self.conn = core::ptr::null_mut();
        }
    }
}
