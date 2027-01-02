//! UEFI GOP スナップショット確定および Write-Only フレームバッファ転送実装。

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::mem::offset_of;

use crate::bare_metal::validate_bgra_buffer;
use crate::error::{PalError, PalErrorKind, PalResult};
use crate::event::PalEvent;
use crate::types::{
    CursorIcon, DPI_SCALE_100_Q8_8, DirtyRectPx, PalWindowId, RawSurfaceToken, WindowDescriptor,
    WindowKind, WindowSizePx,
};
use crate::window_ext::{
    FileDropQuota, ScreenRectPx, WindowChromeMode, WindowState, clamp_dropped_paths,
};

const EFI_SUCCESS: usize = 0;

#[repr(C)]
#[derive(Clone, Copy)]
struct EfiGuid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const EFI_GRAPHICS_OUTPUT_PROTOCOL_GUID: EfiGuid = EfiGuid {
    data1: 0x9042_A9DE,
    data2: 0x23DC,
    data3: 0x4A38,
    data4: [0x96, 0xFB, 0x7A, 0xDE, 0xD0, 0x80, 0x51, 0x6A],
};

#[repr(C)]
struct EfiTableHeader {
    signature: u64,
    revision: u32,
    header_size: u32,
    crc32: u32,
    reserved: u32,
}

