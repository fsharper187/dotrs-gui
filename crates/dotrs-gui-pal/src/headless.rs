//! 全ターゲット共通利用可能なインメモリヘッドレス PAL 実装。

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::bare_metal::validate_bgra_buffer;
use crate::error::{PalError, PalErrorKind, PalResult};
use crate::event::PalEvent;
use crate::types::{
    CursorIcon, DPI_SCALE_100_Q8_8, DirtyRectPx, PalWindowId, RawSurfaceToken, WindowDescriptor,
    WindowKind, WindowSizePx,
};
use crate::window_ext::{
    FileDropQuota, ScreenPointPx, ScreenRectPx, WindowChromeMode, WindowState, clamp_dropped_paths,
};

const VIRTUAL_SCREEN_W: u32 = 1920;
const VIRTUAL_SCREEN_H: u32 = 1080;

struct HeadlessWindowSlot {
    generation: u32,
    alive: bool,
    owner: Option<PalWindowId>,
    title: String,
    x_px: i32,
    y_px: i32,
    width_px: u32,
    height_px: u32,
    dpi_scale_q8_8: u16,
    chrome_mode: WindowChromeMode,
    state: WindowState,
    saved_fs: Option<(WindowState, i32, i32, u32, u32)>,
    resizable: bool,
    min_size_px: Option<(u32, u32)>,
    max_size_px: Option<(u32, u32)>,
    always_on_top: bool,
    z_rank: u64,
    cursor: CursorIcon,
    ime_rect: (i32, i32, u32, u32),
    icon_size_px: Option<(u32, u32)>,
    drag_move_count: u32,
    pixels_bgra8: Vec<u8>,
}

/// OS API を一切呼び出さない決定論的インメモリ PAL バックエンドです。
pub struct HeadlessPal {
    default_dpi_q8_8: u16,
    slots: Vec<HeadlessWindowSlot>,
    events: VecDeque<PalEvent>,
    clipboard: Option<String>,
    drop_quota: FileDropQuota,
    next_z_rank: u64,
}

impl HeadlessPal {
    /// 既定 DPI スケール（`0` 指定時は 100% = `256`）でインスタンスを構築します。
    pub const fn new(default_dpi_q8_8: u16) -> Self {
        let dpi = if default_dpi_q8_8 == 0 {
            DPI_SCALE_100_Q8_8
        } else {
            default_dpi_q8_8
        };
        Self {
            default_dpi_q8_8: dpi,
            slots: Vec::new(),
            events: VecDeque::new(),
            clipboard: None,
            drop_quota: FileDropQuota::DEFAULT,
            next_z_rank: 1,
        }
    }

