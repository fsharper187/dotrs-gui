//! Linux（Wayland / XCB）ファイルドロップ URI デコードおよびクォータ補助。

use alloc::string::String;
use alloc::vec::Vec;

use crate::error::{PalError, PalResult};
use crate::event::PalEvent;
use crate::linux_chrome as lchrome;
use crate::linux_dl;
use crate::linux_wayland_ffi::{self as wl_ffi, WlArgument};
use crate::linux_wayland_window::{WaylandPal, stale_err as wl_stale_err};
use crate::linux_xcb_window::{XcbPal, stale_err as xcb_stale_err};
use crate::types::PalWindowId;
use crate::window_ext::{
    FileDropQuota, ScreenPointPx, ScreenRectPx, WindowChromeMode, WindowState,
    try_push_dropped_path,
};

/// `text/uri-list` テキストを `FileDropQuota` 付きローカル UTF-8 パス配列へ変換します。
#[allow(dead_code)]
pub(crate) fn parse_uri_list_with_quota(raw: &[u8], quota: FileDropQuota) -> Vec<String> {
    let mut out = Vec::new();
    let mut used = 0usize;
    let Ok(text) = core::str::from_utf8(raw) else {
        return out;
    };
    for line in text.split('\n') {
        let trimmed = line.trim_end_matches('\r').trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let path_part = if let Some(rest) = trimmed.strip_prefix("file://localhost") {
            rest
        } else if let Some(rest) = trimmed.strip_prefix("file://") {
            rest
        } else {
            continue;
        };
        let decoded = percent_decode_utf8(path_part);
        if decoded.is_empty() {
            continue;
        }
        if !try_push_dropped_path(&mut out, &mut used, decoded, quota) {
            break;
        }
    }
    out
}