#[repr(C)]
struct EfiSystemTableHeaderView {
    hdr: EfiTableHeader,
    firmware_vendor: *const u16,
    firmware_revision: u32,
    console_in_handle: *mut c_void,
    con_in: *mut c_void,
    console_out_handle: *mut c_void,
    con_out: *mut c_void,
    standard_error_handle: *mut c_void,
    std_err: *mut c_void,
    runtime_services: *mut c_void,
    boot_services: *mut u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EfiPixelBitmask {
    red_mask: u32,
    green_mask: u32,
    blue_mask: u32,
    reserved_mask: u32,
}

#[repr(C)]
struct EfiGopModeInfo {
    version: u32,
    horizontal_resolution: u32,
    vertical_resolution: u32,
    pixel_format: u32,
    pixel_information: EfiPixelBitmask,
    pixels_per_scan_line: u32,
}

#[repr(C)]
struct EfiGopMode {
    max_mode: u32,
    mode: u32,
    info: *const EfiGopModeInfo,
    size_of_info: usize,
    frame_buffer_base: u64,
    frame_buffer_size: usize,
}

#[repr(C)]
struct EfiGopProtocol {
    query_mode: *mut c_void,
    set_mode: *mut c_void,
    blt: *mut c_void,
    mode: *const EfiGopMode,
}

type PfnLocateProtocol =
    unsafe extern "efiapi" fn(*const EfiGuid, *mut c_void, *mut *mut c_void) -> usize;

const BOOT_SERVICES_LOCATE_PROTOCOL_OFFSET: usize = 320;

#[cfg(target_pointer_width = "64")]
const _: () = {
    const fn check_eq(actual: usize, expected: usize) -> usize {
        actual - expected
    }
    let _ = [(); check_eq(offset_of!(EfiSystemTableHeaderView, boot_services), 96)];
    let _ = [(); check_eq(offset_of!(EfiGopProtocol, mode), 24)];
};

#[derive(Clone, Copy)]
enum GopPixelFormat {
    Rgb8,
    Bgr8,
    BitMask {
        r_mask: u32,
        r_shift: u32,
        g_mask: u32,
        g_shift: u32,
        b_mask: u32,
        b_shift: u32,
    },
}

/// Boot Services 有効期間中に確定保存する純整数スナップショットです。
///
/// 確定後は `SystemTable` / `BootServices` ポインタを一切保持・参照しません。
#[derive(Clone, Copy)]
struct UefiGopSnapshot {
    frame_buffer_base: u64,
    frame_buffer_size: usize,
    width_px: u32,
    height_px: u32,
    pixels_per_scan_line: u32,
    format: GopPixelFormat,
}

impl UefiGopSnapshot {
    fn try_capture() -> PalResult<Self> {
        let Some(ctx) = dotrs::runtime::uefi_context() else {
            return Err(PalError::from_static(
                PalErrorKind::NotInitialized,
                "UEFI Boot Services コンテキストが無効です",
            ));
        };
        let st_ptr = ctx.system_table_ptr() as *const EfiSystemTableHeaderView;
        if st_ptr.is_null() {
            return Err(PalError::from_static(
                PalErrorKind::NotInitialized,
                "EfiSystemTable ポインタが null です",
            ));
        }
        let bs_ptr = unsafe { (*st_ptr).boot_services };
        if bs_ptr.is_null() {
            return Err(PalError::from_static(
                PalErrorKind::NotInitialized,
                "EfiBootServices ポインタが null です",
            ));
        }

        let locate_slot =
            unsafe { bs_ptr.add(BOOT_SERVICES_LOCATE_PROTOCOL_OFFSET) as *const *const c_void };
        let locate_raw = unsafe { *locate_slot };
        if locate_raw.is_null() {
            return Err(PalError::from_static(
                PalErrorKind::SymbolNotFound,
                "BootServices.LocateProtocol が null です",
            ));
        }
        let locate_protocol: PfnLocateProtocol = unsafe { core::mem::transmute(locate_raw) };

        let mut iface: *mut c_void = core::ptr::null_mut();
        let status = unsafe {
            locate_protocol(
                &EFI_GRAPHICS_OUTPUT_PROTOCOL_GUID,
                core::ptr::null_mut(),
                &mut iface,
            )
        };
        if status != EFI_SUCCESS || iface.is_null() {
            return Err(PalError::from_static(
                PalErrorKind::Unsupported,
                "EFI_GRAPHICS_OUTPUT_PROTOCOL が利用できません",
            ));
        }

        let gop = iface as *const EfiGopProtocol;
        let mode_ptr = unsafe { (*gop).mode };
        if mode_ptr.is_null() {
            return Err(PalError::from_static(
                PalErrorKind::Unsupported,
                "GOP mode ポインタが null です",
            ));
        }
        let mode = unsafe { &*mode_ptr };
        if mode.info.is_null() || mode.frame_buffer_base == 0 || mode.frame_buffer_size == 0 {
            return Err(PalError::from_static(
                PalErrorKind::Unsupported,
                "GOP フレームバッファ情報が無効です",
            ));
        }
        let info = unsafe { &*mode.info };
        if info.horizontal_resolution == 0
            || info.vertical_resolution == 0
            || info.pixels_per_scan_line < info.horizontal_resolution
        {
            return Err(PalError::from_static(
                PalErrorKind::Unsupported,
                "GOP 解像度または scanline が不正です",
            ));
        }

        let format = match info.pixel_format {
            0 => GopPixelFormat::Rgb8,
            1 => GopPixelFormat::Bgr8,
            2 => {
                let pm = info.pixel_information;
                if pm.red_mask == 0 || pm.green_mask == 0 || pm.blue_mask == 0 {
                    return Err(PalError::from_static(
                        PalErrorKind::Unsupported,
                        "GOP BitMask のカラーマスクが不正です",
                    ));
                }
                GopPixelFormat::BitMask {
                    r_mask: pm.red_mask,
                    r_shift: pm.red_mask.trailing_zeros(),
                    g_mask: pm.green_mask,
                    g_shift: pm.green_mask.trailing_zeros(),
                    b_mask: pm.blue_mask,
                    b_shift: pm.blue_mask.trailing_zeros(),
                }
            }
            _ => {
                return Err(PalError::from_static(
                    PalErrorKind::Unsupported,
                    "BltOnly または未知の GOP ピクセル形式です",
                ));
            }
        };

        Ok(Self {
            frame_buffer_base: mode.frame_buffer_base,
            frame_buffer_size: mode.frame_buffer_size,
            width_px: info.horizontal_resolution,
            height_px: info.vertical_resolution,
            pixels_per_scan_line: info.pixels_per_scan_line,
            format,
        })
    }
}

struct UefiWindowSlot {
    generation: u32,
    alive: bool,
    owner: Option<PalWindowId>,
    is_main: bool,
}

/// UEFI GOP スナップショットを保持する Write-Only PAL 実装です。
pub(crate) struct UefiGopPal {
    snapshot: UefiGopSnapshot,
    slots: Vec<UefiWindowSlot>,
    events: VecDeque<PalEvent>,
    drop_quota: FileDropQuota,
}

impl UefiGopPal {
    pub(crate) fn try_create() -> PalResult<Self> {
        let snapshot = UefiGopSnapshot::try_capture()?;
        Ok(Self {
            snapshot,
            slots: Vec::new(),
            events: VecDeque::new(),
            drop_quota: FileDropQuota::DEFAULT,
        })
    }

    fn slot(&self, window: PalWindowId) -> Option<&UefiWindowSlot> {
        let slot = self.slots.get(window.index as usize)?;
        if slot.alive && slot.generation == window.generation {
            Some(slot)
        } else {
            None
        }
    }

    fn slot_mut(&mut self, window: PalWindowId) -> Option<&mut UefiWindowSlot> {
        let slot = self.slots.get_mut(window.index as usize)?;
        if slot.alive && slot.generation == window.generation {
            Some(slot)
        } else {
            None
        }
    }

