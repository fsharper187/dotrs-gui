//! 連続録画・ワンショット単発取得の両対応キャプチャハブです。

use alloc::sync::Arc;
use alloc::vec::Vec;

use dotrs::System::Threading::Mutex;

use crate::app::frame_tap::{FrameCaptureInfo, FrameCaptureTap};
use crate::capture::frame::{CaptureTriggerKind, CapturedFrame};

/// 連続録画キューの挙動設定です。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameCaptureConfig {
    /// 連続録画キューに保持する最大フレーム数（最小 1 にクランプ）。
    pub max_queued_frames: usize,
    /// `true`: 満杯時は最古を破棄して最新を保持。`false`: 満杯時は新規を破棄して既存を保護。
    pub drop_oldest_on_full: bool,
}

impl Default for FrameCaptureConfig {
    fn default() -> Self {
        Self {
            max_queued_frames: 8,
            drop_oldest_on_full: true,
        }
    }
}

impl FrameCaptureConfig {
    /// 指定上限フレーム数の設定を作成します（`0` は `1` に切り上げ）。
    pub const fn new(max_queued_frames: usize) -> Self {
        Self {
            max_queued_frames: if max_queued_frames == 0 {
                1
            } else {
                max_queued_frames
            },
            drop_oldest_on_full: true,
        }
    }

    /// 満杯時のドロップ方針を設定します。
    pub const fn with_drop_oldest_on_full(mut self, drop_oldest: bool) -> Self {
        self.drop_oldest_on_full = drop_oldest;
        self
    }
}

/// キャプチャハブの稼働統計です。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct CaptureStats {
    pub presented_frames: u64,
    pub scheduled_readbacks: u64,
    pub captured_continuous_frames: u64,
    pub captured_one_shot_frames: u64,
    pub dropped_queue_full_frames: u64,
    pub dropped_gpu_busy_frames: u64,
}

/// 固定容量リングキュー（`VecDeque` 非使用・単相化抑制）。
struct FrameRingQueue {
    slots: Vec<Option<CapturedFrame>>,
    capacity: usize,
    head: usize,
    len: usize,
}

impl FrameRingQueue {
    fn new(capacity: usize) -> Self {
        let cap = if capacity == 0 { 1 } else { capacity };
        let mut slots = Vec::with_capacity(cap);
        for _ in 0..cap {
            slots.push(None);
        }
        Self {
            slots,
            capacity: cap,
            head: 0,
            len: 0,
        }
    }

    fn len(&self) -> usize {
        self.len
    }

    fn clear(&mut self) {
        for slot in &mut self.slots {
            *slot = None;
        }
        self.head = 0;
        self.len = 0;
    }

    fn pop_front(&mut self) -> Option<CapturedFrame> {
        if self.len == 0 || self.capacity == 0 {
            return None;
        }
        let idx = self.head % self.capacity;
        let item = self.slots.get_mut(idx).and_then(Option::take);
        self.head = (idx + 1) % self.capacity;
        self.len = self.len.saturating_sub(1);
        item
    }

    fn push_back(&mut self, frame: CapturedFrame, drop_oldest: bool) -> bool {
        if self.capacity == 0 {
            return false;
        }
        if self.len >= self.capacity {
            if !drop_oldest {
                return false;
            }
            let _ = self.pop_front();
            let tail = (self.head.saturating_add(self.len)) % self.capacity;
            if let Some(slot) = self.slots.get_mut(tail) {
                *slot = Some(frame);
                self.len = self.len.saturating_add(1);
            }
            return false;
        }
        let tail = (self.head.saturating_add(self.len)) % self.capacity;
        if let Some(slot) = self.slots.get_mut(tail) {
            *slot = Some(frame);
            self.len = self.len.saturating_add(1);
        }
        true
    }
}

struct HubInner {
    drop_oldest_on_full: bool,
    continuous_enabled: bool,
    one_shot_pending: bool,
    last_info: Option<FrameCaptureInfo>,
    queue: FrameRingQueue,
    ready_one_shot: Option<CapturedFrame>,
    stats: CaptureStats,
}

/// アプリスレッド・非同期タスクとレンダラの橋渡しを行う共有キャプチャハブです。
#[derive(Clone)]
pub struct FrameCaptureHub {
    inner: Arc<Mutex<HubInner>>,
}

impl FrameCaptureHub {
    /// 指定設定で新しいキャプチャハブを作成します。
    pub fn new(config: FrameCaptureConfig) -> Self {
        let cap = if config.max_queued_frames == 0 {
            1
        } else {
            config.max_queued_frames
        };
        let inner = HubInner {
            drop_oldest_on_full: config.drop_oldest_on_full,
            continuous_enabled: false,
            one_shot_pending: false,
            last_info: None,
            queue: FrameRingQueue::new(cap),
            ready_one_shot: None,
            stats: CaptureStats::default(),
        };
        Self {
            inner: Arc::new(Mutex::new(inner)),
        }
    }

    /// 既定容量（8 フレーム・最古破棄）でキャプチャハブを作成します。
    pub fn with_default_capacity() -> Self {
        Self::new(FrameCaptureConfig::default())
    }

    /// 連続録画の有効・無効を切り替えます。
    pub fn set_continuous(&self, enabled: bool) {
        {
            let mut guard = self.inner.lock();
            guard.continuous_enabled = enabled;
        }
        if enabled {
            crate::reactive::signal::notify_reactive_dirty();
        }
    }

    /// 連続録画が現在有効かを返します。
    pub fn is_continuous(&self) -> bool {
        let guard = self.inner.lock();
        guard.continuous_enabled
    }

