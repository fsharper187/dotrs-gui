//! Wayland 共有状態・リスナー表・C ABI イベントコールバック定義。

use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use core::ffi::c_void;

use crate::event::{KeyMod, PalEvent};
use crate::linux_dl;
use crate::linux_wayland_ffi::{self as ffi, WaylandFfi, WlArgument, WlArray};
use crate::types::PalWindowId;

pub(crate) struct WaylandWindowCtx {
    pub state: *const WaylandSharedState,
    pub id: PalWindowId,
    pub width_px: Cell<u32>,
    pub height_px: Cell<u32>,
}

pub(crate) struct WaylandSharedState {
    pub ffi: *const WaylandFfi,
    pub compositor: Cell<*mut c_void>,
    pub compositor_ver: Cell<u32>,
    pub shm: Cell<*mut c_void>,
    pub xdg_wm_base: Cell<*mut c_void>,
    pub seat: Cell<*mut c_void>,
    pub seat_ver: Cell<u32>,
    pub pointer: Cell<*mut c_void>,
    pub keyboard: Cell<*mut c_void>,
    pub events: RefCell<VecDeque<PalEvent>>,
    pub surface_map: RefCell<Vec<(*mut c_void, PalWindowId)>>,
    pub pointer_focus: Cell<Option<PalWindowId>>,
    pub pointer_xy: Cell<(i32, i32)>,
    pub last_serial: Cell<u32>,
    pub keyboard_focus: Cell<Option<PalWindowId>>,
    pub modifiers: Cell<u8>,
}

impl WaylandSharedState {
    pub(crate) fn new(ffi_ptr: *const WaylandFfi) -> Self {
        let null = core::ptr::null_mut;
        Self {
            ffi: ffi_ptr,
            compositor: Cell::new(null()),
            compositor_ver: Cell::new(1),
            shm: Cell::new(null()),
            xdg_wm_base: Cell::new(null()),
            seat: Cell::new(null()),
            seat_ver: Cell::new(1),
            pointer: Cell::new(null()),
            keyboard: Cell::new(null()),
            events: RefCell::new(VecDeque::new()),
            surface_map: RefCell::new(Vec::new()),
            pointer_focus: Cell::new(None),
            pointer_xy: Cell::new((0, 0)),
            last_serial: Cell::new(0),
            keyboard_focus: Cell::new(None),
            modifiers: Cell::new(0),
        }
    }

    pub(crate) fn push_event(&self, ev: PalEvent) {
        self.events.borrow_mut().push_back(ev);
    }

    pub(crate) fn find_window(&self, s: *mut c_void) -> Option<PalWindowId> {
        self.surface_map
            .borrow()
            .iter()
            .find(|(p, _)| *p == s)
            .map(|(_, id)| *id)
    }

    pub(crate) fn unregister_window(&self, id: PalWindowId) {
        self.surface_map.borrow_mut().retain(|(_, wid)| *wid != id);
        if self.pointer_focus.get() == Some(id) {
            self.pointer_focus.set(None);
        }
        if self.keyboard_focus.get() == Some(id) {
            self.keyboard_focus.set(None);
        }
    }
}

unsafe fn state_ref<'a>(d: *mut c_void) -> Option<&'a WaylandSharedState> {
    (!d.is_null()).then(|| unsafe { &*d.cast::<WaylandSharedState>() })
}

unsafe extern "C" fn on_reg_global(
    d: *mut c_void,
    reg: *mut c_void,
    name: u32,
    iface: *const u8,
    ver: u32,
) {
    let Some(st) = (unsafe { state_ref(d) }) else {
        return;
    };
    if reg.is_null() {
        return;
    }
    let wf = unsafe { &*st.ffi };
    unsafe {
        if ffi::c_bytes_eq(iface, b"wl_compositor") && st.compositor.get().is_null() {
            let v = ver.clamp(1, 4);
            st.compositor.set(wf.bind_global(
                reg,
                name,
                b"wl_compositor\0",
                wf.iface_compositor,
                v,
            ));
            st.compositor_ver.set(v);
        } else if ffi::c_bytes_eq(iface, b"wl_shm") && st.shm.get().is_null() {
            st.shm
                .set(wf.bind_global(reg, name, b"wl_shm\0", wf.iface_shm, 1));
        } else if ffi::c_bytes_eq(iface, b"xdg_wm_base") && st.xdg_wm_base.get().is_null() {
            st.xdg_wm_base.set(wf.bind_global(
                reg,
                name,
                b"xdg_wm_base\0",
                &ffi::XDG_WM_BASE_INTERFACE,
                ver.clamp(1, 2),
            ));
        } else if ffi::c_bytes_eq(iface, b"wl_seat") && st.seat.get().is_null() {
            let v = ver.clamp(1, 5);
            st.seat
                .set(wf.bind_global(reg, name, b"wl_seat\0", wf.iface_seat, v));
            st.seat_ver.set(v);
        }
    }
}

