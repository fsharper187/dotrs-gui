//! Win32 スクリーン座標変換および自プロセス最前面ウィンドウ判定。

use core::ffi::c_void;

use crate::error::{PalError, PalErrorKind, PalResult};
use crate::types::PalWindowId;
use crate::win32_chrome::{build_argb_dib_resource, destroy_owned_hicon, monitor_info_for_hwnd};
use crate::win32_ffi::{self as ffi, Point, Rect};
use crate::win32_ffi_ext as ext;
use crate::win32_window::{Win32Pal, stale_err_pub};
use crate::window_ext::{ScreenPointPx, ScreenRectPx, WindowChromeMode, WindowState};

impl Win32Pal {
    /// 指定ウィンドウのクライアント領域をスクリーン物理座標矩形で返します。
    pub(crate) fn try_window_client_screen_rect(
        &self,
        window: PalWindowId,
    ) -> PalResult<ScreenRectPx> {
        let (hwnd, _) = self.slot_hwnd_ctx(window).ok_or_else(stale_err_pub)?;
        let mut rc = Rect::default();
        unsafe {
            let _ = (self.apis.user32.get_client_rect)(hwnd, &mut rc);
        }
        let mut origin = Point { x: 0, y: 0 };
        if let Some(c2s) = self
            .sink
            .ext
            .user32
            .as_ref()
            .and_then(|u| u.client_to_screen)
        {
            unsafe {
                let _ = c2s(hwnd, &mut origin);
            }
        }
        Ok(ScreenRectPx::new(
            origin.x,
            origin.y,
            rc.right.saturating_sub(rc.left).max(0) as u32,
            rc.bottom.saturating_sub(rc.top).max(0) as u32,
        ))
    }

    /// 指定ウィンドウのクライアント左上スクリーン座標を返します。
    pub(crate) fn try_window_position_px(&self, window: PalWindowId) -> PalResult<ScreenPointPx> {
        let r = self.try_window_client_screen_rect(window)?;
        Ok(ScreenPointPx::new(r.x_px, r.y_px))
    }

    /// 指定スクリーン物理座標における自プロセス最前面ウィンドウとローカル座標を返します。
    pub(crate) fn try_topmost_window_at_screen_point(
        &self,
        pt: ScreenPointPx,
        exclude: Option<PalWindowId>,
    ) -> PalResult<Option<(PalWindowId, ScreenPointPx)>> {
        if let Some(u) = self.sink.ext.user32.as_ref()
            && let (Some(wfp), Some(ga), Some(s2c)) =
                (u.window_from_point, u.get_ancestor, u.screen_to_client)
        {
            let hit = unsafe {
                wfp(Point {
                    x: pt.x_px,
                    y: pt.y_px,
                })
            };
            if !hit.is_null() {
                let root = unsafe { ga(hit, ext::GA_ROOT) };
                let target_hwnd = if root.is_null() { hit } else { root };
                if let Some(id) = self.find_window_by_hwnd(target_hwnd) {
                    if Some(id) != exclude {
                        let mut local = Point {
                            x: pt.x_px,
                            y: pt.y_px,
                        };
                        unsafe {
                            let _ = s2c(target_hwnd, &mut local);
                        }
                        return Ok(Some((id, ScreenPointPx::new(local.x, local.y))));
                    }
                    return Ok(None);
                }
                return Ok(None);
            }
        }
        // すべての自プロセス窓が非表示（テストモード）の場合は登録 Z 順でフォールバック判定する。
        let all_hidden = self
            .alive_window_ids_top_down()
            .into_iter()
            .all(|id| !self.is_hwnd_visible(id));
        if all_hidden {
            for id in self.alive_window_ids_top_down() {
                if Some(id) == exclude {
                    continue;
                }
                if let Ok(r) = self.try_window_client_screen_rect(id)
                    && r.contains(pt)
                {
                    return Ok(Some((
                        id,
                        ScreenPointPx::new(
                            pt.x_px.saturating_sub(r.x_px),
                            pt.y_px.saturating_sub(r.y_px),
                        ),
                    )));
                }
            }
        }
        Ok(None)
    }

    fn is_hwnd_visible(&self, id: PalWindowId) -> bool {
        let Some((hwnd, _)) = self.slot_hwnd_ctx(id) else {
            return false;
        };
        self.sink
            .ext
            .user32
            .as_ref()
            .and_then(|u| u.is_window_visible)
            .is_some_and(|f| unsafe { f(hwnd) } != 0)
    }

