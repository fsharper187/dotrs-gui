//! リアクティブ値コンテナ `Signal<T>`、固定識別子 `SignalId`、および起床通知レジストリです。

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use dotrs::System::Threading::Mutex;

/// 次に採番する `SignalId` のカウンタ（`0` は未割当予約値）。
static NEXT_SIGNAL_ID: AtomicU64 = AtomicU64::new(1);
/// 次に採番する `WakeRegistrationId` のカウンタ（`0` は未割当予約値）。
static NEXT_WAKE_ID: AtomicU64 = AtomicU64::new(1);
/// リアクティブ状態の変更ごとに単調増加するグローバル Dirty エポック。
static GLOBAL_DIRTY_EPOCH: AtomicU64 = AtomicU64::new(1);
/// 登録済み起床リスナー数のロックフリー参照用カウンタ。
static WAKE_LISTENER_COUNT: AtomicUsize = AtomicUsize::new(0);
/// 登録済み起床リスナー一覧。
static WAKE_REGISTRY: Mutex<Vec<(WakeRegistrationId, Arc<dyn ReactiveWakeListener>)>> =
    Mutex::new(Vec::new());

/// ツリー位置に依存しない 64-bit 恒久識別子です。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SignalId(u64);

impl SignalId {
    /// `1` 以上の単調増加する新しい識別子を採番します。
    pub fn allocate() -> Self {
        let id = NEXT_SIGNAL_ID.fetch_add(1, Ordering::Relaxed);
        if id == 0 {
            Self(NEXT_SIGNAL_ID.fetch_add(1, Ordering::Relaxed))
        } else {
            Self(id)
        }
    }

    /// 内部の 64-bit 生識別値を返します。
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// リアクティブ状態の変更通知を受け取る起床リスナーです。
pub trait ReactiveWakeListener: Send + Sync {
    /// リアクティブ状態が更新された際にロック解放後の文脈で呼び出されます。
    fn on_reactive_dirty(&self);
}

/// `register_wake_listener` が返す登録解除用識別子です。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WakeRegistrationId(u64);

/// 現在のグローバル Dirty エポック値を返します。
pub fn reactive_dirty_epoch() -> u64 {
    GLOBAL_DIRTY_EPOCH.load(Ordering::Acquire)
}

/// グローバル起床リスナーを登録し、解除用の `WakeRegistrationId` を返します。
pub fn register_wake_listener(listener: Arc<dyn ReactiveWakeListener>) -> WakeRegistrationId {
    let raw = NEXT_WAKE_ID.fetch_add(1, Ordering::Relaxed);
    let id = if raw == 0 {
        WakeRegistrationId(NEXT_WAKE_ID.fetch_add(1, Ordering::Relaxed))
    } else {
        WakeRegistrationId(raw)
    };
    let mut guard = WAKE_REGISTRY.lock();
    guard.push((id, listener));
    WAKE_LISTENER_COUNT.store(guard.len(), Ordering::Release);
    id
}

/// 指定した `WakeRegistrationId` の起床リスナーを登録解除します。
pub fn unregister_wake_listener(id: WakeRegistrationId) {
    let mut guard = WAKE_REGISTRY.lock();
    guard.retain(|(entry_id, _)| *entry_id != id);
    WAKE_LISTENER_COUNT.store(guard.len(), Ordering::Release);
}

/// グローバル Dirty エポックを進め、ロック解放後に登録済みリスナーへ通知します。
pub(crate) fn notify_reactive_dirty() {
    GLOBAL_DIRTY_EPOCH.fetch_add(1, Ordering::AcqRel);
    if WAKE_LISTENER_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let listeners: Vec<Arc<dyn ReactiveWakeListener>> = {
        let guard = WAKE_REGISTRY.lock();
        guard
            .iter()
            .map(|(_, listener)| Arc::clone(listener))
            .collect()
    };
    for listener in listeners {
        listener.on_reactive_dirty();
    }
}

struct SignalInner<T> {
    id: SignalId,
    generation: AtomicU64,
    value: Mutex<T>,
}

/// スレッド安全に値を共有し、変更時のみ Dirty 通知を行うリアクティブ値コンテナです。
pub struct Signal<T> {
    inner: Arc<SignalInner<T>>,
}

impl<T> Clone for Signal<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T: Default> Default for Signal<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T: fmt::Debug> fmt::Debug for Signal<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = f.debug_struct("Signal");
        s.field("id", &self.inner.id);
        s.field("generation", &self.generation());
        match self.inner.value.try_lock() {
            Some(guard) => s.field("value", &*guard),
            None => s.field("value", &format_args!("<locked>")),
        };
        s.finish()
    }
}

