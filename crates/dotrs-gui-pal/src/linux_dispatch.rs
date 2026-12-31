//! Linux 向け Wayland / XCB / Headless 統合ディスパッチ実装。

use alloc::string::String;

use crate::error::{PalError, PalResult};
use crate::event::PalEvent;
use crate::headless::HeadlessPal;
use crate::linux_dl;
use crate::linux_wayland_window::WaylandPal;
use crate::linux_xcb_window::XcbPal;
use crate::types::{
    CursorIcon, DPI_SCALE_100_Q8_8, DirtyRectPx, PalBackendKind, PalBackendPreference,
    PalCreateOptions, PalWindowId, RawSurfaceToken, WindowDescriptor, WindowSizePx,
};

enum LinuxPalInner {
    Wayland(WaylandPal),
    Xcb(XcbPal),
    Headless(HeadlessPal),
}

/// Linux 環境で動的ロード結果に応じて Wayland / XCB / Headless を切り替えるファサードです。
pub(crate) struct LinuxPal {
    kind: PalBackendKind,
    inner: LinuxPalInner,
}

impl LinuxPal {
    /// 指定オプションと環境変数 `DOTRS_GUI_PAL_BACKEND` に従ってバックエンドを構築します。
    pub(crate) fn try_create(opts: PalCreateOptions<'_>) -> PalResult<Self> {
        match opts.preference {
            PalBackendPreference::Headless => Ok(Self::new_headless()),
            PalBackendPreference::Wayland => {
                let wl = WaylandPal::try_create(opts.wayland_soname_override)?;
                Ok(Self {
                    kind: PalBackendKind::Wayland,
                    inner: LinuxPalInner::Wayland(wl),
                })
            }
            PalBackendPreference::Xcb => {
                let xcb = XcbPal::try_create(opts.xcb_soname_override)?;
                Ok(Self {
                    kind: PalBackendKind::Xcb,
                    inner: LinuxPalInner::Xcb(xcb),
                })
            }
            PalBackendPreference::Auto => {
                if opts.wayland_soname_override.is_none()
                    && opts.xcb_soname_override.is_none()
                    && let Some(env_val) = linux_dl::getenv_non_empty(b"DOTRS_GUI_PAL_BACKEND\0")
                {
                    if env_val.eq_ignore_ascii_case(b"headless") {
                        return Ok(Self::new_headless());
                    }
                    if env_val.eq_ignore_ascii_case(b"wayland") {
                        let wl = WaylandPal::try_create(None)?;
                        return Ok(Self {
                            kind: PalBackendKind::Wayland,
                            inner: LinuxPalInner::Wayland(wl),
                        });
                    }
                    if env_val.eq_ignore_ascii_case(b"xcb") {
                        let xcb = XcbPal::try_create(None)?;
                        return Ok(Self {
                            kind: PalBackendKind::Xcb,
                            inner: LinuxPalInner::Xcb(xcb),
                        });
                    }
                }
                if let Ok(wl) = WaylandPal::try_create(opts.wayland_soname_override) {
                    return Ok(Self {
                        kind: PalBackendKind::Wayland,
                        inner: LinuxPalInner::Wayland(wl),
                    });
                }
                if let Ok(xcb) = XcbPal::try_create(opts.xcb_soname_override) {
                    return Ok(Self {
                        kind: PalBackendKind::Xcb,
                        inner: LinuxPalInner::Xcb(xcb),
                    });
                }
                Ok(Self::new_headless())
            }
        }
    }

    const fn new_headless() -> Self {
        Self {
            kind: PalBackendKind::Headless,
            inner: LinuxPalInner::Headless(HeadlessPal::new(DPI_SCALE_100_Q8_8)),
        }
    }

    pub(crate) const fn backend_kind(&self) -> PalBackendKind {
        self.kind
    }