unsafe extern "C" fn on_wm_ping(d: *mut c_void, wm: *mut c_void, serial: u32) {
    if let Some(st) = (unsafe { state_ref(d) })
        && !wm.is_null()
    {
        unsafe {
            (&*st.ffi).marshal_request(wm, ffi::XDG_WM_BASE_PONG, &mut [WlArgument { u: serial }])
        };
    }
}

unsafe extern "C" fn on_seat_caps(d: *mut c_void, seat: *mut c_void, caps: u32) {
    let Some(st) = (unsafe { state_ref(d) }) else {
        return;
    };
    if seat.is_null() {
        return;
    }
    let (wf, ver) = (unsafe { &*st.ffi }, st.seat_ver.get());
    unsafe {
        if (caps & ffi::WL_SEAT_CAPABILITY_POINTER) != 0 && st.pointer.get().is_null() {
            let p = wf.marshal_constructor(
                seat,
                ffi::WL_SEAT_GET_POINTER,
                wf.iface_pointer,
                ver,
                &mut [WlArgument { n: 0 }],
            );
            if !p.is_null() {
                let _ = (wf.proxy_add_listener)(p, core::ptr::from_ref(&PTR_LISTENER).cast(), d);
                st.pointer.set(p);
            }
        }
        if (caps & ffi::WL_SEAT_CAPABILITY_KEYBOARD) != 0 && st.keyboard.get().is_null() {
            let k = wf.marshal_constructor(
                seat,
                ffi::WL_SEAT_GET_KEYBOARD,
                wf.iface_keyboard,
                ver,
                &mut [WlArgument { n: 0 }],
            );
            if !k.is_null() {
                let _ = (wf.proxy_add_listener)(k, core::ptr::from_ref(&KBD_LISTENER).cast(), d);
                st.keyboard.set(k);
            }
        }
    }
}

unsafe extern "C" fn on_ptr_enter(
    d: *mut c_void,
    _: *mut c_void,
    _: u32,
    s: *mut c_void,
    sx: i32,
    sy: i32,
) {
    if let Some(st) = (unsafe { state_ref(d) })
        && let Some(window) = st.find_window(s)
    {
        let (x_px, y_px) = (sx >> 8, sy >> 8);
        st.pointer_focus.set(Some(window));
        st.pointer_xy.set((x_px, y_px));
        st.push_event(PalEvent::MouseMove {
            window,
            x_px,
            y_px,
            modifiers: KeyMod(st.modifiers.get()),
        });
    }
}

unsafe extern "C" fn on_ptr_leave(d: *mut c_void, _: *mut c_void, _: u32, s: *mut c_void) {
    if let Some(st) = (unsafe { state_ref(d) })
        && let Some(w) = st.find_window(s)
        && st.pointer_focus.get() == Some(w)
    {
        st.pointer_focus.set(None);
    }
}

unsafe extern "C" fn on_ptr_motion(d: *mut c_void, _: *mut c_void, _: u32, sx: i32, sy: i32) {
    if let Some(st) = (unsafe { state_ref(d) })
        && let Some(window) = st.pointer_focus.get()
    {
        let (x_px, y_px) = (sx >> 8, sy >> 8);
        st.pointer_xy.set((x_px, y_px));
        st.push_event(PalEvent::MouseMove {
            window,
            x_px,
            y_px,
            modifiers: KeyMod(st.modifiers.get()),
        });
    }
}

unsafe extern "C" fn on_ptr_btn(
    d: *mut c_void,
    _: *mut c_void,
    serial: u32,
    _: u32,
    btn: u32,
    state: u32,
) {
    if let Some(st) = unsafe { state_ref(d) } {
        st.last_serial.set(serial);
        if let Some(window) = st.pointer_focus.get()
            && let Some(button) = linux_dl::map_evdev_mouse_button(btn)
        {
            let ((x_px, y_px), modifiers) = (st.pointer_xy.get(), KeyMod(st.modifiers.get()));
            st.push_event(if state != 0 {
                PalEvent::MouseDown {
                    window,
                    button,
                    x_px,
                    y_px,
                    modifiers,
                }
            } else {
                PalEvent::MouseUp {
                    window,
                    button,
                    x_px,
                    y_px,
                    modifiers,
                }
            });
        }
    }
}

unsafe extern "C" fn on_ptr_axis(d: *mut c_void, _: *mut c_void, _: u32, axis: u32, val: i32) {
    let Some(st) = (unsafe { state_ref(d) }) else {
        return;
    };
    let Some(window) = st.pointer_focus.get() else {
        return;
    };
    let (delta_x_q8, delta_y_q8) = match axis {
        ffi::WL_POINTER_AXIS_VERTICAL => (0, val.saturating_neg()),
        ffi::WL_POINTER_AXIS_HORIZONTAL => (val.saturating_neg(), 0),
        _ => return,
    };
    st.push_event(PalEvent::MouseWheel {
        window,
        delta_x_q8,
        delta_y_q8,
        modifiers: KeyMod(st.modifiers.get()),
    });
}

