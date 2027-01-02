//! XCB イベント変換および `xcb_put_image` チャンク転送ヘルパー。

use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::ffi::c_void;

use crate::error::{PalError, PalErrorKind, PalResult};
use crate::event::{KeyMod, MouseButton, PalEvent};
use crate::linux_dl;
use crate::linux_xcb_ffi::{self as ffi, XcbFfi};
use crate::types::{DirtyRectPx, PalWindowId};

const MAX_PUT_IMAGE_BAND_BYTES: u32 = 65_536;

pub(crate) struct XcbWindowSlot {
    pub generation: u32,
    pub alive: bool,
    pub owner: Option<PalWindowId>,
    pub xid: u32,
    pub gc: u32,
    pub width_px: u32,
    pub height_px: u32,
    pub meta: crate::linux_chrome::LinuxWinMeta,
}

const fn map_xcb_mods(state: u16) -> KeyMod {
    let mut bits = 0u8;
    if (state & ffi::XCB_MOD_MASK_SHIFT) != 0 {
        bits |= KeyMod::SHIFT.0;
    }
    if (state & ffi::XCB_MOD_MASK_CONTROL) != 0 {
        bits |= KeyMod::CTRL.0;
    }
    if (state & ffi::XCB_MOD_MASK_1) != 0 {
        bits |= KeyMod::ALT.0;
    }
    if (state & ffi::XCB_MOD_MASK_4) != 0 {
        bits |= KeyMod::SUPER.0;
    }
    KeyMod(bits)
}

/// クリップ済み Dirty 矩形群を 64 KiB 以下の水平バンドへ分割して `xcb_put_image` 転送します。
#[allow(clippy::too_many_arguments)]
pub(crate) fn present_dirty_rects_xcb(
    xf: &XcbFfi,
    conn: *mut c_void,
    xid: u32,
    gc: u32,
    depth: u8,
    clip_w: u32,
    clip_h: u32,
    full_bgra8: &[u8],
    src_stride: usize,
    dirty_rects: &[DirtyRectPx],
    scratch_bgra: &mut Vec<u8>,
) -> PalResult<()> {
    let mut sent_any = false;
    for rect in dirty_rects {
        let Some(c) = rect.clip_to(clip_w, clip_h) else {
            continue;
        };
        let row_u32 = c
            .width
            .checked_mul(4)
            .ok_or_else(|| PalError::from_static(PalErrorKind::OutOfBounds, "行長桁あふれ"))?;
        let row_bytes = row_u32 as usize;
        let x_bytes = (c.x as usize)
            .checked_mul(4)
            .ok_or_else(|| PalError::from_static(PalErrorKind::OutOfBounds, "X 桁あふれ"))?;
        let band_cap = MAX_PUT_IMAGE_BAND_BYTES
            .checked_div(row_u32)
            .unwrap_or(1)
            .max(1)
            .min(c.height);
        let mut off_y = 0u32;
        while off_y < c.height {
            let bh = band_cap.min(c.height.saturating_sub(off_y));
            let band_bytes = row_bytes.checked_mul(bh as usize).ok_or_else(|| {
                PalError::from_static(PalErrorKind::OutOfBounds, "バンド長桁あふれ")
            })?;
            let band_u32 = u32::try_from(band_bytes).map_err(|_| {
                PalError::from_static(PalErrorKind::OutOfBounds, "バンド長上限超過")
            })?;
            scratch_bgra.clear();
            scratch_bgra.reserve(band_bytes);
            for row in 0..bh {
                let y = c.y.saturating_add(off_y).saturating_add(row) as usize;
                let s0 = y
                    .checked_mul(src_stride)
                    .and_then(|v| v.checked_add(x_bytes))
                    .ok_or_else(|| {
                        PalError::from_static(PalErrorKind::OutOfBounds, "ソース位置桁あふれ")
                    })?;
                let s1 = s0.checked_add(row_bytes).ok_or_else(|| {
                    PalError::from_static(PalErrorKind::OutOfBounds, "ソース終端桁あふれ")
                })?;
                let Some(src_row) = full_bgra8.get(s0..s1) else {
                    return Err(PalError::from_static(
                        PalErrorKind::OutOfBounds,
                        "コピー範囲外",
                    ));
                };
                scratch_bgra.extend_from_slice(src_row);
            }
            unsafe {
                let _ = (xf.put_image)(
                    conn,
                    ffi::XCB_IMAGE_FORMAT_Z_PIXMAP,
                    xid,
                    gc,
                    c.width.min(u16::MAX as u32) as u16,
                    bh.min(u16::MAX as u32) as u16,
                    c.x.min(i16::MAX as u32) as i16,
                    c.y.saturating_add(off_y).min(i16::MAX as u32) as i16,
                    0,
                    depth,
                    band_u32,
                    scratch_bgra.as_ptr(),
                );
            }
            sent_any = true;
            off_y = off_y.saturating_add(bh);
        }
    }
    if sent_any {
        unsafe {
            let _ = (xf.flush)(conn);
        }
    }
    Ok(())
}

fn find_slot_by_xid(slots: &[XcbWindowSlot], xid: u32) -> Option<(usize, PalWindowId)> {
    slots
        .iter()
        .enumerate()
        .find(|(_, s)| s.alive && s.xid == xid)
        .and_then(|(idx, s)| {
            Some((
                idx,
                PalWindowId::from_parts(u32::try_from(idx).ok()?, s.generation),
            ))
        })
}

