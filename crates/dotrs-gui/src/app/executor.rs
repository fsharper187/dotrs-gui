//! 100% Safe Rust `Waker` を備えたハイブリッド／単一スレッド協調縮退非同期ランナーです。

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::task::Wake;
use alloc::vec::Vec;
use core::future::Future;
use core::pin::Pin;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use core::task::{Context, Poll, Waker};
use core::time::Duration;

use dotrs::System::Threading::{Condvar, Mutex, Task};

use crate::app::frame_tap::AsyncExecutionPolicy;
use crate::error::GuiResult;
use crate::reactive::ReactiveWakeListener;

/// 1 ティック内で協調ポーリングを回す最大ラウンド数です。
const MAX_COOP_ROUNDS: usize = 32;
/// OS ワーカーステップ完了を待機する上限時間（マイクロ秒）です。
const WORKER_WAIT_MICROS: u64 = 2_000;

/// アプリケーション層が実行する型消去済み非同期タスク型です。
pub(crate) type BoxedAppFuture = Pin<Box<dyn Future<Output = GuiResult<()>> + Send + 'static>>;

/// リアクティブ状態変化およびタスク起床をランタイムループへ伝える共有フラグです。
pub(crate) struct RuntimeWakeFlag {
    dirty: AtomicBool,
}

impl RuntimeWakeFlag {
    pub(crate) const fn new() -> Self {
        Self {
            dirty: AtomicBool::new(false),
        }
    }

    pub(crate) fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::Release);
    }

    pub(crate) fn take_dirty(&self) -> bool {
        self.dirty.swap(false, Ordering::AcqRel)
    }

    pub(crate) fn is_dirty(&self) -> bool {
        self.dirty.load(Ordering::Acquire)
    }
}

impl ReactiveWakeListener for RuntimeWakeFlag {
    fn on_reactive_dirty(&self) {
        self.mark_dirty();
    }
}

/// 次フレーム境界まで協調タスクを一時停止させる `Future` です。
#[derive(Clone, Copy, Debug, Default)]
pub struct YieldNowFuture {
    yielded: bool,
}

impl Future for YieldNowFuture {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        if self.yielded {
            Poll::Ready(())
        } else {
            self.yielded = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }
}

/// 次フレーム境界まで実行権を譲る補助関数です。
pub fn yield_now_async() -> YieldNowFuture {
    YieldNowFuture { yielded: false }
}

/// 単一スレッド協調タスクの起床状態です。
struct CoopTaskWake {
    ready: AtomicBool,
    polling_now: AtomicBool,
    yielded_for_next_frame: AtomicBool,
    runtime_wake: Arc<RuntimeWakeFlag>,
}

impl CoopTaskWake {
    fn new(runtime_wake: Arc<RuntimeWakeFlag>, initial_ready: bool, initial_yielded: bool) -> Self {
        Self {
            ready: AtomicBool::new(initial_ready),
            polling_now: AtomicBool::new(false),
            yielded_for_next_frame: AtomicBool::new(initial_yielded),
            runtime_wake,
        }
    }
}

impl Wake for CoopTaskWake {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        if self.polling_now.load(Ordering::Acquire) {
            self.yielded_for_next_frame.store(true, Ordering::Release);
        } else {
            self.ready.store(true, Ordering::Release);
        }
        self.runtime_wake.mark_dirty();
    }
}

struct CoopTaskSlot {
    fut: BoxedAppFuture,
    wake: Arc<CoopTaskWake>,
}

/// OS ワーカーステップ群が共有する完了通知・結果キューです。
struct WorkerShared {
    in_flight_polls: AtomicUsize,
    cond_mutex: Mutex<()>,
    condvar: Condvar,
    results: Mutex<VecDeque<GuiResult<()>>>,
    runtime_wake: Arc<RuntimeWakeFlag>,
}

