//! `dotrs-gui` プラットフォーム抽象化層（PAL）。
//!
//! ワークスペース内で唯一 `unsafe` と OS `#[cfg]` が許容される隔離クレートです。

#![no_std]

extern crate alloc;

pub use crate::bare_metal::{
    BareMetalDisplayInfo, BareMetalGuiDriver, registered_gui_driver, try_register_gui_driver,
};
pub use crate::error::{PalError, PalErrorKind, PalResult};
pub use crate::event::{KeyCode, KeyMod, MouseButton, PalEvent};
pub use crate::types::{
    CursorIcon, DPI_SCALE_100_Q8_8, DirtyRectPx, PalBackendKind, PalBackendPreference,
    PalCreateOptions, PalWindowId, RawSurfaceToken, WindowDescriptor, WindowKind, WindowSizePx,
    WindowVisibility,
};

pub mod bare_metal;
pub mod error;
pub mod event;
pub mod headless;
pub mod probe;
pub mod types;

#[cfg(target_os = "linux")]
mod linux_dispatch;
#[cfg(target_os = "linux")]
mod linux_dl;
#[cfg(target_os = "linux")]
mod linux_wayland_events;
#[cfg(target_os = "linux")]
mod linux_wayland_ffi;
#[cfg(target_os = "linux")]
mod linux_wayland_window;
#[cfg(target_os = "linux")]
mod linux_xcb_events;
#[cfg(target_os = "linux")]
mod linux_xcb_ffi;
#[cfg(target_os = "linux")]
mod linux_xcb_window;
#[cfg(target_os = "uefi")]
mod uefi_gop;
#[cfg(target_os = "windows")]
mod win32_ffi;
#[cfg(target_os = "windows")]
mod win32_window;

use alloc::string::String;

use crate::bare_metal::BareMetalPal;
use crate::headless::HeadlessPal;

enum PalInner {
    #[cfg(target_os = "windows")]
    Win32(win32_window::Win32Pal),
    #[cfg(target_os = "linux")]
    Linux(linux_dispatch::LinuxPal),
    Headless(HeadlessPal),
    #[cfg(target_os = "uefi")]
    UefiGop(uefi_gop::UefiGopPal),
    BareMetal(BareMetalPal),
}

/// ターゲット透過の統一 GUI PAL ファサードです。
pub struct GuiPal {
    kind: PalBackendKind,
    inner: PalInner,
}