    pub(crate) fn try_set_window_position_px(
        &mut self,
        window: PalWindowId,
        x_px: i32,
        y_px: i32,
    ) -> PalResult<()> {
        let (hwnd, _) = self.slot_hwnd_ctx(window).ok_or_else(stale_err_pub)?;
        unsafe {
            let _ = (self.apis.user32.set_window_pos)(
                hwnd,
                core::ptr::null_mut(),
                x_px,
                y_px,
                0,
                0,
                ext::SWP_NOSIZE | ffi::SWP_NOZORDER | ffi::SWP_NOACTIVATE,
            );
        }
        Ok(())
    }

    pub(crate) fn try_set_window_size_px(
        &mut self,
        window: PalWindowId,
        width_px: u32,
        height_px: u32,
    ) -> PalResult<()> {
        let (ow, oh) = self.outer_size_for_client(window, width_px, height_px)?;
        let (hwnd, _) = self.slot_hwnd_ctx(window).ok_or_else(stale_err_pub)?;
        unsafe {
            let _ = (self.apis.user32.set_window_pos)(
                hwnd,
                core::ptr::null_mut(),
                0,
                0,
                ow,
                oh,
                ext::SWP_NOMOVE | ffi::SWP_NOZORDER | ffi::SWP_NOACTIVATE,
            );
        }
        Ok(())
    }

    pub(crate) fn try_set_window_bounds_px(
        &mut self,
        window: PalWindowId,
        x_px: i32,
        y_px: i32,
        width_px: u32,
        height_px: u32,
    ) -> PalResult<()> {
        let (ow, oh) = self.outer_size_for_client(window, width_px, height_px)?;
        let (hwnd, _) = self.slot_hwnd_ctx(window).ok_or_else(stale_err_pub)?;
        unsafe {
            let _ = (self.apis.user32.set_window_pos)(
                hwnd,
                core::ptr::null_mut(),
                x_px,
                y_px,
                ow,
                oh,
                ffi::SWP_NOZORDER | ffi::SWP_NOACTIVATE,
            );
        }
        Ok(())
    }

    fn outer_size_for_client(
        &self,
        window: PalWindowId,
        width_px: u32,
        height_px: u32,
    ) -> PalResult<(i32, i32)> {
        if width_px == 0 || height_px == 0 {
            return Err(PalError::invalid_input("ウィンドウ寸法は 1 以上が必要です"));
        }
        let (hwnd, ctx) = self.slot_hwnd_ctx(window).ok_or_else(stale_err_pub)?;
        let mut r = Rect {
            left: 0,
            top: 0,
            right: width_px.min(i32::MAX as u32) as i32,
            bottom: height_px.min(i32::MAX as u32) as i32,
        };
        if unsafe { (*ctx).ext.chrome_mode.get() } == WindowChromeMode::NativeOs {
            let style =
                unsafe { (self.apis.user32.get_window_long_ptr_w)(hwnd, ext::GWL_STYLE) } as u32;
            let ex = if unsafe { (*ctx).ext.is_main } {
                0
            } else {
                ffi::WS_EX_TOOLWINDOW
            };
            let dpi = self
                .apis
                .user32
                .get_dpi_for_window
                .map_or(96, |f| unsafe { f(hwnd) });
            if let Some(adj) = self.apis.user32.adjust_window_rect_ex_for_dpi {
                unsafe {
                    let _ = adj(&mut r, style, 0, ex, dpi);
                }
            } else {
                unsafe {
                    let _ = (self.apis.user32.adjust_window_rect_ex)(&mut r, style, 0, ex);
                }
            }
        }
        Ok((
            r.right.saturating_sub(r.left).max(1),
            r.bottom.saturating_sub(r.top).max(1),
        ))
    }

    pub(crate) fn try_center_window_on_screen(&mut self, window: PalWindowId) -> PalResult<()> {
        let (hwnd, _) = self.slot_hwnd_ctx(window).ok_or_else(stale_err_pub)?;
        let Some(mi) = monitor_info_for_hwnd(&self.sink, hwnd) else {
            return Ok(());
        };
        let Some(gwr) = self
            .sink
            .ext
            .user32
            .as_ref()
            .and_then(|u| u.get_window_rect)
        else {
            return Ok(());
        };
        let mut wr = Rect::default();
        if unsafe { gwr(hwnd, &mut wr) } == 0 {
            return Ok(());
        }
        let ww = wr.right.saturating_sub(wr.left);
        let wh = wr.bottom.saturating_sub(wr.top);
        let mw = mi.rcWork.right.saturating_sub(mi.rcWork.left);
        let mh = mi.rcWork.bottom.saturating_sub(mi.rcWork.top);
        let x = mi.rcWork.left.saturating_add(mw.saturating_sub(ww) / 2);
        let y = mi.rcWork.top.saturating_add(mh.saturating_sub(wh) / 2);
        self.try_set_window_position_px(window, x, y)
    }

