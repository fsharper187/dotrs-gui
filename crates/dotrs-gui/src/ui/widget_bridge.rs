//! 特権なし公開コントロール向け永続状態・フォント計測・組版・ストリーム同期ブリッジ。

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;

use dotrs_font::{
    DfntFont, FontResult, GridLayoutConfig, GridLayoutSummary, PixelFormat, PositionedGlyph,
    RasterMetrics, StrikeInfo, TextGridLayout, Tier0Font, WidthProfile,
};
use dotrs_gui_pal::{KeyCode, KeyMod};

use crate::color::{PointPx, RectPx};
use crate::error::GuiResult;
use crate::resources::{FontSlotId, ResourceStore};
use crate::ui::context::{ControlCtx, StreamBindingRef, Ui};
use crate::ui::input_state::UiMemory;
use crate::ui::layout::{LayoutDir, LayoutNode};
use crate::ui::painter::Painter;
use crate::ui::popup_overlay::PopupOverlayMemory;
use crate::ui::types::{ControlId, SizeSpec, UiCmd, derive_scoped_id};

const DUP_ID_TAG_BASE: u64 = 0x4455_5031;

/// `ControlId` 単位の型安全な永続状態・クリップボード・重複 ID 回避を保持する内部メモリ。
#[derive(Default)]
pub(crate) struct WidgetBridgeMemory {
    states: Vec<(ControlId, Box<dyn Any + Send + Sync>)>,
    pub(crate) clipboard_text: Option<String>,
    pub(crate) clipboard_modified_this_frame: bool,
    pub(crate) press_pos_px: Option<PointPx>,
    seen_control_ids: Vec<(ControlId, u32)>,
    pub(crate) popup: PopupOverlayMemory,
}

impl WidgetBridgeMemory {
    pub(crate) fn begin_frame(&mut self) {
        self.clipboard_modified_this_frame = false;
        self.press_pos_px = None;
        self.seen_control_ids.clear();
    }

    pub(crate) fn unique_control_id(&mut self, candidate: ControlId) -> ControlId {
        if let Some((_, count)) = self
            .seen_control_ids
            .iter_mut()
            .find(|(id, _)| *id == candidate)
        {
            let mut seq = *count;
            *count = count.saturating_add(1);
            loop {
                let derived =
                    derive_scoped_id(candidate.0, (seq as u64).wrapping_add(DUP_ID_TAG_BASE));
                if !self.seen_control_ids.iter().any(|(id, _)| *id == derived) {
                    self.seen_control_ids.push((derived, 1));
                    return derived;
                }
                seq = seq.saturating_add(1);
            }
        }
        self.seen_control_ids.push((candidate, 1));
        candidate
    }

    pub(crate) fn with_state_mut<S, I, R, F>(&mut self, id: ControlId, init: I, f: F) -> R
    where
        S: Send + Sync + 'static,
        I: FnOnce() -> S,
        F: FnOnce(&mut S) -> R,
    {
        if let Some(i) = self.states.iter().position(|(k, _)| *k == id) {
            if let Some((_, boxed)) = self.states.get_mut(i) {
                if let Some(state) = boxed.downcast_mut::<S>() {
                    return f(state);
                }
                let mut val = init();
                let res = f(&mut val);
                *boxed = Box::new(val);
                return res;
            }
        }
        let mut val = init();
        let res = f(&mut val);
        self.states.push((id, Box::new(val)));
        res
    }
}

pub(crate) struct DragPayload {
    pub(crate) source: ControlId,
    pub(crate) data: Box<dyn Any + Send + Sync>,
    pub(crate) dropped: bool,
}

