//! `libwayland-client.so.0` の動的シンボル解決と内蔵 `xdg-shell` C ABI 定義。

use core::ffi::c_void;

use crate::error::{PalError, PalErrorKind, PalResult};
use crate::linux_dl::{self, SharedLib};
use crate::types::DirtyRectPx;

pub(crate) const DEFAULT_WAYLAND_SONAME: &str = "libwayland-client.so.0";

pub(crate) const WL_MARSHAL_FLAG_DESTROY: u32 = 1;
pub(crate) const WL_SHM_FORMAT_ARGB8888: u32 = 0;

pub(crate) const WL_SEAT_CAPABILITY_POINTER: u32 = 1;
pub(crate) const WL_SEAT_CAPABILITY_KEYBOARD: u32 = 2;

pub(crate) const WL_POINTER_AXIS_VERTICAL: u32 = 0;
pub(crate) const WL_POINTER_AXIS_HORIZONTAL: u32 = 1;

pub(crate) const WL_DISPLAY_GET_REGISTRY: u32 = 1;
pub(crate) const WL_REGISTRY_BIND: u32 = 0;
pub(crate) const WL_COMPOSITOR_CREATE_SURFACE: u32 = 0;
pub(crate) const WL_SHM_CREATE_POOL: u32 = 0;
pub(crate) const WL_SHM_POOL_CREATE_BUFFER: u32 = 0;
pub(crate) const WL_SHM_POOL_DESTROY: u32 = 1;
pub(crate) const WL_BUFFER_DESTROY: u32 = 0;

pub(crate) const WL_SURFACE_DESTROY: u32 = 0;
pub(crate) const WL_SURFACE_ATTACH: u32 = 1;
pub(crate) const WL_SURFACE_DAMAGE: u32 = 2;
pub(crate) const WL_SURFACE_COMMIT: u32 = 6;
pub(crate) const WL_SURFACE_DAMAGE_BUFFER: u32 = 9;

pub(crate) const WL_SEAT_GET_POINTER: u32 = 0;
pub(crate) const WL_SEAT_GET_KEYBOARD: u32 = 1;
pub(crate) const WL_SEAT_RELEASE: u32 = 3;
pub(crate) const WL_POINTER_RELEASE: u32 = 1;
pub(crate) const WL_KEYBOARD_RELEASE: u32 = 0;

pub(crate) const XDG_WM_BASE_DESTROY: u32 = 0;
pub(crate) const XDG_WM_BASE_GET_XDG_SURFACE: u32 = 2;
pub(crate) const XDG_WM_BASE_PONG: u32 = 3;

pub(crate) const XDG_SURFACE_DESTROY: u32 = 0;
pub(crate) const XDG_SURFACE_GET_TOPLEVEL: u32 = 1;
pub(crate) const XDG_SURFACE_ACK_CONFIGURE: u32 = 4;

pub(crate) const XDG_TOPLEVEL_DESTROY: u32 = 0;
pub(crate) const XDG_TOPLEVEL_SET_PARENT: u32 = 1;
pub(crate) const XDG_TOPLEVEL_SET_TITLE: u32 = 2;
pub(crate) const XDG_TOPLEVEL_SET_APP_ID: u32 = 3;
pub(crate) const XDG_TOPLEVEL_SET_MAX_SIZE: u32 = 7;
pub(crate) const XDG_TOPLEVEL_SET_MIN_SIZE: u32 = 8;

/// `<wayland-util.h>` の `struct wl_message` 互換構造体です。
#[repr(C)]
pub(crate) struct WlMessage {
    pub name: *const u8,
    pub signature: *const u8,
    pub types: *const *const WlInterface,
}
unsafe impl Sync for WlMessage {}

/// `<wayland-util.h>` の `struct wl_interface` 互換構造体です。
#[repr(C)]
pub(crate) struct WlInterface {
    pub name: *const u8,
    pub version: i32,
    pub method_count: i32,
    pub methods: *const WlMessage,
    pub event_count: i32,
    pub events: *const WlMessage,
}
unsafe impl Sync for WlInterface {}

