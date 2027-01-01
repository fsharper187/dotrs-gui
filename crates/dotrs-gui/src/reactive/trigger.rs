//! イベント列挙型不要で非同期処理を直結する `Trigger`・`AsyncAction`・`BindableAction` です。

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;
use core::future::Future;
use core::pin::Pin;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use core::task::{Context, Poll, Waker};

use dotrs::System::Threading::Mutex;

use crate::reactive::signal::{SignalId, notify_reactive_dirty};

/// 2 つの `Trigger` を同時待機した際にどちらが先に発火したかを示します。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Select2Choice {
    First,
    Second,
}

impl Select2Choice {
    /// 第 1 トリガーが先に発火した場合に `true` を返します。
    pub const fn is_first(self) -> bool {
        matches!(self, Self::First)
    }

    /// 第 2 トリガーが先に発火した場合に `true` を返します。
    pub const fn is_second(self) -> bool {
        matches!(self, Self::Second)
    }
}

struct TriggerInner {
    id: SignalId,
    fire_count: AtomicU64,
    next_waiter_id: AtomicU64,
    waiters: Mutex<Vec<(u64, Waker)>>,
}

/// ボタン押下やショートカットを非同期タスクへ直結する軽量通知トリガーです。
pub struct Trigger {
    inner: Arc<TriggerInner>,
}

impl Clone for Trigger {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl Default for Trigger {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for Trigger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Trigger")
            .field("id", &self.inner.id)
            .field("fire_count", &self.fire_count())
            .finish()
    }
}

impl Trigger {
    /// 発火回数 `0` の新しい `Trigger` を生成します。
    pub fn new() -> Self {
        Self {
            inner: Arc::new(TriggerInner {
                id: SignalId::allocate(),
                fire_count: AtomicU64::new(0),
                next_waiter_id: AtomicU64::new(1),
                waiters: Mutex::new(Vec::new()),
            }),
        }
    }

    /// この `Trigger` の固定識別子を返します。
    pub fn id(&self) -> SignalId {
        self.inner.id
    }

    /// これまでの累計発火回数を返します。
    pub fn fire_count(&self) -> u64 {
        self.inner.fire_count.load(Ordering::Acquire)
    }

    /// トリガーを発火させ、ロック解放後に全待機ウェイター起床と Dirty 通知を行います。
    pub fn fire(&self) {
        let wakers = {
            let mut guard = self.inner.waiters.lock();
            self.inner.fire_count.fetch_add(1, Ordering::AcqRel);
            core::mem::take(&mut *guard)
        };
        for (_, waker) in wakers {
            waker.wake();
        }
        notify_reactive_dirty();
    }

    /// `last_seen` より発火が進んでいれば更新して `true` を返します。
    pub fn try_consume_since(&self, last_seen: &mut u64) -> bool {
        let current = self.fire_count();
        if current > *last_seen {
            *last_seen = current;
            true
        } else {
            false
        }
    }

    /// この呼び出し時点以降の次回発火を待機する `Future` を返します。
    pub fn wait_async(&self) -> TriggerWaitFuture {
        TriggerWaitFuture {
            trigger: self.clone(),
            observed_count: self.fire_count(),
            waiter_id: 0,
        }
    }

    /// 2 つの `Trigger` のうち先に発火した方を返す `Future` を生成します。
    pub fn select2_async(first: &Trigger, second: &Trigger) -> TriggerSelect2Future {
        TriggerSelect2Future {
            first: first.clone(),
            first_observed: first.fire_count(),
            first_waiter_id: 0,
            second: second.clone(),
            second_observed: second.fire_count(),
            second_waiter_id: 0,
        }
    }

    fn allocate_waiter_id(&self) -> u64 {
        let id = self.inner.next_waiter_id.fetch_add(1, Ordering::Relaxed);
        if id == 0 {
            self.inner.next_waiter_id.fetch_add(1, Ordering::Relaxed)
        } else {
            id
        }
    }

    /// ウェイターを登録・更新しつつロック下で Double-Check を行い、発火済みなら `true` を返します。
    fn register_or_check(&self, waiter_id: u64, observed_count: u64, waker: &Waker) -> bool {
        let mut guard = self.inner.waiters.lock();
        let mut found = false;
        for (entry_id, entry_waker) in guard.iter_mut() {
            if *entry_id == waiter_id {
                entry_waker.clone_from(waker);
                found = true;
                break;
            }
        }
        if !found {
            guard.push((waiter_id, waker.clone()));
        }
        if self.inner.fire_count.load(Ordering::Acquire) > observed_count {
            guard.retain(|(entry_id, _)| *entry_id != waiter_id);
            true
        } else {
            false
        }
    }