impl UiMemory {
    pub fn set_drag_payload<T: Send + Sync + 'static>(&mut self, source_id: ControlId, payload: T) {
        self.drag_payload = Some(DragPayload {
            source: source_id,
            data: Box::new(payload),
            dropped: false,
        });
    }

    pub fn drag_payload<T: 'static>(&self) -> Option<&T> {
        self.drag_payload.as_ref()?.data.downcast_ref::<T>()
    }

    pub fn drag_payload_source(&self) -> Option<ControlId> {
        self.drag_payload.as_ref().map(|e| e.source)
    }

    pub fn has_drag_payload(&self) -> bool {
        self.drag_payload.is_some()
    }

    pub fn take_dropped_payload<T: 'static>(&mut self) -> Option<T> {
        let e = self.drag_payload.as_ref()?;
        if !e.dropped || !e.data.is::<T>() {
            return None;
        }
        self.drag_payload
            .take()?
            .data
            .downcast::<T>()
            .ok()
            .map(|b| *b)
    }

    pub(crate) fn prepare_scroll(
        &self,
        id: ControlId,
        init: PointPx,
        vp: RectPx,
        clip: RectPx,
    ) -> PointPx {
        let d = self.scroll_delta_for_area(id, vp, clip);
        let pm = self.scroll_entry(id).1;
        let max_x = if pm.x > 0 { pm.x } else { i32::MAX };
        let max_y = if pm.y > 0 { pm.y } else { i32::MAX };
        PointPx::new(
            init.x.saturating_add(d.x).clamp(0, max_x),
            init.y.saturating_add(d.y).clamp(0, max_y),
        )
    }

    pub(crate) fn finish_scroll(
        &mut self,
        id: ControlId,
        cur: PointPx,
        vp: RectPx,
        cnt: (u32, u32),
    ) -> PointPx {
        let mx = cnt.0.saturating_sub(vp.width).min(i32::MAX as u32) as i32;
        let my = cnt.1.saturating_sub(vp.height).min(i32::MAX as u32) as i32;
        let c = PointPx::new(cur.x.clamp(0, mx), cur.y.clamp(0, my));
        self.upsert_scroll(id, c, Some(PointPx::new(mx, my)));
        c
    }

    /// クリップボードバッファの現在値を返します。
    pub fn clipboard_text(&self) -> Option<String> {
        self.bridge.clipboard_text.clone()
    }

    /// PAL 側クリップボードの現在値をキャッシュへ同期します（変更フラグはリセット）。
    pub fn set_clipboard_buffer(&mut self, text: Option<String>) {
        self.bridge.clipboard_text = text;
        self.bridge.clipboard_modified_this_frame = false;
    }

    /// クリップボード文字列を更新し、今フレーム変更フラグを立てます。
    pub fn set_clipboard_text(&mut self, text: &str) {
        self.bridge.clipboard_text = Some(String::from(text));
        self.bridge.clipboard_modified_this_frame = true;
    }

    /// 今フレーム中に変更されたクリップボード文字列があれば 1 回だけ取り出します。
    pub fn take_modified_clipboard(&mut self) -> Option<String> {
        if self.bridge.clipboard_modified_this_frame {
            self.bridge.clipboard_modified_this_frame = false;
            self.bridge.clipboard_text.clone()
        } else {
            None
        }
    }
}

/// フォントスロットの整数セルメトリクス（`Tier0Font` / `.dfnt` 共通）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontCellMetrics {
    pub resolved_slot: FontSlotId,
    pub ppem_px: u16,
    pub half_width_px: u16,
    pub full_width_px: u16,
    pub line_height_px: u16,
    pub ascender_px: i16,
    pub descender_px: i16,
}

impl FontCellMetrics {
    /// 内蔵 `Tier0Font`（8×16 等幅）の既定セルメトリクスを返します。
    pub const fn tier0() -> Self {
        Self {
            resolved_slot: FontSlotId::TIER0,
            ppem_px: 16,
            half_width_px: 8,
            full_width_px: 16,
            line_height_px: 16,
            ascender_px: 13,
            descender_px: -3,
        }
    }

    const fn from_strike(resolved_slot: FontSlotId, info: StrikeInfo) -> Self {
        Self {
            resolved_slot,
            ppem_px: info.ppem_y,
            half_width_px: info.half_cell_w as u16,
            full_width_px: info.full_cell_w(),
            line_height_px: info.line_height_px as u16,
            ascender_px: info.ascender_px as i16,
            descender_px: info.descender_px as i16,
        }
    }

    /// `DisplayList` の `DlGlyphInstance.glyph_id` 規約へ変換します。
    pub fn dl_glyph_id(&self, glyph: &PositionedGlyph) -> u32 {
        if self.resolved_slot == FontSlotId::TIER0 {
            glyph.ch as u32
        } else {
            glyph.glyph_id.0
        }
    }

    /// `ResourceStore` と要求サイズから整数セルメトリクスを解決します（未登録・失敗時は `Tier0`）。
    pub fn from_resources(
        resources: Option<&ResourceStore>,
        font_slot: FontSlotId,
        ppem_px: u16,
    ) -> Self {
        if font_slot == FontSlotId::TIER0 {
            return Self::tier0();
        }
        let Some((dfnt_bytes, _)) = resources.and_then(|s| s.font_entry(font_slot)) else {
            return Self::tier0();
        };
        let Ok(dfnt) = DfntFont::try_load(dfnt_bytes) else {
            return Self::tier0();
        };
        let ppem = if ppem_px == 0 { 16 } else { ppem_px };
        let mut fallback_strike: Option<StrikeInfo> = None;
        for idx in 0..dfnt.strike_count() {
            if let Some(info) = dfnt.strike_info(idx)
                && info.ppem_y == ppem
                && info.half_cell_w > 0
                && info.line_height_px > 0
            {
                if info.pixel_format == PixelFormat::Alpha8bpp {
                    return Self::from_strike(font_slot, info);
                }
                fallback_strike.get_or_insert(info);
            }
        }
        if let Some(info) = fallback_strike {
            return Self::from_strike(font_slot, info);
        }
        match RasterMetrics::try_from_font_metrics(dfnt.font_metrics(), ppem) {
            Ok(rm) => Self {
                resolved_slot: font_slot,
                ppem_px: rm.ppem_px,
                half_width_px: rm.half_cell_width_px,
                full_width_px: rm.full_cell_width_px,
                line_height_px: rm.line_height_px,
                ascender_px: rm.ascender_px,
                descender_px: rm.descender_px,
            },
            Err(_) => Self::tier0(),
        }
    }
}

