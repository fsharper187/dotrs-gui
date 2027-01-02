//! Wayland 動的ロードマルチウィンドウ・`wl_shm` Dirty 転送実装。

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::Cell;
use core::ffi::c_void;

use crate::bare_metal::validate_bgra_buffer;
use crate::error::{PalError, PalErrorKind, PalResult};
use crate::event::PalEvent;
use crate::linux_chrome::{self as lchrome, LinuxWinMeta};
use crate::linux_dl::{self, AnonShmBuffer};
use crate::linux_wayland_events::{
    REG_LISTENER, SEAT_LISTENER, SURF_LISTENER, TL_LISTENER, WM_LISTENER, WaylandSharedState,
    WaylandWindowCtx,
};
use crate::linux_wayland_ffi::{self as ffi, WaylandFfi, WlArgument};
use crate::types::{
    CursorIcon, DPI_SCALE_100_Q8_8, DirtyRectPx, PalWindowId, RawSurfaceToken, WindowDescriptor,
    WindowKind, WindowSizePx, WindowVisibility,
};
use crate::window_ext::{FileDropQuota, ScreenPointPx, clamp_dropped_paths};

pub(crate) const fn stale_err() -> PalError {
    PalError::from_static(
        PalErrorKind::StaleWindowId,
        "指定ウィンドウは既に破棄されているか無効です",
    )
}

const fn oob(msg: &'static str) -> PalError {
    PalError::from_static(PalErrorKind::OutOfBounds, msg)
}

pub(crate) struct WaylandWindowSlot {
    pub(crate) generation: u32,
    pub(crate) alive: bool,
    pub(crate) owner: Option<PalWindowId>,
    pub(crate) visible: bool,
    pub(crate) wl_surface: *mut c_void,
    pub(crate) xdg_surface: *mut c_void,
    pub(crate) xdg_toplevel: *mut c_void,
    pub(crate) shm: Option<AnonShmBuffer>,
    pub(crate) shm_pool: *mut c_void,
    pub(crate) wl_buffer: *mut c_void,
    pub(crate) shm_w: u32,
    pub(crate) shm_h: u32,
    pub(crate) ctx_ptr: *mut WaylandWindowCtx,
    pub(crate) meta: LinuxWinMeta,
}

/// Wayland（`libwayland-client.so.0` 動的ロード）バックエンドです。
pub(crate) struct WaylandPal {
    pub(crate) ffi: Box<WaylandFfi>,
    pub(crate) display: *mut c_void,
    pub(crate) registry: *mut c_void,
    pub(crate) state: Box<WaylandSharedState>,
    pub(crate) slots: Vec<WaylandWindowSlot>,
    pub(crate) clipboard: Option<String>,
    pub(crate) drop_quota: FileDropQuota,
}

