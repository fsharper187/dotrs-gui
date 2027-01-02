//! アプリケーション駆動モード・実行ポリシー・単調増加 PTS・フレーム同期／提示ヘルパーです。

use alloc::boxed::Box;
use alloc::vec::Vec;

use dotrs_gui_pal::{CursorIcon, DirtyRectPx, GuiPal, PalBackendKind, PalEvent, PalWindowId};

use crate::color::{ColorBgra8, RectPx};
use crate::dl_codec::DisplayList;
use crate::error::GuiResult;
use crate::reactive::{SignalId, StreamSyncView};
use crate::renderer::{ActiveBackendKind, GuiRenderer};
use crate::resources::{ResourceStore, StreamSlotId};
use crate::ui::{StreamBindingRef, Theme};

/// 連続駆動モードの既定フレーム間隔（約 60 FPS = 16,667 マイクロ秒）です。
pub(crate) const DEFAULT_CONTINUOUS_INTERVAL_MICROS: u64 = 16_667;
/// `EventDriven` 待機時の最大イベントポーリング間隔（マイクロ秒）です。
pub(crate) const EVENT_DRIVEN_WAIT_MICROS: u64 = 16_000;
/// OS ワーカースレッド稼働中の短間隔イベントポーリング時間（マイクロ秒）です。
pub(crate) const WORKER_ACTIVE_WAIT_MICROS: u64 = 2_000;

/// `M` / `C` に依存しない `App` 共通設定です（単相化肥大防止用）。
pub(crate) struct AppConfig {
    pub(crate) window_options: crate::app::window_options::WindowOptions,
    pub(crate) loop_mode: LoopMode,
    pub(crate) continuous_interval_micros: u64,
    pub(crate) execution_policy: AsyncExecutionPolicy,
    pub(crate) theme: Theme,
    pub(crate) capture_tap: Option<Box<dyn FrameCaptureTap>>,
    #[cfg(feature = "gpu")]
    pub(crate) gpu_frame_tap: Option<Box<dyn crate::gpu::GpuFrameTap>>,
    pub(crate) prefer_cpu_renderer: bool,
    pub(crate) always_readback: bool,
}

impl AppConfig {
    pub(crate) fn new(title: &str, width_px: u32, height_px: u32) -> Self {
        Self {
            window_options: crate::app::window_options::WindowOptions::new(
                title, width_px, height_px,
            ),
            loop_mode: LoopMode::EventDriven,
            continuous_interval_micros: DEFAULT_CONTINUOUS_INTERVAL_MICROS,
            execution_policy: AsyncExecutionPolicy::Auto,
            theme: Theme::dark(),
            capture_tap: None,
            #[cfg(feature = "gpu")]
            gpu_frame_tap: None,
            prefer_cpu_renderer: false,
            always_readback: false,
        }
    }
}

/// `M` / `C` に依存しないセッションのフレーム状態・ウィンドウ状態です。
pub(crate) struct SessionFrameState {
    pub(crate) loop_mode: LoopMode,
    pub(crate) continuous_interval_micros: u64,
    pub(crate) theme: Theme,
    pub(crate) always_readback: bool,
    pub(crate) should_close: bool,
    pub(crate) has_rendered_initial_frame: bool,
    pub(crate) needs_repaint_next_frame: bool,
    pub(crate) last_rendered_epoch: u64,
    pub(crate) last_frame_clock_micros: u64,
    pub(crate) rendered_frame_count: u64,
    pub(crate) pts_tracker: PtsTracker,
    pub(crate) width_px: u32,
    pub(crate) height_px: u32,
    pub(crate) dpi_scale_q8_8: u16,
    pub(crate) last_cursor: CursorIcon,
    pub(crate) last_ime_spot: Option<RectPx>,
    pub(crate) active_ime_spot: Option<RectPx>,
    pub(crate) last_notified_ime_spot: Option<RectPx>,
}