    pub(crate) fn try_set_window_title(
        &mut self,
        window: PalWindowId,
        title: &str,
    ) -> PalResult<()> {
        let (hwnd, _) = self.slot_hwnd_ctx(window).ok_or_else(stale_err_pub)?;
        if let Some(set_txt) = self
            .sink
            .ext
            .user32
            .as_ref()
            .and_then(|u| u.set_window_text_w)
        {
            let wide = ffi::to_wide_nul(title);
            unsafe {
                let _ = set_txt(hwnd, wide.as_ptr());
            }
        }
        Ok(())
    }

    pub(crate) fn try_set_window_icon_bgra8(
        &mut self,
        window: PalWindowId,
        width_px: u32,
        height_px: u32,
        pixels_bgra8: &[u8],
    ) -> PalResult<()> {
        if width_px == 0 || height_px == 0 {
            return Err(PalError::invalid_input("アイコン寸法は 1 以上が必要です"));
        }
        let Some(dib) = build_argb_dib_resource(width_px, height_px, pixels_bgra8) else {
            return Err(PalError::invalid_input(
                "アイコンの BGRA8 バイト長が寸法と一致しません",
            ));
        };
        let (hwnd, ctx) = self.slot_hwnd_ctx(window).ok_or_else(stale_err_pub)?;
        let Some(u) = self.sink.ext.user32.as_ref() else {
            return Ok(());
        };
        let (Some(create_fn), Some(send_fn)) = (u.create_icon_from_resource_ex, u.send_message_w)
        else {
            return Ok(());
        };
        let hicon = unsafe {
            create_fn(
                dib.as_ptr(),
                dib.len() as u32,
                1,
                0x0003_0000,
                width_px.min(i32::MAX as u32) as i32,
                height_px.min(i32::MAX as u32) as i32,
                0,
            )
        };
        if hicon.is_null() {
            return Err(PalError::from_static(
                PalErrorKind::OsError,
                "HICON 生成に失敗しました",
            ));
        }
        unsafe {
            let _ = send_fn(hwnd, ext::WM_SETICON, ext::ICON_SMALL, hicon as isize);
            let _ = send_fn(hwnd, ext::WM_SETICON, ext::ICON_BIG, hicon as isize);
        }
        destroy_owned_hicon(&self.sink, ctx);
        unsafe { (*ctx).ext.owned_hicon.set(hicon) };
        Ok(())
    }

    pub(crate) fn try_set_window_always_on_top(
        &mut self,
        window: PalWindowId,
        topmost: bool,
    ) -> PalResult<()> {
        let (hwnd, ctx) = self.slot_hwnd_ctx(window).ok_or_else(stale_err_pub)?;
        let insert = (if topmost {
            ext::HWND_TOPMOST
        } else {
            ext::HWND_NOTOPMOST
        }) as *mut c_void;
        unsafe {
            (*ctx).ext.always_on_top.set(topmost);
            let _ = (self.apis.user32.set_window_pos)(
                hwnd,
                insert,
                0,
                0,
                0,
                0,
                ext::SWP_NOMOVE | ext::SWP_NOSIZE | ffi::SWP_NOACTIVATE,
            );
        }
        Ok(())
    }

    pub(crate) fn try_begin_window_drag_move(&mut self, window: PalWindowId) -> PalResult<()> {
        let (hwnd, ctx) = self.slot_hwnd_ctx(window).ok_or_else(stale_err_pub)?;
        if unsafe { (*ctx).ext.state.get() } == WindowState::Fullscreen {
            return Ok(());
        }
        unsafe {
            let _ = (self.apis.user32.release_capture)();
            if let Some(send) = self.sink.ext.user32.as_ref().and_then(|u| u.send_message_w) {
                let _ = send(hwnd, ext::WM_NCLBUTTONDOWN, ext::HTCAPTION as usize, 0);
            }
        }
        Ok(())
    }
}