    fn remove_waiter(&self, waiter_id: u64) {
        if waiter_id == 0 {
            return;
        }
        let mut guard = self.inner.waiters.lock();
        guard.retain(|(entry_id, _)| *entry_id != waiter_id);
    }
}

/// 単一 `Trigger` の次回発火を Lost Wakeup なしで待機する `Future` です。
#[derive(Debug)]
pub struct TriggerWaitFuture {
    trigger: Trigger,
    observed_count: u64,
    waiter_id: u64,
}

impl Future for TriggerWaitFuture {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        if self.trigger.fire_count() > self.observed_count {
            self.trigger.remove_waiter(self.waiter_id);
            self.waiter_id = 0;
            return Poll::Ready(());
        }
        if self.waiter_id == 0 {
            self.waiter_id = self.trigger.allocate_waiter_id();
        }
        if self
            .trigger
            .register_or_check(self.waiter_id, self.observed_count, cx.waker())
        {
            self.waiter_id = 0;
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

impl Drop for TriggerWaitFuture {
    fn drop(&mut self) {
        self.trigger.remove_waiter(self.waiter_id);
        self.waiter_id = 0;
    }
}

/// 2 つの `Trigger` のいずれか先に発火した方を返す `Future` です。
#[derive(Debug)]
pub struct TriggerSelect2Future {
    first: Trigger,
    first_observed: u64,
    first_waiter_id: u64,
    second: Trigger,
    second_observed: u64,
    second_waiter_id: u64,
}

impl TriggerSelect2Future {
    fn cleanup_waiters(&mut self) {
        self.first.remove_waiter(self.first_waiter_id);
        self.first_waiter_id = 0;
        self.second.remove_waiter(self.second_waiter_id);
        self.second_waiter_id = 0;
    }
}

impl Future for TriggerSelect2Future {
    type Output = Select2Choice;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        if self.first.fire_count() > self.first_observed {
            self.cleanup_waiters();
            return Poll::Ready(Select2Choice::First);
        }
        if self.second.fire_count() > self.second_observed {
            self.cleanup_waiters();
            return Poll::Ready(Select2Choice::Second);
        }
        if self.first_waiter_id == 0 {
            self.first_waiter_id = self.first.allocate_waiter_id();
        }
        if self
            .first
            .register_or_check(self.first_waiter_id, self.first_observed, cx.waker())
        {
            self.first_waiter_id = 0;
            self.cleanup_waiters();
            return Poll::Ready(Select2Choice::First);
        }
        if self.second_waiter_id == 0 {
            self.second_waiter_id = self.second.allocate_waiter_id();
        }
        if self
            .second
            .register_or_check(self.second_waiter_id, self.second_observed, cx.waker())
        {
            self.second_waiter_id = 0;
            self.cleanup_waiters();
            return Poll::Ready(Select2Choice::Second);
        }
        if self.first.fire_count() > self.first_observed {
            self.cleanup_waiters();
            return Poll::Ready(Select2Choice::First);
        }
        Poll::Pending
    }
}

impl Drop for TriggerSelect2Future {
    fn drop(&mut self) {
        self.cleanup_waiters();
    }
}

struct AsyncActionState {
    pending_fire: bool,
    is_running: bool,
}

struct AsyncActionInner {
    id: SignalId,
    generation: AtomicU64,
    running_flag: AtomicBool,
    state: Mutex<AsyncActionState>,
}

/// 実行中フラグを備え、非同期処理中の二重押しを自動抑止するアクション状態です。
pub struct AsyncAction {
    inner: Arc<AsyncActionInner>,
}

impl Clone for AsyncAction {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl Default for AsyncAction {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for AsyncAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = f.debug_struct("AsyncAction");
        s.field("id", &self.inner.id);
        s.field("generation", &self.generation());
        s.field("is_running", &self.is_running());
        match self.inner.state.try_lock() {
            Some(guard) => s.field("pending_fire", &guard.pending_fire),
            None => s.field("pending_fire", &format_args!("<locked>")),
        };
        s.finish()
    }
}

impl AsyncAction {
    /// 待機状態（初期世代 `1`）の新しい `AsyncAction` を生成します。
    pub fn new() -> Self {
        Self {
            inner: Arc::new(AsyncActionInner {
                id: SignalId::allocate(),
                generation: AtomicU64::new(1),
                running_flag: AtomicBool::new(false),
                state: Mutex::new(AsyncActionState {
                    pending_fire: false,
                    is_running: false,
                }),
            }),
        }
    }

