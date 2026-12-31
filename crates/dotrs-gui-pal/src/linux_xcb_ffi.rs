//! `libxcb.so.1` 単体動的シンボル解決と `<xcb/xproto.h>` 互換構造体定義。

use core::ffi::c_void;

use crate::error::PalResult;
use crate::linux_dl::SharedLib;

pub(crate) const DEFAULT_XCB_SONAME: &str = "libxcb.so.1";

pub(crate) const XCB_WINDOW_CLASS_INPUT_OUTPUT: u16 = 1;
pub(crate) const XCB_PROP_MODE_REPLACE: u8 = 0;
pub(crate) const XCB_IMAGE_FORMAT_Z_PIXMAP: u8 = 2;

pub(crate) const XCB_CW_BACK_PIXEL: u32 = 2;
pub(crate) const XCB_CW_EVENT_MASK: u32 = 2048;

pub(crate) const XCB_EVENT_MASK_KEY_PRESS: u32 = 1;
pub(crate) const XCB_EVENT_MASK_KEY_RELEASE: u32 = 2;
pub(crate) const XCB_EVENT_MASK_BUTTON_PRESS: u32 = 4;
pub(crate) const XCB_EVENT_MASK_BUTTON_RELEASE: u32 = 8;
pub(crate) const XCB_EVENT_MASK_ENTER_WINDOW: u32 = 16;
pub(crate) const XCB_EVENT_MASK_LEAVE_WINDOW: u32 = 32;
pub(crate) const XCB_EVENT_MASK_POINTER_MOTION: u32 = 64;
pub(crate) const XCB_EVENT_MASK_EXPOSURE: u32 = 32768;
pub(crate) const XCB_EVENT_MASK_STRUCTURE_NOTIFY: u32 = 131_072;
pub(crate) const XCB_EVENT_MASK_FOCUS_CHANGE: u32 = 2_097_152;

pub(crate) const XCB_ATOM_ATOM: u32 = 4;
pub(crate) const XCB_ATOM_STRING: u32 = 31;
pub(crate) const XCB_ATOM_WINDOW: u32 = 33;
pub(crate) const XCB_ATOM_WM_NAME: u32 = 39;
pub(crate) const XCB_ATOM_WM_NORMAL_HINTS: u32 = 40;
pub(crate) const XCB_ATOM_WM_TRANSIENT_FOR: u32 = 68;

pub(crate) const XCB_KEY_PRESS: u8 = 2;
pub(crate) const XCB_KEY_RELEASE: u8 = 3;
pub(crate) const XCB_BUTTON_PRESS: u8 = 4;
pub(crate) const XCB_BUTTON_RELEASE: u8 = 5;
pub(crate) const XCB_MOTION_NOTIFY: u8 = 6;
pub(crate) const XCB_FOCUS_IN: u8 = 9;
pub(crate) const XCB_FOCUS_OUT: u8 = 10;
pub(crate) const XCB_EXPOSE: u8 = 12;
pub(crate) const XCB_CONFIGURE_NOTIFY: u8 = 22;
pub(crate) const XCB_CLIENT_MESSAGE: u8 = 33;

pub(crate) const XCB_MOD_MASK_SHIFT: u16 = 1 << 0;
pub(crate) const XCB_MOD_MASK_CONTROL: u16 = 1 << 2;
pub(crate) const XCB_MOD_MASK_1: u16 = 1 << 3;
pub(crate) const XCB_MOD_MASK_4: u16 = 1 << 6;

/// `<xcb/xcb.h>` の `xcb_void_cookie_t` 互換構造体です。
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub(crate) struct XcbVoidCookie {
    pub sequence: u32,
}

/// `<xcb/xproto.h>` の `xcb_intern_atom_cookie_t` 互換構造体です。
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub(crate) struct XcbInternAtomCookie {
    pub sequence: u32,
}

/// `<xcb/xproto.h>` の `xcb_intern_atom_reply_t` 互換構造体です。
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub(crate) struct XcbInternAtomReply {
    pub response_type: u8,
    pub pad0: u8,
    pub sequence: u16,
    pub length: u32,
    pub atom: u32,
}

/// `<xcb/xproto.h>` の `xcb_screen_t` 互換構造体です。
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub(crate) struct XcbScreen {
    pub root: u32,
    pub default_colormap: u32,
    pub white_pixel: u32,
    pub black_pixel: u32,
    pub current_input_masks: u32,
    pub width_in_pixels: u16,
    pub height_in_pixels: u16,
    pub width_in_millimeters: u16,
    pub height_in_millimeters: u16,
    pub min_installed_maps: u16,
    pub max_installed_maps: u16,
    pub root_visual: u32,
    pub backing_stores: u8,
    pub save_unders: u8,
    pub root_depth: u8,
    pub allowed_depths_len: u8,
}

/// `<xcb/xproto.h>` の `xcb_screen_iterator_t` 互換構造体です。
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub(crate) struct XcbScreenIterator {
    pub data: *mut XcbScreen,
    pub rem: i32,
    pub index: i32,
}