/// `<wayland-util.h>` の `struct wl_array` 互換構造体です。
#[repr(C)]
#[allow(dead_code)]
pub(crate) struct WlArray {
    pub size: usize,
    pub alloc: usize,
    pub data: *mut c_void,
}

/// `<wayland-util.h>` の `union wl_argument` 互換共用体です。
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub(crate) union WlArgument {
    pub i: i32,
    pub u: u32,
    pub f: i32,
    pub s: *const u8,
    pub o: *mut c_void,
    pub n: u32,
    pub a: *mut WlArray,
    pub h: i32,
}

macro_rules! wl_msg {
    ($name:literal, $sig:literal, $types:expr) => {
        WlMessage {
            name: $name.as_ptr(),
            signature: $sig.as_ptr(),
            types: $types.as_ptr().cast(),
        }
    };
}

macro_rules! stub_iface {
    ($ident:ident, $name:literal, $ver:expr) => {
        static $ident: WlInterface = WlInterface {
            name: $name.as_ptr(),
            version: $ver,
            method_count: 0,
            methods: core::ptr::null(),
            event_count: 0,
            events: core::ptr::null(),
        };
    };
}

const NULL_IFACE: Option<&'static WlInterface> = None;
static TYPES_4_NULL: [Option<&'static WlInterface>; 4] = [NULL_IFACE; 4];

stub_iface!(STUB_WL_SURFACE, b"wl_surface\0", 4);
stub_iface!(STUB_WL_SEAT, b"wl_seat\0", 5);
stub_iface!(STUB_WL_OUTPUT, b"wl_output\0", 1);
stub_iface!(STUB_XDG_POS, b"xdg_positioner\0", 1);
stub_iface!(STUB_XDG_POPUP, b"xdg_popup\0", 1);

static WM_BASE_POS_TYPES: [Option<&'static WlInterface>; 1] = [Some(&STUB_XDG_POS)];
static WM_BASE_SURF_TYPES: [Option<&'static WlInterface>; 2] =
    [Some(&XDG_SURFACE_INTERFACE), Some(&STUB_WL_SURFACE)];
static XDG_WM_BASE_METHODS: [WlMessage; 4] = [
    wl_msg!(b"destroy\0", b"\0", TYPES_4_NULL),
    wl_msg!(b"create_positioner\0", b"n\0", WM_BASE_POS_TYPES),
    wl_msg!(b"get_xdg_surface\0", b"no\0", WM_BASE_SURF_TYPES),
    wl_msg!(b"pong\0", b"u\0", TYPES_4_NULL),
];
static XDG_WM_BASE_EVENTS: [WlMessage; 1] = [wl_msg!(b"ping\0", b"u\0", TYPES_4_NULL)];

pub(crate) static XDG_WM_BASE_INTERFACE: WlInterface = WlInterface {
    name: b"xdg_wm_base\0".as_ptr(),
    version: 2,
    method_count: 4,
    methods: XDG_WM_BASE_METHODS.as_ptr(),
    event_count: 1,
    events: XDG_WM_BASE_EVENTS.as_ptr(),
};

static SURF_TL_TYPES: [Option<&'static WlInterface>; 1] = [Some(&XDG_TOPLEVEL_INTERFACE)];
static SURF_POPUP_TYPES: [Option<&'static WlInterface>; 3] = [
    Some(&STUB_XDG_POPUP),
    Some(&XDG_SURFACE_INTERFACE),
    Some(&STUB_XDG_POS),
];
static XDG_SURFACE_METHODS: [WlMessage; 5] = [
    wl_msg!(b"destroy\0", b"\0", TYPES_4_NULL),
    wl_msg!(b"get_toplevel\0", b"n\0", SURF_TL_TYPES),
    wl_msg!(b"get_popup\0", b"n?oo\0", SURF_POPUP_TYPES),
    wl_msg!(b"set_window_geometry\0", b"iiii\0", TYPES_4_NULL),
    wl_msg!(b"ack_configure\0", b"u\0", TYPES_4_NULL),
];
static XDG_SURFACE_EVENTS: [WlMessage; 1] = [wl_msg!(b"configure\0", b"u\0", TYPES_4_NULL)];

pub(crate) static XDG_SURFACE_INTERFACE: WlInterface = WlInterface {
    name: b"xdg_surface\0".as_ptr(),
    version: 1,
    method_count: 5,
    methods: XDG_SURFACE_METHODS.as_ptr(),
    event_count: 1,
    events: XDG_SURFACE_EVENTS.as_ptr(),
};

static TL_PARENT_TYPES: [Option<&'static WlInterface>; 1] = [Some(&XDG_TOPLEVEL_INTERFACE)];
static TL_MENU_TYPES: [Option<&'static WlInterface>; 4] =
    [Some(&STUB_WL_SEAT), NULL_IFACE, NULL_IFACE, NULL_IFACE];
static TL_MOVE_TYPES: [Option<&'static WlInterface>; 2] = [Some(&STUB_WL_SEAT), NULL_IFACE];
static TL_RESIZE_TYPES: [Option<&'static WlInterface>; 3] =
    [Some(&STUB_WL_SEAT), NULL_IFACE, NULL_IFACE];
static TL_FS_TYPES: [Option<&'static WlInterface>; 1] = [Some(&STUB_WL_OUTPUT)];
static XDG_TOPLEVEL_METHODS: [WlMessage; 14] = [
    wl_msg!(b"destroy\0", b"\0", TYPES_4_NULL),
    wl_msg!(b"set_parent\0", b"?o\0", TL_PARENT_TYPES),
    wl_msg!(b"set_title\0", b"s\0", TYPES_4_NULL),
    wl_msg!(b"set_app_id\0", b"s\0", TYPES_4_NULL),
    wl_msg!(b"show_window_menu\0", b"ouii\0", TL_MENU_TYPES),
    wl_msg!(b"move\0", b"ou\0", TL_MOVE_TYPES),
    wl_msg!(b"resize\0", b"ouu\0", TL_RESIZE_TYPES),
    wl_msg!(b"set_max_size\0", b"ii\0", TYPES_4_NULL),
    wl_msg!(b"set_min_size\0", b"ii\0", TYPES_4_NULL),
    wl_msg!(b"set_maximized\0", b"\0", TYPES_4_NULL),
    wl_msg!(b"unset_maximized\0", b"\0", TYPES_4_NULL),
    wl_msg!(b"set_fullscreen\0", b"?o\0", TL_FS_TYPES),
    wl_msg!(b"unset_fullscreen\0", b"\0", TYPES_4_NULL),
    wl_msg!(b"set_minimized\0", b"\0", TYPES_4_NULL),
];
static XDG_TOPLEVEL_EVENTS: [WlMessage; 2] = [
    wl_msg!(b"configure\0", b"iia\0", TYPES_4_NULL),
    wl_msg!(b"close\0", b"\0", TYPES_4_NULL),
];

pub(crate) static XDG_TOPLEVEL_INTERFACE: WlInterface = WlInterface {
    name: b"xdg_toplevel\0".as_ptr(),
    version: 1,
    method_count: 14,
    methods: XDG_TOPLEVEL_METHODS.as_ptr(),
    event_count: 2,
    events: XDG_TOPLEVEL_EVENTS.as_ptr(),
};

pub(crate) type PfnDisplayConnect = unsafe extern "C" fn(*const u8) -> *mut c_void;
pub(crate) type PfnDisplayDisconnect = unsafe extern "C" fn(*mut c_void);
pub(crate) type PfnDisplayGetFd = unsafe extern "C" fn(*mut c_void) -> i32;
pub(crate) type PfnDisplayFlush = unsafe extern "C" fn(*mut c_void) -> i32;
pub(crate) type PfnDisplayRoundtrip = unsafe extern "C" fn(*mut c_void) -> i32;
pub(crate) type PfnDisplayDispatchPending = unsafe extern "C" fn(*mut c_void) -> i32;
pub(crate) type PfnDisplayPrepareRead = unsafe extern "C" fn(*mut c_void) -> i32;
pub(crate) type PfnDisplayReadEvents = unsafe extern "C" fn(*mut c_void) -> i32;
pub(crate) type PfnDisplayCancelRead = unsafe extern "C" fn(*mut c_void);
pub(crate) type PfnProxyAddListener =
    unsafe extern "C" fn(*mut c_void, *const *const c_void, *mut c_void) -> i32;
pub(crate) type PfnProxyDestroy = unsafe extern "C" fn(*mut c_void);
pub(crate) type PfnProxyGetVersion = unsafe extern "C" fn(*mut c_void) -> u32;
pub(crate) type PfnProxyMarshalArrayFlags = unsafe extern "C" fn(
    *mut c_void,
    u32,
    *const WlInterface,
    u32,
    u32,
    *mut WlArgument,
) -> *mut c_void;
pub(crate) type PfnProxyMarshalArrayCtorVer =
    unsafe extern "C" fn(*mut c_void, u32, *mut WlArgument, *const WlInterface, u32) -> *mut c_void;
pub(crate) type PfnProxyMarshalArrayCtor =
    unsafe extern "C" fn(*mut c_void, u32, *mut WlArgument, *const WlInterface) -> *mut c_void;
pub(crate) type PfnProxyMarshalArray = unsafe extern "C" fn(*mut c_void, u32, *mut WlArgument);

#[repr(C)]
pub(crate) struct WlRegistryListener {
    pub global: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *const u8, u32),
    pub global_remove: unsafe extern "C" fn(*mut c_void, *mut c_void, u32),
}

#[repr(C)]
pub(crate) struct WlSeatListener {
    pub capabilities: unsafe extern "C" fn(*mut c_void, *mut c_void, u32),
    pub name: unsafe extern "C" fn(*mut c_void, *mut c_void, *const u8),
}

#[repr(C)]
pub(crate) struct WlPointerListener {
    pub enter: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut c_void, i32, i32),
    pub leave: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut c_void),
    pub motion: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, i32, i32),
    pub button: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, u32, u32, u32),
    pub axis: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, u32, i32),
    pub frame: unsafe extern "C" fn(*mut c_void, *mut c_void),
    pub axis_source: unsafe extern "C" fn(*mut c_void, *mut c_void, u32),
    pub axis_stop: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, u32),
    pub axis_discrete: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, i32),
}

#[repr(C)]
pub(crate) struct WlKeyboardListener {
    pub keymap: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, i32, u32),
    pub enter: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut c_void, *mut WlArray),
    pub leave: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut c_void),
    pub key: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, u32, u32, u32),
    pub modifiers: unsafe extern "C" fn(*mut c_void, *mut c_void, u32, u32, u32, u32, u32),
    pub repeat_info: unsafe extern "C" fn(*mut c_void, *mut c_void, i32, i32),
}