fn measure_text_px_impl(
    resources: Option<&ResourceStore>,
    font_slot: FontSlotId,
    ppem_px: u16,
    text: &str,
) -> (u32, u32) {
    if text.is_empty() {
        return (0, 0);
    }
    let m = FontCellMetrics::from_resources(resources, font_slot, ppem_px);
    let span = WidthProfile::MsGothicStrict.measure_text(
        text,
        m.half_width_px.min(u8::MAX as u16) as u8,
        m.line_height_px.min(u8::MAX as u16) as u8,
        4,
    );
    (
        span.max_columns.saturating_mul(m.half_width_px as u32),
        span.line_count.saturating_mul(m.line_height_px as u32),
    )
}

fn layout_text_grid_impl(
    resources: Option<&ResourceStore>,
    grid: &mut TextGridLayout,
    font_slot: FontSlotId,
    text: &str,
    config: &GridLayoutConfig,
) -> FontResult<(FontSlotId, GridLayoutSummary)> {
    if font_slot != FontSlotId::TIER0
        && let Some((dfnt_bytes, _)) = resources.and_then(|s| s.font_entry(font_slot))
        && let Ok(dfnt) = DfntFont::try_load(dfnt_bytes)
    {
        return Ok((font_slot, grid.try_layout(text, &dfnt, config)?));
    }
    let tier0 = Tier0Font::with_width_profile(config.width_profile);
    Ok((FontSlotId::TIER0, grid.try_layout(text, &tier0, config)?))
}

/// `UiFrameOutput::stream_bindings` を `ResourceStore` へ一括同期します。
pub fn try_sync_stream_bindings(
    bindings: &[StreamBindingRef],
    store: &mut ResourceStore,
) -> GuiResult<()> {
    for binding in bindings {
        let _new_gen = crate::app::frame_tap::sync_single_stream_binding(binding, 0, store)?;
    }
    Ok(())
}

impl<'m, C: UiCmd> Ui<'m, C> {
    /// 現在のクリップボード文字列キャッシュを返します。
    pub fn clipboard_text(&self) -> Option<String> {
        self.memory.clipboard_text()
    }
    /// クリップボード文字列キャッシュを更新し、次回の PAL 書き戻しを予約します。
    pub fn set_clipboard_text(&mut self, text: &str) {
        self.memory.set_clipboard_text(text);
    }
    /// 指定フォントスロットとサイズの整数セルメトリクスを返します。
    pub fn font_cell_metrics(&self, font_slot: FontSlotId, ppem_px: u16) -> FontCellMetrics {
        FontCellMetrics::from_resources(self.resources, font_slot, ppem_px)
    }
    /// 指定フォントスロットとサイズでテキスト全体の物理寸法 `(幅, 高さ)` を計測します。
    pub fn measure_text_px(&self, font_slot: FontSlotId, ppem_px: u16, text: &str) -> (u32, u32) {
        measure_text_px_impl(self.resources, font_slot, ppem_px, text)
    }
    /// 指定フォントスロットで `TextGridLayout` 組版を実行します。
    pub fn layout_text_grid(
        &self,
        grid: &mut TextGridLayout,
        font_slot: FontSlotId,
        text: &str,
        config: &GridLayoutConfig,
    ) -> FontResult<(FontSlotId, GridLayoutSummary)> {
        layout_text_grid_impl(self.resources, grid, font_slot, text, config)
    }
    /// 現在レイアウトから指定サイズの矩形を確保して返します。
    pub fn allocate_space(&mut self, size: SizeSpec) -> RectPx {
        self.layout.allocate_rect(size, self.dpi_scale_q8_8)
    }
    /// 現在のレイヤとクリップ矩形で `Painter` 描画を行います。
    pub fn paint<F: FnOnce(&mut Painter<'_>)>(&mut self, f: F) {
        let clip = self.layout.clip_rect();
        let mut painter = Painter::new(&mut self.recorder, self.current_layer, clip);
        f(&mut painter);
    }
    /// 指定矩形を新たなレイアウト領域として一時的にスコープ実行します。
    pub fn scope_rect<R, F: FnOnce(&mut Ui<C>) -> R>(
        &mut self,
        rect_px: RectPx,
        clip_to_rect: bool,
        f: F,
    ) -> R {
        let clip = if clip_to_rect {
            rect_px
                .intersect(&self.layout.clip_rect())
                .unwrap_or_default()
        } else {
            self.layout.clip_rect()
        };
        self.layout
            .push(LayoutNode::new(rect_px, clip, LayoutDir::Vertical, 0));
        let out = f(self);
        self.layout.pop();
        if let Some(cur) = self.layout.current_mut() {
            cur.track_rect(rect_px);
        }
        out
    }
    /// 同一フレーム内で重複した `ControlId` を決定論的に一意化します。
    pub fn unique_control_id(&mut self, candidate: ControlId) -> ControlId {
        self.memory.bridge.unique_control_id(candidate)
    }
    /// `ResourceStore` がこのフレームに接続されているかを返します。
    pub const fn has_resources(&self) -> bool {
        self.resources.is_some()
    }
}