impl<T> Signal<T> {
    /// 指定された初期値（初期世代 `1`）で `Signal` を生成します。
    pub fn new(initial: T) -> Self {
        Self {
            inner: Arc::new(SignalInner {
                id: SignalId::allocate(),
                generation: AtomicU64::new(1),
                value: Mutex::new(initial),
            }),
        }
    }

    /// この `Signal` の固定識別子を返します。
    pub fn id(&self) -> SignalId {
        self.inner.id
    }

    /// 現在の世代番号を返します。
    pub fn generation(&self) -> u64 {
        self.inner.generation.load(Ordering::Acquire)
    }

    /// 内部値を複製して返します。
    pub fn get(&self) -> T
    where
        T: Clone,
    {
        let guard = self.inner.value.lock();
        guard.clone()
    }

    /// ロック下で内部値への共有参照を受け取るクロージャを実行します。
    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        let guard = self.inner.value.lock();
        f(&*guard)
    }

    /// 内部値を置換し、世代番号を更新した上でロック解放後に Dirty 通知を行います。
    pub fn set(&self, value: T) {
        {
            let mut guard = self.inner.value.lock();
            *guard = value;
            self.inner.generation.fetch_add(1, Ordering::AcqRel);
        }
        notify_reactive_dirty();
    }

    /// 既存値と異なる場合のみ置換・世代更新・Dirty 通知を行います。
    pub fn set_if_changed(&self, value: T) -> bool
    where
        T: PartialEq,
    {
        let changed = {
            let mut guard = self.inner.value.lock();
            if *guard == value {
                false
            } else {
                *guard = value;
                self.inner.generation.fetch_add(1, Ordering::AcqRel);
                true
            }
        };
        if changed {
            notify_reactive_dirty();
        }
        changed
    }

    /// 内部値を可変参照で更新し、世代番号を更新した上でロック解放後に Dirty 通知を行います。
    pub fn update(&self, f: impl FnOnce(&mut T)) {
        {
            let mut guard = self.inner.value.lock();
            f(&mut *guard);
            self.inner.generation.fetch_add(1, Ordering::AcqRel);
        }
        notify_reactive_dirty();
    }

    /// クロージャが `true` を返した場合のみ世代番号を更新し、ロック解放後に Dirty 通知を行います。
    pub fn try_update_if(&self, f: impl FnOnce(&mut T) -> bool) -> bool {
        let changed = {
            let mut guard = self.inner.value.lock();
            if f(&mut *guard) {
                self.inner.generation.fetch_add(1, Ordering::AcqRel);
                true
            } else {
                false
            }
        };
        if changed {
            notify_reactive_dirty();
        }
        changed
    }

    /// 内部通知を伴わず自身の世代番号のみを進めます（委譲更新向け）。
    pub(crate) fn bump_generation(&self) {
        self.inner.generation.fetch_add(1, Ordering::AcqRel);
    }
}

impl Signal<bool> {
    /// 真偽値を反転して新値を返し、世代番号更新とロック解放後の Dirty 通知を行います。
    pub fn toggle(&self) -> bool {
        let next = {
            let mut guard = self.inner.value.lock();
            let value = !*guard;
            *guard = value;
            self.inner.generation.fetch_add(1, Ordering::AcqRel);
            value
        };
        notify_reactive_dirty();
        next
    }
}