#[repr(C)]
pub(crate) struct XdgWmBaseListener {
    pub ping: unsafe extern "C" fn(*mut c_void, *mut c_void, u32),
}

#[repr(C)]
pub(crate) struct XdgSurfaceListener {
    pub configure: unsafe extern "C" fn(*mut c_void, *mut c_void, u32),
}

#[repr(C)]
pub(crate) struct XdgToplevelListener {
    pub configure: unsafe extern "C" fn(*mut c_void, *mut c_void, i32, i32, *mut WlArray),
    pub close: unsafe extern "C" fn(*mut c_void, *mut c_void),
}

/// 動的ロード済み `libwayland-client.so.0` 関数およびインターフェース表です。
pub(crate) struct WaylandFfi {
    _lib: SharedLib,
    pub display_connect: PfnDisplayConnect,
    pub display_disconnect: PfnDisplayDisconnect,
    pub display_get_fd: PfnDisplayGetFd,
    pub display_flush: PfnDisplayFlush,
    pub display_roundtrip: PfnDisplayRoundtrip,
    pub display_dispatch_pending: PfnDisplayDispatchPending,
    pub display_prepare_read: Option<PfnDisplayPrepareRead>,
    pub display_read_events: Option<PfnDisplayReadEvents>,
    pub display_cancel_read: Option<PfnDisplayCancelRead>,
    pub proxy_add_listener: PfnProxyAddListener,
    pub proxy_destroy: PfnProxyDestroy,
    pub proxy_get_version: PfnProxyGetVersion,
    pub marshal_array_flags: Option<PfnProxyMarshalArrayFlags>,
    pub marshal_array_ctor_ver: Option<PfnProxyMarshalArrayCtorVer>,
    pub marshal_array_ctor: Option<PfnProxyMarshalArrayCtor>,
    pub marshal_array: Option<PfnProxyMarshalArray>,
    pub iface_registry: *const WlInterface,
    pub iface_compositor: *const WlInterface,
    pub iface_surface: *const WlInterface,
    pub iface_shm: *const WlInterface,
    pub iface_shm_pool: *const WlInterface,
    pub iface_buffer: *const WlInterface,
    pub iface_seat: *const WlInterface,
    pub iface_pointer: *const WlInterface,
    pub iface_keyboard: *const WlInterface,
}