impl SessionFrameState {
    pub(crate) fn from_config(cfg: &AppConfig, width_px: u32, height_px: u32, dpi: u16) -> Self {
        Self {
            loop_mode: cfg.loop_mode,
            continuous_interval_micros: cfg.continuous_interval_micros,
            theme: cfg.theme,
            always_readback: cfg.always_readback,
            should_close: false,
            has_rendered_initial_frame: false,
            needs_repaint_next_frame: false,
            last_rendered_epoch: 0,
            last_frame_clock_micros: 0,
            rendered_frame_count: 0,
            pts_tracker: PtsTracker::new(),
            width_px,
            height_px,
            dpi_scale_q8_8: dpi,
            last_cursor: CursorIcon::Arrow,
            last_ime_spot: None,
            active_ime_spot: None,
            last_notified_ime_spot: None,
        }
    }

    /// 今回のティックでフレーム描画を実行すべきかを判定します。
    pub(crate) fn should_render(
        &self,
        has_events: bool,
        window_dirty: bool,
        woke: bool,
        current_epoch: u64,
        now_micros: u64,
    ) -> bool {
        let reactive_changed = woke || (current_epoch != self.last_rendered_epoch);
        let continuous_due = self.loop_mode == LoopMode::Continuous
            && (!self.has_rendered_initial_frame
                || now_micros.saturating_sub(self.last_frame_clock_micros)
                    >= self.continuous_interval_micros);
        !self.has_rendered_initial_frame
            || has_events
            || window_dirty
            || self.needs_repaint_next_frame
            || reactive_changed
            || continuous_due
    }

    /// アイドル時の待機タイムアウト（マイクロ秒）を算出します。
    pub(crate) fn wait_timeout_micros(
        &self,
        has_immediate_work: bool,
        active_workers: usize,
    ) -> Option<u64> {
        if has_immediate_work {
            return None;
        }
        if self.loop_mode == LoopMode::Continuous {
            let elapsed = dotrs::runtime::now_micros().saturating_sub(self.last_frame_clock_micros);
            let rem = self.continuous_interval_micros.saturating_sub(elapsed);
            return if rem == 0 { None } else { Some(rem) };
        }
        if active_workers > 0 {
            Some(WORKER_ACTIVE_WAIT_MICROS)
        } else {
            Some(EVENT_DRIVEN_WAIT_MICROS)
        }
    }
}

/// フレーム駆動ループの動作モードです。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LoopMode {
    /// 入力イベント・リアクティブ状態変化・再描画要求がある時のみ描画し、待機時は負荷ゼロを保つ既定モードです。
    #[default]
    EventDriven,
    /// エミュレータ・映像再生向けに指定間隔（既定 16,667 マイクロ秒）で連続フレーム駆動するモードです。
    Continuous,
}

/// 非同期タスクの実行バックエンド選択ポリシーです。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AsyncExecutionPolicy {
    /// OS ワーカースレッド利用可能時は並列実行し、非対応環境では単一スレッド協調ポーリングへ自動縮退します。
    #[default]
    Auto,
    /// 決定論テストおよび単一スレッド縮退検証用に協調ポーリングを強制します。
    SingleThreadCooperative,
}

/// 提示済みフレームのメタデータです。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameCaptureInfo {
    /// 対象ウィンドウの識別子です。
    pub window_id: PalWindowId,
    /// 1 始まりの累計描画フレーム番号です。
    pub frame_seq: u64,
    /// 整数演算のみで厳密単調増加が保証された提示タイムスタンプ（マイクロ秒）です。
    pub pts_micros: u64,
    /// 提示フレームの物理幅（ピクセル）です。
    pub width_px: u32,
    /// 提示フレームの物理高さ（ピクセル）です。
    pub height_px: u32,
    /// このフレームで更新された Dirty タイル数です（取得不可の場合は `0`）。
    pub dirty_tile_count: u32,
    /// 前回排出以降にリング満杯やビジーでスキップされたフレーム枚数です。
    pub dropped_frames_delta: u32,
}