impl WaylandPal {
    /// `libwayland-client` を動的ロードしてコンポジタへ接続します。
    pub(crate) fn try_create(soname_override: Option<&str>) -> PalResult<Self> {
        if soname_override.is_none() && linux_dl::getenv_non_empty(b"WAYLAND_DISPLAY\0").is_none() {
            return Err(PalError::from_static(
                PalErrorKind::LoaderNotFound,
                "WAYLAND_DISPLAY が未設定です",
            ));
        }
        let wf = Box::new(WaylandFfi::try_load(
            soname_override.unwrap_or(ffi::DEFAULT_WAYLAND_SONAME),
        )?);
        let display = unsafe { (wf.display_connect)(core::ptr::null()) };
        if display.is_null() {
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "Wayland ディスプレイ接続失敗",
            ));
        }
        let state = Box::new(WaylandSharedState::new(&*wf as *const WaylandFfi));
        let registry = unsafe {
            wf.marshal_constructor(
                display,
                ffi::WL_DISPLAY_GET_REGISTRY,
                wf.iface_registry,
                1,
                &mut [WlArgument { n: 0 }],
            )
        };
        let pal = Self {
            ffi: wf,
            display,
            registry,
            state,
            slots: Vec::new(),
            clipboard: None,
            drop_quota: FileDropQuota::DEFAULT,
        };
        if pal.registry.is_null() {
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "wl_registry 取得失敗",
            ));
        }
        let sp = (&*pal.state as *const WaylandSharedState).cast_mut().cast();
        unsafe {
            let _ = (pal.ffi.proxy_add_listener)(
                pal.registry,
                core::ptr::from_ref(&REG_LISTENER).cast(),
                sp,
            );
            let _ = (pal.ffi.display_roundtrip)(pal.display);
        }
        if pal.state.compositor.get().is_null()
            || pal.state.shm.get().is_null()
            || pal.state.xdg_wm_base.get().is_null()
        {
            return Err(PalError::from_static(
                PalErrorKind::Unsupported,
                "必須 Wayland グローバル不足",
            ));
        }
        unsafe {
            let _ = (pal.ffi.proxy_add_listener)(
                pal.state.xdg_wm_base.get(),
                core::ptr::from_ref(&WM_LISTENER).cast(),
                sp,
            );
            if !pal.state.seat.get().is_null() {
                let _ = (pal.ffi.proxy_add_listener)(
                    pal.state.seat.get(),
                    core::ptr::from_ref(&SEAT_LISTENER).cast(),
                    sp,
                );
                let _ = (pal.ffi.display_roundtrip)(pal.display);
            }
        }
        Ok(pal)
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
            WindowKind::ToolWindow { owner } if self.is_window_alive(owner) => Some(owner),
            WindowKind::ToolWindow { .. } => {
                return Err(PalError::from_static(
                    PalErrorKind::OwnerNotFound,
                    "親ウィンドウ不在",
                ));
            }
        };
        let (slot_idx, generation) = self.alloc_slot_id()?;
        let id = PalWindowId::from_parts(slot_idx, generation);
        let wl_surface = unsafe {
            self.ffi.marshal_constructor(
                self.state.compositor.get(),
                ffi::WL_COMPOSITOR_CREATE_SURFACE,
                self.ffi.iface_surface,
                self.state.compositor_ver.get(),
                &mut [WlArgument { n: 0 }],
            )
        };
        if wl_surface.is_null() {
            return Err(PalError::from_static(
                PalErrorKind::WindowCreationFailed,
                "wl_surface 生成失敗",
            ));
        }
        let ctx_ptr = Box::into_raw(Box::new(WaylandWindowCtx {
            state: &*self.state as *const WaylandSharedState,
            id,
            width_px: Cell::new(desc.width_px),
            height_px: Cell::new(desc.height_px),
        }));
        self.state.surface_map.borrow_mut().push((wl_surface, id));
        let visible = matches!(desc.visibility, WindowVisibility::Visible);
        let (mut xdg_surface, mut xdg_toplevel) = (core::ptr::null_mut(), core::ptr::null_mut());
        if visible {
            let owner_tl = owner
                .and_then(|oid| self.slot(oid))
                .map(|s| s.xdg_toplevel)
                .unwrap_or(core::ptr::null_mut());
            match unsafe { self.init_xdg_toplevel(wl_surface, ctx_ptr, desc, owner_tl) } {
                Ok((xs, tl)) => {
                    xdg_surface = xs;
                    xdg_toplevel = tl;
                }
                Err(e) => {
                    self.state.unregister_window(id);
                    unsafe {
                        self.ffi
                            .marshal_destroy(wl_surface, ffi::WL_SURFACE_DESTROY);
                        drop(Box::from_raw(ctx_ptr));
                    }
                    return Err(e);
                }
            }
        }
        let slot = WaylandWindowSlot {
            generation,
            alive: true,
            owner,
            visible,
            wl_surface,
            xdg_surface,
            xdg_toplevel,
            shm: None,
            shm_pool: core::ptr::null_mut(),
            wl_buffer: core::ptr::null_mut(),
            shm_w: 0,
            shm_h: 0,
            ctx_ptr,
            meta: LinuxWinMeta::new(
                desc.chrome_mode,
                desc.resizable,
                desc.min_size_px,
                desc.max_size_px,
                ScreenPointPx::new(desc.x_px.unwrap_or(0), desc.y_px.unwrap_or(0)),
                desc.always_on_top,
            ),
        };
        if let Some(dst) = self.slots.get_mut(slot_idx as usize) {
            *dst = slot;
        } else {
            self.slots.push(slot);
        }
        Ok(id)
    }

    unsafe fn init_xdg_toplevel(
        &self,
        wl_surface: *mut c_void,
        ctx_ptr: *mut WaylandWindowCtx,
        desc: &WindowDescriptor<'_>,
        owner_tl: *mut c_void,
    ) -> PalResult<(*mut c_void, *mut c_void)> {
        let xs = unsafe {
            self.ffi.marshal_constructor(
                self.state.xdg_wm_base.get(),
                ffi::XDG_WM_BASE_GET_XDG_SURFACE,
                &ffi::XDG_SURFACE_INTERFACE,
                1,
                &mut [WlArgument { n: 0 }, WlArgument { o: wl_surface }],
            )
        };
        if xs.is_null() {
            return Err(PalError::from_static(
                PalErrorKind::WindowCreationFailed,
                "xdg_surface 生成失敗",
            ));
        }
        unsafe {
            let _ = (self.ffi.proxy_add_listener)(
                xs,
                core::ptr::from_ref(&SURF_LISTENER).cast(),
                ctx_ptr.cast(),
            );
        }
        let tl = unsafe {
            self.ffi.marshal_constructor(
                xs,
                ffi::XDG_SURFACE_GET_TOPLEVEL,
                &ffi::XDG_TOPLEVEL_INTERFACE,
                1,
                &mut [WlArgument { n: 0 }],
            )
        };
        if tl.is_null() {
            unsafe { self.ffi.marshal_destroy(xs, ffi::XDG_SURFACE_DESTROY) };
            return Err(PalError::from_static(
                PalErrorKind::WindowCreationFailed,
                "xdg_toplevel 生成失敗",
            ));
        }
        unsafe {
            let _ = (self.ffi.proxy_add_listener)(
                tl,
                core::ptr::from_ref(&TL_LISTENER).cast(),
                ctx_ptr.cast(),
            );
            self.ffi.configure_toplevel(
                self.display,
                wl_surface,
                tl,
                desc.title,
                desc.resizable,
                desc.width_px,
                desc.height_px,
                owner_tl,
            );
        }
        Ok((xs, tl))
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
            let _ = (self.ffi.display_flush)(self.display);
        }
        Ok(())
    }

    pub(crate) fn is_window_alive(&self, window: PalWindowId) -> bool {
        self.slot(window).is_some()
    }

    pub(crate) fn try_window_size(&self, window: PalWindowId) -> PalResult<WindowSizePx> {
        let Some(slot) = self.slot(window) else {
            return Err(stale_err());
        };
        let ctx = unsafe { &*slot.ctx_ptr };
        Ok(WindowSizePx {
            width_px: ctx.width_px.get(),
            height_px: ctx.height_px.get(),
            dpi_scale_q8_8: DPI_SCALE_100_Q8_8,
        })
    }

    pub(crate) fn try_raw_surface_token(&self, window: PalWindowId) -> PalResult<RawSurfaceToken> {
        let Some(slot) = self.slot(window) else {
            return Err(stale_err());
        };
        Ok(RawSurfaceToken::Wayland {
            display: self.display as usize,
            surface: slot.wl_surface as usize,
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
        let Some(idx) = usize::try_from(window.index).ok() else {
            return Err(stale_err());
        };
        let (win_w, win_h, visible, wl_surface) = {
            let Some(slot) = self.slot(window) else {
                return Err(stale_err());
            };
            let ctx = unsafe { &*slot.ctx_ptr };
            (
                ctx.width_px.get(),
                ctx.height_px.get(),
                slot.visible,
                slot.wl_surface,
            )
        };
        if !visible {
            return Ok(());
        }
        let recreated = self.ensure_shm_buffer(idx, win_w, win_h)?;
        let Some(slot) = self.slots.get_mut(idx) else {
            return Err(stale_err());
        };
        let Some(shm) = slot.shm.as_mut() else {
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "wl_shm 未初期化",
            ));
        };
        let damaged = linux_dl::copy_bgra_dirty_to_shm(
            shm,
            full_bgra8,
            full_w,
            full_h,
            src_stride,
            win_w,
            win_h,
            dirty_rects,
        )?;
        if recreated || !damaged.is_empty() {
            unsafe {
                self.ffi
                    .flush_damage_commit(self.display, wl_surface, slot.wl_buffer, &damaged);
            }
        }
        Ok(())
    }

    pub(crate) fn try_poll_event(&mut self) -> PalResult<Option<PalEvent>> {
        self.try_wait_event_timeout(0)
    }

    pub(crate) fn try_wait_event_timeout(
        &mut self,
        timeout_micros: u64,
    ) -> PalResult<Option<PalEvent>> {
        if let Some(ev) = self.state.events.borrow_mut().pop_front() {
            return Ok(Some(ev));
        }
        unsafe {
            self.ffi.pump_events(self.display, timeout_micros);
        }
        Ok(self.state.events.borrow_mut().pop_front())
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
        self.state.push_event(ev);
        Ok(())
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
        icon: CursorIcon,
    ) -> PalResult<()> {
        if !self.is_window_alive(window) {
            return Err(stale_err());
        }
        if icon == CursorIcon::Hidden {
            lchrome::wl_hide_cursor(&self.ffi, self.display, self.state.pointer.get());
        }
        Ok(())
    }

    pub(crate) fn slot_mut(&mut self, id: PalWindowId) -> Option<&mut WaylandWindowSlot> {
        let s = self.slots.get_mut(usize::try_from(id.index).ok()?)?;
        (s.alive && s.generation == id.generation && id.generation != 0).then_some(s)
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

    fn ensure_shm_buffer(&mut self, slot_idx: usize, width: u32, height: u32) -> PalResult<bool> {
        let Some(slot) = self.slots.get_mut(slot_idx) else {
            return Err(stale_err());
        };
        if slot.shm.is_some()
            && !slot.wl_buffer.is_null()
            && slot.shm_w == width
            && slot.shm_h == height
        {
            return Ok(false);
        }
        Self::release_slot_shm(&self.ffi, slot);
        let stride_u32 = width
            .checked_mul(4)
            .ok_or_else(|| oob("幅バイト数桁あふれ"))?;
        let total = (stride_u32 as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| oob("バッファ長桁あふれ"))?;
        let size_i32 = i32::try_from(total).map_err(|_| oob("i32 上限超過"))?;
        let shm = AnonShmBuffer::try_allocate(total)?;
        let (pool, buf) = unsafe {
            self.ffi.create_shm_pool_buffer(
                self.state.shm.get(),
                shm.fd(),
                width,
                height,
                stride_u32,
                size_i32,
            )?
        };
        slot.shm = Some(shm);
        slot.shm_pool = pool;
        slot.wl_buffer = buf;
        slot.shm_w = width;
        slot.shm_h = height;
        Ok(true)
    }

    fn release_slot_shm(wf: &WaylandFfi, slot: &mut WaylandWindowSlot) {
        unsafe {
            wf.destroy_opt(&mut slot.wl_buffer, ffi::WL_BUFFER_DESTROY);
            wf.destroy_opt(&mut slot.shm_pool, ffi::WL_SHM_POOL_DESTROY);
        }
        slot.shm = None;
        slot.shm_w = 0;
        slot.shm_h = 0;
    }

    fn destroy_single_slot(&mut self, id: PalWindowId) {
        let Ok(idx) = usize::try_from(id.index) else {
            return;
        };
        let Some(slot) = self.slots.get_mut(idx) else {
            return;
        };
        if !slot.alive || slot.generation != id.generation || id.generation == 0 {
            return;
        }
        self.state.unregister_window(id);
        slot.alive = false;
        slot.owner = None;
        let next = slot.generation.wrapping_add(1);
        slot.generation = if next == 0 { 1 } else { next };
        Self::release_slot_shm(&self.ffi, slot);
        unsafe {
            self.ffi
                .destroy_opt(&mut slot.xdg_toplevel, ffi::XDG_TOPLEVEL_DESTROY);
            self.ffi
                .destroy_opt(&mut slot.xdg_surface, ffi::XDG_SURFACE_DESTROY);
            self.ffi
                .destroy_opt(&mut slot.wl_surface, ffi::WL_SURFACE_DESTROY);
            if !slot.ctx_ptr.is_null() {
                drop(Box::from_raw(slot.ctx_ptr));
                slot.ctx_ptr = core::ptr::null_mut();
            }
        }
    }

    fn alloc_slot_id(&self) -> PalResult<(u32, u32)> {
        if let Some((idx, s)) = self.slots.iter().enumerate().find(|(_, s)| !s.alive) {
            return Ok((
                u32::try_from(idx).map_err(|_| oob("上限超過"))?,
                s.generation,
            ));
        }
        Ok((
            u32::try_from(self.slots.len()).map_err(|_| oob("上限超過"))?,
            1,
        ))
    }

    pub(crate) fn slot(&self, id: PalWindowId) -> Option<&WaylandWindowSlot> {
        let slot = self.slots.get(usize::try_from(id.index).ok()?)?;
        (slot.alive && slot.generation == id.generation && id.generation != 0).then_some(slot)
    }
}

impl Drop for WaylandPal {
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
        unsafe {
            self.ffi.release_versioned(
                self.state.pointer.replace(core::ptr::null_mut()),
                3,
                ffi::WL_POINTER_RELEASE,
            );
            self.ffi.release_versioned(
                self.state.keyboard.replace(core::ptr::null_mut()),
                3,
                ffi::WL_KEYBOARD_RELEASE,
            );
            self.ffi.release_versioned(
                self.state.seat.replace(core::ptr::null_mut()),
                5,
                ffi::WL_SEAT_RELEASE,
            );
            let mut xdg = self.state.xdg_wm_base.replace(core::ptr::null_mut());
            self.ffi.destroy_opt(&mut xdg, ffi::XDG_WM_BASE_DESTROY);
            for raw in [
                self.state.shm.replace(core::ptr::null_mut()),
                self.state.compositor.replace(core::ptr::null_mut()),
                self.registry,
            ] {
                if !raw.is_null() {
                    (self.ffi.proxy_destroy)(raw);
                }
            }
            self.registry = core::ptr::null_mut();
            if !self.display.is_null() {
                (self.ffi.display_disconnect)(self.display);
                self.display = core::ptr::null_mut();
            }
        }
    }
}
