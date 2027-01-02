//! Linux（XCB / Wayland）追加クローム・状態・リサイズ・スクリーン座標ヘルパ。

use core::ffi::c_void;

use crate::error::{PalError, PalResult};
use crate::event::PalEvent;
use crate::linux_dl::{self, SharedLib};
use crate::linux_wayland_ffi::{self as wl_ffi, WaylandFfi, WlArgument};
use crate::linux_xcb_ffi as xcb_ffi;
use crate::linux_xcb_window::{XcbPal, stale_err as xcb_stale_err};
use crate::types::PalWindowId;
use crate::window_ext::{FileDropQuota, ScreenPointPx, WindowChromeMode, WindowState};

pub(crate) const XDG_TOPLEVEL_MOVE: u32 = 5;
pub(crate) const XDG_TOPLEVEL_SET_MAXIMIZED: u32 = 9;
pub(crate) const XDG_TOPLEVEL_UNSET_MAXIMIZED: u32 = 10;
pub(crate) const XDG_TOPLEVEL_SET_FULLSCREEN: u32 = 11;
pub(crate) const XDG_TOPLEVEL_UNSET_FULLSCREEN: u32 = 12;
pub(crate) const XDG_TOPLEVEL_SET_MINIMIZED: u32 = 13;
pub(crate) const WL_POINTER_SET_CURSOR: u32 = 0;

pub(crate) const XCB_CONFIG_WINDOW_X: u16 = 1;
pub(crate) const XCB_CONFIG_WINDOW_Y: u16 = 2;
pub(crate) const XCB_CONFIG_WINDOW_WIDTH: u16 = 4;
pub(crate) const XCB_CONFIG_WINDOW_HEIGHT: u16 = 8;
pub(crate) const XCB_NET_WM_STATE_REMOVE: u32 = 0;
pub(crate) const XCB_NET_WM_STATE_ADD: u32 = 1;
pub(crate) const XCB_NET_WM_MOVERESIZE_MOVE: u32 = 8;

