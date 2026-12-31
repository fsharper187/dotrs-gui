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

struct HeadlessWindowSlot {
    generation: u32,
    alive: bool,
    owner: Option<PalWindowId>,
    width_px: u32,
    height_px: u32,
    dpi_scale_q8_8: u16,
    cursor: CursorIcon,
    ime_rect: (i32, i32, u32, u32),
    pixels_bgra8: Vec<u8>,
}

/// OS API を一切呼び出さない決定論的インメモリ PAL バックエンドです。
pub struct HeadlessPal {
    default_dpi_q8_8: u16,
    slots: Vec<HeadlessWindowSlot>,
    events: VecDeque<PalEvent>,
    clipboard: Option<String>,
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

        if let Some((idx, slot)) = self.slots.iter_mut().enumerate().find(|(_, s)| !s.alive) {
            let index = u32::try_from(idx).map_err(|_| {
                PalError::from_static(PalErrorKind::OutOfBounds, "ウィンドウ数が上限を超えました")
            })?;
            slot.alive = true;
            slot.owner = owner;
            slot.width_px = desc.width_px;
            slot.height_px = desc.height_px;
            slot.dpi_scale_q8_8 = self.default_dpi_q8_8;
            slot.cursor = CursorIcon::Arrow;
            slot.ime_rect = (0, 0, 0, 0);
            slot.pixels_bgra8 = pixels;
            return Ok(PalWindowId::from_parts(index, slot.generation));
        }

        let index = u32::try_from(self.slots.len()).map_err(|_| {
            PalError::from_static(PalErrorKind::OutOfBounds, "ウィンドウ数が上限を超えました")
        })?;
        self.slots.push(HeadlessWindowSlot {
            generation: 1,
            alive: true,
            owner,
            width_px: desc.width_px,
            height_px: desc.height_px,
            dpi_scale_q8_8: self.default_dpi_q8_8,
            cursor: CursorIcon::Arrow,
            ime_rect: (0, 0, 0, 0),
            pixels_bgra8: pixels,
        });
        Ok(PalWindowId::from_parts(index, 1))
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

    /// 検証用イベントをキュー末尾へ注入します。
    pub fn try_inject_event(&mut self, event: PalEvent) -> PalResult<()> {
        self.events.push_back(event);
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