/// フレーム提示直後に呼び出されるキャプチャ観測フックです。
pub trait FrameCaptureTap: Send {
    /// フレーム提示直後に通知されます（CPU/ヘッドレス BGRA8 が取得可能な場合のみ `Some(slice)`）。
    fn on_frame_presented(
        &mut self,
        info: &FrameCaptureInfo,
        cpu_bgra8_if_available: Option<&[u8]>,
    );

    /// 今フレームのピクセル取得（GPU 非同期 Readback または CPU `CapturedFrame` 生成）を要求するか。
    fn wants_pixel_readback(&self) -> bool {
        false
    }

    /// 今フレームで要求されているキャプチャ種別（`OneShot` 優先、なければ `Continuous`）。
    fn pending_capture_trigger(&self) -> Option<crate::capture::CaptureTriggerKind> {
        if self.wants_pixel_readback() {
            Some(crate::capture::CaptureTriggerKind::Continuous)
        } else {
            None
        }
    }

    /// 今フレームのピクセル取得が正式に受理された通知です（ワンショット要求はここで解除）。
    fn on_readback_scheduled(&mut self, _trigger: crate::capture::CaptureTriggerKind) {}

    /// 確定した `CapturedFrame` を受け取ります。
    fn on_captured_frame(&mut self, _frame: crate::capture::CapturedFrame) {}

    /// GPU 3 面リング満杯により今フレームの Readback 投入を見送った通知です。
    fn on_gpu_busy_drop(&mut self) {}

    /// 内部ブリッジが `FrameCaptureHub` を保持するための補助フックです。
    #[doc(hidden)]
    fn capture_hub_clone(&self) -> Option<crate::capture::FrameCaptureHub> {
        None
    }
}

/// 整数演算のみで厳密単調増加 PTS（マイクロ秒）を生成する追跡器です。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PtsTracker {
    initialized: bool,
    last_pts: u64,
}

impl PtsTracker {
    pub(crate) const fn new() -> Self {
        Self {
            initialized: false,
            last_pts: 0,
        }
    }

    pub(crate) fn next_pts_micros(&mut self, now_micros: u64) -> u64 {
        let pts = if !self.initialized {
            self.initialized = true;
            now_micros
        } else if now_micros > self.last_pts {
            now_micros
        } else {
            self.last_pts.saturating_add(1)
        };
        self.last_pts = pts;
        pts
    }

    pub(crate) const fn last_pts_micros(&self) -> u64 {
        self.last_pts
    }
}

/// `StreamSignal` と `ResourceStore` 側 `StreamSlotId` の同期履歴です。
pub(crate) struct StreamSlotEntry {
    signal_id: SignalId,
    slot_id: StreamSlotId,
    last_synced_gen: u64,
}

/// PAL イベントを回収し、クローズ・リサイズ・DPI 変更を抽出します。
pub(crate) fn drain_pal_events(
    pal: &mut GuiPal,
    main_window: PalWindowId,
    out_events: &mut Vec<PalEvent>,
) -> GuiResult<(bool, Option<(u32, u32)>, Option<u16>)> {
    let mut should_close = false;
    let mut resized = None;
    let mut new_dpi = None;
    while let Some(ev) = pal.try_poll_event()? {
        match ev {
            PalEvent::CloseRequested { window } if window == main_window => {
                should_close = true;
            }
            PalEvent::Resized {
                window,
                width_px,
                height_px,
            } if window == main_window && width_px > 0 && height_px > 0 => {
                resized = Some((width_px, height_px));
            }
            PalEvent::DpiChanged {
                window,
                dpi_scale_q8_8,
                ..
            } if window == main_window && dpi_scale_q8_8 > 0 => {
                new_dpi = Some(dpi_scale_q8_8);
            }
            _ => {}
        }
        out_events.push(ev);
    }
    Ok((should_close, resized, new_dpi))
}

