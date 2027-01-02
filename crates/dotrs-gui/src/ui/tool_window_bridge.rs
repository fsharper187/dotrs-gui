//! `ui/context.rs` を無改変のまま `UiMemory` と `AppSession` 間でツール子窓状態を受け渡すブリッジ層。

use alloc::string::String;
use alloc::vec::Vec;

use dotrs_gui_pal::{CursorIcon, PalEvent, PalWindowId};

use crate::color::RectPx;
use crate::dl_codec::DisplayList;
use crate::ui::input_state::UiMemory;
use crate::ui::types::{ControlId, StreamBindingRef};

/// メイン `UiMemory` 内で `ToolWindowBridge` を保持する予約固定 ID。
pub(crate) const TOOL_WINDOW_BRIDGE_ID: ControlId = ControlId(0x4447_5457_4252_4944);

/// `ToolWindowState` と 1:1 対応する型非依存の幾何・属性スナップショット。
#[derive(Clone, Copy)]
pub(crate) struct ToolWindowGeom {
    pub(crate) open: bool,
    pub(crate) x_logical: i32,
    pub(crate) y_logical: i32,
    pub(crate) w_logical: i32,
    pub(crate) h_logical: i32,
    pub(crate) min_w_logical: i32,
    pub(crate) min_h_logical: i32,
    pub(crate) resizable: bool,
}

/// 同期実行された子ツール窓 1 フレーム分の描画成果物（コマンド型 `C` 非依存）。
pub(crate) struct ChildRenderOutput {
    pub(crate) display_list: DisplayList,
    pub(crate) requested_cursor: CursorIcon,
    pub(crate) ime_spot_px: Option<RectPx>,
    pub(crate) needs_repaint: bool,
    pub(crate) stream_bindings: Vec<StreamBindingRef>,
}

/// 個別ツール子窓のブリッジエントリ。
pub(crate) struct ToolWindowEntryState {
    pub(crate) id: ControlId,
    pub(crate) title: String,
    pub(crate) desired: ToolWindowGeom,
    pub(crate) declared_this_frame: bool,
    pub(crate) close_requested: bool,
    pub(crate) os_window_active: bool,
    pub(crate) pal_window_id: Option<PalWindowId>,
    pub(crate) child_memory: UiMemory,
    pub(crate) pending_events: Vec<PalEvent>,
    pub(crate) child_size_px: (u32, u32),
    pub(crate) child_dpi_q8_8: u16,
    pub(crate) last_output: Option<ChildRenderOutput>,
    pub(crate) last_rect_px: RectPx,
}

impl ToolWindowEntryState {
    pub(crate) fn new(id: ControlId, title: String, desired: ToolWindowGeom, dpi: u16) -> Self {
        Self {
            id,
            title,
            desired,
            declared_this_frame: false,
            close_requested: false,
            os_window_active: false,
            pal_window_id: None,
            child_memory: UiMemory::new(),
            pending_events: Vec::new(),
            child_size_px: (0, 0),
            child_dpi_q8_8: if dpi == 0 { 256 } else { dpi },
            last_output: None,
            last_rect_px: RectPx::default(),
        }
    }
}

/// 全ツール子窓分のブリッジテーブル。
#[derive(Default)]
pub(crate) struct ToolWindowBridge {
    pub(crate) host_enabled: bool,
    pub(crate) floating_fallback: bool,
    pub(crate) now_micros: u64,
    pub(crate) entries: Vec<ToolWindowEntryState>,
}

impl ToolWindowBridge {
    /// メイン `view()` 開始前にフレーム宣言フラグをクリアし、時刻・ホスト設定を反映します。
    pub(crate) fn begin_main_frame(
        &mut self,
        host_enabled: bool,
        floating_fallback: bool,
        now_micros: u64,
    ) {
        self.host_enabled = host_enabled;
        self.floating_fallback = floating_fallback;
        self.now_micros = now_micros;
        for entry in &mut self.entries {
            entry.declared_this_frame = false;
        }
    }

    /// 指定 `ControlId` のエントリを検索します。
    pub(crate) fn entry_index(&self, id: ControlId) -> Option<usize> {
        self.entries.iter().position(|e| e.id == id)
    }

    /// 指定 `ControlId` のエントリを確保して添字を返します。
    pub(crate) fn ensure_entry(
        &mut self,
        id: ControlId,
        title: &str,
        desired: ToolWindowGeom,
        dpi: u16,
    ) -> usize {
        if let Some(idx) = self.entry_index(id) {
            if let Some(entry) = self.entries.get_mut(idx) {
                entry.title.clear();
                entry.title.push_str(title);
                entry.desired = desired;
            }
            return idx;
        }
        let idx = self.entries.len();
        self.entries.push(ToolWindowEntryState::new(
            id,
            String::from(title),
            desired,
            dpi,
        ));
        idx
    }

    /// 指定 `ControlId` のエントリから子コンテキストを一時貸し出します。
    pub(crate) fn take_child_context(
        &mut self,
        id: ControlId,
    ) -> (UiMemory, Vec<PalEvent>, bool, (u32, u32), u16) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            return (
                core::mem::take(&mut e.child_memory),
                core::mem::take(&mut e.pending_events),
                e.close_requested,
                e.child_size_px,
                e.child_dpi_q8_8,
            );
        }
        (UiMemory::new(), Vec::new(), false, (0, 0), 256)
    }

    /// 同期実行後の子 `UiMemory`・描画成果物・矩形をブリッジへ書き戻します。
    pub(crate) fn store_child_result(
        &mut self,
        id: ControlId,
        child_memory: UiMemory,
        output: Option<ChildRenderOutput>,
        rect_px: RectPx,
        desired: ToolWindowGeom,
        clear_close_req: bool,
    ) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            (e.child_memory, e.last_output, e.last_rect_px, e.desired) =
                (child_memory, output, rect_px, desired);
            if clear_close_req {
                e.close_requested = false;
            }
        }
    }
}

/// `UiMemory` と `ToolWindowBridge` を O(1) で一時受け渡しします（非ジェネリック）。
pub(crate) fn take_tool_window_bridge(memory: &mut UiMemory) -> ToolWindowBridge {
    memory.bridge.with_state_mut(
        TOOL_WINDOW_BRIDGE_ID,
        ToolWindowBridge::default,
        core::mem::take,
    )
}

/// 一時取り出しした `ToolWindowBridge` を `UiMemory` へ O(1) で書き戻します。
pub(crate) fn put_tool_window_bridge(memory: &mut UiMemory, bridge: ToolWindowBridge) {
    memory
        .bridge
        .with_state_mut(TOOL_WINDOW_BRIDGE_ID, ToolWindowBridge::default, |s| {
            *s = bridge
        });
}