macro_rules! load_fn {
    ($lib:expr, $sym:literal, $ty:ty) => {{ unsafe { core::mem::transmute::<*mut c_void, $ty>($lib.try_sym_ptr($sym)?) } }};
}

macro_rules! load_opt_fn {
    ($lib:expr, $sym:literal, $ty:ty) => {{
        let ptr = $lib.opt_sym_ptr($sym);
        if ptr.is_null() {
            None
        } else {
            Some(unsafe { core::mem::transmute::<*mut c_void, $ty>(ptr) })
        }
    }};
}

impl WaylandFfi {
    /// 指定 SONAME から `libwayland-client` を動的ロードし、全必須シンボルを解決します。
    pub(crate) fn try_load(soname: &str) -> PalResult<Self> {
        let lib = SharedLib::try_open(soname)?;
        let marshal_array_flags = load_opt_fn!(
            lib,
            b"wl_proxy_marshal_array_flags\0",
            PfnProxyMarshalArrayFlags
        );
        let marshal_array_ctor_ver = load_opt_fn!(
            lib,
            b"wl_proxy_marshal_array_constructor_versioned\0",
            PfnProxyMarshalArrayCtorVer
        );
        let marshal_array_ctor = load_opt_fn!(
            lib,
            b"wl_proxy_marshal_array_constructor\0",
            PfnProxyMarshalArrayCtor
        );
        let marshal_array = load_opt_fn!(lib, b"wl_proxy_marshal_array\0", PfnProxyMarshalArray);

        if marshal_array_flags.is_none()
            && (marshal_array.is_none()
                || (marshal_array_ctor_ver.is_none() && marshal_array_ctor.is_none()))
        {
            return Err(PalError::from_static(
                PalErrorKind::SymbolNotFound,
                "Wayland マーシャリング関数が見つかりませんでした",
            ));
        }

        Ok(Self {
            display_connect: load_fn!(lib, b"wl_display_connect\0", PfnDisplayConnect),
            display_disconnect: load_fn!(lib, b"wl_display_disconnect\0", PfnDisplayDisconnect),
            display_get_fd: load_fn!(lib, b"wl_display_get_fd\0", PfnDisplayGetFd),
            display_flush: load_fn!(lib, b"wl_display_flush\0", PfnDisplayFlush),
            display_roundtrip: load_fn!(lib, b"wl_display_roundtrip\0", PfnDisplayRoundtrip),
            display_dispatch_pending: load_fn!(
                lib,
                b"wl_display_dispatch_pending\0",
                PfnDisplayDispatchPending
            ),
            display_prepare_read: load_opt_fn!(
                lib,
                b"wl_display_prepare_read\0",
                PfnDisplayPrepareRead
            ),
            display_read_events: load_opt_fn!(
                lib,
                b"wl_display_read_events\0",
                PfnDisplayReadEvents
            ),
            display_cancel_read: load_opt_fn!(
                lib,
                b"wl_display_cancel_read\0",
                PfnDisplayCancelRead
            ),
            proxy_add_listener: load_fn!(lib, b"wl_proxy_add_listener\0", PfnProxyAddListener),
            proxy_destroy: load_fn!(lib, b"wl_proxy_destroy\0", PfnProxyDestroy),
            proxy_get_version: load_fn!(lib, b"wl_proxy_get_version\0", PfnProxyGetVersion),
            marshal_array_flags,
            marshal_array_ctor_ver,
            marshal_array_ctor,
            marshal_array,
            iface_registry: lib.try_sym_ptr(b"wl_registry_interface\0")?.cast(),
            iface_compositor: lib.try_sym_ptr(b"wl_compositor_interface\0")?.cast(),
            iface_surface: lib.try_sym_ptr(b"wl_surface_interface\0")?.cast(),
            iface_shm: lib.try_sym_ptr(b"wl_shm_interface\0")?.cast(),
            iface_shm_pool: lib.try_sym_ptr(b"wl_shm_pool_interface\0")?.cast(),
            iface_buffer: lib.try_sym_ptr(b"wl_buffer_interface\0")?.cast(),
            iface_seat: lib.try_sym_ptr(b"wl_seat_interface\0")?.cast(),
            iface_pointer: lib.try_sym_ptr(b"wl_pointer_interface\0")?.cast(),
            iface_keyboard: lib.try_sym_ptr(b"wl_keyboard_interface\0")?.cast(),
            _lib: lib,
        })
    }