    fn retire_slot(slot: &mut UefiWindowSlot) {
        slot.alive = false;
        slot.owner = None;
        slot.is_main = false;
        let next = slot.generation.wrapping_add(1);
        slot.generation = if next == 0 { 1 } else { next };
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
        let (owner, is_main) = match desc.kind {
            WindowKind::MainWindow => {
                if self.slots.iter().any(|s| s.alive && s.is_main) {
                    return Err(PalError::from_static(
                        PalErrorKind::AlreadyInitialized,
                        "UEFI GOP のメインウィンドウは既に作成されています",
                    ));
                }
                (None, true)
            }
            WindowKind::ToolWindow { owner } => {
                if !self.is_window_alive(owner) {
                    return Err(PalError::from_static(
                        PalErrorKind::OwnerNotFound,
                        "ToolWindow の親ウィンドウが存在しません",
                    ));
                }
                (Some(owner), false)
            }
        };

        if let Some((idx, slot)) = self.slots.iter_mut().enumerate().find(|(_, s)| !s.alive) {
            let index = u32::try_from(idx).map_err(|_| {
                PalError::from_static(PalErrorKind::OutOfBounds, "ウィンドウ数が上限を超えました")
            })?;
            slot.alive = true;
            slot.owner = owner;
            slot.is_main = is_main;
            return Ok(PalWindowId::from_parts(index, slot.generation));
        }

        let index = u32::try_from(self.slots.len()).map_err(|_| {
            PalError::from_static(PalErrorKind::OutOfBounds, "ウィンドウ数が上限を超えました")
        })?;
        self.slots.push(UefiWindowSlot {
            generation: 1,
            alive: true,
            owner,
            is_main,
        });
        Ok(PalWindowId::from_parts(index, 1))
    }