impl WorkerShared {
    fn new(runtime_wake: Arc<RuntimeWakeFlag>) -> Self {
        Self {
            in_flight_polls: AtomicUsize::new(0),
            cond_mutex: Mutex::new(()),
            condvar: Condvar::new(),
            results: Mutex::new(VecDeque::new()),
            runtime_wake,
        }
    }
}

/// OS ワーカープール上で 1 ステップずつ安全に駆動されるタスク本体です。
struct WorkerTask {
    fut: Mutex<Option<BoxedAppFuture>>,
    ready: AtomicBool,
    polling_now: AtomicBool,
    yielded_for_next_frame: AtomicBool,
    scheduled: AtomicBool,
    done: AtomicBool,
    shared: Arc<WorkerShared>,
}

impl WorkerTask {
    fn new(fut: BoxedAppFuture, shared: Arc<WorkerShared>) -> Self {
        Self {
            fut: Mutex::new(Some(fut)),
            ready: AtomicBool::new(true),
            polling_now: AtomicBool::new(false),
            yielded_for_next_frame: AtomicBool::new(false),
            scheduled: AtomicBool::new(false),
            done: AtomicBool::new(false),
            shared,
        }
    }
}

impl Wake for WorkerTask {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        if self.done.load(Ordering::Acquire) {
            return;
        }
        if self.polling_now.load(Ordering::Acquire) {
            self.yielded_for_next_frame.store(true, Ordering::Release);
            self.shared.runtime_wake.mark_dirty();
            return;
        }
        self.ready.store(true, Ordering::Release);
        self.shared.runtime_wake.mark_dirty();
        let _ = schedule_worker_if_idle(self);
    }
}

fn schedule_worker_if_idle(task: &Arc<WorkerTask>) -> bool {
    if task.done.load(Ordering::Acquire) || task.scheduled.swap(true, Ordering::AcqRel) {
        return true;
    }
    task.shared.in_flight_polls.fetch_add(1, Ordering::AcqRel);
    let job_task = Arc::clone(task);
    if Task::try_run(move || run_worker_step(job_task)).is_some() {
        return true;
    }
    task.scheduled.store(false, Ordering::Release);
    task.shared.in_flight_polls.fetch_sub(1, Ordering::AcqRel);
    let _guard = task.shared.cond_mutex.lock();
    task.shared.condvar.notify_all();
    false
}

fn run_worker_step(task: Arc<WorkerTask>) {
    let mut should_notify = false;
    loop {
        if task.done.load(Ordering::Acquire) || !task.ready.swap(false, Ordering::AcqRel) {
            break;
        }
        let Some(mut fut) = task.fut.lock().take() else {
            break;
        };
        let waker = Waker::from(Arc::clone(&task));
        let mut cx = Context::from_waker(&waker);
        task.polling_now.store(true, Ordering::Release);
        let poll_res = fut.as_mut().poll(&mut cx);
        task.polling_now.store(false, Ordering::Release);
        match poll_res {
            Poll::Ready(res) => {
                task.done.store(true, Ordering::Release);
                // Permit / AsyncActionGuard 解放後に完了結果通知を行う。
                drop(fut);
                task.shared.results.lock().push_back(res);
                task.shared.runtime_wake.mark_dirty();
                should_notify = true;
                break;
            }
            Poll::Pending => {
                *task.fut.lock() = Some(fut);
                if !task.ready.load(Ordering::Acquire) {
                    break;
                }
            }
        }
    }

    task.scheduled.store(false, Ordering::Release);
    if !task.done.load(Ordering::Acquire)
        && task.ready.load(Ordering::Acquire)
        && !task.scheduled.swap(true, Ordering::AcqRel)
    {
        let next = Arc::clone(&task);
        if Task::try_run(move || run_worker_step(next)).is_some() {
            let _guard = task.shared.cond_mutex.lock();
            task.shared.condvar.notify_all();
            return;
        }
        task.scheduled.store(false, Ordering::Release);
    }

    task.shared.in_flight_polls.fetch_sub(1, Ordering::AcqRel);
    if should_notify {
        task.shared.runtime_wake.mark_dirty();
    }
    let _guard = task.shared.cond_mutex.lock();
    task.shared.condvar.notify_all();
}