    /// 戻り値オブジェクトを伴わないリクエストを送信します。
    pub(crate) unsafe fn marshal_request(
        &self,
        proxy: *mut c_void,
        opcode: u32,
        args: &mut [WlArgument],
    ) {
        if let Some(f) = self.marshal_array_flags {
            let ver = unsafe { (self.proxy_get_version)(proxy) };
            let _ = unsafe { f(proxy, opcode, core::ptr::null(), ver, 0, args.as_mut_ptr()) };
        } else if let Some(f) = self.marshal_array {
            unsafe { f(proxy, opcode, args.as_mut_ptr()) };
        }
    }

    /// 引数なしのデストラクタリクエスト送信と proxy 破棄を実行します。
    pub(crate) unsafe fn marshal_destroy(&self, proxy: *mut c_void, opcode: u32) {
        let mut empty: [WlArgument; 0] = [];
        if let Some(f) = self.marshal_array_flags {
            let ver = unsafe { (self.proxy_get_version)(proxy) };
            let _ = unsafe {
                f(
                    proxy,
                    opcode,
                    core::ptr::null(),
                    ver,
                    WL_MARSHAL_FLAG_DESTROY,
                    empty.as_mut_ptr(),
                )
            };
        } else {
            if let Some(f) = self.marshal_array {
                unsafe { f(proxy, opcode, empty.as_mut_ptr()) };
            }
            unsafe { (self.proxy_destroy)(proxy) };
        }
    }

