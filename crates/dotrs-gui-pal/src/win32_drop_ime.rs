//! Win32 `WM_DROPFILES`（可変 `FileDropQuota`）および ATOK 共存インライン IME 処理。

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::c_void;

use crate::event::PalEvent;
use crate::types::PalWindowId;
use crate::win32_chrome as chrome;
use crate::win32_ffi::{self as ffi, Point};
use crate::win32_ffi_ext::{self as ext, PfnDragFinish};
use crate::win32_window::{SharedSink, Win32Pal, WindowCtx};
use crate::window_ext::try_push_dropped_path;

struct HdropGuard {
    hdrop: *mut c_void,
    finish: PfnDragFinish,
}

impl Drop for HdropGuard {
    fn drop(&mut self) {
        if !self.hdrop.is_null() {
            unsafe { (self.finish)(self.hdrop) };
        }
    }
}

pub(crate) fn handle_drop_ime_message(
    ctx: &WindowCtx,
    sink: &SharedSink,
    hwnd: *mut c_void,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> Option<isize> {
    match msg {
        ext::WM_DROPFILES => {
            handle_wm_dropfiles(ctx, sink, wparam as *mut c_void);
            Some(0)
        }
        ext::WM_IME_STARTCOMPOSITION => {
            ctx.ext.ime_composing.set(true);
            Some(0)
        }
        ext::WM_IME_COMPOSITION => {
            handle_wm_ime_composition(ctx, sink, hwnd, lparam as u32);
            Some(0)
        }
        ext::WM_IME_ENDCOMPOSITION => {
            ctx.ext.ime_composing.set(false);
            sink.push(PalEvent::ImePreedit {
                window: ctx.id,
                text: String::new(),
                target_byte_range: None,
                cursor_byte: 0,
            });
            Some(0)
        }
        // WM_IME_NOTIFY は ATOK / MS-IME の候補・推測変換ウィンドウを機能させるため必ず素通しする。
        ext::WM_IME_NOTIFY => Some(unsafe { (sink.def_window_proc_w)(hwnd, msg, wparam, lparam) }),
        _ => None,
    }
}

/// IME 変換中に制御キーを GUI 側が横取りしないよう判定します。
pub(crate) fn should_pass_key_to_ime(ctx: &WindowCtx, wparam: usize) -> bool {
    if wparam == ext::VK_PROCESSKEY {
        return true;
    }
    if !ctx.ext.ime_composing.get() {
        return false;
    }
    matches!(
        wparam,
        0x08 | 0x09 | 0x0D | 0x1B | 0x20 | 0x21..=0x28 | 0x2E | 0x70..=0x7B
    )
}

pub(crate) fn decode_vk_event(sink: &SharedSink, vk: u16, lparam: isize) -> crate::event::KeyCode {
    let mv = sink.ext.user32.as_ref().and_then(|u| u.map_virtual_key_w);
    ext::map_vk_ext_to_keycode(vk, lparam, mv)
}

fn handle_wm_dropfiles(ctx: &WindowCtx, sink: &SharedSink, hdrop: *mut c_void) {
    let Some(shell) = sink.ext.shell32.as_ref() else {
        return;
    };
    let _guard = HdropGuard {
        hdrop,
        finish: shell.drag_finish,
    };
    let mut pt = Point { x: 0, y: 0 };
    unsafe {
        let _ = (shell.drag_query_point)(hdrop, &mut pt);
    }
    let count = unsafe { (shell.drag_query_file_w)(hdrop, u32::MAX, core::ptr::null_mut(), 0) };
    let quota = sink.drop_quota.get();
    let limit = count.min(quota.max_files.min(u32::MAX as usize) as u32);
    let mut paths = Vec::new();
    let mut used_bytes = 0usize;
    let mut wide_buf: Vec<u16> = Vec::new();
    for idx in 0..limit {
        let needed = unsafe { (shell.drag_query_file_w)(hdrop, idx, core::ptr::null_mut(), 0) };
        if needed == 0 {
            continue;
        }
        wide_buf.clear();
        wide_buf.resize((needed as usize).saturating_add(1), 0);
        let written = unsafe {
            (shell.drag_query_file_w)(hdrop, idx, wide_buf.as_mut_ptr(), wide_buf.len() as u32)
        };
        if written == 0 {
            continue;
        }
        let slice = wide_buf.get(..written as usize).unwrap_or(&[]);
        let utf8 = String::from_utf16_lossy(slice);
        if !try_push_dropped_path(&mut paths, &mut used_bytes, utf8, quota) {
            break;
        }
    }
    if !paths.is_empty() {
        sink.push(PalEvent::FilesDropped {
            window: ctx.id,
            paths,
            x_px: pt.x,
            y_px: pt.y,
        });
    }
}

fn handle_wm_ime_composition(ctx: &WindowCtx, sink: &SharedSink, hwnd: *mut c_void, flags: u32) {
    let Some(imm) = sink.ext.imm32.as_ref() else {
        return;
    };
    let himc = unsafe { (imm.get_context)(hwnd) };
    if himc.is_null() {
        return;
    }
    if (flags & ext::GCS_RESULTSTR) != 0
        && let Some(units) = read_ime_u16(imm, himc, ext::GCS_RESULTSTR)
    {
        for ch in char::decode_utf16(units).filter_map(Result::ok) {
            sink.push(PalEvent::TextInput { window: ctx.id, ch });
        }
    }
    if (flags & ext::GCS_COMPSTR) != 0 {
        let units = read_ime_u16(imm, himc, ext::GCS_COMPSTR).unwrap_or_default();
        let attrs = read_ime_bytes(imm, himc, ext::GCS_COMPATTR).unwrap_or_default();
        let cursor_u16 = unsafe {
            (imm.get_composition_string_w)(himc, ext::GCS_CURSORPOS, core::ptr::null_mut(), 0)
        }
        .max(0) as usize;
        let (text, utf8_offsets) = decode_utf16_with_offsets(&units);
        let cursor_byte = utf8_offsets
            .get(cursor_u16.min(units.len()))
            .copied()
            .unwrap_or(text.len())
            .min(u32::MAX as usize) as u32;
        let target_byte_range = find_target_clause_range(&attrs, &utf8_offsets, units.len());
        ctx.ext.ime_composing.set(!text.is_empty());
        sink.push(PalEvent::ImePreedit {
            window: ctx.id,
            text,
            target_byte_range,
            cursor_byte,
        });
    }
    unsafe {
        let _ = (imm.release_context)(hwnd, himc);
    }
}

fn read_ime_bytes(imm: &ext::Imm32Ext, himc: *mut c_void, index: u32) -> Option<Vec<u8>> {
    let byte_len = unsafe { (imm.get_composition_string_w)(himc, index, core::ptr::null_mut(), 0) };
    if byte_len <= 0 {
        return None;
    }
    let len = byte_len as usize;
    let mut buf = vec![0u8; len];
    let got =
        unsafe { (imm.get_composition_string_w)(himc, index, buf.as_mut_ptr().cast(), len as u32) };
    if got <= 0 {
        return None;
    }
    buf.truncate((got as usize).min(len));
    Some(buf)
}

fn read_ime_u16(imm: &ext::Imm32Ext, himc: *mut c_void, index: u32) -> Option<Vec<u16>> {
    let raw = read_ime_bytes(imm, himc, index)?;
    let mut out = Vec::with_capacity(raw.len() / 2);
    for pair in raw.chunks_exact(2) {
        if let [lo, hi] = pair {
            out.push(u16::from_le_bytes([*lo, *hi]));
        }
    }
    Some(out)
}

fn decode_utf16_with_offsets(units: &[u16]) -> (String, Vec<usize>) {
    let mut out = String::new();
    let mut offsets = Vec::with_capacity(units.len().saturating_add(1));
    let mut i = 0usize;
    while i < units.len() {
        let Some(&u) = units.get(i) else {
            break;
        };
        offsets.push(out.len());
        if (0xD800..=0xDBFF).contains(&u)
            && let Some(&lo) = units.get(i.saturating_add(1))
            && (0xDC00..=0xDFFF).contains(&lo)
        {
            let scalar = 0x1_0000u32.saturating_add(
                ((u as u32).saturating_sub(0xD800) << 10) | (lo as u32).saturating_sub(0xDC00),
            );
            let ch = char::from_u32(scalar).unwrap_or('\u{FFFD}');
            out.push(ch);
            offsets.push(out.len());
            i = i.saturating_add(2);
            continue;
        }
        let ch = char::from_u32(u as u32).unwrap_or('\u{FFFD}');
        out.push(ch);
        i = i.saturating_add(1);
    }
    offsets.push(out.len());
    (out, offsets)
}

fn find_target_clause_range(
    attrs: &[u8],
    utf8_offsets: &[usize],
    unit_len: usize,
) -> Option<(u32, u32)> {
    let mut start: Option<usize> = None;
    let mut end: usize = 0;
    for (idx, &a) in attrs.iter().enumerate().take(unit_len) {
        let is_target = a == ext::ATTR_TARGET_CONVERTED || a == ext::ATTR_TARGET_NOTCONVERTED;
        if is_target {
            if start.is_none() {
                start = Some(idx);
            }
            end = idx.saturating_add(1);
        } else if start.is_some() {
            break;
        }
    }
    let s_u16 = start?;
    let s_b = utf8_offsets.get(s_u16).copied()?;
    let e_b = utf8_offsets.get(end.min(unit_len)).copied()?;
    (e_b > s_b).then_some((
        s_b.min(u32::MAX as usize) as u32,
        e_b.min(u32::MAX as usize) as u32,
    ))
}

impl Win32Pal {
    pub(crate) fn destroy_slot_by_id(&mut self, id: PalWindowId) {
        let Ok(idx) = usize::try_from(id.index) else {
            return;
        };
        let Some(slot) = self.slots.get_mut(idx) else {
            return;
        };
        if !slot.alive || slot.generation != id.generation {
            return;
        }
        let (hwnd, ctx_ptr) = (slot.hwnd, slot.ctx_ptr);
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
            chrome::destroy_owned_hicon(&self.sink, ctx_ptr);
            unsafe { drop(Box::from_raw(ctx_ptr)) };
        }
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