/// XCB 追加動的関数（`libxcb.so.1` から遅延解決・非必須）。
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct XcbGenericCookie {
    pub sequence: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct XcbTranslateCoordsReply {
    pub response_type: u8,
    pub same_screen: u8,
    pub sequence: u16,
    pub length: u32,
    pub child: u32,
    pub dst_x: i16,
    pub dst_y: i16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct XcbQueryPointerReply {
    pub response_type: u8,
    pub same_screen: u8,
    pub sequence: u16,
    pub length: u32,
    pub root: u32,
    pub child: u32,
    pub root_x: i16,
    pub root_y: i16,
    pub win_x: i16,
    pub win_y: i16,
    pub mask: u16,
}

pub(crate) type PfnXcbSendEvent =
    unsafe extern "C" fn(*mut c_void, u8, u32, u32, *const u8) -> xcb_ffi::XcbVoidCookie;
pub(crate) type PfnXcbTranslateCoords =
    unsafe extern "C" fn(*mut c_void, u32, u32, i16, i16) -> XcbGenericCookie;
pub(crate) type PfnXcbTranslateCoordsReply = unsafe extern "C" fn(
    *mut c_void,
    XcbGenericCookie,
    *mut *mut c_void,
) -> *mut XcbTranslateCoordsReply;
pub(crate) type PfnXcbQueryPointer = unsafe extern "C" fn(*mut c_void, u32) -> XcbGenericCookie;
pub(crate) type PfnXcbQueryPointerReply = unsafe extern "C" fn(
    *mut c_void,
    XcbGenericCookie,
    *mut *mut c_void,
) -> *mut XcbQueryPointerReply;

pub(crate) struct XcbChromeExt {
    _lib: Option<SharedLib>,
    pub(crate) send_event: Option<PfnXcbSendEvent>,
    pub(crate) translate_coords: Option<PfnXcbTranslateCoords>,
    pub(crate) translate_coords_reply: Option<PfnXcbTranslateCoordsReply>,
    pub(crate) query_pointer: Option<PfnXcbQueryPointer>,
    pub(crate) query_pointer_reply: Option<PfnXcbQueryPointerReply>,
}

impl XcbChromeExt {
    pub(crate) fn load(soname: &str) -> Self {
        let lib = SharedLib::try_open(soname).ok();
        let opt = |name: &[u8]| {
            lib.as_ref()
                .map(|l| l.opt_sym_ptr(name))
                .unwrap_or(core::ptr::null_mut())
        };
        let to_fn = |ptr: *mut c_void| (!ptr.is_null()).then_some(ptr);
        Self {
            send_event: to_fn(opt(b"xcb_send_event\0")).map(|p| unsafe { core::mem::transmute(p) }),
            translate_coords: to_fn(opt(b"xcb_translate_coordinates\0"))
                .map(|p| unsafe { core::mem::transmute(p) }),
            translate_coords_reply: to_fn(opt(b"xcb_translate_coordinates_reply\0"))
                .map(|p| unsafe { core::mem::transmute(p) }),
            query_pointer: to_fn(opt(b"xcb_query_pointer\0"))
                .map(|p| unsafe { core::mem::transmute(p) }),
            query_pointer_reply: to_fn(opt(b"xcb_query_pointer_reply\0"))
                .map(|p| unsafe { core::mem::transmute(p) }),
            _lib: lib,
        }
    }
}

pub(crate) fn xcb_pack_client_msg(window: u32, type_atom: u32, data: [u32; 5]) -> [u8; 32] {
    let mut buf = [0u8; 32];
    if let Some(slot) = buf.get_mut(0) {
        *slot = xcb_ffi::XCB_CLIENT_MESSAGE;
    }
    if let Some(slot) = buf.get_mut(1) {
        *slot = 32;
    }
    if let Some(s) = buf.get_mut(4..8) {
        s.copy_from_slice(&window.to_le_bytes());
    }
    if let Some(s) = buf.get_mut(8..12) {
        s.copy_from_slice(&type_atom.to_le_bytes());
    }
    for (i, v) in data.iter().enumerate() {
        let start = 12usize.saturating_add(i.saturating_mul(4));
        if let Some(s) = buf.get_mut(start..start.saturating_add(4)) {
            s.copy_from_slice(&v.to_le_bytes());
        }
    }
    buf
}

pub(crate) fn validate_icon_bgra8(w: u32, h: u32, pixels: &[u8]) -> PalResult<()> {
    if w == 0 || h == 0 {
        return Err(PalError::invalid_input("アイコン寸法は 1 以上が必要です"));
    }
    let expect = (w as usize)
        .checked_mul(h as usize)
        .and_then(|p| p.checked_mul(4));
    if expect != Some(pixels.len()) {
        return Err(PalError::invalid_input(
            "アイコンの BGRA8 バイト長が寸法と一致しません",
        ));
    }
    Ok(())
}

pub(crate) fn wl_apply_chrome_state(
    wf: &WaylandFfi,
    display: *mut c_void,
    tl: *mut c_void,
    prev: WindowState,
    next: WindowState,
) {
    if tl.is_null() || prev == next {
        return;
    }
    unsafe {
        if prev == WindowState::Fullscreen {
            wf.marshal_request(tl, XDG_TOPLEVEL_UNSET_FULLSCREEN, &mut []);
        } else if prev == WindowState::Maximized {
            wf.marshal_request(tl, XDG_TOPLEVEL_UNSET_MAXIMIZED, &mut []);
        }
        match next {
            WindowState::Normal => {}
            WindowState::Minimized => wf.marshal_request(tl, XDG_TOPLEVEL_SET_MINIMIZED, &mut []),
            WindowState::Maximized => wf.marshal_request(tl, XDG_TOPLEVEL_SET_MAXIMIZED, &mut []),
            WindowState::Fullscreen => wf.marshal_request(
                tl,
                XDG_TOPLEVEL_SET_FULLSCREEN,
                &mut [WlArgument {
                    o: core::ptr::null_mut(),
                }],
            ),
        }
        let _ = (wf.display_flush)(display);
    }
}

pub(crate) fn wl_set_min_max(
    wf: &WaylandFfi,
    display: *mut c_void,
    tl: *mut c_void,
    min_px: Option<(u32, u32)>,
    max_px: Option<(u32, u32)>,
) {
    if tl.is_null() {
        return;
    }
    let (mw, mh) = min_px.unwrap_or((0, 0));
    let (xw, xh) = max_px.unwrap_or((0, 0));
    unsafe {
        wf.marshal_request(
            tl,
            wl_ffi::XDG_TOPLEVEL_SET_MIN_SIZE,
            &mut [
                WlArgument {
                    i: mw.min(i32::MAX as u32) as i32,
                },
                WlArgument {
                    i: mh.min(i32::MAX as u32) as i32,
                },
            ],
        );
        wf.marshal_request(
            tl,
            wl_ffi::XDG_TOPLEVEL_SET_MAX_SIZE,
            &mut [
                WlArgument {
                    i: xw.min(i32::MAX as u32) as i32,
                },
                WlArgument {
                    i: xh.min(i32::MAX as u32) as i32,
                },
            ],
        );
        let _ = (wf.display_flush)(display);
    }
}

pub(crate) fn wl_hide_cursor(wf: &WaylandFfi, display: *mut c_void, pointer: *mut c_void) {
    if pointer.is_null() {
        return;
    }
    unsafe {
        wf.marshal_request(
            pointer,
            WL_POINTER_SET_CURSOR,
            &mut [
                WlArgument { u: 0 },
                WlArgument {
                    o: core::ptr::null_mut(),
                },
                WlArgument { i: 0 },
                WlArgument { i: 0 },
            ],
        );
        let _ = (wf.display_flush)(display);
    }
}

pub(crate) fn wl_begin_move(
    wf: &WaylandFfi,
    display: *mut c_void,
    tl: *mut c_void,
    seat: *mut c_void,
    serial: u32,
) {
    if tl.is_null() || seat.is_null() {
        return;
    }
    unsafe {
        wf.marshal_request(
            tl,
            XDG_TOPLEVEL_MOVE,
            &mut [WlArgument { o: seat }, WlArgument { u: serial }],
        );
        let _ = (wf.display_flush)(display);
    }
}

#[derive(Clone, Copy)]
pub(crate) struct LinuxWinMeta {
    pub(crate) chrome_mode: WindowChromeMode,
    pub(crate) state: WindowState,
    pub(crate) resizable: bool,
    pub(crate) min_size_px: Option<(u32, u32)>,
    pub(crate) max_size_px: Option<(u32, u32)>,
    pub(crate) pos: ScreenPointPx,
    pub(crate) always_on_top: bool,
}

impl LinuxWinMeta {
    pub(crate) const fn new(
        chrome_mode: WindowChromeMode,
        resizable: bool,
        min_size_px: Option<(u32, u32)>,
        max_size_px: Option<(u32, u32)>,
        pos: ScreenPointPx,
        always_on_top: bool,
    ) -> Self {
        Self {
            chrome_mode,
            state: WindowState::Normal,
            resizable,
            min_size_px,
            max_size_px,
            pos,
            always_on_top,
        }
    }
}

impl XcbPal {
    pub(crate) const fn file_drop_quota(&self) -> FileDropQuota {
        self.drop_quota
    }
    pub(crate) fn set_file_drop_quota(&mut self, q: FileDropQuota) {
        self.drop_quota = q;
    }
    pub(crate) fn try_window_chrome_mode(&self, w: PalWindowId) -> PalResult<WindowChromeMode> {
        Ok(self.slot(w).ok_or_else(xcb_stale_err)?.meta.chrome_mode)
    }
    pub(crate) fn try_set_window_chrome_mode(
        &mut self,
        w: PalWindowId,
        mode: WindowChromeMode,
    ) -> PalResult<()> {
        let xid = self.slot(w).ok_or_else(xcb_stale_err)?.xid;
        if let Some(s) = self.slot_mut(w) {
            s.meta.chrome_mode = mode;
        }
        let dec = if mode == WindowChromeMode::Frameless {
            0
        } else {
            1
        };
        unsafe {
            self.set_prop_u32(
                xid,
                self.atoms.motif_wm_hints,
                self.atoms.motif_wm_hints,
                &[2, 0, dec, 0, 0],
            );
            let _ = (self.ffi.flush)(self.conn);
        }
        Ok(())
    }
    pub(crate) fn try_window_state(&self, w: PalWindowId) -> PalResult<WindowState> {
        Ok(self.slot(w).ok_or_else(xcb_stale_err)?.meta.state)
    }
    fn send_wm_state(&self, xid: u32, add: bool, a1: u32, a2: u32) {
        if self.atoms.net_wm_state != 0
            && a1 != 0
            && let Some(send) = self.ext.send_event
        {
            let op = if add {
                XCB_NET_WM_STATE_ADD
            } else {
                XCB_NET_WM_STATE_REMOVE
            };
            let raw = xcb_pack_client_msg(xid, self.atoms.net_wm_state, [op, a1, a2, 1, 0]);
            unsafe {
                let _ = send(self.conn, 0, self.root, 0x0018_0000, raw.as_ptr());
                let _ = (self.ffi.flush)(self.conn);
            }
        }
    }
    pub(crate) fn try_set_window_state(
        &mut self,
        w: PalWindowId,
        st: WindowState,
    ) -> PalResult<()> {
        let (xid, prev) = {
            let s = self.slot(w).ok_or_else(xcb_stale_err)?;
            (s.xid, s.meta.state)
        };
        if prev != st {
            if let Some(s) = self.slot_mut(w) {
                s.meta.state = st;
            }
            self.send_wm_state(
                xid,
                st == WindowState::Fullscreen,
                self.atoms.net_wm_state_fullscreen,
                0,
            );
            self.send_wm_state(
                xid,
                st == WindowState::Maximized,
                self.atoms.net_wm_state_max_h,
                self.atoms.net_wm_state_max_v,
            );
            self.events.push_back(PalEvent::WindowStateChanged {
                window: w,
                state: st,
            });
        }
        Ok(())
    }
    pub(crate) fn try_is_window_resizable(&self, w: PalWindowId) -> PalResult<bool> {
        Ok(self.slot(w).ok_or_else(xcb_stale_err)?.meta.resizable)
    }
    fn apply_size_hints(&self, xid: u32, min_px: Option<(u32, u32)>, max_px: Option<(u32, u32)>) {
        let mut hints = [0u32; 18];
        let mut flags = 0u32;
        if let Some((mw, mh)) = min_px {
            flags |= 1 << 4;
            if let Some(p) = hints.get_mut(5) {
                *p = mw;
            }
            if let Some(p) = hints.get_mut(6) {
                *p = mh;
            }
        }
        if let Some((xw, xh)) = max_px {
            flags |= 1 << 5;
            if let Some(p) = hints.get_mut(7) {
                *p = xw;
            }
            if let Some(p) = hints.get_mut(8) {
                *p = xh;
            }
        }
        if let Some(p) = hints.get_mut(0) {
            *p = flags;
        }
        unsafe {
            self.set_prop_u32(
                xid,
                xcb_ffi::XCB_ATOM_WM_NORMAL_HINTS,
                xcb_ffi::XCB_ATOM_WM_NORMAL_HINTS,
                &hints,
            );
            let _ = (self.ffi.flush)(self.conn);
        }
    }
    pub(crate) fn try_set_window_resizable(&mut self, w: PalWindowId, res: bool) -> PalResult<()> {
        let (xid, wp, hp, mn, mx) = {
            let s = self.slot_mut(w).ok_or_else(xcb_stale_err)?;
            s.meta.resizable = res;
            (
                s.xid,
                s.width_px,
                s.height_px,
                s.meta.min_size_px,
                s.meta.max_size_px,
            )
        };
        if res {
            self.apply_size_hints(xid, mn, mx);
        } else {
            self.apply_size_hints(xid, Some((wp, hp)), Some((wp, hp)));
        }
        Ok(())
    }
    pub(crate) fn try_set_window_min_max_size(
        &mut self,
        w: PalWindowId,
        mn: Option<(u32, u32)>,
        mx: Option<(u32, u32)>,
    ) -> PalResult<()> {
        let (xid, res) = {
            let s = self.slot_mut(w).ok_or_else(xcb_stale_err)?;
            s.meta.min_size_px = mn;
            s.meta.max_size_px = mx;
            (s.xid, s.meta.resizable)
        };
        if res {
            self.apply_size_hints(xid, mn, mx);
        }
        Ok(())
    }
    pub(crate) fn try_set_window_title(&mut self, w: PalWindowId, title: &str) -> PalResult<()> {
        let xid = self.slot(w).ok_or_else(xcb_stale_err)?.xid;
        unsafe {
            self.set_prop_bytes(
                xid,
                self.atoms.net_wm_name,
                self.atoms.utf8_string,
                title.as_bytes(),
            );
            self.set_prop_bytes(
                xid,
                xcb_ffi::XCB_ATOM_WM_NAME,
                xcb_ffi::XCB_ATOM_STRING,
                title.as_bytes(),
            );
            let _ = (self.ffi.flush)(self.conn);
        }
        Ok(())
    }
    pub(crate) fn try_set_window_icon_bgra8(
        &mut self,
        w: PalWindowId,
        iw: u32,
        ih: u32,
        px: &[u8],
    ) -> PalResult<()> {
        validate_icon_bgra8(iw, ih, px)?;
        self.is_window_alive(w)
            .then_some(())
            .ok_or_else(xcb_stale_err)
    }
    pub(crate) fn try_set_window_always_on_top(
        &mut self,
        w: PalWindowId,
        top: bool,
    ) -> PalResult<()> {
        let xid = {
            let s = self.slot_mut(w).ok_or_else(xcb_stale_err)?;
            s.meta.always_on_top = top;
            s.xid
        };
        self.send_wm_state(xid, top, self.atoms.net_wm_state_above, 0);
        Ok(())
    }
    pub(crate) fn try_begin_window_drag_move(&mut self, w: PalWindowId) -> PalResult<()> {
        let (xid, st) = {
            let s = self.slot(w).ok_or_else(xcb_stale_err)?;
            (s.xid, s.meta.state)
        };
        if st != WindowState::Fullscreen
            && self.atoms.net_wm_moveresize != 0
            && let Some(send) = self.ext.send_event
        {
            let (mut rx, mut ry) = (0u32, 0u32);
            if let (Some(qp), Some(qpr)) = (self.ext.query_pointer, self.ext.query_pointer_reply) {
                let ck = unsafe { qp(self.conn, self.root) };
                let rp = unsafe { qpr(self.conn, ck, core::ptr::null_mut()) };
                if !rp.is_null() {
                    rx = unsafe { (*rp).root_x as i32 as u32 };
                    ry = unsafe { (*rp).root_y as i32 as u32 };
                    linux_dl::free_c_ptr(rp.cast());
                }
            }
            let raw = xcb_pack_client_msg(
                xid,
                self.atoms.net_wm_moveresize,
                [rx, ry, XCB_NET_WM_MOVERESIZE_MOVE, 1, 1],
            );
            unsafe {
                let _ = send(self.conn, 0, self.root, 0x0018_0000, raw.as_ptr());
                let _ = (self.ffi.flush)(self.conn);
            }
        }
        Ok(())
    }
}