/// 変化時のみ PAL へカーソル形状・IME 基準矩形を反映します。
pub(crate) fn apply_cursor_and_ime(
    pal: &mut GuiPal,
    main_window: PalWindowId,
    cursor: CursorIcon,
    ime_spot: Option<RectPx>,
    last_cursor: &mut CursorIcon,
    last_ime_spot: &mut Option<RectPx>,
    last_notified_ime_spot: &mut Option<RectPx>,
) {
    if cursor != *last_cursor {
        let _ = pal.try_set_cursor_icon(main_window, cursor);
        *last_cursor = cursor;
    }
    if ime_spot != *last_ime_spot {
        if let Some(rect) = ime_spot
            && pal
                .try_set_ime_cursor_rect(main_window, rect.x, rect.y, rect.width, rect.height)
                .is_ok()
        {
            *last_notified_ime_spot = Some(rect);
        }
        *last_ime_spot = ime_spot;
    }
}

fn ensure_stream_slot_exists(
    store: &mut ResourceStore,
    target_slot: StreamSlotId,
    width_px: u32,
    height_px: u32,
) -> GuiResult<()> {
    let init_w = width_px.max(1);
    let init_h = height_px.max(1);
    while store.stream(target_slot).is_none() {
        let created = store.try_create_stream_slot(init_w, init_h)?;
        if created.0 >= target_slot.0 {
            break;
        }
    }
    Ok(())
}

/// 単一の `StreamBindingRef` を `last_gen` 基準で `ResourceStore` へ同期し、新世代を返します。
pub(crate) fn sync_single_stream_binding(
    binding: &StreamBindingRef,
    last_gen: u64,
    store: &mut ResourceStore,
) -> GuiResult<u64> {
    let slot_id = binding.assigned_slot;
    binding
        .signal
        .with_sync_view(last_gen, |current_gen, view| -> GuiResult<u64> {
            match view {
                StreamSyncView::Empty | StreamSyncView::UpToDate => Ok(last_gen),
                StreamSyncView::Full {
                    width_px,
                    height_px,
                    pixels_bgra8,
                } => {
                    ensure_stream_slot_exists(store, slot_id, width_px, height_px)?;
                    store.try_update_stream_full(slot_id, width_px, height_px, pixels_bgra8)?;
                    Ok(current_gen)
                }
                StreamSyncView::Partial {
                    width_px,
                    height_px,
                    full_pixels_bgra8,
                    stride_bytes,
                    dirty_rects,
                } => {
                    ensure_stream_slot_exists(store, slot_id, width_px, height_px)?;
                    let dim_mismatch = store
                        .stream(slot_id)
                        .is_none_or(|d| d.width != width_px || d.height != height_px);
                    if dim_mismatch {
                        store.try_update_stream_full(
                            slot_id,
                            width_px,
                            height_px,
                            full_pixels_bgra8,
                        )?;
                        return Ok(current_gen);
                    }
                    let stride_usize = stride_bytes as usize;
                    for rect in dirty_rects {
                        let Some(clipped) = rect.clip_to(width_px, height_px) else {
                            continue;
                        };
                        let start_opt =
                            (clipped.y as usize)
                                .checked_mul(stride_usize)
                                .and_then(|row_off| {
                                    (clipped.x as usize)
                                        .checked_mul(4)
                                        .and_then(|x_off| row_off.checked_add(x_off))
                                });
                        if let Some(start) = start_opt
                            && let Some(src_slice) = full_pixels_bgra8.get(start..)
                        {
                            store.try_update_stream_rect(
                                slot_id,
                                clipped.x,
                                clipped.y,
                                clipped.width,
                                clipped.height,
                                src_slice,
                                stride_bytes,
                            )?;
                        }
                    }
                    Ok(current_gen)
                }
            }
        })
}

/// `StreamSignal` の全体／部分矩形更新を `ResourceStore` の `StreamSlotId` へ同期します。
pub(crate) fn sync_streams(
    resources: &mut ResourceStore,
    entries: &mut Vec<StreamSlotEntry>,
    bindings: &[StreamBindingRef],
) -> GuiResult<()> {
    for binding in bindings {
        let signal_id = binding.signal.id();
        let slot_id = binding.assigned_slot;
        let entry_idx = entries
            .iter()
            .position(|e| e.signal_id == signal_id && e.slot_id == slot_id)
            .unwrap_or_else(|| {
                let idx = entries.len();
                entries.push(StreamSlotEntry {
                    signal_id,
                    slot_id,
                    last_synced_gen: 0,
                });
                idx
            });
        let last_gen = entries.get(entry_idx).map_or(0, |e| e.last_synced_gen);
        let new_gen = sync_single_stream_binding(binding, last_gen, resources)?;
        if let Some(entry) = entries.get_mut(entry_idx) {
            entry.last_synced_gen = new_gen;
        }
    }
    Ok(())
}