    pub(crate) fn try_create_window(
        &mut self,
        desc: &WindowDescriptor<'_>,
    ) -> PalResult<PalWindowId> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_create_window(desc),
            LinuxPalInner::Xcb(p) => p.try_create_window(desc),
            LinuxPalInner::Headless(p) => p.try_create_window(desc),
        }
    }

    pub(crate) fn try_destroy_window(&mut self, window: PalWindowId) -> PalResult<()> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_destroy_window(window),
            LinuxPalInner::Xcb(p) => p.try_destroy_window(window),
            LinuxPalInner::Headless(p) => p.try_destroy_window(window),
        }
    }

    pub(crate) fn is_window_alive(&self, window: PalWindowId) -> bool {
        match &self.inner {
            LinuxPalInner::Wayland(p) => p.is_window_alive(window),
            LinuxPalInner::Xcb(p) => p.is_window_alive(window),
            LinuxPalInner::Headless(p) => p.is_window_alive(window),
        }
    }

    pub(crate) fn try_window_size(&self, window: PalWindowId) -> PalResult<WindowSizePx> {
        match &self.inner {
            LinuxPalInner::Wayland(p) => p.try_window_size(window),
            LinuxPalInner::Xcb(p) => p.try_window_size(window),
            LinuxPalInner::Headless(p) => p.try_window_size(window),
        }
    }

    pub(crate) fn try_raw_surface_token(&self, window: PalWindowId) -> PalResult<RawSurfaceToken> {
        match &self.inner {
            LinuxPalInner::Wayland(p) => p.try_raw_surface_token(window),
            LinuxPalInner::Xcb(p) => p.try_raw_surface_token(window),
            LinuxPalInner::Headless(p) => p.try_raw_surface_token(window),
        }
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
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_present_dirty_rects(
                window,
                full_bgra8,
                full_width_px,
                full_height_px,
                stride_bytes,
                dirty_rects,
            ),
            LinuxPalInner::Xcb(p) => p.try_present_dirty_rects(
                window,
                full_bgra8,
                full_width_px,
                full_height_px,
                stride_bytes,
                dirty_rects,
            ),
            LinuxPalInner::Headless(p) => p.try_present_dirty_rects(
                window,
                full_bgra8,
                full_width_px,
                full_height_px,
                stride_bytes,
                dirty_rects,
            ),
        }
    }

    pub(crate) fn try_poll_event(&mut self) -> PalResult<Option<PalEvent>> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_poll_event(),
            LinuxPalInner::Xcb(p) => p.try_poll_event(),
            LinuxPalInner::Headless(p) => p.try_poll_event(),
        }
    }

    pub(crate) fn try_wait_event_timeout(
        &mut self,
        timeout_micros: u64,
    ) -> PalResult<Option<PalEvent>> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_wait_event_timeout(timeout_micros),
            LinuxPalInner::Xcb(p) => p.try_wait_event_timeout(timeout_micros),
            LinuxPalInner::Headless(p) => p.try_wait_event_timeout(timeout_micros),
        }
    }

    pub(crate) fn try_inject_event(&mut self, event: PalEvent) -> PalResult<()> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_inject_event(event),
            LinuxPalInner::Xcb(p) => p.try_inject_event(event),
            LinuxPalInner::Headless(p) => p.try_inject_event(event),
        }
    }

    pub(crate) fn try_clipboard_text(&mut self) -> PalResult<Option<String>> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_clipboard_text(),
            LinuxPalInner::Xcb(p) => p.try_clipboard_text(),
            LinuxPalInner::Headless(p) => p.try_clipboard_text(),
        }
    }

    pub(crate) fn try_set_clipboard_text(&mut self, text: &str) -> PalResult<()> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_set_clipboard_text(text),
            LinuxPalInner::Xcb(p) => p.try_set_clipboard_text(text),
            LinuxPalInner::Headless(p) => p.try_set_clipboard_text(text),
        }
    }

    pub(crate) fn try_set_cursor_icon(
        &mut self,
        window: PalWindowId,
        icon: CursorIcon,
    ) -> PalResult<()> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_set_cursor_icon(window, icon),
            LinuxPalInner::Xcb(p) => p.try_set_cursor_icon(window, icon),
            LinuxPalInner::Headless(p) => p.try_set_cursor_icon(window, icon),
        }
    }

    pub(crate) fn try_set_ime_cursor_rect(
        &mut self,
        window: PalWindowId,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
    ) -> PalResult<()> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_set_ime_cursor_rect(window, x, y, w, h),
            LinuxPalInner::Xcb(p) => p.try_set_ime_cursor_rect(window, x, y, w, h),
            LinuxPalInner::Headless(p) => p.try_set_ime_cursor_rect(window, x, y, w, h),
        }
    }

    pub(crate) fn try_read_headless_pixels(&self, window: PalWindowId) -> PalResult<&[u8]> {
        match &self.inner {
            LinuxPalInner::Headless(p) => p.try_read_pixels(window),
            _ => Err(PalError::unsupported(
                "try_read_headless_pixels は Headless バックエンド専用です",
            )),
        }
    }
}