/// マルチスレッド並列実行と単一スレッド協調縮退を透過的に切り替えるランナーです。
pub(crate) struct AppAsyncExecutor {
    policy: AsyncExecutionPolicy,
    runtime_wake: Arc<RuntimeWakeFlag>,
    shared: Arc<WorkerShared>,
    coop_tasks: Vec<CoopTaskSlot>,
    worker_tasks: Vec<Arc<WorkerTask>>,
}

impl AppAsyncExecutor {
    pub(crate) fn new(policy: AsyncExecutionPolicy, runtime_wake: Arc<RuntimeWakeFlag>) -> Self {
        let shared = Arc::new(WorkerShared::new(Arc::clone(&runtime_wake)));
        Self {
            policy,
            runtime_wake,
            shared,
            coop_tasks: Vec::new(),
            worker_tasks: Vec::new(),
        }
    }

    /// 新しい非同期タスクを投入し、スレッド非対応環境では協調キューへ自動縮退します。
    pub(crate) fn spawn(&mut self, fut: BoxedAppFuture) {
        if self.policy == AsyncExecutionPolicy::SingleThreadCooperative {
            self.push_coop(fut, true, false);
            return;
        }
        let worker = Arc::new(WorkerTask::new(fut, Arc::clone(&self.shared)));
        if schedule_worker_if_idle(&worker) {
            self.worker_tasks.push(worker);
            return;
        }
        // ベアメタル等で `Task::try_run` が `None` を返しても `WorkerTask` から回収可能。
        if let Some(recovered) = worker.fut.lock().take() {
            let ready = worker.ready.load(Ordering::Acquire);
            let yielded = worker.yielded_for_next_frame.load(Ordering::Acquire);
            self.push_coop(recovered, ready, yielded);
        }
    }

    /// フレーム境界で自己イールド保留中のタスクを起床させ、次ステップを実行可能にします。
    pub(crate) fn promote_yielded_tasks(&mut self) {
        for slot in &self.coop_tasks {
            if slot
                .wake
                .yielded_for_next_frame
                .swap(false, Ordering::AcqRel)
            {
                slot.wake.ready.store(true, Ordering::Release);
            }
        }
        let mut idx = 0usize;
        while idx < self.worker_tasks.len() {
            let Some(task) = self.worker_tasks.get(idx).cloned() else {
                break;
            };
            if !task.done.load(Ordering::Acquire)
                && task.yielded_for_next_frame.swap(false, Ordering::AcqRel)
            {
                task.ready.store(true, Ordering::Release);
                if !schedule_worker_if_idle(&task)
                    && !task.scheduled.load(Ordering::Acquire)
                    && let Some(recovered) = task.fut.lock().take()
                {
                    let _ = self.worker_tasks.swap_remove(idx);
                    self.push_coop(recovered, true, false);
                    continue;
                }
            }
            idx = idx.saturating_add(1);
        }
    }

    /// ワーカー結果回収と協調タスクのポーリングを行い、進行した回数を返します。
    pub(crate) fn try_pump(&mut self) -> GuiResult<usize> {
        self.wait_workers_briefly();
        let mut progressed = self.drain_worker_results()?;
        self.reap_and_recover_workers();
        progressed = progressed.saturating_add(self.pump_coop_tasks()?);
        Ok(progressed)
    }

    pub(crate) fn active_worker_count(&self) -> usize {
        self.shared.in_flight_polls.load(Ordering::Acquire)
    }

    pub(crate) fn has_pending_wake_tasks(&self) -> bool {
        self.coop_tasks.iter().any(|s| {
            s.wake.ready.load(Ordering::Acquire)
                || s.wake.yielded_for_next_frame.load(Ordering::Acquire)
        }) || self.worker_tasks.iter().any(|t| {
            !t.done.load(Ordering::Acquire)
                && (t.ready.load(Ordering::Acquire)
                    || t.yielded_for_next_frame.load(Ordering::Acquire))
        })
    }