    /// この `AsyncAction` の固定識別子を返します。
    pub fn id(&self) -> SignalId {
        self.inner.id
    }

    /// 現在の世代番号を返します。
    pub fn generation(&self) -> u64 {
        self.inner.generation.load(Ordering::Acquire)
    }

    /// 現在非同期処理が実行中かどうかをロックフリーで返します。
    pub fn is_running(&self) -> bool {
        self.inner.running_flag.load(Ordering::Acquire)
    }

    /// 起動待ちの発火要求があるかどうかを返します。
    pub fn has_pending(&self) -> bool {
        let guard = self.inner.state.lock();
        guard.pending_fire
    }

    /// 実行中・起動待ちでなければ発火要求を記録し、ロック解放後に Dirty 通知を行います。
    pub fn trigger(&self) -> bool {
        let accepted = {
            let mut guard = self.inner.state.lock();
            if guard.is_running || guard.pending_fire {
                false
            } else {
                guard.pending_fire = true;
                self.inner.generation.fetch_add(1, Ordering::AcqRel);
                true
            }
        };
        if accepted {
            notify_reactive_dirty();
        }
        accepted
    }

    /// 起動待ち要求があり未実行の場合のみ実行権を取得し、RAII ガードを返します。
    pub fn try_begin_execution(&self) -> Option<AsyncActionGuard> {
        let acquired = {
            let mut guard = self.inner.state.lock();
            if guard.pending_fire && !guard.is_running {
                guard.pending_fire = false;
                guard.is_running = true;
                self.inner.running_flag.store(true, Ordering::Release);
                self.inner.generation.fetch_add(1, Ordering::AcqRel);
                true
            } else {
                false
            }
        };
        if acquired {
            notify_reactive_dirty();
            Some(AsyncActionGuard {
                inner: Arc::clone(&self.inner),
            })
        } else {
            None
        }
    }
}

/// `AsyncAction` 実行中に保持される RAII ガードです（破棄時に実行中フラグを解除します）。
pub struct AsyncActionGuard {
    inner: Arc<AsyncActionInner>,
}

impl fmt::Debug for AsyncActionGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AsyncActionGuard")
            .field("id", &self.inner.id)
            .finish()
    }
}

impl Drop for AsyncActionGuard {
    fn drop(&mut self) {
        {
            let mut guard = self.inner.state.lock();
            guard.is_running = false;
            self.inner.running_flag.store(false, Ordering::Release);
            self.inner.generation.fetch_add(1, Ordering::AcqRel);
        }
        notify_reactive_dirty();
    }
}

/// `BindableAction` から取得される実行許可トークンです。
#[derive(Debug)]
pub struct BindablePermit {
    _guard: Option<AsyncActionGuard>,
}

/// `Trigger` と `AsyncAction` を `bind_async` 向けに統一的に扱うトレイトです。
pub trait BindableAction: Clone + Send + Sync + 'static {
    /// バインド先コントロールを識別する `SignalId` を返します。
    fn action_signal_id(&self) -> SignalId;

    /// 発火済みであれば実行許可トークンを取得します。
    fn try_acquire_bind_permit(&self, last_seen: &mut u64) -> Option<BindablePermit>;
}

impl BindableAction for Trigger {
    fn action_signal_id(&self) -> SignalId {
        self.id()
    }

    fn try_acquire_bind_permit(&self, last_seen: &mut u64) -> Option<BindablePermit> {
        if self.try_consume_since(last_seen) {
            Some(BindablePermit { _guard: None })
        } else {
            None
        }
    }
}

impl BindableAction for AsyncAction {
    fn action_signal_id(&self) -> SignalId {
        self.id()
    }

    fn try_acquire_bind_permit(&self, last_seen: &mut u64) -> Option<BindablePermit> {
        let guard = self.try_begin_execution()?;
        *last_seen = self.generation();
        Some(BindablePermit {
            _guard: Some(guard),
        })
    }
}
