//! ベアメタル／独自 OS 向け GUI ドライバ VTable 登録とアダプタ実装。

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU8, Ordering};

use crate::error::{PalError, PalErrorKind, PalResult};
use crate::event::PalEvent;
use crate::types::{
    CursorIcon, DirtyRectPx, PalWindowId, RawSurfaceToken, WindowDescriptor, WindowKind,
    WindowSizePx,
};
use crate::window_ext::{
    FileDropQuota, ScreenPointPx, ScreenRectPx, WindowChromeMode, WindowState, clamp_dropped_paths,
};

const STATE_UNINIT: u8 = 0;
const STATE_INITING: u8 = 1;
const STATE_READY: u8 = 2;

/// ベアメタル表示デバイスの幾何情報と不透明トークンです。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BareMetalDisplayInfo {
    pub display_id: u32,
    pub width_px: u32,
    pub height_px: u32,
    pub dpi_scale_q8_8: u16,
    pub framebuffer_token: u64,
}

/// ベアメタル／独自 OS から差し込まれる GUI ドライバ VTable です（純整数・FPU ゼロ）。
pub trait BareMetalGuiDriver: Send + Sync {
    /// 表示デバイスの現在解像度・DPI・トークンを返します。
    fn display_info(&self) -> PalResult<BareMetalDisplayInfo>;

    /// 指定 BGRA8 ソース矩形を表示領域 `(dst_x, dst_y)` へ転送します。
    fn present_rect(
        &self,
        dst_x: u32,
        dst_y: u32,
        width: u32,
        height: u32,
        src_bgra8: &[u8],
        src_stride_bytes: u32,
    ) -> PalResult<()>;

    /// 非ブロッキングで入力イベントを 1 件取り出します。
    fn poll_event(&self) -> PalResult<Option<PalEvent>>;

    /// 指定タイムアウト（マイクロ秒）でイベントを待機します。
    fn wait_event_timeout(&self, timeout_micros: u64) -> PalResult<Option<PalEvent>> {
        let _ = timeout_micros;
        self.poll_event()
    }

    /// クリップボード文字列を読み取ります。
    fn clipboard_text(&self) -> PalResult<Option<String>> {
        Err(PalError::unsupported("clipboard unavailable"))
    }

    /// クリップボード文字列を設定します。
    fn set_clipboard_text(&self, _text: &str) -> PalResult<()> {
        Err(PalError::unsupported("clipboard unavailable"))
    }

    /// カーソル形状を設定します。
    fn set_cursor_icon(&self, _icon: CursorIcon) -> PalResult<()> {
        Ok(())
    }

    /// IME 変換候補ウィンドウ基準矩形を設定します。
    fn set_ime_cursor_rect(&self, _x: i32, _y: i32, _w: u32, _h: u32) -> PalResult<()> {
        Ok(())
    }
}