    /// 新しいヘッドレスウィンドウを作成し、世代付き識別子を返します。
    pub fn try_create_window(&mut self, desc: &WindowDescriptor<'_>) -> PalResult<PalWindowId> {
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
        let total_bytes = (desc.width_px as usize)
            .checked_mul(desc.height_px as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| {
                PalError::from_static(
                    PalErrorKind::OutOfBounds,
                    "ウィンドウピクセルバッファサイズが桁あふれしました",
                )
            })?;
        let pixels = vec![0u8; total_bytes];
        let z_rank = self.next_z_rank;
        self.next_z_rank = self.next_z_rank.saturating_add(1);
        let (init_w, init_h) = clamp_size(
            desc.width_px,
            desc.height_px,
            desc.min_size_px,
            desc.max_size_px,
        );
        let init_x = desc.x_px.unwrap_or(0);
        let init_y = desc.y_px.unwrap_or(0);

        let id = if let Some((idx, slot)) =
            self.slots.iter_mut().enumerate().find(|(_, s)| !s.alive)
        {
            let index = u32::try_from(idx).map_err(|_| {
                PalError::from_static(PalErrorKind::OutOfBounds, "ウィンドウ数が上限を超えました")
            })?;
            slot.alive = true;
            slot.owner = owner;
            slot.title = String::from(desc.title);
            slot.x_px = init_x;
            slot.y_px = init_y;
            slot.width_px = init_w;
            slot.height_px = init_h;
            slot.dpi_scale_q8_8 = self.default_dpi_q8_8;
            slot.chrome_mode = desc.chrome_mode;
            slot.state = WindowState::Normal;
            slot.saved_fs = None;
            slot.resizable = desc.resizable;
            slot.min_size_px = desc.min_size_px;
            slot.max_size_px = desc.max_size_px;
            slot.always_on_top = desc.always_on_top;
            slot.z_rank = z_rank;
            slot.cursor = CursorIcon::Arrow;
            slot.ime_rect = (0, 0, 0, 0);
            slot.icon_size_px = None;
            slot.drag_move_count = 0;
            slot.pixels_bgra8 = pixels;
            PalWindowId::from_parts(index, slot.generation)
        } else {
            let index = u32::try_from(self.slots.len()).map_err(|_| {
                PalError::from_static(PalErrorKind::OutOfBounds, "ウィンドウ数が上限を超えました")
            })?;
            self.slots.push(HeadlessWindowSlot {
                generation: 1,
                alive: true,
                owner,
                title: String::from(desc.title),
                x_px: init_x,
                y_px: init_y,
                width_px: init_w,
                height_px: init_h,
                dpi_scale_q8_8: self.default_dpi_q8_8,
                chrome_mode: desc.chrome_mode,
                state: WindowState::Normal,
                saved_fs: None,
                resizable: desc.resizable,
                min_size_px: desc.min_size_px,
                max_size_px: desc.max_size_px,
                always_on_top: desc.always_on_top,
                z_rank,
                cursor: CursorIcon::Arrow,
                ime_rect: (0, 0, 0, 0),
                icon_size_px: None,
                drag_move_count: 0,
                pixels_bgra8: pixels,
            });
            PalWindowId::from_parts(index, 1)
        };
        if desc.center_on_screen {
            let _ = self.try_center_window_on_screen(id);
        }
        if desc.initial_state != WindowState::Normal {
            let _ = self.try_set_window_state(id, desc.initial_state);
        }
        Ok(id)
    }

