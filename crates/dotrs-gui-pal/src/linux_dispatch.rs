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
use crate::window_ext::{
    FileDropQuota, ScreenPointPx, ScreenRectPx, WindowChromeMode, WindowState,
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

    pub(crate) fn file_drop_quota(&self) -> FileDropQuota {
        match &self.inner {
            LinuxPalInner::Wayland(p) => p.file_drop_quota(),
            LinuxPalInner::Xcb(p) => p.file_drop_quota(),
            LinuxPalInner::Headless(p) => p.file_drop_quota(),
        }
    }
    pub(crate) fn set_file_drop_quota(&mut self, q: FileDropQuota) {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.set_file_drop_quota(q),
            LinuxPalInner::Xcb(p) => p.set_file_drop_quota(q),
            LinuxPalInner::Headless(p) => p.set_file_drop_quota(q),
        }
    }
    pub(crate) fn try_window_chrome_mode(&self, w: PalWindowId) -> PalResult<WindowChromeMode> {
        match &self.inner {
            LinuxPalInner::Wayland(p) => p.try_window_chrome_mode(w),
            LinuxPalInner::Xcb(p) => p.try_window_chrome_mode(w),
            LinuxPalInner::Headless(p) => p.try_window_chrome_mode(w),
        }
    }
    pub(crate) fn try_set_window_chrome_mode(
        &mut self,
        w: PalWindowId,
        m: WindowChromeMode,
    ) -> PalResult<()> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_set_window_chrome_mode(w, m),
            LinuxPalInner::Xcb(p) => p.try_set_window_chrome_mode(w, m),
            LinuxPalInner::Headless(p) => p.try_set_window_chrome_mode(w, m),
        }
    }
    pub(crate) fn try_window_state(&self, w: PalWindowId) -> PalResult<WindowState> {
        match &self.inner {
            LinuxPalInner::Wayland(p) => p.try_window_state(w),
            LinuxPalInner::Xcb(p) => p.try_window_state(w),
            LinuxPalInner::Headless(p) => p.try_window_state(w),
        }
    }
    pub(crate) fn try_set_window_state(&mut self, w: PalWindowId, s: WindowState) -> PalResult<()> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_set_window_state(w, s),
            LinuxPalInner::Xcb(p) => p.try_set_window_state(w, s),
            LinuxPalInner::Headless(p) => p.try_set_window_state(w, s),
        }
    }
    pub(crate) fn try_is_window_resizable(&self, w: PalWindowId) -> PalResult<bool> {
        match &self.inner {
            LinuxPalInner::Wayland(p) => p.try_is_window_resizable(w),
            LinuxPalInner::Xcb(p) => p.try_is_window_resizable(w),
            LinuxPalInner::Headless(p) => p.try_is_window_resizable(w),
        }
    }
    pub(crate) fn try_set_window_resizable(&mut self, w: PalWindowId, r: bool) -> PalResult<()> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_set_window_resizable(w, r),
            LinuxPalInner::Xcb(p) => p.try_set_window_resizable(w, r),
            LinuxPalInner::Headless(p) => p.try_set_window_resizable(w, r),
        }
    }
    pub(crate) fn try_set_window_min_max_size(
        &mut self,
        w: PalWindowId,
        mn: Option<(u32, u32)>,
        mx: Option<(u32, u32)>,
    ) -> PalResult<()> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_set_window_min_max_size(w, mn, mx),
            LinuxPalInner::Xcb(p) => p.try_set_window_min_max_size(w, mn, mx),
            LinuxPalInner::Headless(p) => p.try_set_window_min_max_size(w, mn, mx),
        }
    }
    pub(crate) fn try_window_position_px(&self, w: PalWindowId) -> PalResult<ScreenPointPx> {
        match &self.inner {
            LinuxPalInner::Wayland(p) => p.try_window_position_px(w),
            LinuxPalInner::Xcb(p) => p.try_window_position_px(w),
            LinuxPalInner::Headless(p) => p.try_window_position_px(w),
        }
    }
    pub(crate) fn try_set_window_position_px(
        &mut self,
        w: PalWindowId,
        x: i32,
        y: i32,
    ) -> PalResult<()> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_set_window_position_px(w, x, y),
            LinuxPalInner::Xcb(p) => p.try_set_window_position_px(w, x, y),
            LinuxPalInner::Headless(p) => p.try_set_window_position_px(w, x, y),
        }
    }
    pub(crate) fn try_set_window_size_px(
        &mut self,
        w: PalWindowId,
        wp: u32,
        hp: u32,
    ) -> PalResult<()> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_set_window_size_px(w, wp, hp),
            LinuxPalInner::Xcb(p) => p.try_set_window_size_px(w, wp, hp),
            LinuxPalInner::Headless(p) => p.try_set_window_size_px(w, wp, hp),
        }
    }
    pub(crate) fn try_set_window_bounds_px(
        &mut self,
        w: PalWindowId,
        x: i32,
        y: i32,
        wp: u32,
        hp: u32,
    ) -> PalResult<()> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_set_window_bounds_px(w, x, y, wp, hp),
            LinuxPalInner::Xcb(p) => p.try_set_window_bounds_px(w, x, y, wp, hp),
            LinuxPalInner::Headless(p) => p.try_set_window_bounds_px(w, x, y, wp, hp),
        }
    }
    pub(crate) fn try_center_window_on_screen(&mut self, w: PalWindowId) -> PalResult<()> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_center_window_on_screen(w),
            LinuxPalInner::Xcb(p) => p.try_center_window_on_screen(w),
            LinuxPalInner::Headless(p) => p.try_center_window_on_screen(w),
        }
    }
    pub(crate) fn try_set_window_title(&mut self, w: PalWindowId, t: &str) -> PalResult<()> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_set_window_title(w, t),
            LinuxPalInner::Xcb(p) => p.try_set_window_title(w, t),
            LinuxPalInner::Headless(p) => p.try_set_window_title(w, t),
        }
    }
    pub(crate) fn try_set_window_icon_bgra8(
        &mut self,
        w: PalWindowId,
        iw: u32,
        ih: u32,
        px: &[u8],
    ) -> PalResult<()> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_set_window_icon_bgra8(w, iw, ih, px),
            LinuxPalInner::Xcb(p) => p.try_set_window_icon_bgra8(w, iw, ih, px),
            LinuxPalInner::Headless(p) => p.try_set_window_icon_bgra8(w, iw, ih, px),
        }
    }
    pub(crate) fn try_set_window_always_on_top(
        &mut self,
        w: PalWindowId,
        top: bool,
    ) -> PalResult<()> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_set_window_always_on_top(w, top),
            LinuxPalInner::Xcb(p) => p.try_set_window_always_on_top(w, top),
            LinuxPalInner::Headless(p) => p.try_set_window_always_on_top(w, top),
        }
    }
    pub(crate) fn try_begin_window_drag_move(&mut self, w: PalWindowId) -> PalResult<()> {
        match &mut self.inner {
            LinuxPalInner::Wayland(p) => p.try_begin_window_drag_move(w),
            LinuxPalInner::Xcb(p) => p.try_begin_window_drag_move(w),
            LinuxPalInner::Headless(p) => p.try_begin_window_drag_move(w),
        }
    }
    pub(crate) fn try_window_client_screen_rect(&self, w: PalWindowId) -> PalResult<ScreenRectPx> {
        match &self.inner {
            LinuxPalInner::Wayland(p) => p.try_window_client_screen_rect(w),
            LinuxPalInner::Xcb(p) => p.try_window_client_screen_rect(w),
            LinuxPalInner::Headless(p) => p.try_window_client_screen_rect(w),
        }
    }
    pub(crate) fn try_topmost_window_at_screen_point(
        &self,
        pt: ScreenPointPx,
        ex: Option<PalWindowId>,
    ) -> PalResult<Option<(PalWindowId, ScreenPointPx)>> {
        match &self.inner {
            LinuxPalInner::Wayland(p) => p.try_topmost_window_at_screen_point(pt, ex),
            LinuxPalInner::Xcb(p) => p.try_topmost_window_at_screen_point(pt, ex),
            LinuxPalInner::Headless(p) => p.try_topmost_window_at_screen_point(pt, ex),
        }
    }
}