impl GuiPal {
    /// 現在のターゲットに最適なバックエンドで初期化します。
    pub fn try_create_default() -> PalResult<Self> {
        #[cfg(target_os = "windows")]
        {
            let win32 = win32_window::Win32Pal::try_create()?;
            Ok(Self {
                kind: PalBackendKind::Win32,
                inner: PalInner::Win32(win32),
            })
        }
        #[cfg(target_os = "linux")]
        {
            Self::try_create_with_preference(PalBackendPreference::Auto)
        }
        #[cfg(target_os = "uefi")]
        {
            Self::try_create_uefi_gop()
        }
        #[cfg(target_os = "none")]
        {
            let bm = BareMetalPal::try_create()?;
            Ok(Self {
                kind: PalBackendKind::BareMetal,
                inner: PalInner::BareMetal(bm),
            })
        }
        #[cfg(not(any(
            target_os = "windows",
            target_os = "linux",
            target_os = "uefi",
            target_os = "none"
        )))]
        {
            Ok(Self::create_headless(DPI_SCALE_100_Q8_8))
        }
    }

    /// 指定されたバックエンド選択方針で初期化します。
    pub fn try_create_with_preference(pref: PalBackendPreference) -> PalResult<Self> {
        Self::try_create_with_options(PalCreateOptions::new(pref))
    }

    /// 指定されたオプション（選択方針および動的ライブラリ SONAME 上書き）で初期化します。
    pub fn try_create_with_options(opts: PalCreateOptions<'_>) -> PalResult<Self> {
        #[cfg(target_os = "linux")]
        {
            let lp = linux_dispatch::LinuxPal::try_create(opts)?;
            Ok(Self {
                kind: lp.backend_kind(),
                inner: PalInner::Linux(lp),
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            match opts.preference {
                PalBackendPreference::Auto => Self::try_create_default(),
                PalBackendPreference::Headless => Ok(Self::create_headless(DPI_SCALE_100_Q8_8)),
                PalBackendPreference::Wayland => Err(PalError::unsupported(
                    "Wayland バックエンドは Linux ターゲット専用です",
                )),
                PalBackendPreference::Xcb => Err(PalError::unsupported(
                    "XCB バックエンドは Linux ターゲット専用です",
                )),
            }
        }
    }

    /// 全ターゲット共通で利用可能なインメモリ `HeadlessPal` を生成します。
    pub fn create_headless(default_dpi_q8_8: u16) -> Self {
        Self {
            kind: PalBackendKind::Headless,
            inner: PalInner::Headless(HeadlessPal::new(default_dpi_q8_8)),
        }
    }

    /// UEFI Boot Services 有効期間中に GOP スナップショットを確定して初期化します。
    pub fn try_create_uefi_gop() -> PalResult<Self> {
        #[cfg(target_os = "uefi")]
        {
            let gop = uefi_gop::UefiGopPal::try_create()?;
            Ok(Self {
                kind: PalBackendKind::UefiGop,
                inner: PalInner::UefiGop(gop),
            })
        }
        #[cfg(not(target_os = "uefi"))]
        {
            Err(PalError::unsupported("UEFI GOP は UEFI ターゲット専用です"))
        }
    }

    /// 登録済み `BareMetalGuiDriver` から `BareMetal` バックエンドを生成します。
    pub fn try_create_bare_metal() -> PalResult<Self> {
        let bm = BareMetalPal::try_create()?;
        Ok(Self {
            kind: PalBackendKind::BareMetal,
            inner: PalInner::BareMetal(bm),
        })
    }

    /// 稼働中バックエンド種別を返します。
    pub const fn backend_kind(&self) -> PalBackendKind {
        self.kind
    }

    /// ウィンドウを作成します。
    pub fn try_create_window(&mut self, desc: &WindowDescriptor<'_>) -> PalResult<PalWindowId> {
        match &mut self.inner {
            #[cfg(target_os = "windows")]
            PalInner::Win32(p) => p.try_create_window(desc),
            #[cfg(target_os = "linux")]
            PalInner::Linux(p) => p.try_create_window(desc),
            PalInner::Headless(p) => p.try_create_window(desc),
            #[cfg(target_os = "uefi")]
            PalInner::UefiGop(p) => p.try_create_window(desc),
            PalInner::BareMetal(p) => p.try_create_window(desc),
        }
    }

    /// ウィンドウ（および子 `ToolWindow` 群）を破棄します。
    pub fn try_destroy_window(&mut self, window: PalWindowId) -> PalResult<()> {
        match &mut self.inner {
            #[cfg(target_os = "windows")]
            PalInner::Win32(p) => p.try_destroy_window(window),
            #[cfg(target_os = "linux")]
            PalInner::Linux(p) => p.try_destroy_window(window),
            PalInner::Headless(p) => p.try_destroy_window(window),
            #[cfg(target_os = "uefi")]
            PalInner::UefiGop(p) => p.try_destroy_window(window),
            PalInner::BareMetal(p) => p.try_destroy_window(window),
        }
    }

    /// ウィンドウ識別子が現在生存中かを返します。
    pub fn is_window_alive(&self, window: PalWindowId) -> bool {
        match &self.inner {
            #[cfg(target_os = "windows")]
            PalInner::Win32(p) => p.is_window_alive(window),
            #[cfg(target_os = "linux")]
            PalInner::Linux(p) => p.is_window_alive(window),
            PalInner::Headless(p) => p.is_window_alive(window),
            #[cfg(target_os = "uefi")]
            PalInner::UefiGop(p) => p.is_window_alive(window),
            PalInner::BareMetal(p) => p.is_window_alive(window),
        }
    }

    /// ウィンドウのクライアントサイズと DPI スケールを返します。
    pub fn try_window_size(&self, window: PalWindowId) -> PalResult<WindowSizePx> {
        match &self.inner {
            #[cfg(target_os = "windows")]
            PalInner::Win32(p) => p.try_window_size(window),
            #[cfg(target_os = "linux")]
            PalInner::Linux(p) => p.try_window_size(window),
            PalInner::Headless(p) => p.try_window_size(window),
            #[cfg(target_os = "uefi")]
            PalInner::UefiGop(p) => p.try_window_size(window),
            PalInner::BareMetal(p) => p.try_window_size(window),
        }
    }

    /// 外部 GPU 層向けサーフェストークンを返します。
    pub fn try_raw_surface_token(&self, window: PalWindowId) -> PalResult<RawSurfaceToken> {
        match &self.inner {
            #[cfg(target_os = "windows")]
            PalInner::Win32(p) => p.try_raw_surface_token(window),
            #[cfg(target_os = "linux")]
            PalInner::Linux(p) => p.try_raw_surface_token(window),
            PalInner::Headless(p) => p.try_raw_surface_token(window),
            #[cfg(target_os = "uefi")]
            PalInner::UefiGop(p) => p.try_raw_surface_token(window),
            PalInner::BareMetal(p) => p.try_raw_surface_token(window),
        }
    }

    /// BGRA8 フルフレームバッファから Dirty 矩形群のみを Write-Only 転送します。
    pub fn try_present_dirty_rects(
        &mut self,
        window: PalWindowId,
        full_bgra8: &[u8],
        full_width_px: u32,
        full_height_px: u32,
        stride_bytes: u32,
        dirty_rects: &[DirtyRectPx],
    ) -> PalResult<()> {
        match &mut self.inner {
            #[cfg(target_os = "windows")]
            PalInner::Win32(p) => p.try_present_dirty_rects(
                window,
                full_bgra8,
                full_width_px,
                full_height_px,
                stride_bytes,
                dirty_rects,
            ),
            #[cfg(target_os = "linux")]
            PalInner::Linux(p) => p.try_present_dirty_rects(
                window,
                full_bgra8,
                full_width_px,
                full_height_px,
                stride_bytes,
                dirty_rects,
            ),
            PalInner::Headless(p) => p.try_present_dirty_rects(
                window,
                full_bgra8,
                full_width_px,
                full_height_px,
                stride_bytes,
                dirty_rects,
            ),
            #[cfg(target_os = "uefi")]
            PalInner::UefiGop(p) => p.try_present_dirty_rects(
                window,
                full_bgra8,
                full_width_px,
                full_height_px,
                stride_bytes,
                dirty_rects,
            ),
            PalInner::BareMetal(p) => p.try_present_dirty_rects(
                window,
                full_bgra8,
                full_width_px,
                full_height_px,
                stride_bytes,
                dirty_rects,
            ),
        }
    }

    /// 非ブロッキングでイベントを 1 件取り出します。
    pub fn try_poll_event(&mut self) -> PalResult<Option<PalEvent>> {
        match &mut self.inner {
            #[cfg(target_os = "windows")]
            PalInner::Win32(p) => p.try_poll_event(),
            #[cfg(target_os = "linux")]
            PalInner::Linux(p) => p.try_poll_event(),
            PalInner::Headless(p) => p.try_poll_event(),
            #[cfg(target_os = "uefi")]
            PalInner::UefiGop(p) => p.try_poll_event(),
            PalInner::BareMetal(p) => p.try_poll_event(),
        }
    }

    /// 指定タイムアウト（マイクロ秒）でイベントを待機します。
    pub fn try_wait_event_timeout(&mut self, timeout_micros: u64) -> PalResult<Option<PalEvent>> {
        match &mut self.inner {
            #[cfg(target_os = "windows")]
            PalInner::Win32(p) => p.try_wait_event_timeout(timeout_micros),
            #[cfg(target_os = "linux")]
            PalInner::Linux(p) => p.try_wait_event_timeout(timeout_micros),
            PalInner::Headless(p) => p.try_wait_event_timeout(timeout_micros),
            #[cfg(target_os = "uefi")]
            PalInner::UefiGop(p) => p.try_wait_event_timeout(timeout_micros),
            PalInner::BareMetal(p) => p.try_wait_event_timeout(timeout_micros),
        }
    }

    /// 検証用イベントをキューへ注入します。
    pub fn try_inject_event(&mut self, event: PalEvent) -> PalResult<()> {
        match &mut self.inner {
            #[cfg(target_os = "windows")]
            PalInner::Win32(p) => p.try_inject_event(event),
            #[cfg(target_os = "linux")]
            PalInner::Linux(p) => p.try_inject_event(event),
            PalInner::Headless(p) => p.try_inject_event(event),
            #[cfg(target_os = "uefi")]
            PalInner::UefiGop(p) => p.try_inject_event(event),
            PalInner::BareMetal(p) => p.try_inject_event(event),
        }
    }

    /// クリップボード文字列を取得します。
    pub fn try_clipboard_text(&mut self) -> PalResult<Option<String>> {
        match &mut self.inner {
            #[cfg(target_os = "windows")]
            PalInner::Win32(p) => p.try_clipboard_text(),
            #[cfg(target_os = "linux")]
            PalInner::Linux(p) => p.try_clipboard_text(),
            PalInner::Headless(p) => p.try_clipboard_text(),
            #[cfg(target_os = "uefi")]
            PalInner::UefiGop(p) => p.try_clipboard_text(),
            PalInner::BareMetal(p) => p.try_clipboard_text(),
        }
    }

    /// クリップボード文字列を設定します。
    pub fn try_set_clipboard_text(&mut self, text: &str) -> PalResult<()> {
        match &mut self.inner {
            #[cfg(target_os = "windows")]
            PalInner::Win32(p) => p.try_set_clipboard_text(text),
            #[cfg(target_os = "linux")]
            PalInner::Linux(p) => p.try_set_clipboard_text(text),
            PalInner::Headless(p) => p.try_set_clipboard_text(text),
            #[cfg(target_os = "uefi")]
            PalInner::UefiGop(p) => p.try_set_clipboard_text(text),
            PalInner::BareMetal(p) => p.try_set_clipboard_text(text),
        }
    }

    /// カーソルアイコンを設定します。
    pub fn try_set_cursor_icon(&mut self, window: PalWindowId, icon: CursorIcon) -> PalResult<()> {
        match &mut self.inner {
            #[cfg(target_os = "windows")]
            PalInner::Win32(p) => p.try_set_cursor_icon(window, icon),
            #[cfg(target_os = "linux")]
            PalInner::Linux(p) => p.try_set_cursor_icon(window, icon),
            PalInner::Headless(p) => p.try_set_cursor_icon(window, icon),
            #[cfg(target_os = "uefi")]
            PalInner::UefiGop(p) => p.try_set_cursor_icon(window, icon),
            PalInner::BareMetal(p) => p.try_set_cursor_icon(window, icon),
        }
    }

    /// IME 変換候補ウィンドウ基準矩形を設定します。
    pub fn try_set_ime_cursor_rect(
        &mut self,
        window: PalWindowId,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
    ) -> PalResult<()> {
        match &mut self.inner {
            #[cfg(target_os = "windows")]
            PalInner::Win32(p) => p.try_set_ime_cursor_rect(window, x, y, w, h),
            #[cfg(target_os = "linux")]
            PalInner::Linux(p) => p.try_set_ime_cursor_rect(window, x, y, w, h),
            PalInner::Headless(p) => p.try_set_ime_cursor_rect(window, x, y, w, h),
            #[cfg(target_os = "uefi")]
            PalInner::UefiGop(p) => p.try_set_ime_cursor_rect(window, x, y, w, h),
            PalInner::BareMetal(p) => p.try_set_ime_cursor_rect(window, x, y, w, h),
        }
    }

    /// `Headless` モード時にウィンドウの保持ピクセル（BGRA8）を読み取ります。
    pub fn try_read_headless_pixels(&self, window: PalWindowId) -> PalResult<&[u8]> {
        match &self.inner {
            PalInner::Headless(p) => p.try_read_pixels(window),
            #[cfg(target_os = "linux")]
            PalInner::Linux(p) => p.try_read_headless_pixels(window),
            _ => Err(PalError::unsupported(
                "try_read_headless_pixels は Headless バックエンド専用です",
            )),
        }
    }
}

/// ターゲット別のヘッドレス検証用診断行を出力します。
pub fn write_diagnostic_line(line: &str) {
    #[cfg(target_os = "uefi")]
    {
        uefi_gop::write_com1_line(line);
        if dotrs::runtime::uefi_context().is_some() {
            dotrs::System::Console::write_line(line);
        }
    }
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        dotrs::System::Console::write_line(line);
    }
    #[cfg(target_os = "none")]
    {
        let _ = line;
    }
}