    /// ウィンドウと、それを親に持つ生存中の全 `ToolWindow` を連動破棄します。
    pub fn try_destroy_window(&mut self, window: PalWindowId) -> PalResult<()> {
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

    /// ウィンドウ識別子が現在生存中かを返します。
    pub fn is_window_alive(&self, window: PalWindowId) -> bool {
        self.slot(window).is_some()
    }

    /// ウィンドウの現在サイズと DPI スケールを返します。
    pub fn try_window_size(&self, window: PalWindowId) -> PalResult<WindowSizePx> {
        let Some(slot) = self.slot(window) else {
            return Err(PalError::from_static(
                PalErrorKind::StaleWindowId,
                "指定ウィンドウは既に破棄されているか無効です",
            ));
        };
        Ok(WindowSizePx {
            width_px: slot.width_px,
            height_px: slot.height_px,
            dpi_scale_q8_8: slot.dpi_scale_q8_8,
        })
    }

    /// サーフェストークン（常に `RawSurfaceToken::Headless`）を返します。
    pub fn try_raw_surface_token(&self, window: PalWindowId) -> PalResult<RawSurfaceToken> {
        if !self.is_window_alive(window) {
            return Err(PalError::from_static(
                PalErrorKind::StaleWindowId,
                "指定ウィンドウは既に破棄されているか無効です",
            ));
        }
        Ok(RawSurfaceToken::Headless)
    }

    /// 指定された Dirty 矩形領域のみをウィンドウ内フレームバッファへコピーします。
    pub fn try_present_dirty_rects(
        &mut self,
        window: PalWindowId,
        full_bgra8: &[u8],
        full_width_px: u32,
        full_height_px: u32,
        stride_bytes: u32,
        dirty_rects: &[DirtyRectPx],
    ) -> PalResult<()> {
        let src_stride =
            validate_bgra_buffer(full_bgra8, full_width_px, full_height_px, stride_bytes)?;
        let Some(slot) = self.slot_mut(window) else {
            return Err(PalError::from_static(
                PalErrorKind::StaleWindowId,
                "指定ウィンドウは既に破棄されているか無効です",
            ));
        };
        let clip_w = slot.width_px.min(full_width_px);
        let clip_h = slot.height_px.min(full_height_px);
        let dst_stride = (slot.width_px as usize).checked_mul(4).ok_or_else(|| {
            PalError::from_static(
                PalErrorKind::OutOfBounds,
                "転送先ストライドが桁あふれしました",
            )
        })?;

        for rect in dirty_rects {
            let Some(clipped) = rect.clip_to(clip_w, clip_h) else {
                continue;
            };
            let copy_bytes = (clipped.width as usize).checked_mul(4).ok_or_else(|| {
                PalError::from_static(
                    PalErrorKind::OutOfBounds,
                    "コピー行バイト数が桁あふれしました",
                )
            })?;
            let x_bytes = (clipped.x as usize).checked_mul(4).ok_or_else(|| {
                PalError::from_static(
                    PalErrorKind::OutOfBounds,
                    "コピー X オフセットが桁あふれしました",
                )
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
                            "転送先位置が桁あふれしました",
                        )
                    })?;
                let dst_end = dst_start.checked_add(copy_bytes).ok_or_else(|| {
                    PalError::from_static(PalErrorKind::OutOfBounds, "転送先終端が桁あふれしました")
                })?;
                let (Some(src), Some(dst)) = (
                    full_bgra8.get(src_start..src_end),
                    slot.pixels_bgra8.get_mut(dst_start..dst_end),
                ) else {
                    return Err(PalError::from_static(
                        PalErrorKind::OutOfBounds,
                        "Dirty 矩形コピー範囲がバッファ外です",
                    ));
                };
                dst.copy_from_slice(src);
            }
        }
        Ok(())
    }

    /// 保持ピクセル（BGRA8）を読み取り専用スライスで返します。
    pub fn try_read_pixels(&self, window: PalWindowId) -> PalResult<&[u8]> {
        let Some(slot) = self.slot(window) else {
            return Err(PalError::from_static(
                PalErrorKind::StaleWindowId,
                "指定ウィンドウは既に破棄されているか無効です",
            ));
        };
        Ok(slot.pixels_bgra8.as_slice())
    }

    /// イベントキュー先頭からイベントを 1 件取り出します。
    pub fn try_poll_event(&mut self) -> PalResult<Option<PalEvent>> {
        Ok(self.events.pop_front())
    }

    /// ヘッドレス実装では待機せず即座にキュー先頭を返します。
    pub fn try_wait_event_timeout(&mut self, timeout_micros: u64) -> PalResult<Option<PalEvent>> {
        let _ = timeout_micros;
        self.try_poll_event()
    }

    /// 検証用イベントをキュー末尾へ注入します（`FilesDropped` はクォータ適用）。
    pub fn try_inject_event(&mut self, event: PalEvent) -> PalResult<()> {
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
            PalEvent::Focused {
                window,
                focused: true,
            } => {
                let z = self.next_z_rank;
                self.next_z_rank = self.next_z_rank.saturating_add(1);
                if let Some(s) = self.slot_mut(window) {
                    s.z_rank = z;
                }
                event
            }
            other => other,
        };
        self.events.push_back(ev);
        Ok(())
    }

    /// インメモリクリップボードの内容を取得します。
    pub fn try_clipboard_text(&self) -> PalResult<Option<String>> {
        Ok(self.clipboard.clone())
    }

    /// インメモリクリップボードへ文字列を格納します。
    pub fn try_set_clipboard_text(&mut self, text: &str) -> PalResult<()> {
        self.clipboard = Some(String::from(text));
        Ok(())
    }

    /// ウィンドウのカーソルアイコン記録を更新します。
    pub fn try_set_cursor_icon(&mut self, window: PalWindowId, icon: CursorIcon) -> PalResult<()> {
        let Some(slot) = self.slot_mut(window) else {
            return Err(PalError::from_static(
                PalErrorKind::StaleWindowId,
                "指定ウィンドウは既に破棄されているか無効です",
            ));
        };
        slot.cursor = icon;
        Ok(())
    }

    /// ウィンドウの IME 変換位置矩形記録を更新します。
    pub fn try_set_ime_cursor_rect(
        &mut self,
        window: PalWindowId,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
    ) -> PalResult<()> {
        let Some(slot) = self.slot_mut(window) else {
            return Err(PalError::from_static(
                PalErrorKind::StaleWindowId,
                "指定ウィンドウは既に破棄されているか無効です",
            ));
        };
        slot.ime_rect = (x, y, w, h);
        Ok(())
    }

    pub(crate) const fn file_drop_quota(&self) -> FileDropQuota {
        self.drop_quota
    }
    pub(crate) fn set_file_drop_quota(&mut self, quota: FileDropQuota) {
        self.drop_quota = quota;
    }
    pub(crate) fn try_window_chrome_mode(&self, w: PalWindowId) -> PalResult<WindowChromeMode> {
        Ok(self.slot(w).ok_or_else(stale_err)?.chrome_mode)
    }
    pub(crate) fn try_set_window_chrome_mode(
        &mut self,
        w: PalWindowId,
        m: WindowChromeMode,
    ) -> PalResult<()> {
        self.slot_mut(w).ok_or_else(stale_err)?.chrome_mode = m;
        Ok(())
    }
    pub(crate) fn try_window_state(&self, w: PalWindowId) -> PalResult<WindowState> {
        Ok(self.slot(w).ok_or_else(stale_err)?.state)
    }
    pub(crate) fn try_set_window_state(
        &mut self,
        w: PalWindowId,
        state: WindowState,
    ) -> PalResult<()> {
        let Some(s) = self.slot_mut(w) else {
            return Err(stale_err());
        };
        if s.state == state {
            return Ok(());
        }
        let prev = s.state;
        if state == WindowState::Fullscreen {
            s.saved_fs = Some((prev, s.x_px, s.y_px, s.width_px, s.height_px));
            s.x_px = 0;
            s.y_px = 0;
            s.width_px = VIRTUAL_SCREEN_W;
            s.height_px = VIRTUAL_SCREEN_H;
            resize_pixels(s, VIRTUAL_SCREEN_W, VIRTUAL_SCREEN_H)?;
        } else if prev == WindowState::Fullscreen {
            if let Some((_ps, bx, by, bw, bh)) = s.saved_fs.take() {
                s.x_px = bx;
                s.y_px = by;
                s.width_px = bw;
                s.height_px = bh;
                resize_pixels(s, bw, bh)?;
            }
        } else if state == WindowState::Maximized {
            s.saved_fs = Some((prev, s.x_px, s.y_px, s.width_px, s.height_px));
            s.x_px = 0;
            s.y_px = 0;
            s.width_px = VIRTUAL_SCREEN_W;
            s.height_px = VIRTUAL_SCREEN_H;
            resize_pixels(s, VIRTUAL_SCREEN_W, VIRTUAL_SCREEN_H)?;
        } else if prev == WindowState::Maximized
            && state == WindowState::Normal
            && let Some((_, bx, by, bw, bh)) = s.saved_fs.take()
        {
            s.x_px = bx;
            s.y_px = by;
            s.width_px = bw;
            s.height_px = bh;
            resize_pixels(s, bw, bh)?;
        }
        s.state = state;
        let (rw, rh, rx, ry) = (s.width_px, s.height_px, s.x_px, s.y_px);
        self.events
            .push_back(PalEvent::WindowStateChanged { window: w, state });
        self.events.push_back(PalEvent::Moved {
            window: w,
            x_px: rx,
            y_px: ry,
        });
        self.events.push_back(PalEvent::Resized {
            window: w,
            width_px: rw,
            height_px: rh,
        });
        Ok(())
    }
    pub(crate) fn try_is_window_resizable(&self, w: PalWindowId) -> PalResult<bool> {
        Ok(self.slot(w).ok_or_else(stale_err)?.resizable)
    }
    pub(crate) fn try_set_window_resizable(&mut self, w: PalWindowId, res: bool) -> PalResult<()> {
        let Some(s) = self.slot_mut(w) else {
            return Err(stale_err());
        };
        s.resizable = res;
        let was_max = s.state == WindowState::Maximized;
        if !res && was_max {
            self.try_set_window_state(w, WindowState::Normal)?;
        }
        Ok(())
    }
    pub(crate) fn try_set_window_min_max_size(
        &mut self,
        w: PalWindowId,
        min_px: Option<(u32, u32)>,
        max_px: Option<(u32, u32)>,
    ) -> PalResult<()> {
        let Some(s) = self.slot_mut(w) else {
            return Err(stale_err());
        };
        s.min_size_px = min_px;
        s.max_size_px = max_px;
        let (nw, nh) = clamp_size(s.width_px, s.height_px, min_px, max_px);
        if nw != s.width_px || nh != s.height_px {
            s.width_px = nw;
            s.height_px = nh;
            resize_pixels(s, nw, nh)?;
        }
        Ok(())
    }
    pub(crate) fn try_window_position_px(&self, w: PalWindowId) -> PalResult<ScreenPointPx> {
        let s = self.slot(w).ok_or_else(stale_err)?;
        Ok(ScreenPointPx::new(s.x_px, s.y_px))
    }
    pub(crate) fn try_set_window_position_px(
        &mut self,
        w: PalWindowId,
        x: i32,
        y: i32,
    ) -> PalResult<()> {
        let s = self.slot_mut(w).ok_or_else(stale_err)?;
        s.x_px = x;
        s.y_px = y;
        Ok(())
    }
    pub(crate) fn try_set_window_size_px(
        &mut self,
        w: PalWindowId,
        wp: u32,
        hp: u32,
    ) -> PalResult<()> {
        if wp == 0 || hp == 0 {
            return Err(PalError::invalid_input("ウィンドウ寸法は 1 以上が必要です"));
        }
        let s = self.slot_mut(w).ok_or_else(stale_err)?;
        let (nw, nh) = clamp_size(wp, hp, s.min_size_px, s.max_size_px);
        s.width_px = nw;
        s.height_px = nh;
        resize_pixels(s, nw, nh)?;
        Ok(())
    }
    pub(crate) fn try_set_window_bounds_px(
        &mut self,
        w: PalWindowId,
        x: i32,
        y: i32,
        wp: u32,
        hp: u32,
    ) -> PalResult<()> {
        self.try_set_window_position_px(w, x, y)?;
        self.try_set_window_size_px(w, wp, hp)
    }
    pub(crate) fn try_center_window_on_screen(&mut self, w: PalWindowId) -> PalResult<()> {
        let s = self.slot_mut(w).ok_or_else(stale_err)?;
        s.x_px = (VIRTUAL_SCREEN_W as i32).saturating_sub(s.width_px as i32) / 2;
        s.y_px = (VIRTUAL_SCREEN_H as i32).saturating_sub(s.height_px as i32) / 2;
        Ok(())
    }
    pub(crate) fn try_set_window_title(&mut self, w: PalWindowId, title: &str) -> PalResult<()> {
        self.slot_mut(w).ok_or_else(stale_err)?.title = String::from(title);
        Ok(())
    }
    pub(crate) fn try_set_window_icon_bgra8(
        &mut self,
        w: PalWindowId,
        iw: u32,
        ih: u32,
        px: &[u8],
    ) -> PalResult<()> {
        if iw == 0 || ih == 0 {
            return Err(PalError::invalid_input("アイコン寸法は 1 以上が必要です"));
        }
        let exp = (iw as usize)
            .checked_mul(ih as usize)
            .and_then(|p| p.checked_mul(4));
        if exp != Some(px.len()) {
            return Err(PalError::invalid_input(
                "アイコンの BGRA8 バイト長が寸法と一致しません",
            ));
        }
        self.slot_mut(w).ok_or_else(stale_err)?.icon_size_px = Some((iw, ih));
        Ok(())
    }
    pub(crate) fn try_set_window_always_on_top(
        &mut self,
        w: PalWindowId,
        top: bool,
    ) -> PalResult<()> {
        let z = self.next_z_rank;
        self.next_z_rank = self.next_z_rank.saturating_add(1);
        let s = self.slot_mut(w).ok_or_else(stale_err)?;
        s.always_on_top = top;
        s.z_rank = z;
        Ok(())
    }
    pub(crate) fn try_begin_window_drag_move(&mut self, w: PalWindowId) -> PalResult<()> {
        let s = self.slot_mut(w).ok_or_else(stale_err)?;
        if s.state != WindowState::Fullscreen {
            s.drag_move_count = s.drag_move_count.saturating_add(1);
        }
        Ok(())
    }
    pub(crate) fn try_window_client_screen_rect(&self, w: PalWindowId) -> PalResult<ScreenRectPx> {
        let s = self.slot(w).ok_or_else(stale_err)?;
        Ok(ScreenRectPx::new(s.x_px, s.y_px, s.width_px, s.height_px))
    }
    pub(crate) fn try_topmost_window_at_screen_point(
        &self,
        pt: ScreenPointPx,
        exclude: Option<PalWindowId>,
    ) -> PalResult<Option<(PalWindowId, ScreenPointPx)>> {
        let mut best: Option<(bool, u64, PalWindowId, ScreenPointPx)> = None;
        for (idx, s) in self.slots.iter().enumerate() {
            if !s.alive || s.state == WindowState::Minimized {
                continue;
            }
            let Ok(i) = u32::try_from(idx) else { continue };
            let id = PalWindowId::from_parts(i, s.generation);
            if Some(id) == exclude {
                continue;
            }
            let r = ScreenRectPx::new(s.x_px, s.y_px, s.width_px, s.height_px);
            if !r.contains(pt) {
                continue;
            }
            let local = ScreenPointPx::new(
                pt.x_px.saturating_sub(r.x_px),
                pt.y_px.saturating_sub(r.y_px),
            );
            let take = match best {
                None => true,
                Some((bt, bz, _, _)) => (s.always_on_top, s.z_rank) > (bt, bz),
            };
            if take {
                best = Some((s.always_on_top, s.z_rank, id, local));
            }
        }
        Ok(best.map(|(_, _, id, local)| (id, local)))
    }
    pub(crate) fn headless_cursor_icon(&self, w: PalWindowId) -> PalResult<CursorIcon> {
        Ok(self.slot(w).ok_or_else(stale_err)?.cursor)
    }
    pub(crate) fn headless_window_title(&self, w: PalWindowId) -> PalResult<&str> {
        Ok(self.slot(w).ok_or_else(stale_err)?.title.as_str())
    }
    pub(crate) fn headless_drag_move_count(&self, w: PalWindowId) -> PalResult<u32> {
        Ok(self.slot(w).ok_or_else(stale_err)?.drag_move_count)
    }

    fn slot(&self, id: PalWindowId) -> Option<&HeadlessWindowSlot> {
        let idx = usize::try_from(id.index).ok()?;
        let slot = self.slots.get(idx)?;
        if slot.alive && slot.generation == id.generation && id.generation != 0 {
            Some(slot)
        } else {
            None
        }
    }

    fn slot_mut(&mut self, id: PalWindowId) -> Option<&mut HeadlessWindowSlot> {
        let idx = usize::try_from(id.index).ok()?;
        let slot = self.slots.get_mut(idx)?;
        if slot.alive && slot.generation == id.generation && id.generation != 0 {
            Some(slot)
        } else {
            None
        }
    }

    fn retire_slot(slot: &mut HeadlessWindowSlot) {
        slot.alive = false;
        slot.owner = None;
        slot.pixels_bgra8.clear();
        let next = slot.generation.wrapping_add(1);
        slot.generation = if next == 0 { 1 } else { next };
    }
}

const fn stale_err() -> PalError {
    PalError::from_static(
        PalErrorKind::StaleWindowId,
        "指定ウィンドウは既に破棄されているか無効です",
    )
}

fn clamp_size(
    w: u32,
    h: u32,
    min_px: Option<(u32, u32)>,
    max_px: Option<(u32, u32)>,
) -> (u32, u32) {
    let mut ow = w.max(1);
    let mut oh = h.max(1);
    if let Some((mw, mh)) = min_px {
        ow = ow.max(mw.max(1));
        oh = oh.max(mh.max(1));
    }
    if let Some((xw, xh)) = max_px {
        ow = ow.min(xw.max(1));
        oh = oh.min(xh.max(1));
    }
    (ow, oh)
}

fn resize_pixels(s: &mut HeadlessWindowSlot, w: u32, h: u32) -> PalResult<()> {
    let total = (w as usize)
        .checked_mul(h as usize)
        .and_then(|p| p.checked_mul(4))
        .ok_or_else(|| {
            PalError::from_static(PalErrorKind::OutOfBounds, "バッファサイズ桁あふれ")
        })?;
    s.pixels_bgra8.resize(total, 0);
    Ok(())
}