    pub(crate) fn try_destroy_window(&mut self, window: PalWindowId) -> PalResult<()> {
        let Some(slot) = self.slot_mut(window) else {
            return Err(PalError::from_static(
                PalErrorKind::StaleWindowId,
                "指定ウィンドウは既に破棄されているか無効です",
            ));
        };
        Self::retire_slot(slot);
        let mut stack = Vec::new();
        stack.push(window);
        while let Some(parent) = stack.pop() {
            for idx in 0..self.slots.len() {
                let Some(child) = self.slots.get_mut(idx) else {
                    continue;
                };
                if child.alive && child.owner == Some(parent) {
                    let child_gen = child.generation;
                    Self::retire_slot(child);
                    if let Ok(child_idx) = u32::try_from(idx) {
                        stack.push(PalWindowId::from_parts(child_idx, child_gen));
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn is_window_alive(&self, window: PalWindowId) -> bool {
        self.slot(window).is_some()
    }

    pub(crate) fn try_window_size(&self, window: PalWindowId) -> PalResult<WindowSizePx> {
        if !self.is_window_alive(window) {
            return Err(PalError::from_static(
                PalErrorKind::StaleWindowId,
                "指定ウィンドウは既に破棄されているか無効です",
            ));
        }
        Ok(WindowSizePx {
            width_px: self.snapshot.width_px,
            height_px: self.snapshot.height_px,
            dpi_scale_q8_8: DPI_SCALE_100_Q8_8,
        })
    }

    pub(crate) fn try_raw_surface_token(&self, window: PalWindowId) -> PalResult<RawSurfaceToken> {
        if !self.is_window_alive(window) {
            return Err(PalError::from_static(
                PalErrorKind::StaleWindowId,
                "指定ウィンドウは既に破棄されているか無効です",
            ));
        }
        Ok(RawSurfaceToken::BareMetal {
            display_id: 0,
            framebuffer_token: self.snapshot.frame_buffer_base,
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
        if !self.is_window_alive(window) {
            return Err(PalError::from_static(
                PalErrorKind::StaleWindowId,
                "指定ウィンドウは既に破棄されているか無効です",
            ));
        }
        let src_stride =
            validate_bgra_buffer(full_bgra8, full_width_px, full_height_px, stride_bytes)?;
        let dst_stride = (self.snapshot.pixels_per_scan_line as usize)
            .checked_mul(4)
            .ok_or_else(|| {
                PalError::from_static(PalErrorKind::OutOfBounds, "GOP scanline が桁あふれしました")
            })?;
        let clip_w = self.snapshot.width_px.min(full_width_px);
        let clip_h = self.snapshot.height_px.min(full_height_px);
        let fb_base = self.snapshot.frame_buffer_base as *mut u8;

        for rect in dirty_rects {
            let Some(clipped) = rect.clip_to(clip_w, clip_h) else {
                continue;
            };
            let copy_bytes = (clipped.width as usize).checked_mul(4).ok_or_else(|| {
                PalError::from_static(PalErrorKind::OutOfBounds, "行コピー長が桁あふれしました")
            })?;
            let x_bytes = (clipped.x as usize).checked_mul(4).ok_or_else(|| {
                PalError::from_static(PalErrorKind::OutOfBounds, "X バイト位置が桁あふれしました")
            })?;
            for row in 0..clipped.height {
                let y = clipped.y.saturating_add(row) as usize;
                let src_start = y
                    .checked_mul(src_stride)
                    .and_then(|v| v.checked_add(x_bytes))
                    .ok_or_else(|| {
                        PalError::from_static(
                            PalErrorKind::OutOfBounds,
                            "ソース位置が桁あふれしました",
                        )
                    })?;
                let src_end = src_start.checked_add(copy_bytes).ok_or_else(|| {
                    PalError::from_static(PalErrorKind::OutOfBounds, "ソース終端が桁あふれしました")
                })?;
                let dst_start = y
                    .checked_mul(dst_stride)
                    .and_then(|v| v.checked_add(x_bytes))
                    .ok_or_else(|| {
                        PalError::from_static(
                            PalErrorKind::OutOfBounds,
                            "GOP 位置が桁あふれしました",
                        )
                    })?;
                let dst_end = dst_start.checked_add(copy_bytes).ok_or_else(|| {
                    PalError::from_static(PalErrorKind::OutOfBounds, "GOP 終端が桁あふれしました")
                })?;
                if dst_end > self.snapshot.frame_buffer_size {
                    return Err(PalError::from_static(
                        PalErrorKind::OutOfBounds,
                        "GOP フレームバッファ境界を超えました",
                    ));
                }
                let Some(src_row) = full_bgra8.get(src_start..src_end) else {
                    return Err(PalError::from_static(
                        PalErrorKind::OutOfBounds,
                        "入力バッファ境界を超えました",
                    ));
                };
                let dst_ptr = unsafe { fb_base.add(dst_start) };
                match self.snapshot.format {
                    GopPixelFormat::Bgr8 => unsafe {
                        core::ptr::copy_nonoverlapping(src_row.as_ptr(), dst_ptr, copy_bytes);
                    },
                    GopPixelFormat::Rgb8 => write_converted_rgb8(src_row, dst_ptr),
                    GopPixelFormat::BitMask {
                        r_mask,
                        r_shift,
                        g_mask,
                        g_shift,
                        b_mask,
                        b_shift,
                    } => write_converted_bitmask(
                        src_row, dst_ptr, r_mask, r_shift, g_mask, g_shift, b_mask, b_shift,
                    ),
                }
            }
        }
        Ok(())
    }

    pub(crate) fn try_poll_event(&mut self) -> PalResult<Option<PalEvent>> {
        Ok(self.events.pop_front())
    }

    pub(crate) fn try_wait_event_timeout(
        &mut self,
        timeout_micros: u64,
    ) -> PalResult<Option<PalEvent>> {
        let _ = timeout_micros;
        self.try_poll_event()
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

    pub(crate) const fn file_drop_quota(&self) -> FileDropQuota {
        self.drop_quota
    }
    pub(crate) fn set_file_drop_quota(&mut self, q: FileDropQuota) {
        self.drop_quota = q;
    }
    pub(crate) fn try_window_client_screen_rect(&self, w: PalWindowId) -> PalResult<ScreenRectPx> {
        self.is_window_alive(w)
            .then_some(ScreenRectPx::new(
                0,
                0,
                self.snapshot.width_px,
                self.snapshot.height_px,
            ))
            .ok_or_else(|| PalError::from_static(PalErrorKind::StaleWindowId, "無効ウィンドウ"))
    }
    pub(crate) fn try_window_chrome_mode(&self, w: PalWindowId) -> PalResult<WindowChromeMode> {
        self.is_window_alive(w)
            .then_some(WindowChromeMode::Frameless)
            .ok_or_else(|| PalError::from_static(PalErrorKind::StaleWindowId, "無効ウィンドウ"))
    }
    pub(crate) fn try_window_state(&self, w: PalWindowId) -> PalResult<WindowState> {
        self.is_window_alive(w)
            .then_some(WindowState::Fullscreen)
            .ok_or_else(|| PalError::from_static(PalErrorKind::StaleWindowId, "無効ウィンドウ"))
    }

    pub(crate) fn try_clipboard_text(&mut self) -> PalResult<Option<String>> {
        Err(PalError::unsupported("UEFI GOP はクリップボード非対応です"))
    }

    pub(crate) fn try_set_clipboard_text(&mut self, _text: &str) -> PalResult<()> {
        Err(PalError::unsupported("UEFI GOP はクリップボード非対応です"))
    }

    pub(crate) fn try_set_cursor_icon(
        &mut self,
        window: PalWindowId,
        _icon: CursorIcon,
    ) -> PalResult<()> {
        if !self.is_window_alive(window) {
            return Err(PalError::from_static(
                PalErrorKind::StaleWindowId,
                "指定ウィンドウは既に破棄されているか無効です",
            ));
        }
        Ok(())
    }

    pub(crate) fn try_set_ime_cursor_rect(
        &mut self,
        window: PalWindowId,
        _x: i32,
        _y: i32,
        _w: u32,
        _h: u32,
    ) -> PalResult<()> {
        if !self.is_window_alive(window) {
            return Err(PalError::from_static(
                PalErrorKind::StaleWindowId,
                "指定ウィンドウは既に破棄されているか無効です",
            ));
        }
        Ok(())
    }
}

fn write_converted_rgb8(src_row: &[u8], dst_ptr: *mut u8) {
    let mut staging = [0u8; 256];
    let mut offset = 0usize;
    let mut out_len = 0usize;
    for px in src_row.chunks_exact(4) {
        let (Some(&b), Some(&g), Some(&r)) = (px.first(), px.get(1), px.get(2)) else {
            continue;
        };
        if let Some(dst) = staging.get_mut(out_len..out_len.saturating_add(4)) {
            dst.copy_from_slice(&[r, g, b, 0]);
        }
        out_len = out_len.saturating_add(4);
        if out_len == staging.len() {
            unsafe {
                core::ptr::copy_nonoverlapping(staging.as_ptr(), dst_ptr.add(offset), out_len);
            }
            offset = offset.saturating_add(out_len);
            out_len = 0;
        }
    }
    if out_len > 0 {
        unsafe {
            core::ptr::copy_nonoverlapping(staging.as_ptr(), dst_ptr.add(offset), out_len);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn write_converted_bitmask(
    src_row: &[u8],
    dst_ptr: *mut u8,
    r_mask: u32,
    r_shift: u32,
    g_mask: u32,
    g_shift: u32,
    b_mask: u32,
    b_shift: u32,
) {
    let mut staging = [0u8; 256];
    let mut offset = 0usize;
    let mut out_len = 0usize;
    for px in src_row.chunks_exact(4) {
        let (Some(&b), Some(&g), Some(&r)) = (px.first(), px.get(1), px.get(2)) else {
            continue;
        };
        let packed = (((r as u32) << r_shift) & r_mask)
            | (((g as u32) << g_shift) & g_mask)
            | (((b as u32) << b_shift) & b_mask);
        if let Some(dst) = staging.get_mut(out_len..out_len.saturating_add(4)) {
            dst.copy_from_slice(&packed.to_le_bytes());
        }
        out_len = out_len.saturating_add(4);
        if out_len == staging.len() {
            unsafe {
                core::ptr::copy_nonoverlapping(staging.as_ptr(), dst_ptr.add(offset), out_len);
            }
            offset = offset.saturating_add(out_len);
            out_len = 0;
        }
    }
    if out_len > 0 {
        unsafe {
            core::ptr::copy_nonoverlapping(staging.as_ptr(), dst_ptr.add(offset), out_len);
        }
    }
}

/// x86 COM1（`0x3F8`）へ ASCII バイト列と改行を送信します（汎用レジスタ `dx`/`al` のみ）。
pub(crate) fn write_com1_line(line: &str) {
    #[cfg(target_arch = "x86_64")]
    {
        for &b in line.as_bytes() {
            com1_write_byte(b);
        }
        com1_write_byte(b'\n');
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = line;
    }
}

#[cfg(target_arch = "x86_64")]
fn com1_write_byte(byte: u8) {
    const COM1_DATA: u16 = 0x03F8;
    const COM1_LSR: u16 = 0x03FD;
    const LSR_TX_EMPTY: u8 = 0x20;
    for _ in 0..65_536u32 {
        let lsr: u8;
        unsafe {
            core::arch::asm!(
                "in al, dx",
                out("al") lsr,
                in("dx") COM1_LSR,
                options(nomem, nostack, preserves_flags),
            );
        }
        if (lsr & LSR_TX_EMPTY) != 0 {
            break;
        }
    }
    unsafe {
        core::arch::asm!(
            "out dx, al",
            in("dx") COM1_DATA,
            in("al") byte,
            options(nomem, nostack, preserves_flags),
        );
    }
}