#[allow(dead_code)]
fn percent_decode_utf8(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let Some(&b) = bytes.get(i) else {
            break;
        };
        if b == b'%'
            && let (Some(&hi), Some(&lo)) = (
                bytes.get(i.saturating_add(1)),
                bytes.get(i.saturating_add(2)),
            )
            && let (Some(h), Some(l)) = (hex_nibble(hi), hex_nibble(lo))
        {
            out.push((h << 4) | l);
            i = i.saturating_add(3);
            continue;
        }
        out.push(b);
        i = i.saturating_add(1);
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[allow(dead_code)]
const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

impl WaylandPal {
    pub(crate) const fn file_drop_quota(&self) -> FileDropQuota {
        self.drop_quota
    }
    pub(crate) fn set_file_drop_quota(&mut self, q: FileDropQuota) {
        self.drop_quota = q;
    }
    pub(crate) fn try_window_chrome_mode(&self, w: PalWindowId) -> PalResult<WindowChromeMode> {
        Ok(self.slot(w).ok_or_else(wl_stale_err)?.meta.chrome_mode)
    }
    pub(crate) fn try_set_window_chrome_mode(
        &mut self,
        w: PalWindowId,
        mode: WindowChromeMode,
    ) -> PalResult<()> {
        self.slot_mut(w).ok_or_else(wl_stale_err)?.meta.chrome_mode = mode;
        Ok(())
    }
    pub(crate) fn try_window_state(&self, w: PalWindowId) -> PalResult<WindowState> {
        Ok(self.slot(w).ok_or_else(wl_stale_err)?.meta.state)
    }
    pub(crate) fn try_set_window_state(
        &mut self,
        w: PalWindowId,
        st: WindowState,
    ) -> PalResult<()> {
        let idx = usize::try_from(w.index).map_err(|_| wl_stale_err())?;
        let s = self
            .slots
            .get_mut(idx)
            .filter(|x| x.alive && x.generation == w.generation)
            .ok_or_else(wl_stale_err)?;
        let prev = s.meta.state;
        if prev != st {
            s.meta.state = st;
            lchrome::wl_apply_chrome_state(&self.ffi, self.display, s.xdg_toplevel, prev, st);
            self.state.push_event(PalEvent::WindowStateChanged {
                window: w,
                state: st,
            });
        }
        Ok(())
    }
    pub(crate) fn try_is_window_resizable(&self, w: PalWindowId) -> PalResult<bool> {
        Ok(self.slot(w).ok_or_else(wl_stale_err)?.meta.resizable)
    }
    pub(crate) fn try_set_window_resizable(&mut self, w: PalWindowId, res: bool) -> PalResult<()> {
        let sz = self.try_window_size(w)?;
        let idx = usize::try_from(w.index).map_err(|_| wl_stale_err())?;
        let s = self
            .slots
            .get_mut(idx)
            .filter(|x| x.alive && x.generation == w.generation)
            .ok_or_else(wl_stale_err)?;
        s.meta.resizable = res;
        let (min_px, max_px) = if res {
            (s.meta.min_size_px, s.meta.max_size_px)
        } else {
            (
                Some((sz.width_px, sz.height_px)),
                Some((sz.width_px, sz.height_px)),
            )
        };
        lchrome::wl_set_min_max(&self.ffi, self.display, s.xdg_toplevel, min_px, max_px);
        Ok(())
    }
    pub(crate) fn try_set_window_min_max_size(
        &mut self,
        w: PalWindowId,
        min_px: Option<(u32, u32)>,
        max_px: Option<(u32, u32)>,
    ) -> PalResult<()> {
        let idx = usize::try_from(w.index).map_err(|_| wl_stale_err())?;
        let s = self
            .slots
            .get_mut(idx)
            .filter(|x| x.alive && x.generation == w.generation)
            .ok_or_else(wl_stale_err)?;
        s.meta.min_size_px = min_px;
        s.meta.max_size_px = max_px;
        if s.meta.resizable {
            lchrome::wl_set_min_max(&self.ffi, self.display, s.xdg_toplevel, min_px, max_px);
        }
        Ok(())
    }
    pub(crate) fn try_window_position_px(&self, w: PalWindowId) -> PalResult<ScreenPointPx> {
        Ok(self.slot(w).ok_or_else(wl_stale_err)?.meta.pos)
    }
    pub(crate) fn try_set_window_position_px(
        &mut self,
        w: PalWindowId,
        x: i32,
        y: i32,
    ) -> PalResult<()> {
        self.slot_mut(w).ok_or_else(wl_stale_err)?.meta.pos = ScreenPointPx::new(x, y);
        Ok(())
    }
    pub(crate) fn try_set_window_size_px(
        &mut self,
        w: PalWindowId,
        wp: u32,
        hp: u32,
    ) -> PalResult<()> {
        if wp == 0 || hp == 0 {
            return Err(PalError::invalid_input("ウィンドウ寸法は 1 以上が必要です"));
        }
        let s = self.slot_mut(w).ok_or_else(wl_stale_err)?;
        if !s.ctx_ptr.is_null() {
            unsafe {
                (*s.ctx_ptr).width_px.set(wp);
                (*s.ctx_ptr).height_px.set(hp);
            }
        }
        Ok(())
    }
    pub(crate) fn try_set_window_bounds_px(
        &mut self,
        w: PalWindowId,
        x: i32,
        y: i32,
        wp: u32,
        hp: u32,
    ) -> PalResult<()> {
        self.try_set_window_position_px(w, x, y)?;
        self.try_set_window_size_px(w, wp, hp)
    }
    pub(crate) fn try_center_window_on_screen(&mut self, w: PalWindowId) -> PalResult<()> {
        self.is_window_alive(w)
            .then_some(())
            .ok_or_else(wl_stale_err)
    }
    pub(crate) fn try_set_window_title(&mut self, w: PalWindowId, title: &str) -> PalResult<()> {
        let s = self.slot(w).ok_or_else(wl_stale_err)?;
        if !s.xdg_toplevel.is_null() {
            let c = linux_dl::to_c_bytes(title);
            unsafe {
                self.ffi.marshal_request(
                    s.xdg_toplevel,
                    wl_ffi::XDG_TOPLEVEL_SET_TITLE,
                    &mut [WlArgument { s: c.as_ptr() }],
                );
                let _ = (self.ffi.display_flush)(self.display);
            }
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
        lchrome::validate_icon_bgra8(iw, ih, px)?;
        self.is_window_alive(w)
            .then_some(())
            .ok_or_else(wl_stale_err)
    }
    pub(crate) fn try_set_window_always_on_top(
        &mut self,
        w: PalWindowId,
        top: bool,
    ) -> PalResult<()> {
        self.slot_mut(w)
            .ok_or_else(wl_stale_err)?
            .meta
            .always_on_top = top;
        Ok(())
    }
    pub(crate) fn try_begin_window_drag_move(&mut self, w: PalWindowId) -> PalResult<()> {
        let s = self.slot(w).ok_or_else(wl_stale_err)?;
        if s.meta.state != WindowState::Fullscreen {
            lchrome::wl_begin_move(
                &self.ffi,
                self.display,
                s.xdg_toplevel,
                self.state.seat.get(),
                self.state.last_serial.get(),
            );
        }
        Ok(())
    }
    pub(crate) fn try_window_client_screen_rect(&self, w: PalWindowId) -> PalResult<ScreenRectPx> {
        let sz = self.try_window_size(w)?;
        let pos = self.try_window_position_px(w)?;
        Ok(ScreenRectPx::new(
            pos.x_px,
            pos.y_px,
            sz.width_px,
            sz.height_px,
        ))
    }
    pub(crate) fn try_topmost_window_at_screen_point(
        &self,
        pt: ScreenPointPx,
        exclude: Option<PalWindowId>,
    ) -> PalResult<Option<(PalWindowId, ScreenPointPx)>> {
        if let Some(pf) = self.state.pointer_focus.get()
            && Some(pf) != exclude
            && let Ok(r) = self.try_window_client_screen_rect(pf)
            && r.contains(pt)
        {
            return Ok(Some((
                pf,
                ScreenPointPx::new(
                    pt.x_px.saturating_sub(r.x_px),
                    pt.y_px.saturating_sub(r.y_px),
                ),
            )));
        }
        Ok(None)
    }
}

impl XcbPal {
    pub(crate) fn try_window_position_px(&self, w: PalWindowId) -> PalResult<ScreenPointPx> {
        let s = self.slot(w).ok_or_else(xcb_stale_err)?;
        if let (Some(tc), Some(tcr)) = (self.ext.translate_coords, self.ext.translate_coords_reply)
        {
            let ck = unsafe { tc(self.conn, s.xid, self.root, 0, 0) };
            let rp = unsafe { tcr(self.conn, ck, core::ptr::null_mut()) };
            if !rp.is_null() {
                let (dx, dy) = unsafe { ((*rp).dst_x as i32, (*rp).dst_y as i32) };
                linux_dl::free_c_ptr(rp.cast());
                return Ok(ScreenPointPx::new(dx, dy));
            }
        }
        Ok(s.meta.pos)
    }
    pub(crate) fn try_set_window_position_px(
        &mut self,
        w: PalWindowId,
        x: i32,
        y: i32,
    ) -> PalResult<()> {
        let xid = {
            let s = self.slot_mut(w).ok_or_else(xcb_stale_err)?;
            s.meta.pos = ScreenPointPx::new(x, y);
            s.xid
        };
        let vals = [x as u32, y as u32];
        unsafe {
            let _ = (self.ffi.configure_window)(
                self.conn,
                xid,
                lchrome::XCB_CONFIG_WINDOW_X | lchrome::XCB_CONFIG_WINDOW_Y,
                vals.as_ptr(),
            );
            let _ = (self.ffi.flush)(self.conn);
        }
        Ok(())
    }
    pub(crate) fn try_set_window_size_px(
        &mut self,
        w: PalWindowId,
        wp: u32,
        hp: u32,
    ) -> PalResult<()> {
        if wp == 0 || hp == 0 {
            return Err(PalError::invalid_input("ウィンドウ寸法は 1 以上が必要です"));
        }
        let xid = {
            let s = self.slot_mut(w).ok_or_else(xcb_stale_err)?;
            s.width_px = wp;
            s.height_px = hp;
            s.xid
        };
        let vals = [wp, hp];
        unsafe {
            let _ = (self.ffi.configure_window)(
                self.conn,
                xid,
                lchrome::XCB_CONFIG_WINDOW_WIDTH | lchrome::XCB_CONFIG_WINDOW_HEIGHT,
                vals.as_ptr(),
            );
            let _ = (self.ffi.flush)(self.conn);
        }
        Ok(())
    }
    pub(crate) fn try_set_window_bounds_px(
        &mut self,
        w: PalWindowId,
        x: i32,
        y: i32,
        wp: u32,
        hp: u32,
    ) -> PalResult<()> {
        self.try_set_window_position_px(w, x, y)?;
        self.try_set_window_size_px(w, wp, hp)
    }
    pub(crate) fn try_center_window_on_screen(&mut self, w: PalWindowId) -> PalResult<()> {
        self.is_window_alive(w)
            .then_some(())
            .ok_or_else(xcb_stale_err)
    }
    pub(crate) fn try_window_client_screen_rect(&self, w: PalWindowId) -> PalResult<ScreenRectPx> {
        let pos = self.try_window_position_px(w)?;
        let sz = self.try_window_size(w)?;
        Ok(ScreenRectPx::new(
            pos.x_px,
            pos.y_px,
            sz.width_px,
            sz.height_px,
        ))
    }
    pub(crate) fn try_topmost_window_at_screen_point(
        &self,
        pt: ScreenPointPx,
        exclude: Option<PalWindowId>,
    ) -> PalResult<Option<(PalWindowId, ScreenPointPx)>> {
        for (idx, s) in self.slots.iter().enumerate().rev() {
            if !s.alive {
                continue;
            }
            let Ok(i) = u32::try_from(idx) else { continue };
            let id = PalWindowId::from_parts(i, s.generation);
            if Some(id) == exclude {
                continue;
            }
            if let Ok(r) = self.try_window_client_screen_rect(id)
                && r.contains(pt)
            {
                return Ok(Some((
                    id,
                    ScreenPointPx::new(
                        pt.x_px.saturating_sub(r.x_px),
                        pt.y_px.saturating_sub(r.y_px),
                    ),
                )));
            }
        }
        Ok(None)
    }
}