/// `<xcb/xcb.h>` の `xcb_generic_event_t` 互換構造体です。
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub(crate) struct XcbGenericEvent {
    pub response_type: u8,
    pub pad0: u8,
    pub sequence: u16,
    pub pad: [u32; 7],
    pub full_sequence: u32,
}

/// `<xcb/xproto.h>` のキー／ボタン／ポインタ移動共通イベント互換構造体です。
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub(crate) struct XcbInputEvent {
    pub response_type: u8,
    pub detail: u8,
    pub sequence: u16,
    pub time: u32,
    pub root: u32,
    pub event: u32,
    pub child: u32,
    pub root_x: i16,
    pub root_y: i16,
    pub event_x: i16,
    pub event_y: i16,
    pub state: u16,
    pub same_screen: u8,
    pub pad0: u8,
}

/// `<xcb/xproto.h>` の `xcb_configure_notify_event_t` 互換構造体です。
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub(crate) struct XcbConfigureNotifyEvent {
    pub response_type: u8,
    pub pad0: u8,
    pub sequence: u16,
    pub event: u32,
    pub window: u32,
    pub above_sibling: u32,
    pub x: i16,
    pub y: i16,
    pub width: u16,
    pub height: u16,
    pub border_width: u16,
    pub override_redirect: u8,
    pub pad1: u8,
}

/// `<xcb/xproto.h>` の `xcb_client_message_event_t` 互換構造体です。
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub(crate) struct XcbClientMessageEvent {
    pub response_type: u8,
    pub format: u8,
    pub sequence: u16,
    pub window: u32,
    pub type_: u32,
    pub data32: [u32; 5],
}

pub(crate) type PfnXcbConnect = unsafe extern "C" fn(*const u8, *mut i32) -> *mut c_void;
pub(crate) type PfnXcbConnHasError = unsafe extern "C" fn(*mut c_void) -> i32;
pub(crate) type PfnXcbDisconnect = unsafe extern "C" fn(*mut c_void);
pub(crate) type PfnXcbGetSetup = unsafe extern "C" fn(*mut c_void) -> *const c_void;
pub(crate) type PfnXcbSetupRootsIter = unsafe extern "C" fn(*const c_void) -> XcbScreenIterator;
pub(crate) type PfnXcbScreenNext = unsafe extern "C" fn(*mut XcbScreenIterator);
pub(crate) type PfnXcbGenerateId = unsafe extern "C" fn(*mut c_void) -> u32;
pub(crate) type PfnXcbFlush = unsafe extern "C" fn(*mut c_void) -> i32;
pub(crate) type PfnXcbGetFd = unsafe extern "C" fn(*mut c_void) -> i32;
pub(crate) type PfnXcbCreateWindow = unsafe extern "C" fn(
    *mut c_void,
    u8,
    u32,
    u32,
    i16,
    i16,
    u16,
    u16,
    u16,
    u16,
    u32,
    u32,
    *const u32,
) -> XcbVoidCookie;
pub(crate) type PfnXcbDestroyWindow = unsafe extern "C" fn(*mut c_void, u32) -> XcbVoidCookie;
pub(crate) type PfnXcbMapWindow = unsafe extern "C" fn(*mut c_void, u32) -> XcbVoidCookie;
pub(crate) type PfnXcbUnmapWindow = unsafe extern "C" fn(*mut c_void, u32) -> XcbVoidCookie;
pub(crate) type PfnXcbConfigureWindow =
    unsafe extern "C" fn(*mut c_void, u32, u16, *const u32) -> XcbVoidCookie;
pub(crate) type PfnXcbChangeProperty =
    unsafe extern "C" fn(*mut c_void, u8, u32, u32, u32, u8, u32, *const c_void) -> XcbVoidCookie;
pub(crate) type PfnXcbInternAtom =
    unsafe extern "C" fn(*mut c_void, u8, u16, *const u8) -> XcbInternAtomCookie;
pub(crate) type PfnXcbInternAtomReply = unsafe extern "C" fn(
    *mut c_void,
    XcbInternAtomCookie,
    *mut *mut c_void,
) -> *mut XcbInternAtomReply;
pub(crate) type PfnXcbCreateGc =
    unsafe extern "C" fn(*mut c_void, u32, u32, u32, *const u32) -> XcbVoidCookie;
pub(crate) type PfnXcbFreeGc = unsafe extern "C" fn(*mut c_void, u32) -> XcbVoidCookie;
pub(crate) type PfnXcbPutImage = unsafe extern "C" fn(
    *mut c_void,
    u8,
    u32,
    u32,
    u16,
    u16,
    i16,
    i16,
    u8,
    u8,
    u32,
    *const u8,
) -> XcbVoidCookie;
pub(crate) type PfnXcbPollForEvent = unsafe extern "C" fn(*mut c_void) -> *mut XcbGenericEvent;