/// 1 フレームの描画・提示・リードバック・キャプチャ通知を実行します。
pub(crate) struct FrameRenderState<'a> {
    pub(crate) pal: &'a mut GuiPal,
    pub(crate) main_window: PalWindowId,
    pub(crate) renderer: &'a mut GuiRenderer,
    pub(crate) resources: &'a ResourceStore,
    pub(crate) width_px: u32,
    pub(crate) height_px: u32,
    pub(crate) always_readback: bool,
    pub(crate) last_readback_bgra8: &'a mut Vec<u8>,
    pub(crate) capture_tap: &'a mut Option<Box<dyn FrameCaptureTap>>,
    pub(crate) rendered_frame_count: &'a mut u64,
    pub(crate) pts_tracker: &'a mut PtsTracker,
}

/// `DisplayList` を描画・提示し、必要時リードバックと `FrameCaptureTap` 通知を行います。
pub(crate) fn render_and_present_frame(
    st: &mut FrameRenderState<'_>,
    display_list: &DisplayList,
    clear_color: ColorBgra8,
    now_micros: u64,
) -> GuiResult<()> {
    #[cfg(feature = "gpu")]
    let has_gpu_tap = st.renderer.gpu_frame_tap.is_some();
    #[cfg(not(feature = "gpu"))]
    let has_gpu_tap = false;
    if st.capture_tap.is_some() || has_gpu_tap {
        return crate::app::capture_bridge::render_and_present_with_tap(
            st,
            display_list,
            clear_color,
            now_micros,
        );
    }
    let is_headless = st.pal.backend_kind() == PalBackendKind::Headless;
    let need_cpu_tap =
        st.capture_tap.is_some() && st.renderer.active_backend() == ActiveBackendKind::Cpu;
    if is_headless || st.always_readback || need_cpu_tap {
        let report = st.renderer.try_render_window_and_readback_bgra8(
            st.pal,
            st.main_window,
            display_list,
            st.resources,
            clear_color,
            st.last_readback_bgra8,
        )?;
        if is_headless
            && report.rendered_by == ActiveBackendKind::Gpu
            && st.width_px > 0
            && st.height_px > 0
            && !st.last_readback_bgra8.is_empty()
        {
            let stride = st.width_px.saturating_mul(4);
            let full_rect = [DirtyRectPx::new(0, 0, st.width_px, st.height_px)];
            let _ = st.pal.try_present_dirty_rects(
                st.main_window,
                st.last_readback_bgra8.as_slice(),
                st.width_px,
                st.height_px,
                stride,
                &full_rect,
            );
        }
    } else {
        st.last_readback_bgra8.clear();
        let _report = st.renderer.try_render_window(
            st.pal,
            st.main_window,
            display_list,
            st.resources,
            clear_color,
        )?;
    }
    *st.rendered_frame_count = st.rendered_frame_count.saturating_add(1);
    let pts = st.pts_tracker.next_pts_micros(now_micros);
    if let Some(tap) = st.capture_tap.as_mut() {
        let info = FrameCaptureInfo {
            window_id: st.main_window,
            frame_seq: *st.rendered_frame_count,
            pts_micros: pts,
            width_px: st.width_px,
            height_px: st.height_px,
            dirty_tile_count: 0,
            dropped_frames_delta: 0,
        };
        let cpu_slice = if st.last_readback_bgra8.is_empty() {
            None
        } else {
            Some(st.last_readback_bgra8.as_slice())
        };
        tap.on_frame_presented(&info, cpu_slice);
    }
    Ok(())
}
