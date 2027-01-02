//! `AppSession` と `GuiPal` 間のクリップボード往復同期および IME 物理座標差分通知。

use alloc::string::String;

use dotrs_gui_pal::{CursorIcon, GuiPal, PalWindowId};

use crate::app::frame_tap::{SessionFrameState, apply_cursor_and_ime};
use crate::app::runtime::AppSession;
use crate::color::RectPx;
use crate::ui::{UiCmd, UiMemory};

/// フレーム構築前に `GuiPal` のクリップボード内容を `UiMemory` キャッシュへ反映します。
pub(crate) fn pull_clipboard_from_pal(pal: &mut GuiPal, memory: &mut UiMemory) {
    if let Ok(text) = pal.try_clipboard_text() {
        memory.set_clipboard_buffer(text);
    }
}

/// フレーム構築後に変更済みクリップボード・カーソル・IME 物理矩形を `GuiPal` へ同期します。
pub(crate) fn sync_after_view(
    pal: &mut GuiPal,
    main_window: PalWindowId,
    memory: &mut UiMemory,
    state: &mut SessionFrameState,
    cursor: CursorIcon,
    ime_spot: Option<RectPx>,
) {
    if let Some(text) = memory.take_modified_clipboard() {
        let _ = pal.try_set_clipboard_text(text.as_str());
    }
    state.active_ime_spot = ime_spot;
    apply_cursor_and_ime(
        pal,
        main_window,
        cursor,
        ime_spot,
        &mut state.last_cursor,
        &mut state.last_ime_spot,
        &mut state.last_notified_ime_spot,
    );
}

impl<M, C> AppSession<M, C>
where
    M: Clone + Send + Sync + 'static,
    C: UiCmd,
{
    /// 内部 `GuiPal` への可変参照を返します。
    pub fn pal_mut(&mut self) -> &mut GuiPal {
        &mut self.pal
    }

    /// `GuiPal` とキャッシュを整合させつつ現在のクリップボード文字列を取得します。
    pub fn clipboard_text(&mut self) -> Option<String> {
        match self.pal.try_clipboard_text() {
            Ok(val) => {
                self.memory.set_clipboard_buffer(val.clone());
                val
            }
            Err(_) => self.memory.clipboard_text(),
        }
    }

    /// `GuiPal` と `UiMemory` キャッシュの両方へクリップボード文字列を書き込みます。
    pub fn set_clipboard_text(&mut self, text: &str) {
        self.memory.set_clipboard_buffer(Some(String::from(text)));
        let _ = self.pal.try_set_clipboard_text(text);
    }

    /// 直近フレームでアクティブだった IME 基準矩形を返します（非テキスト時は `None`）。
    pub const fn active_ime_cursor_rect(&self) -> Option<RectPx> {
        self.state.active_ime_spot
    }

    /// これまでに `GuiPal` へ通知された最後の有効 IME 基準矩形を返します。
    pub const fn last_notified_ime_cursor_rect(&self) -> Option<RectPx> {
        self.state.last_notified_ime_spot
    }

    /// `GuiPal` がメインウィンドウに対して記録している直近の IME 物理矩形を返します。
    pub fn last_ime_cursor_rect(&self) -> Option<RectPx> {
        self.pal
            .last_ime_cursor_rect(self.main_window)
            .map(|r| RectPx::new(r.x_px, r.y_px, r.width_px, r.height_px))
    }

    /// 内部 `GuiPal` への共有参照を返します。
    pub const fn pal(&self) -> &GuiPal {
        &self.pal
    }
}