/// 動的ロード済み `libxcb.so.1` 関数テーブルです。
#[allow(dead_code)]
pub(crate) struct XcbFfi {
    _lib: SharedLib,
    pub connect: PfnXcbConnect,
    pub connection_has_error: PfnXcbConnHasError,
    pub disconnect: PfnXcbDisconnect,
    pub get_setup: PfnXcbGetSetup,
    pub setup_roots_iterator: PfnXcbSetupRootsIter,
    pub screen_next: Option<PfnXcbScreenNext>,
    pub generate_id: PfnXcbGenerateId,
    pub flush: PfnXcbFlush,
    pub get_file_descriptor: PfnXcbGetFd,
    pub create_window: PfnXcbCreateWindow,
    pub destroy_window: PfnXcbDestroyWindow,
    pub map_window: PfnXcbMapWindow,
    pub unmap_window: PfnXcbUnmapWindow,
    pub configure_window: PfnXcbConfigureWindow,
    pub change_property: PfnXcbChangeProperty,
    pub intern_atom: PfnXcbInternAtom,
    pub intern_atom_reply: PfnXcbInternAtomReply,
    pub create_gc: PfnXcbCreateGc,
    pub free_gc: PfnXcbFreeGc,
    pub put_image: PfnXcbPutImage,
    pub poll_for_event: PfnXcbPollForEvent,
}

macro_rules! load_xcb_fn {
    ($lib:expr, $sym:literal, $ty:ty) => {{
        let ptr = $lib.try_sym_ptr($sym)?;
        unsafe { core::mem::transmute::<*mut c_void, $ty>(ptr) }
    }};
}

impl XcbFfi {
    /// 指定 SONAME から `libxcb` を動的ロードし、全必須シンボルを解決します。
    pub(crate) fn try_load(soname: &str) -> PalResult<Self> {
        let lib = SharedLib::try_open(soname)?;
        let connect = load_xcb_fn!(lib, b"xcb_connect\0", PfnXcbConnect);
        let connection_has_error =
            load_xcb_fn!(lib, b"xcb_connection_has_error\0", PfnXcbConnHasError);
        let disconnect = load_xcb_fn!(lib, b"xcb_disconnect\0", PfnXcbDisconnect);
        let get_setup = load_xcb_fn!(lib, b"xcb_get_setup\0", PfnXcbGetSetup);
        let setup_roots_iterator =
            load_xcb_fn!(lib, b"xcb_setup_roots_iterator\0", PfnXcbSetupRootsIter);
        let screen_next_ptr = lib.opt_sym_ptr(b"xcb_screen_next\0");
        let screen_next = if screen_next_ptr.is_null() {
            None
        } else {
            Some(unsafe { core::mem::transmute::<*mut c_void, PfnXcbScreenNext>(screen_next_ptr) })
        };
        let generate_id = load_xcb_fn!(lib, b"xcb_generate_id\0", PfnXcbGenerateId);
        let flush = load_xcb_fn!(lib, b"xcb_flush\0", PfnXcbFlush);
        let get_file_descriptor = load_xcb_fn!(lib, b"xcb_get_file_descriptor\0", PfnXcbGetFd);
        let create_window = load_xcb_fn!(lib, b"xcb_create_window\0", PfnXcbCreateWindow);
        let destroy_window = load_xcb_fn!(lib, b"xcb_destroy_window\0", PfnXcbDestroyWindow);
        let map_window = load_xcb_fn!(lib, b"xcb_map_window\0", PfnXcbMapWindow);
        let unmap_window = load_xcb_fn!(lib, b"xcb_unmap_window\0", PfnXcbUnmapWindow);
        let configure_window = load_xcb_fn!(lib, b"xcb_configure_window\0", PfnXcbConfigureWindow);
        let change_property = load_xcb_fn!(lib, b"xcb_change_property\0", PfnXcbChangeProperty);
        let intern_atom = load_xcb_fn!(lib, b"xcb_intern_atom\0", PfnXcbInternAtom);
        let intern_atom_reply =
            load_xcb_fn!(lib, b"xcb_intern_atom_reply\0", PfnXcbInternAtomReply);
        let create_gc = load_xcb_fn!(lib, b"xcb_create_gc\0", PfnXcbCreateGc);
        let free_gc = load_xcb_fn!(lib, b"xcb_free_gc\0", PfnXcbFreeGc);
        let put_image = load_xcb_fn!(lib, b"xcb_put_image\0", PfnXcbPutImage);
        let poll_for_event = load_xcb_fn!(lib, b"xcb_poll_for_event\0", PfnXcbPollForEvent);

        Ok(Self {
            _lib: lib,
            connect,
            connection_has_error,
            disconnect,
            get_setup,
            setup_roots_iterator,
            screen_next,
            generate_id,
            flush,
            get_file_descriptor,
            create_window,
            destroy_window,
            map_window,
            unmap_window,
            configure_window,
            change_property,
            intern_atom,
            intern_atom_reply,
            create_gc,
            free_gc,
            put_image,
            poll_for_event,
        })
    }
}