    /// 次回描画される 1 フレームをワンショット静止画として取得予約します。
    pub fn request_one_shot(&self) {
        {
            let mut guard = self.inner.lock();
            guard.one_shot_pending = true;
        }
        crate::reactive::signal::notify_reactive_dirty();
    }

    /// 未処理キャプチャ要求または GPU 3 面リング内の未回収チケットが存在するかを返します。
    pub fn has_pending_or_in_flight(&self, renderer: &crate::renderer::GuiRenderer) -> bool {
        self.wants_pixel_readback() || renderer.has_in_flight_captures()
    }

    /// 未スケジュールのワンショット要求を取り消します。
    pub fn cancel_pending_one_shot(&self) {
        let mut guard = self.inner.lock();
        guard.one_shot_pending = false;
    }

    /// 未スケジュールのワンショット要求が存在するかを返します。
    pub fn has_pending_one_shot(&self) -> bool {
        let guard = self.inner.lock();
        guard.one_shot_pending
    }

    /// 連続録画キューの先頭から FIFO 順で 1 フレームを取り出します。
    pub fn try_pop_frame(&self) -> Option<CapturedFrame> {
        let mut guard = self.inner.lock();
        guard.queue.pop_front()
    }

    /// 確定済みの最新ワンショット静止画を取り出します。
    pub fn try_take_one_shot(&self) -> Option<CapturedFrame> {
        let mut guard = self.inner.lock();
        guard.ready_one_shot.take()
    }

    /// 直近に提示されたフレームのメタデータを返します。
    pub fn last_presented_info(&self) -> Option<FrameCaptureInfo> {
        let guard = self.inner.lock();
        guard.last_info
    }

    /// 連続録画キューに現在待機中のフレーム数を返します。
    pub fn queued_frame_count(&self) -> usize {
        let guard = self.inner.lock();
        guard.queue.len()
    }

    /// 連続録画キュー内の待機フレームをすべて破棄します。
    pub fn clear_queued_frames(&self) {
        let mut guard = self.inner.lock();
        guard.queue.clear();
    }

    /// GPU 3 面リング満杯によりフレーム取得を見送った回数を加算します。
    pub fn record_gpu_busy_drop(&self) {
        let mut guard = self.inner.lock();
        guard.stats.dropped_gpu_busy_frames = guard.stats.dropped_gpu_busy_frames.saturating_add(1);
    }

    /// 現在のキャプチャ統計スナップショットを返します。
    pub fn stats(&self) -> CaptureStats {
        let guard = self.inner.lock();
        guard.stats
    }
}

impl FrameCaptureTap for FrameCaptureHub {
    fn on_frame_presented(
        &mut self,
        info: &FrameCaptureInfo,
        _cpu_bgra8_if_available: Option<&[u8]>,
    ) {
        let mut guard = self.inner.lock();
        guard.last_info = Some(*info);
        guard.stats.presented_frames = guard.stats.presented_frames.saturating_add(1);
    }

    fn wants_pixel_readback(&self) -> bool {
        let guard = self.inner.lock();
        guard.one_shot_pending || guard.continuous_enabled
    }

    fn pending_capture_trigger(&self) -> Option<CaptureTriggerKind> {
        let guard = self.inner.lock();
        if guard.one_shot_pending {
            Some(CaptureTriggerKind::OneShot)
        } else if guard.continuous_enabled {
            Some(CaptureTriggerKind::Continuous)
        } else {
            None
        }
    }

    fn on_readback_scheduled(&mut self, trigger: CaptureTriggerKind) {
        let mut guard = self.inner.lock();
        guard.stats.scheduled_readbacks = guard.stats.scheduled_readbacks.saturating_add(1);
        if trigger == CaptureTriggerKind::OneShot {
            guard.one_shot_pending = false;
        }
    }

    fn on_captured_frame(&mut self, frame: CapturedFrame) {
        let mut guard = self.inner.lock();
        match frame.trigger_kind() {
            CaptureTriggerKind::OneShot => {
                guard.stats.captured_one_shot_frames =
                    guard.stats.captured_one_shot_frames.saturating_add(1);
                if guard.continuous_enabled {
                    let drop_oldest = guard.drop_oldest_on_full;
                    let pushed_without_drop = guard.queue.push_back(frame.clone(), drop_oldest);
                    if pushed_without_drop {
                        guard.stats.captured_continuous_frames =
                            guard.stats.captured_continuous_frames.saturating_add(1);
                    } else {
                        guard.stats.dropped_queue_full_frames =
                            guard.stats.dropped_queue_full_frames.saturating_add(1);
                        if drop_oldest {
                            guard.stats.captured_continuous_frames =
                                guard.stats.captured_continuous_frames.saturating_add(1);
                        }
                    }
                }
                guard.ready_one_shot = Some(frame);
            }
            CaptureTriggerKind::Continuous => {
                let drop_oldest = guard.drop_oldest_on_full;
                let pushed_without_drop = guard.queue.push_back(frame, drop_oldest);
                if pushed_without_drop {
                    guard.stats.captured_continuous_frames =
                        guard.stats.captured_continuous_frames.saturating_add(1);
                } else {
                    guard.stats.dropped_queue_full_frames =
                        guard.stats.dropped_queue_full_frames.saturating_add(1);
                    if drop_oldest {
                        guard.stats.captured_continuous_frames =
                            guard.stats.captured_continuous_frames.saturating_add(1);
                    }
                }
            }
        }
    }

    fn on_gpu_busy_drop(&mut self) {
        self.record_gpu_busy_drop();
    }

    fn capture_hub_clone(&self) -> Option<FrameCaptureHub> {
        Some(self.clone())
    }
}