    /// 新規 proxy を生成するコンストラクタリクエストを送信します。
    pub(crate) unsafe fn marshal_constructor(
        &self,
        proxy: *mut c_void,
        opcode: u32,
        interface: *const WlInterface,
        version: u32,
        args: &mut [WlArgument],
    ) -> *mut c_void {
        if let Some(f) = self.marshal_array_flags {
            unsafe { f(proxy, opcode, interface, version, 0, args.as_mut_ptr()) }
        } else if let Some(f) = self.marshal_array_ctor_ver {
            unsafe { f(proxy, opcode, args.as_mut_ptr(), interface, version) }
        } else if let Some(f) = self.marshal_array_ctor {
            unsafe { f(proxy, opcode, args.as_mut_ptr(), interface) }
        } else {
            core::ptr::null_mut()
        }
    }

    /// `wl_registry.bind` でグローバルオブジェクトをバインドします。
    pub(crate) unsafe fn bind_global(
        &self,
        reg: *mut c_void,
        name: u32,
        iface_name: &'static [u8],
        iface: *const WlInterface,
        ver: u32,
    ) -> *mut c_void {
        let mut args = [
            WlArgument { u: name },
            WlArgument {
                s: iface_name.as_ptr(),
            },
            WlArgument { u: ver },
            WlArgument { n: 0 },
        ];
        unsafe { self.marshal_constructor(reg, WL_REGISTRY_BIND, iface, ver, &mut args) }
    }

