//! 全ターゲット共通のクリップボードフォールバック状態および IME 矩形記録。

use alloc::string::String;
use alloc::vec::Vec;

use crate::error::{PalError, PalResult};
use crate::types::PalWindowId;

/// IME 変換窓・候補窓の基準物理矩形です。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ImeCursorRectPx {
    pub x_px: i32,
    pub y_px: i32,
    pub width_px: u32,
    pub height_px: u32,
}

impl ImeCursorRectPx {
    /// 物理ピクセル座標・寸法から IME 基準矩形を生成します。
    pub const fn new(x_px: i32, y_px: i32, width_px: u32, height_px: u32) -> Self {
        Self {
            x_px,
            y_px,
            width_px,
            height_px,
        }
    }
}

/// PAL 内部で保持するクリップボードフォールバックおよびウィンドウ別 IME 矩形状態。
#[derive(Default)]
pub(crate) struct PalClipImeState {
    fallback_clipboard: Option<String>,
    os_synced: bool,
    ime_rects: Vec<(PalWindowId, ImeCursorRectPx)>,
}

impl PalClipImeState {
    /// クリップボード文字列の最大許容バイト数（8 MiB）です。
    pub(crate) const MAX_CLIPBOARD_BYTES: usize = 8 * 1024 * 1024;

    /// 空の初期状態を生成します。
    pub(crate) const fn new() -> Self {
        Self {
            fallback_clipboard: None,
            os_synced: false,
            ime_rects: Vec::new(),
        }
    }

    /// 書き込みテキスト長がクォータ上限内かを検証します。
    pub(crate) fn validate_clipboard_text(&self, text: &str) -> PalResult<()> {
        if text.len() > Self::MAX_CLIPBOARD_BYTES {
            return Err(PalError::invalid_input(
                "クリップボード文字列が最大許容サイズを超過しています",
            ));
        }
        Ok(())
    }

    /// フォールバック用インメモリクリップボード文字列を更新します。
    pub(crate) fn set_fallback(&mut self, text: &str) {
        self.fallback_clipboard = Some(String::from(text));
    }

    /// OS クリップボード側と同期済みかどうかの状態を更新します。
    pub(crate) fn set_os_synced(&mut self, synced: bool) {
        self.os_synced = synced;
    }

    /// OS クリップボード側と同期済みかを返します。
    #[allow(dead_code)]
    pub(crate) const fn is_os_synced(&self) -> bool {
        self.os_synced
    }

    /// フォールバック用インメモリクリップボード文字列を返します。
    pub(crate) fn fallback_clipboard(&self) -> Option<String> {
        self.fallback_clipboard.clone()
    }

    /// 指定ウィンドウの直近 IME 物理矩形を記録・更新します。
    pub(crate) fn record_ime_rect(&mut self, window: PalWindowId, rect: ImeCursorRectPx) {
        if let Some((_, stored)) = self.ime_rects.iter_mut().find(|(id, _)| *id == window) {
            *stored = rect;
        } else {
            self.ime_rects.push((window, rect));
        }
    }

    /// 指定ウィンドウの直近 IME 物理矩形を返します。
    pub(crate) fn last_ime_rect(&self, window: PalWindowId) -> Option<ImeCursorRectPx> {
        self.ime_rects
            .iter()
            .find(|(id, _)| *id == window)
            .map(|(_, rect)| *rect)
    }

    /// 破棄済みウィンドウの IME 記録を除去します。
    pub(crate) fn retain_alive<F>(&mut self, mut is_alive: F)
    where
        F: FnMut(PalWindowId) -> bool,
    {
        self.ime_rects.retain(|(id, _)| is_alive(*id));
    }
}