    fn push_coop(&mut self, fut: BoxedAppFuture, initial_ready: bool, initial_yielded: bool) {
        let wake = Arc::new(CoopTaskWake::new(
            Arc::clone(&self.runtime_wake),
            initial_ready,
            initial_yielded,
        ));
        self.coop_tasks.push(CoopTaskSlot { fut, wake });
    }

    fn wait_workers_briefly(&self) {
        if self.shared.in_flight_polls.load(Ordering::Acquire) == 0 {
            return;
        }
        let deadline = dotrs::runtime::now_micros().saturating_add(WORKER_WAIT_MICROS);
        let mut guard = self.shared.cond_mutex.lock();
        while self.shared.in_flight_polls.load(Ordering::Acquire) > 0 {
            let now = dotrs::runtime::now_micros();
            if now >= deadline {
                break;
            }
            let (next_guard, res) = self
                .shared
                .condvar
                .wait_timeout(guard, Duration::from_micros(deadline.saturating_sub(now)));
            guard = next_guard;
            if res.timed_out() {
                break;
            }
        }
    }

    fn drain_worker_results(&mut self) -> GuiResult<usize> {
        let drained: Vec<GuiResult<()>> = self.shared.results.lock().drain(..).collect();
        let count = drained.len();
        for res in drained {
            res?;
        }
        Ok(count)
    }

    fn reap_and_recover_workers(&mut self) {
        let mut idx = 0usize;
        while idx < self.worker_tasks.len() {
            let Some(task) = self.worker_tasks.get(idx).cloned() else {
                break;
            };
            let done = task.done.load(Ordering::Acquire);
            let scheduled = task.scheduled.load(Ordering::Acquire);
            if done && !scheduled {
                let _ = self.worker_tasks.swap_remove(idx);
                continue;
            }
            if !done
                && !scheduled
                && task.ready.load(Ordering::Acquire)
                && !schedule_worker_if_idle(&task)
                && !task.scheduled.load(Ordering::Acquire)
                && let Some(recovered) = task.fut.lock().take()
            {
                let yielded = task.yielded_for_next_frame.load(Ordering::Acquire);
                let _ = self.worker_tasks.swap_remove(idx);
                self.push_coop(recovered, true, yielded);
                continue;
            }
            idx = idx.saturating_add(1);
        }
    }

    fn pump_coop_tasks(&mut self) -> GuiResult<usize> {
        let mut total = 0usize;
        for _round in 0..MAX_COOP_ROUNDS {
            let mut polled = 0usize;
            let mut idx = 0usize;
            while idx < self.coop_tasks.len() {
                let ready = match self.coop_tasks.get(idx) {
                    Some(slot) => slot.wake.ready.swap(false, Ordering::AcqRel),
                    None => break,
                };
                if !ready {
                    idx = idx.saturating_add(1);
                    continue;
                }
                let res = match self.coop_tasks.get_mut(idx) {
                    Some(slot) => {
                        let waker = Waker::from(Arc::clone(&slot.wake));
                        let mut cx = Context::from_waker(&waker);
                        slot.wake.polling_now.store(true, Ordering::Release);
                        let out = slot.fut.as_mut().poll(&mut cx);
                        slot.wake.polling_now.store(false, Ordering::Release);
                        out
                    }
                    None => break,
                };
                polled = polled.saturating_add(1);
                total = total.saturating_add(1);
                match res {
                    Poll::Ready(Ok(())) => {
                        let _ = self.coop_tasks.remove(idx);
                    }
                    Poll::Ready(Err(err)) => {
                        let _ = self.coop_tasks.remove(idx);
                        return Err(err);
                    }
                    Poll::Pending => idx = idx.saturating_add(1),
                }
            }
            if polled == 0 {
                break;
            }
        }
        Ok(total)
    }
}