    /// 既存 proxy を安全に解放します（NULL は無視）。
    pub(crate) unsafe fn destroy_opt(&self, slot: &mut *mut c_void, opcode: u32) {
        if !slot.is_null() {
            unsafe { self.marshal_destroy(*slot, opcode) };
            *slot = core::ptr::null_mut();
        }
    }

    /// リリース用デストラクタを持つ入力 proxy をバージョンに応じて解放します。
    pub(crate) unsafe fn release_versioned(
        &self,
        proxy: *mut c_void,
        min_ver: u32,
        release_op: u32,
    ) {
        if !proxy.is_null() {
            unsafe {
                if (self.proxy_get_version)(proxy) >= min_ver {
                    self.marshal_destroy(proxy, release_op);
                } else {
                    (self.proxy_destroy)(proxy);
                }
            }
        }
    }

    /// `wl_shm_pool` と `wl_buffer`（`ARGB8888`）をまとめて生成します。
    pub(crate) unsafe fn create_shm_pool_buffer(
        &self,
        wl_shm: *mut c_void,
        fd: i32,
        width: u32,
        height: u32,
        stride_u32: u32,
        size_i32: i32,
    ) -> PalResult<(*mut c_void, *mut c_void)> {
        let mut pa = [
            WlArgument { n: 0 },
            WlArgument { h: fd },
            WlArgument { i: size_i32 },
        ];
        let pool = unsafe {
            self.marshal_constructor(wl_shm, WL_SHM_CREATE_POOL, self.iface_shm_pool, 1, &mut pa)
        };
        if pool.is_null() {
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "wl_shm_pool 作成失敗",
            ));
        }
        let mut ba = [
            WlArgument { n: 0 },
            WlArgument { i: 0 },
            WlArgument { i: width as i32 },
            WlArgument { i: height as i32 },
            WlArgument {
                i: stride_u32 as i32,
            },
            WlArgument {
                u: WL_SHM_FORMAT_ARGB8888,
            },
        ];
        let buf = unsafe {
            self.marshal_constructor(
                pool,
                WL_SHM_POOL_CREATE_BUFFER,
                self.iface_buffer,
                1,
                &mut ba,
            )
        };
        if buf.is_null() {
            unsafe { self.marshal_destroy(pool, WL_SHM_POOL_DESTROY) };
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "wl_buffer 作成失敗",
            ));
        }
        Ok((pool, buf))
    }

    /// `xdg_toplevel` の初期プロパティ設定と初期コミットを行います。
    #[allow(clippy::too_many_arguments)]
    pub(crate) unsafe fn configure_toplevel(
        &self,
        display: *mut c_void,
        wl_surface: *mut c_void,
        tl: *mut c_void,
        title: &str,
        resizable: bool,
        width_px: u32,
        height_px: u32,
        owner_tl: *mut c_void,
    ) {
        let title_c = linux_dl::to_c_bytes(title);
        unsafe {
            self.marshal_request(
                tl,
                XDG_TOPLEVEL_SET_TITLE,
                &mut [WlArgument {
                    s: title_c.as_ptr(),
                }],
            );
            self.marshal_request(
                tl,
                XDG_TOPLEVEL_SET_APP_ID,
                &mut [WlArgument {
                    s: b"dotrs-gui\0".as_ptr(),
                }],
            );
            if !resizable {
                let w = width_px.min(i32::MAX as u32) as i32;
                let h = height_px.min(i32::MAX as u32) as i32;
                self.marshal_request(
                    tl,
                    XDG_TOPLEVEL_SET_MIN_SIZE,
                    &mut [WlArgument { i: w }, WlArgument { i: h }],
                );
                self.marshal_request(
                    tl,
                    XDG_TOPLEVEL_SET_MAX_SIZE,
                    &mut [WlArgument { i: w }, WlArgument { i: h }],
                );
            }
            if !owner_tl.is_null() {
                self.marshal_request(
                    tl,
                    XDG_TOPLEVEL_SET_PARENT,
                    &mut [WlArgument { o: owner_tl }],
                );
            }
            self.marshal_request(wl_surface, WL_SURFACE_COMMIT, &mut []);
            let _ = (self.display_roundtrip)(display);
            let _ = (self.display_flush)(display);
        }
    }

    /// `wl_buffer` の attach・damage 通知・commit・flush を実行します。
    pub(crate) unsafe fn flush_damage_commit(
        &self,
        display: *mut c_void,
        wl_surface: *mut c_void,
        buffer: *mut c_void,
        damaged: &[DirtyRectPx],
    ) {
        let op = if unsafe { (self.proxy_get_version)(wl_surface) } >= 4 {
            WL_SURFACE_DAMAGE_BUFFER
        } else {
            WL_SURFACE_DAMAGE
        };
        unsafe {
            self.marshal_request(
                wl_surface,
                WL_SURFACE_ATTACH,
                &mut [
                    WlArgument { o: buffer },
                    WlArgument { i: 0 },
                    WlArgument { i: 0 },
                ],
            );
            for r in damaged {
                self.marshal_request(
                    wl_surface,
                    op,
                    &mut [
                        WlArgument { i: r.x as i32 },
                        WlArgument { i: r.y as i32 },
                        WlArgument { i: r.width as i32 },
                        WlArgument { i: r.height as i32 },
                    ],
                );
            }
            self.marshal_request(wl_surface, WL_SURFACE_COMMIT, &mut []);
            let _ = (self.display_flush)(display);
        }
    }

    /// 非ブロッキングまたは指定タイムアウト付きで Wayland イベントをディスパッチします。
    pub(crate) unsafe fn pump_events(&self, display: *mut c_void, timeout_micros: u64) {
        unsafe {
            let _ = (self.display_flush)(display);
            if let (Some(prep), Some(read_ev), Some(cancel)) = (
                self.display_prepare_read,
                self.display_read_events,
                self.display_cancel_read,
            ) {
                while prep(display) != 0 {
                    if (self.display_dispatch_pending)(display) < 0 {
                        return;
                    }
                }
                if linux_dl::wait_fd_readable((self.display_get_fd)(display), timeout_micros) {
                    let _ = read_ev(display);
                } else {
                    cancel(display);
                }
            }
            let _ = (self.display_dispatch_pending)(display);
        }
    }
}

