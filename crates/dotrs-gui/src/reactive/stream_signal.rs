//! フレーム転送および部分矩形 Dirty 更新を管理する `StreamSignal` です。

use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;
use core::sync::atomic::{AtomicU64, Ordering};

use dotrs::System::Threading::Mutex;
use dotrs_gui_pal::DirtyRectPx;

use crate::error::{GuiError, GuiErrorKind, GuiResult};
use crate::reactive::signal::{SignalId, notify_reactive_dirty};

/// ストリームフレームの片辺最大寸法（ピクセル）です。
const MAX_STREAM_DIMENSION_PX: u32 = 16_384;
/// 部分矩形 Dirty 履歴の保持上限件数です（超過時は全体転送へ昇格）。
const MAX_DIRTY_HISTORY: usize = 64;

/// 描画バックエンドが同期時に受け取るゼロコピー参照ビューです。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamSyncView<'a> {
    Empty,
    UpToDate,
    Full {
        width_px: u32,
        height_px: u32,
        pixels_bgra8: &'a [u8],
    },
    Partial {
        width_px: u32,
        height_px: u32,
        full_pixels_bgra8: &'a [u8],
        stride_bytes: u32,
        dirty_rects: &'a [DirtyRectPx],
    },
}

struct StreamState {
    width_px: u32,
    height_px: u32,
    generation: u64,
    pixels_bgra8: Vec<u8>,
    last_full_reset_gen: u64,
    dirty_gens: Vec<u64>,
    dirty_rects: Vec<DirtyRectPx>,
}

struct StreamSignalInner {
    id: SignalId,
    generation: AtomicU64,
    state: Mutex<StreamState>,
}

/// BGRA8 動画・エミュレータ画面・部分描画キャンバスをリアクティブ共有するシグナルです。
pub struct StreamSignal {
    inner: Arc<StreamSignalInner>,
}

impl Clone for StreamSignal {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl Default for StreamSignal {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for StreamSignal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = f.debug_struct("StreamSignal");
        s.field("id", &self.inner.id);
        s.field("generation", &self.generation());
        match self.inner.state.try_lock() {
            Some(guard) => {
                s.field("width_px", &guard.width_px);
                s.field("height_px", &guard.height_px);
                s.field("dirty_count", &guard.dirty_rects.len());
            }
            None => {
                s.field("state", &format_args!("<locked>"));
            }
        }
        s.finish()
    }
}

fn checked_bgra8_len(width_px: u32, height_px: u32) -> GuiResult<usize> {
    if width_px == 0 || height_px == 0 {
        return Err(GuiError::from_static(
            GuiErrorKind::InvalidDimension,
            "ストリームの幅または高さに 0 は指定できません",
        ));
    }
    if width_px > MAX_STREAM_DIMENSION_PX || height_px > MAX_STREAM_DIMENSION_PX {
        return Err(GuiError::from_static(
            GuiErrorKind::QuotaExceeded,
            "ストリーム寸法が上限を超えています",
        ));
    }
    (width_px as usize)
        .checked_mul(height_px as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| {
            GuiError::from_static(
                GuiErrorKind::QuotaExceeded,
                "ストリームバッファサイズがオーバーフローしました",
            )
        })
}

impl StreamSignal {
    /// 未初期化状態（`0 x 0`・世代 `0`）の新しい `StreamSignal` を生成します。
    pub fn new() -> Self {
        Self {
            inner: Arc::new(StreamSignalInner {
                id: SignalId::allocate(),
                generation: AtomicU64::new(0),
                state: Mutex::new(StreamState {
                    width_px: 0,
                    height_px: 0,
                    generation: 0,
                    pixels_bgra8: Vec::new(),
                    last_full_reset_gen: 0,
                    dirty_gens: Vec::new(),
                    dirty_rects: Vec::new(),
                }),
            }),
        }
    }

    /// 指定寸法のゼロ初期化 BGRA8 バッファ（初期世代 `1`）で `StreamSignal` を構築します。
    pub fn try_with_dimensions(width_px: u32, height_px: u32) -> GuiResult<Self> {
        let byte_len = checked_bgra8_len(width_px, height_px)?;
        let pixels_bgra8 = vec![0u8; byte_len];
        Ok(Self {
            inner: Arc::new(StreamSignalInner {
                id: SignalId::allocate(),
                generation: AtomicU64::new(1),
                state: Mutex::new(StreamState {
                    width_px,
                    height_px,
                    generation: 1,
                    pixels_bgra8,
                    last_full_reset_gen: 1,
                    dirty_gens: Vec::new(),
                    dirty_rects: Vec::new(),
                }),
            }),
        })
    }