struct DriverCell(UnsafeCell<Option<&'static dyn BareMetalGuiDriver>>);

// 書き込みは DRIVER_STATE の UNINIT -> INITING 排他遷移成功時の 1 回のみ、
// 読み出しは READY の Acquire 観測後に限定されるためデータ競合は発生しない。
unsafe impl Sync for DriverCell {}

static DRIVER_STATE: AtomicU8 = AtomicU8::new(STATE_UNINIT);
static DRIVER_SLOT: DriverCell = DriverCell(UnsafeCell::new(None));

/// ベアメタル GUI ドライバをプロセス内に 1 回だけ登録します。
pub fn try_register_gui_driver(driver: &'static dyn BareMetalGuiDriver) -> PalResult<()> {
    if DRIVER_STATE
        .compare_exchange(
            STATE_UNINIT,
            STATE_INITING,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_err()
    {
        return Err(PalError::from_static(
            PalErrorKind::AlreadyInitialized,
            "ベアメタル GUI ドライバは既に登録されています",
        ));
    }
    unsafe {
        *DRIVER_SLOT.0.get() = Some(driver);
    }
    DRIVER_STATE.store(STATE_READY, Ordering::Release);
    Ok(())
}

/// 登録済みベアメタル GUI ドライバの参照を取得します。
pub fn registered_gui_driver() -> Option<&'static dyn BareMetalGuiDriver> {
    if DRIVER_STATE.load(Ordering::Acquire) != STATE_READY {
        return None;
    }
    unsafe { *DRIVER_SLOT.0.get() }
}

struct BareMetalWindowSlot {
    generation: u32,
    alive: bool,
    owner: Option<PalWindowId>,
    x_px: i32,
    y_px: i32,
    width_px: u32,
    height_px: u32,
}

/// 登録済み `BareMetalGuiDriver` へ転送する世代付きマルチウィンドウアダプタです。
pub(crate) struct BareMetalPal {
    driver: &'static dyn BareMetalGuiDriver,
    info: BareMetalDisplayInfo,
    slots: Vec<BareMetalWindowSlot>,
    injected_events: VecDeque<PalEvent>,
    drop_quota: FileDropQuota,
}

impl BareMetalPal {
    pub(crate) fn try_create() -> PalResult<Self> {
        let Some(driver) = registered_gui_driver() else {
            return Err(PalError::from_static(
                PalErrorKind::NotInitialized,
                "BareMetalGuiDriver が登録されていません",
            ));
        };
        let info = driver.display_info()?;
        if info.width_px == 0 || info.height_px == 0 {
            return Err(PalError::invalid_input("表示デバイスの解像度が 0 です"));
        }
        Ok(Self {
            driver,
            info,
            slots: Vec::new(),
            injected_events: VecDeque::new(),
            drop_quota: FileDropQuota::DEFAULT,
        })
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
        let x_px = desc.x_px.unwrap_or(0);
        let y_px = desc.y_px.unwrap_or(0);

        if let Some((idx, slot)) = self.slots.iter_mut().enumerate().find(|(_, s)| !s.alive) {
            let index = u32::try_from(idx).map_err(|_| {
                PalError::from_static(PalErrorKind::OutOfBounds, "ウィンドウ数が上限を超えました")
            })?;
            slot.alive = true;
            slot.owner = owner;
            slot.x_px = x_px;
            slot.y_px = y_px;
            slot.width_px = desc.width_px;
            slot.height_px = desc.height_px;
            return Ok(PalWindowId::from_parts(index, slot.generation));
        }

        let index = u32::try_from(self.slots.len()).map_err(|_| {
            PalError::from_static(PalErrorKind::OutOfBounds, "ウィンドウ数が上限を超えました")
        })?;
        self.slots.push(BareMetalWindowSlot {
            generation: 1,
            alive: true,
            owner,
            x_px,
            y_px,
            width_px: desc.width_px,
            height_px: desc.height_px,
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
                let Some(child_slot) = self.slots.get_mut(idx) else {
                    continue;
                };
                if child_slot.alive && child_slot.owner == Some(parent) {
                    let child_gen = child_slot.generation;
                    Self::retire_slot(child_slot);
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
        let Some(slot) = self.slot(window) else {
            return Err(PalError::from_static(
                PalErrorKind::StaleWindowId,
                "指定ウィンドウは既に破棄されているか無効です",
            ));
        };
        Ok(WindowSizePx {
            width_px: slot.width_px,
            height_px: slot.height_px,
            dpi_scale_q8_8: self.info.dpi_scale_q8_8,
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
            display_id: self.info.display_id,
            framebuffer_token: self.info.framebuffer_token,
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
        let Some(slot) = self.slot(window) else {
            return Err(PalError::from_static(
                PalErrorKind::StaleWindowId,
                "指定ウィンドウは既に破棄されているか無効です",
            ));
        };
        let win_w = slot.width_px;
        let win_h = slot.height_px;
        let origin_x = slot.x_px;
        let origin_y = slot.y_px;
        let info_w = self.info.width_px;
        let info_h = self.info.height_px;

        let stride = validate_bgra_buffer(full_bgra8, full_width_px, full_height_px, stride_bytes)?;
        let clip_w = win_w.min(full_width_px);
        let clip_h = win_h.min(full_height_px);

        for rect in dirty_rects {
            let Some(local) = rect.clip_to(clip_w, clip_h) else {
                continue;
            };
            let Some((dst_x, dst_y, src_off_x, src_off_y, copy_w, copy_h)) =
                clip_to_display(origin_x, origin_y, local, info_w, info_h)
            else {
                continue;
            };
            let row_start = (src_off_y as usize)
                .checked_mul(stride)
                .and_then(|v| v.checked_add((src_off_x as usize).checked_mul(4)?))
                .ok_or_else(|| {
                    PalError::from_static(PalErrorKind::OutOfBounds, "転送開始位置が範囲外です")
                })?;
            let Some(src_slice) = full_bgra8.get(row_start..) else {
                return Err(PalError::from_static(
                    PalErrorKind::OutOfBounds,
                    "転送ソーススライスが範囲外です",
                ));
            };
            self.driver
                .present_rect(dst_x, dst_y, copy_w, copy_h, src_slice, stride_bytes)?;
        }
        Ok(())
    }

    pub(crate) fn try_poll_event(&mut self) -> PalResult<Option<PalEvent>> {
        if let Some(ev) = self.injected_events.pop_front() {
            return Ok(Some(ev));
        }
        self.driver.poll_event()
    }

    pub(crate) fn try_wait_event_timeout(
        &mut self,
        timeout_micros: u64,
    ) -> PalResult<Option<PalEvent>> {
        if let Some(ev) = self.injected_events.pop_front() {
            return Ok(Some(ev));
        }
        self.driver.wait_event_timeout(timeout_micros)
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
        self.injected_events.push_back(ev);
        Ok(())
    }

    pub(crate) const fn file_drop_quota(&self) -> FileDropQuota {
        self.drop_quota
    }
    pub(crate) fn set_file_drop_quota(&mut self, q: FileDropQuota) {
        self.drop_quota = q;
    }
    pub(crate) fn try_window_client_screen_rect(&self, w: PalWindowId) -> PalResult<ScreenRectPx> {
        let s = self
            .slot(w)
            .ok_or_else(|| PalError::from_static(PalErrorKind::StaleWindowId, "無効ウィンドウ"))?;
        Ok(ScreenRectPx::new(s.x_px, s.y_px, s.width_px, s.height_px))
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
    pub(crate) fn try_window_position_px(&self, w: PalWindowId) -> PalResult<ScreenPointPx> {
        let s = self
            .slot(w)
            .ok_or_else(|| PalError::from_static(PalErrorKind::StaleWindowId, "無効ウィンドウ"))?;
        Ok(ScreenPointPx::new(s.x_px, s.y_px))
    }

    pub(crate) fn try_clipboard_text(&mut self) -> PalResult<Option<String>> {
        self.driver.clipboard_text()
    }

    pub(crate) fn try_set_clipboard_text(&mut self, text: &str) -> PalResult<()> {
        self.driver.set_clipboard_text(text)
    }

    pub(crate) fn try_set_cursor_icon(
        &mut self,
        window: PalWindowId,
        icon: CursorIcon,
    ) -> PalResult<()> {
        if !self.is_window_alive(window) {
            return Err(PalError::from_static(
                PalErrorKind::StaleWindowId,
                "指定ウィンドウは既に破棄されているか無効です",
            ));
        }
        self.driver.set_cursor_icon(icon)
    }

    pub(crate) fn try_set_ime_cursor_rect(
        &mut self,
        window: PalWindowId,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
    ) -> PalResult<()> {
        if !self.is_window_alive(window) {
            return Err(PalError::from_static(
                PalErrorKind::StaleWindowId,
                "指定ウィンドウは既に破棄されているか無効です",
            ));
        }
        self.driver.set_ime_cursor_rect(x, y, w, h)
    }

    fn slot(&self, id: PalWindowId) -> Option<&BareMetalWindowSlot> {
        let idx = usize::try_from(id.index).ok()?;
        let slot = self.slots.get(idx)?;
        if slot.alive && slot.generation == id.generation && id.generation != 0 {
            Some(slot)
        } else {
            None
        }
    }

    fn slot_mut(&mut self, id: PalWindowId) -> Option<&mut BareMetalWindowSlot> {
        let idx = usize::try_from(id.index).ok()?;
        let slot = self.slots.get_mut(idx)?;
        if slot.alive && slot.generation == id.generation && id.generation != 0 {
            Some(slot)
        } else {
            None
        }
    }

    fn retire_slot(slot: &mut BareMetalWindowSlot) {
        slot.alive = false;
        slot.owner = None;
        let next = slot.generation.wrapping_add(1);
        slot.generation = if next == 0 { 1 } else { next };
    }
}

pub(crate) fn validate_bgra_buffer(
    full_bgra8: &[u8],
    full_width_px: u32,
    full_height_px: u32,
    stride_bytes: u32,
) -> PalResult<usize> {
    if (stride_bytes & 3) != 0 {
        return Err(PalError::invalid_input(
            "stride_bytes は 4 の倍数である必要があります",
        ));
    }
    let min_stride = full_width_px.checked_mul(4).ok_or_else(|| {
        PalError::from_static(
            PalErrorKind::OutOfBounds,
            "幅のバイト数計算が桁あふれしました",
        )
    })?;
    if stride_bytes < min_stride {
        return Err(PalError::invalid_input(
            "stride_bytes が幅に対して不足しています",
        ));
    }
    let stride = stride_bytes as usize;
    if full_height_px > 0 {
        let required = stride.checked_mul(full_height_px as usize).ok_or_else(|| {
            PalError::from_static(
                PalErrorKind::OutOfBounds,
                "フレームバッファ総バイト数が桁あふれしました",
            )
        })?;
        if full_bgra8.len() < required {
            return Err(PalError::from_static(
                PalErrorKind::OutOfBounds,
                "入力フレームバッファ長が不足しています",
            ));
        }
    }
    Ok(stride)
}

fn clip_to_display(
    origin_x: i32,
    origin_y: i32,
    rect: DirtyRectPx,
    disp_w: u32,
    disp_h: u32,
) -> Option<(u32, u32, u32, u32, u32, u32)> {
    let sx0 = (origin_x as i64).saturating_add(rect.x as i64);
    let sy0 = (origin_y as i64).saturating_add(rect.y as i64);
    let sx1 = sx0.saturating_add(rect.width as i64);
    let sy1 = sy0.saturating_add(rect.height as i64);

    let cx0 = sx0.max(0);
    let cy0 = sy0.max(0);
    let cx1 = sx1.min(disp_w as i64);
    let cy1 = sy1.min(disp_h as i64);
    if cx1 <= cx0 || cy1 <= cy0 {
        return None;
    }

    let trim_x = (cx0 - sx0) as u32;
    let trim_y = (cy0 - sy0) as u32;
    let copy_w = (cx1 - cx0) as u32;
    let copy_h = (cy1 - cy0) as u32;
    Some((
        cx0 as u32,
        cy0 as u32,
        rect.x.saturating_add(trim_x),
        rect.y.saturating_add(trim_y),
        copy_w,
        copy_h,
    ))
}