/// NUL 終端 C 文字列をバイトスライスと比較します。
pub(crate) unsafe fn c_bytes_eq(ptr: *const u8, expected: &[u8]) -> bool {
    if ptr.is_null() {
        return false;
    }
    let mut i = 0usize;
    while i < expected.len() && i < 128 {
        if Some(unsafe { *ptr.add(i) }) != expected.get(i).copied() {
            return false;
        }
        i = i.saturating_add(1);
    }
    i == expected.len() && unsafe { *ptr.add(i) } == 0
}

pub(crate) unsafe extern "C" fn noop_2(_: *mut c_void, _: *mut c_void) {}
pub(crate) unsafe extern "C" fn noop_u32(_: *mut c_void, _: *mut c_void, _: u32) {}
pub(crate) unsafe extern "C" fn noop_ptr(_: *mut c_void, _: *mut c_void, _: *const u8) {}
pub(crate) unsafe extern "C" fn noop_u32_u32(_: *mut c_void, _: *mut c_void, _: u32, _: u32) {}
pub(crate) unsafe extern "C" fn noop_u32_i32(_: *mut c_void, _: *mut c_void, _: u32, _: i32) {}
pub(crate) unsafe extern "C" fn noop_i32_i32(_: *mut c_void, _: *mut c_void, _: i32, _: i32) {}
pub(crate) unsafe extern "C" fn noop_mods(
    _: *mut c_void,
    _: *mut c_void,
    _: u32,
    _: u32,
    _: u32,
    _: u32,
    _: u32,
) {
}