unsafe extern "C" fn on_kbd_keymap(_: *mut c_void, _: *mut c_void, _: u32, fd: i32, _: u32) {
    linux_dl::close_fd(fd);
}

unsafe extern "C" fn on_kbd_enter(
    d: *mut c_void,
    _: *mut c_void,
    _: u32,
    s: *mut c_void,
    _: *mut WlArray,
) {
    if let Some(st) = (unsafe { state_ref(d) })
        && let Some(window) = st.find_window(s)
    {
        st.keyboard_focus.set(Some(window));
        st.push_event(PalEvent::Focused {
            window,
            focused: true,
        });
    }
}

unsafe extern "C" fn on_kbd_leave(d: *mut c_void, _: *mut c_void, _: u32, s: *mut c_void) {
    if let Some(st) = (unsafe { state_ref(d) })
        && let Some(window) = st.find_window(s)
        && st.keyboard_focus.get() == Some(window)
    {
        st.keyboard_focus.set(None);
        st.modifiers.set(0);
        st.push_event(PalEvent::Focused {
            window,
            focused: false,
        });
    }
}

unsafe extern "C" fn on_kbd_key(
    d: *mut c_void,
    _: *mut c_void,
    _: u32,
    _: u32,
    evdev: u32,
    ks: u32,
) {
    let Some(st) = (unsafe { state_ref(d) }) else {
        return;
    };
    let bit = linux_dl::evdev_modifier_bit(evdev);
    if bit != 0 {
        let c = st.modifiers.get();
        st.modifiers.set(if ks != 0 { c | bit } else { c & !bit });
    }
    if let Some(window) = st.keyboard_focus.get() {
        linux_dl::push_evdev_key_events(
            &mut st.events.borrow_mut(),
            window,
            evdev,
            ks != 0,
            KeyMod(st.modifiers.get()),
        );
    }
}

unsafe extern "C" fn on_xdg_surf_cfg(d: *mut c_void, s: *mut c_void, serial: u32) {
    if !d.is_null() && !s.is_null() {
        let wf = unsafe { &*(&*(&*d.cast::<WaylandWindowCtx>()).state).ffi };
        unsafe {
            wf.marshal_request(
                s,
                ffi::XDG_SURFACE_ACK_CONFIGURE,
                &mut [WlArgument { u: serial }],
            )
        };
    }
}

unsafe extern "C" fn on_tl_cfg(d: *mut c_void, _: *mut c_void, w: i32, h: i32, _: *mut WlArray) {
    if d.is_null() || w <= 0 || h <= 0 {
        return;
    }
    let ctx = unsafe { &*d.cast::<WaylandWindowCtx>() };
    let (width_px, height_px) = (w as u32, h as u32);
    if ctx.width_px.get() != width_px || ctx.height_px.get() != height_px {
        ctx.width_px.set(width_px);
        ctx.height_px.set(height_px);
        unsafe {
            (&*ctx.state).push_event(PalEvent::Resized {
                window: ctx.id,
                width_px,
                height_px,
            })
        };
    }
}

unsafe extern "C" fn on_tl_close(d: *mut c_void, _: *mut c_void) {
    if !d.is_null() {
        let ctx = unsafe { &*d.cast::<WaylandWindowCtx>() };
        unsafe { (&*ctx.state).push_event(PalEvent::CloseRequested { window: ctx.id }) };
    }
}

pub(crate) static REG_LISTENER: ffi::WlRegistryListener = ffi::WlRegistryListener {
    global: on_reg_global,
    global_remove: ffi::noop_u32,
};
pub(crate) static WM_LISTENER: ffi::XdgWmBaseListener = ffi::XdgWmBaseListener { ping: on_wm_ping };
pub(crate) static SEAT_LISTENER: ffi::WlSeatListener = ffi::WlSeatListener {
    capabilities: on_seat_caps,
    name: ffi::noop_ptr,
};
static PTR_LISTENER: ffi::WlPointerListener = ffi::WlPointerListener {
    enter: on_ptr_enter,
    leave: on_ptr_leave,
    motion: on_ptr_motion,
    button: on_ptr_btn,
    axis: on_ptr_axis,
    frame: ffi::noop_2,
    axis_source: ffi::noop_u32,
    axis_stop: ffi::noop_u32_u32,
    axis_discrete: ffi::noop_u32_i32,
};
static KBD_LISTENER: ffi::WlKeyboardListener = ffi::WlKeyboardListener {
    keymap: on_kbd_keymap,
    enter: on_kbd_enter,
    leave: on_kbd_leave,
    key: on_kbd_key,
    modifiers: ffi::noop_mods,
    repeat_info: ffi::noop_i32_i32,
};
pub(crate) static SURF_LISTENER: ffi::XdgSurfaceListener = ffi::XdgSurfaceListener {
    configure: on_xdg_surf_cfg,
};
pub(crate) static TL_LISTENER: ffi::XdgToplevelListener = ffi::XdgToplevelListener {
    configure: on_tl_cfg,
    close: on_tl_close,
};