fn find_window_by_xid(slots: &[XcbWindowSlot], xid: u32) -> Option<PalWindowId> {
    find_slot_by_xid(slots, xid).map(|(_, id)| id)
}

/// 受信した生 XCB イベントを `PalEvent` へ変換してキューへ格納します。
pub(crate) fn handle_raw_event(
    ev_ptr: *mut ffi::XcbGenericEvent,
    wm_delete_window: u32,
    slots: &mut [XcbWindowSlot],
    events: &mut VecDeque<PalEvent>,
) {
    let ev_type = unsafe { (*ev_ptr).response_type & 0x7F };
    match ev_type {
        ffi::XCB_CLIENT_MESSAGE => {
            let cm = unsafe { *ev_ptr.cast::<ffi::XcbClientMessageEvent>() };
            if wm_delete_window != 0
                && cm.data32.first().copied() == Some(wm_delete_window)
                && let Some(window) = find_window_by_xid(slots, cm.window)
            {
                events.push_back(PalEvent::CloseRequested { window });
            }
        }
        ffi::XCB_CONFIGURE_NOTIFY => {
            let cfg = unsafe { *ev_ptr.cast::<ffi::XcbConfigureNotifyEvent>() };
            let (nw, nh) = (cfg.width as u32, cfg.height as u32);
            if let Some((idx, window)) = find_slot_by_xid(slots, cfg.window)
                && let Some(s) = slots.get_mut(idx)
                && (s.width_px != nw || s.height_px != nh)
            {
                s.width_px = nw;
                s.height_px = nh;
                events.push_back(PalEvent::Resized {
                    window,
                    width_px: nw,
                    height_px: nh,
                });
            }
        }
        ffi::XCB_EXPOSE => {
            // xcb_expose_event_t のオフセット 4（u32）も対象ウィンドウ XID。
            let cfg = unsafe { *ev_ptr.cast::<ffi::XcbConfigureNotifyEvent>() };
            if let Some(window) = find_window_by_xid(slots, cfg.event) {
                events.push_back(PalEvent::RedrawRequested { window });
            }
        }
        ffi::XCB_FOCUS_IN | ffi::XCB_FOCUS_OUT => {
            let inp = unsafe { *ev_ptr.cast::<ffi::XcbInputEvent>() };
            if let Some(window) = find_window_by_xid(slots, inp.event) {
                events.push_back(PalEvent::Focused {
                    window,
                    focused: ev_type == ffi::XCB_FOCUS_IN,
                });
            }
        }
        ffi::XCB_MOTION_NOTIFY => {
            let inp = unsafe { *ev_ptr.cast::<ffi::XcbInputEvent>() };
            if let Some(window) = find_window_by_xid(slots, inp.event) {
                events.push_back(PalEvent::MouseMove {
                    window,
                    x_px: inp.event_x as i32,
                    y_px: inp.event_y as i32,
                    modifiers: map_xcb_mods(inp.state),
                });
            }
        }
        ffi::XCB_BUTTON_PRESS | ffi::XCB_BUTTON_RELEASE => {
            handle_button_event(ev_ptr, ev_type == ffi::XCB_BUTTON_PRESS, slots, events);
        }
        ffi::XCB_KEY_PRESS | ffi::XCB_KEY_RELEASE => {
            handle_key_event(ev_ptr, ev_type == ffi::XCB_KEY_PRESS, slots, events);
        }
        _ => {}
    }
}

fn handle_button_event(
    ev_ptr: *mut ffi::XcbGenericEvent,
    is_down: bool,
    slots: &[XcbWindowSlot],
    events: &mut VecDeque<PalEvent>,
) {
    let inp = unsafe { *ev_ptr.cast::<ffi::XcbInputEvent>() };
    let Some(window) = find_window_by_xid(slots, inp.event) else {
        return;
    };
    let (modifiers, x_px, y_px) = (
        map_xcb_mods(inp.state),
        inp.event_x as i32,
        inp.event_y as i32,
    );
    match inp.detail {
        1..=3 => {
            let button = match inp.detail {
                1 => MouseButton::Left,
                2 => MouseButton::Middle,
                _ => MouseButton::Right,
            };
            events.push_back(if is_down {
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
        4 | 5 if is_down => events.push_back(PalEvent::MouseWheel {
            window,
            delta_x_q8: 0,
            delta_y_q8: if inp.detail == 4 { 256 } else { -256 },
            modifiers,
        }),
        6 | 7 if is_down => events.push_back(PalEvent::MouseWheel {
            window,
            delta_x_q8: if inp.detail == 6 { -256 } else { 256 },
            delta_y_q8: 0,
            modifiers,
        }),
        _ => {}
    }
}

fn handle_key_event(
    ev_ptr: *mut ffi::XcbGenericEvent,
    is_down: bool,
    slots: &[XcbWindowSlot],
    events: &mut VecDeque<PalEvent>,
) {
    let inp = unsafe { *ev_ptr.cast::<ffi::XcbInputEvent>() };
    if inp.detail < 8 {
        return;
    }
    let Some(window) = find_window_by_xid(slots, inp.event) else {
        return;
    };
    let modifiers = map_xcb_mods(inp.state);
    linux_dl::push_evdev_key_events(events, window, (inp.detail - 8) as u32, is_down, modifiers);
}