impl<'a, C: UiCmd> ControlCtx<'a, C> {
    /// 現在のクリップボード文字列キャッシュを返します。
    pub fn clipboard_text(&self) -> Option<String> {
        self.memory.clipboard_text()
    }
    /// クリップボード文字列キャッシュを更新し、次回の PAL 書き戻しを予約します。
    pub fn set_clipboard_text(&mut self, text: &str) {
        self.memory.set_clipboard_text(text);
    }
    /// IME 変換窓・候補窓の基準物理矩形を通知します（`set_ime_spot` の別名）。
    pub fn set_ime_cursor_rect(&mut self, rect_px: RectPx) {
        self.set_ime_spot(rect_px);
    }
    /// 今フレームで左ボタン押下が開始されたかを返します。
    pub const fn pointer_pressed(&self) -> bool {
        self.resp.drag_started
    }
    /// 今フレームの左ボタン押下開始座標（未発生時は直近ポインタ座標）を返します。
    pub const fn pointer_press_pos_px(&self) -> Option<PointPx> {
        match self.memory.bridge.press_pos_px {
            Some(pos) => Some(pos),
            None => self.memory.pointer_pos_px(),
        }
    }
    /// フォーカス保持中のみ、今フレームの未消費 `KeyDown` を到着順で通知します。
    pub fn for_each_key_down(&self, mut f: impl FnMut(KeyCode, KeyMod)) {
        if self.resp.has_focus {
            for &(key, mods, consumed) in &self.memory.frame.keys {
                if !consumed {
                    f(key, mods);
                }
            }
        }
    }
    /// フォーカス保持中に今フレーム `CTRL` または `ALT` 付き `KeyDown` が到着したかを返します。
    pub fn has_shortcut_keydown_this_frame(&self) -> bool {
        self.resp.has_focus
            && self
                .memory
                .frame
                .keys
                .iter()
                .any(|(_, m, _)| m.contains(KeyMod::CTRL) || m.contains(KeyMod::ALT))
    }
    /// 指定フォントスロットとサイズの整数セルメトリクスを返します。
    pub fn font_cell_metrics(&self, font_slot: FontSlotId, ppem_px: u16) -> FontCellMetrics {
        FontCellMetrics::from_resources(self.resources, font_slot, ppem_px)
    }
    /// 指定フォントスロットとサイズでテキスト全体の物理寸法 `(幅, 高さ)` を計測します。
    pub fn measure_text_px(&self, font_slot: FontSlotId, ppem_px: u16, text: &str) -> (u32, u32) {
        measure_text_px_impl(self.resources, font_slot, ppem_px, text)
    }
    /// 指定フォントスロットで `TextGridLayout` 組版を実行します。
    pub fn layout_text_grid(
        &self,
        grid: &mut TextGridLayout,
        font_slot: FontSlotId,
        text: &str,
        config: &GridLayoutConfig,
    ) -> FontResult<(FontSlotId, GridLayoutSummary)> {
        layout_text_grid_impl(self.resources, grid, font_slot, text, config)
    }
    /// このコントロール ID に紐づく型安全な永続状態へ可変アクセスします。
    pub fn with_state_mut<S, I, R, F>(&mut self, init: I, f: F) -> R
    where
        S: Send + Sync + 'static,
        I: FnOnce() -> S,
        F: FnOnce(&mut S) -> R,
    {
        self.memory.bridge.with_state_mut(self.resp.id, init, f)
    }
    /// `Default` で初期化される永続状態へ可変アクセスします。
    pub fn with_state_default<S, R, F>(&mut self, f: F) -> R
    where
        S: Default + Send + Sync + 'static,
        F: FnOnce(&mut S) -> R,
    {
        self.with_state_mut(S::default, f)
    }
}