    /// この `StreamSignal` の固定識別子を返します。
    pub fn id(&self) -> SignalId {
        self.inner.id
    }

    /// 現在のフレーム世代番号を返します。
    pub fn generation(&self) -> u64 {
        self.inner.generation.load(Ordering::Acquire)
    }

    /// 現在のフレーム寸法 `(幅, 高さ)` を物理ピクセル単位で返します。
    pub fn dimensions_px(&self) -> (u32, u32) {
        let guard = self.inner.state.lock();
        (guard.width_px, guard.height_px)
    }

    /// 全体 BGRA8 フレームを書き込み、ロック解放後に Dirty 通知を行います。
    pub fn submit_bgra8(
        &self,
        width_px: u32,
        height_px: u32,
        pixels_bgra8: &[u8],
    ) -> GuiResult<()> {
        let expected_len = checked_bgra8_len(width_px, height_px)?;
        if pixels_bgra8.len() != expected_len {
            return Err(GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "BGRA8 ピクセル配列のバイト長が寸法と一致しません",
            ));
        }
        {
            let mut state = self.inner.state.lock();
            if state.width_px == width_px
                && state.height_px == height_px
                && state.pixels_bgra8.len() == expected_len
            {
                state.pixels_bgra8.copy_from_slice(pixels_bgra8);
            } else {
                state.width_px = width_px;
                state.height_px = height_px;
                state.pixels_bgra8.clear();
                state.pixels_bgra8.extend_from_slice(pixels_bgra8);
            }
            let new_gen = state.generation.saturating_add(1);
            state.generation = new_gen;
            state.last_full_reset_gen = new_gen;
            state.dirty_gens.clear();
            state.dirty_rects.clear();
            self.inner.generation.store(new_gen, Ordering::Release);
        }
        notify_reactive_dirty();
        Ok(())
    }

    /// 指定された部分矩形領域の BGRA8 ピクセルのみを上書きし、ロック解放後に Dirty 通知を行います。
    pub fn submit_rect_bgra8(
        &self,
        x_px: u32,
        y_px: u32,
        width_px: u32,
        height_px: u32,
        pixels_bgra8: &[u8],
    ) -> GuiResult<()> {
        let expected_len = checked_bgra8_len(width_px, height_px)?;
        if pixels_bgra8.len() != expected_len {
            return Err(GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "部分矩形 BGRA8 ピクセル配列のバイト長が寸法と一致しません",
            ));
        }
        let src_row_bytes = (width_px as usize).checked_mul(4).ok_or_else(|| {
            GuiError::from_static(
                GuiErrorKind::QuotaExceeded,
                "部分矩形の行バイト長がオーバーフローしました",
            )
        })?;
        {
            let mut state = self.inner.state.lock();
            let frame_w = state.width_px;
            let frame_h = state.height_px;
            if frame_w == 0 || frame_h == 0 || state.pixels_bgra8.is_empty() {
                return Err(GuiError::from_static(
                    GuiErrorKind::InvalidDimension,
                    "未初期化のストリームには部分矩形を更新できません",
                ));
            }
            let end_x = x_px.checked_add(width_px).ok_or_else(|| {
                GuiError::from_static(
                    GuiErrorKind::PayloadOutOfBounds,
                    "部分矩形の X 終端がオーバーフローしました",
                )
            })?;
            let end_y = y_px.checked_add(height_px).ok_or_else(|| {
                GuiError::from_static(
                    GuiErrorKind::PayloadOutOfBounds,
                    "部分矩形の Y 終端がオーバーフローしました",
                )
            })?;
            if end_x > frame_w || end_y > frame_h {
                return Err(GuiError::from_static(
                    GuiErrorKind::PayloadOutOfBounds,
                    "部分矩形がフレーム境界を超えています",
                ));
            }
            let dst_stride_bytes = (frame_w as usize).checked_mul(4).ok_or_else(|| {
                GuiError::from_static(
                    GuiErrorKind::QuotaExceeded,
                    "フレームの行ストライドがオーバーフローしました",
                )
            })?;
            let x_byte_offset = (x_px as usize).checked_mul(4).ok_or_else(|| {
                GuiError::from_static(
                    GuiErrorKind::PayloadOutOfBounds,
                    "部分矩形の X バイト位置がオーバーフローしました",
                )
            })?;
            for (row_idx, src_row) in pixels_bgra8.chunks_exact(src_row_bytes).enumerate() {
                let dst_y = (y_px as usize).checked_add(row_idx).ok_or_else(|| {
                    GuiError::from_static(
                        GuiErrorKind::PayloadOutOfBounds,
                        "部分矩形の書き込み行座標がオーバーフローしました",
                    )
                })?;
                let row_start = dst_y
                    .checked_mul(dst_stride_bytes)
                    .and_then(|base| base.checked_add(x_byte_offset))
                    .ok_or_else(|| {
                        GuiError::from_static(
                            GuiErrorKind::PayloadOutOfBounds,
                            "部分矩形の書き込み開始位置がオーバーフローしました",
                        )
                    })?;
                let row_end = row_start.checked_add(src_row_bytes).ok_or_else(|| {
                    GuiError::from_static(
                        GuiErrorKind::PayloadOutOfBounds,
                        "部分矩形の書き込み終端位置がオーバーフローしました",
                    )
                })?;
                let dst_row = state
                    .pixels_bgra8
                    .get_mut(row_start..row_end)
                    .ok_or_else(|| {
                        GuiError::from_static(
                            GuiErrorKind::PayloadOutOfBounds,
                            "部分矩形の書き込み先がバッファ範囲外です",
                        )
                    })?;
                dst_row.copy_from_slice(src_row);
            }
            let new_gen = state.generation.saturating_add(1);
            state.generation = new_gen;
            if state.dirty_rects.len() >= MAX_DIRTY_HISTORY {
                state.dirty_gens.clear();
                state.dirty_rects.clear();
                state.last_full_reset_gen = new_gen;
            } else {
                state.dirty_gens.push(new_gen);
                state
                    .dirty_rects
                    .push(DirtyRectPx::new(x_px, y_px, width_px, height_px));
            }
            self.inner.generation.store(new_gen, Ordering::Release);
        }
        notify_reactive_dirty();
        Ok(())
    }

    /// 同期済み世代 `synced_generation` に基づきゼロコピーで同期ビューをクロージャへ渡します。
    pub fn with_sync_view<R>(
        &self,
        synced_generation: u64,
        f: impl FnOnce(u64, StreamSyncView<'_>) -> R,
    ) -> R {
        let state = self.inner.state.lock();
        let current_gen = state.generation;
        if state.width_px == 0 || state.height_px == 0 || state.pixels_bgra8.is_empty() {
            return f(current_gen, StreamSyncView::Empty);
        }
        if synced_generation >= current_gen {
            return f(current_gen, StreamSyncView::UpToDate);
        }
        if synced_generation < state.last_full_reset_gen {
            return f(
                current_gen,
                StreamSyncView::Full {
                    width_px: state.width_px,
                    height_px: state.height_px,
                    pixels_bgra8: state.pixels_bgra8.as_slice(),
                },
            );
        }
        let start_idx = state
            .dirty_gens
            .iter()
            .position(|entry_gen| *entry_gen > synced_generation);
        if let Some(idx) = start_idx {
            if let Some(rects) = state.dirty_rects.get(idx..) {
                if !rects.is_empty() {
                    let stride_bytes = state.width_px.saturating_mul(4);
                    return f(
                        current_gen,
                        StreamSyncView::Partial {
                            width_px: state.width_px,
                            height_px: state.height_px,
                            full_pixels_bgra8: state.pixels_bgra8.as_slice(),
                            stride_bytes,
                            dirty_rects: rects,
                        },
                    );
                }
            }
        }
        f(
            current_gen,
            StreamSyncView::Full {
                width_px: state.width_px,
                height_px: state.height_px,
                pixels_bgra8: state.pixels_bgra8.as_slice(),
            },
        )
    }

    /// ロック下で現在のフレーム寸法・世代・ピクセル配列・Dirty 履歴を直接参照します。
    pub fn with_frame_data<R>(
        &self,
        f: impl FnOnce(u32, u32, u64, &[u8], &[DirtyRectPx]) -> R,
    ) -> R {
        let state = self.inner.state.lock();
        f(
            state.width_px,
            state.height_px,
            state.generation,
            state.pixels_bgra8.as_slice(),
            state.dirty_rects.as_slice(),
        )
    }
}
