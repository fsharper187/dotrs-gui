//! `v0.3.0` リアクティブ状態プリミティブ単体・境界テスト群です。

use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::future::Future;
use core::pin::Pin;
use core::sync::atomic::{AtomicUsize, Ordering};
use core::task::{Context, Poll, Waker};

use dotrs_gui::{
    AsyncAction, ReactiveWakeListener, Select2Choice, Signal, SignalId, StreamSignal,
    StreamSyncView, TextColorSpan, TextDoc, TextSelection, Trigger, reactive_dirty_epoch,
    register_wake_listener, unregister_wake_listener,
};
use dotrs_gui_pal::DirtyRectPx;

use crate::{TestCase, TestResult, ensure, ensure_eq};

pub const CASES: &[TestCase] = &[
    (
        "v03_signal_generation_and_wake_listener",
        v03_signal_generation_and_wake_listener,
    ),
    (
        "v03_trigger_wait_and_select2_async",
        v03_trigger_wait_and_select2_async,
    ),
    (
        "v03_async_action_double_press_guard",
        v03_async_action_double_press_guard,
    ),
    (
        "v03_stream_signal_full_and_partial_sync",
        v03_stream_signal_full_and_partial_sync,
    ),
    (
        "v03_text_doc_utf8_undo_redo_and_quota",
        v03_text_doc_utf8_undo_redo_and_quota,
    ),
    (
        "v03_text_doc_color_spans_and_signal_delegation",
        v03_text_doc_color_spans_and_signal_delegation,
    ),
];

struct NonCloneBox {
    value: i32,
}

struct CountingListener {
    hits: AtomicUsize,
}

impl CountingListener {
    const fn create() -> Self {
        Self {
            hits: AtomicUsize::new(0),
        }
    }

    fn count(&self) -> usize {
        self.hits.load(Ordering::Acquire)
    }
}

impl ReactiveWakeListener for CountingListener {
    fn on_reactive_dirty(&self) {
        self.hits.fetch_add(1, Ordering::AcqRel);
    }
}

fn build_counting_waker(counter: &Arc<AtomicUsize>) -> Waker {
    struct ArcWakeCounter(Arc<AtomicUsize>);
    impl alloc::task::Wake for ArcWakeCounter {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::AcqRel);
        }
        fn wake_by_ref(self: &Arc<Self>) {
            self.0.fetch_add(1, Ordering::AcqRel);
        }
    }
    Waker::from(Arc::new(ArcWakeCounter(Arc::clone(counter))))
}

fn poll_once<F: Future + Unpin>(fut: &mut F, waker: &Waker) -> Poll<F::Output> {
    let mut cx = Context::from_waker(waker);
    Pin::new(fut).poll(&mut cx)
}

fn v03_signal_generation_and_wake_listener() -> TestResult {
    let id1 = SignalId::allocate();
    let id2 = SignalId::allocate();
    let id3 = SignalId::allocate();
    ensure(id1.raw() > 0, "SignalId は 1 以上期待")?;
    ensure(id1 < id2 && id2 < id3, "SignalId が単調増加していません")?;

    let non_clone = Signal::new(NonCloneBox { value: 10 });
    let cloned_handle = non_clone.clone();
    cloned_handle.update(|b| b.value = b.value.saturating_add(32));
    ensure_eq(
        non_clone.with(|b| b.value),
        42,
        "非 Clone 構造体のハンドル共有更新に失敗",
    )?;
    ensure_eq(non_clone.generation(), 2, "update 後の世代は 2 期待")?;

    let sig = Signal::new(100i32);
    let listener = Arc::new(CountingListener::create());
    let reg_id = register_wake_listener(Arc::clone(&listener) as Arc<dyn ReactiveWakeListener>);

    let gen_before = sig.generation();
    let epoch_before = reactive_dirty_epoch();
    let hits_before = listener.count();

    let changed_same = sig.set_if_changed(100);
    ensure(!changed_same, "同値 set_if_changed は false 期待")?;
    ensure_eq(sig.generation(), gen_before, "同値更新で世代が変化")?;
    ensure_eq(
        reactive_dirty_epoch(),
        epoch_before,
        "同値更新でグローバル Dirty エポックが変化",
    )?;
    ensure_eq(listener.count(), hits_before, "同値更新で起床通知が発火")?;

    let changed_diff = sig.set_if_changed(200);
    ensure(changed_diff, "異値 set_if_changed は true 期待")?;
    ensure_eq(
        sig.generation(),
        gen_before.saturating_add(1),
        "異値更新で世代が +1 されません",
    )?;
    ensure(
        reactive_dirty_epoch() > epoch_before,
        "異値更新でグローバル Dirty エポックが進みません",
    )?;
    ensure(
        listener.count() > hits_before,
        "異値更新で起床リスナーが呼ばれません",
    )?;

    unregister_wake_listener(reg_id);
    let hits_after_unreg = listener.count();
    sig.set(300);
    ensure_eq(
        listener.count(),
        hits_after_unreg,
        "登録解除後に起床リスナーが呼ばれました",
    )
}

fn v03_trigger_wait_and_select2_async() -> TestResult {
    let trig = Trigger::new();
    trig.fire();
    trig.fire();
    ensure_eq(trig.fire_count(), 2, "事前発火カウント不一致")?;

    let wakes = Arc::new(AtomicUsize::new(0));
    let waker = build_counting_waker(&wakes);
    let mut wait_fut = trig.wait_async();
    ensure(
        poll_once(&mut wait_fut, &waker).is_pending(),
        "生成前の過去発火で wait_async が即完了しました",
    )?;

    trig.fire();
    ensure(
        wakes.load(Ordering::Acquire) >= 1,
        "fire 後にウェイター起床が発生しません",
    )?;
    ensure(
        poll_once(&mut wait_fut, &waker).is_ready(),
        "fire 後の wait_async が Ready になりません",
    )?;

    let yes = Trigger::new();
    let no = Trigger::new();
    let mut sel_first = Trigger::select2_async(&yes, &no);
    ensure(
        poll_once(&mut sel_first, &waker).is_pending(),
        "未発火 select2_async が即完了しました",
    )?;
    yes.fire();
    ensure_eq(
        poll_once(&mut sel_first, &waker),
        Poll::Ready(Select2Choice::First),
        "select2_async の First 勝利不一致",
    )?;

    let mut sel_second = Trigger::select2_async(&yes, &no);
    ensure(
        poll_once(&mut sel_second, &waker).is_pending(),
        "2 回目未発火 select2_async が即完了しました",
    )?;
    no.fire();
    ensure_eq(
        poll_once(&mut sel_second, &waker),
        Poll::Ready(Select2Choice::Second),
        "select2_async の Second 勝利不一致",
    )?;

    // 途中 Drop 後の連続発火でウェイター漏れや異常が起きないことを確認
    let drop_wakes = Arc::new(AtomicUsize::new(0));
    let drop_waker = build_counting_waker(&drop_wakes);
    {
        let mut abandoned = Trigger::select2_async(&yes, &no);
        ensure(
            poll_once(&mut abandoned, &drop_waker).is_pending(),
            "破棄前 select2_async が Pending ではありません",
        )?;
    }
    let before_drop_fire = drop_wakes.load(Ordering::Acquire);
    yes.fire();
    no.fire();
    ensure_eq(
        drop_wakes.load(Ordering::Acquire),
        before_drop_fire,
        "Drop 済み Future のウェイターが残留しています",
    )
}

fn v03_async_action_double_press_guard() -> TestResult {
    let action = AsyncAction::new();
    ensure(!action.is_running(), "初期状態は非実行中期待")?;
    ensure(!action.has_pending(), "初期状態は起動待ちなし期待")?;
    ensure(
        action.try_begin_execution().is_none(),
        "未発火で実行権取得不可",
    )?;

    ensure(action.trigger(), "初回 trigger は true 期待")?;
    ensure(action.has_pending(), "trigger 後は起動待ち期待")?;
    ensure(!action.trigger(), "起動待ち中の再 trigger は拒否期待")?;

    {
        let _guard = action
            .try_begin_execution()
            .ok_or("起動待ちから実行権を取得できません")?;
        ensure(action.is_running(), "ガード保持中は is_running=true 期待")?;
        ensure(!action.has_pending(), "実行開始後は起動待ち解除期待")?;
        ensure(!action.trigger(), "実行中の 2 回目 trigger は拒否期待")?;
        ensure(
            action.try_begin_execution().is_none(),
            "実行中の二重 begin_execution は不可",
        )?;
    }

    ensure(
        !action.is_running(),
        "ガード Drop 後は is_running=false 期待",
    )?;
    ensure(action.trigger(), "ガード Drop 後は再 trigger 可能期待")?;
    let guard2 = action
        .try_begin_execution()
        .ok_or("2 回目の実行権を取得できません")?;
    ensure(action.is_running(), "2 回目実行中フラグ不一致")?;
    drop(guard2);
    ensure(!action.is_running(), "2 回目 Drop 後フラグ解除不一致")
}

fn read_px_at(buf: &[u8], w: u32, x: u32, y: u32) -> Result<[u8; 4], &'static str> {
    let off = (y as usize)
        .checked_mul(w as usize)
        .and_then(|v| v.checked_add(x as usize))
        .and_then(|v| v.checked_mul(4))
        .ok_or("ピクセル座標オフセット計算桁あふれ")?;
    let s = buf
        .get(off..off.saturating_add(4))
        .ok_or("ピクセル座標範囲外")?;
    match s {
        &[b, g, r, a] => Ok([b, g, r, a]),
        _ => Err("ピクセルバイト長が 4 ではありません"),
    }
}

fn v03_stream_signal_full_and_partial_sync() -> TestResult {
    ensure(
        StreamSignal::try_with_dimensions(0, 16).is_err(),
        "幅 0 は Err 期待",
    )?;
    ensure(
        StreamSignal::try_with_dimensions(16, 0).is_err(),
        "高さ 0 は Err 期待",
    )?;
    ensure(
        StreamSignal::try_with_dimensions(u32::MAX, 2).is_err(),
        "桁あふれ寸法は Err 期待",
    )?;

    let stream = StreamSignal::new();
    let empty_is_ok = stream.with_sync_view(0, |_, v| matches!(v, StreamSyncView::Empty));
    ensure(empty_is_ok, "初期 StreamSignal は Empty ビュー期待")?;

    let w = 8u32;
    let h = 8u32;
    let base_px = [10u8, 20, 30, 255];
    let mut full = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..(w * h) {
        full.extend_from_slice(&base_px);
    }
    ensure(
        stream.submit_bgra8(w, h, full.as_slice()).is_ok(),
        "全体フレーム投入に失敗",
    )?;
    let (synced_full, saw_full) = stream.with_sync_view(0, |g, v| {
        (
            g,
            matches!(
                v,
                StreamSyncView::Full {
                    width_px: 8,
                    height_px: 8,
                    ..
                }
            ),
        )
    });
    ensure(saw_full, "全体更新後は Full ビュー期待")?;

    let patch_px = [0u8, 255, 0, 255];
    let mut patch = Vec::with_capacity(2 * 2 * 4);
    for _ in 0..4 {
        patch.extend_from_slice(&patch_px);
    }
    stream
        .submit_rect_bgra8(3, 2, 2, 2, &patch)
        .map_err(|_| "部分矩形更新に失敗")?;

    let saw_partial = stream.with_sync_view(synced_full, |_, v| match v {
        StreamSyncView::Partial {
            width_px,
            height_px,
            dirty_rects,
            ..
        } => {
            width_px == 8
                && height_px == 8
                && dirty_rects.first() == Some(&DirtyRectPx::new(3, 2, 2, 2))
        }
        _ => false,
    });
    ensure(saw_partial, "部分更新後は Partial ビュー期待")?;

    let mut pixel_check: TestResult = Ok(());
    stream.with_frame_data(|fw, fh, _, px, _| {
        if fw != 8 || fh != 8 {
            pixel_check = Err("フレーム寸法が不一致");
            return;
        }
        for y in 0..8u32 {
            for x in 0..8u32 {
                let inside = (3..5).contains(&x) && (2..4).contains(&y);
                let expected = if inside { patch_px } else { base_px };
                match read_px_at(px, fw, x, y) {
                    Ok(actual) if actual == expected => {}
                    _ => {
                        pixel_check = Err("部分更新の対象内外ピクセルが不正");
                        return;
                    }
                }
            }
        }
    });
    pixel_check?;

    ensure(
        stream.submit_rect_bgra8(7, 0, 2, 2, &patch).is_err(),
        "境界外部分矩形は Err 期待",
    )?;
    let bad_len = vec![0u8; 7];
    ensure(
        stream.submit_rect_bgra8(0, 0, 2, 2, &bad_len).is_err(),
        "サイズ不一致スライスは Err 期待",
    )?;
    ensure(
        stream.submit_bgra8(8, 8, &bad_len).is_err(),
        "全体更新のサイズ不一致は Err 期待",
    )
}

fn v03_text_doc_utf8_undo_redo_and_quota() -> TestResult {
    let initial = "こんにちは世界\nRust GUI";
    let doc = TextDoc::from_text(initial);
    ensure_eq(doc.text().as_str(), initial, "初期テキスト不一致")?;

    // 日本語 'こ' (3 バイト) の途中バイト位置 (1) 指定は Err でパニックしない
    ensure(
        doc.try_replace_range(1, 2, "X").is_err(),
        "UTF-8 文字途中バイト指定は Err 期待",
    )?;
    ensure_eq(
        doc.text().as_str(),
        initial,
        "Err 後に文書が変化してはいけません",
    )?;

    let world_start = "こんにちは".len();
    let world_end = world_start.saturating_add("世界".len());
    doc.try_replace_range(world_start, world_end, "ドット")
        .map_err(|_| "UTF-8 境界置換 1 失敗")?;
    let state1 = doc.text();
    let sel1 = doc.selection();
    ensure_eq(
        state1.as_str(),
        "こんにちはドット\nRust GUI",
        "1 回目置換結果不一致",
    )?;

    let rust_start = state1.len().saturating_sub("Rust GUI".len());
    doc.try_replace_range(rust_start, state1.len(), "Safe UI")
        .map_err(|_| "UTF-8 境界置換 2 失敗")?;
    let state2 = doc.text();
    let sel2 = doc.selection();
    ensure_eq(
        state2.as_str(),
        "こんにちはドット\nSafe UI",
        "2 回目置換結果不一致",
    )?;

    ensure(doc.undo(), "1 回目 undo 失敗")?;
    ensure_eq(
        doc.text().as_str(),
        state1.as_str(),
        "1 回目 undo テキスト不一致",
    )?;
    ensure_eq(doc.selection(), sel1, "1 回目 undo 選択復元不一致")?;

    ensure(doc.undo(), "2 回目 undo 失敗")?;
    ensure_eq(doc.text().as_str(), initial, "2 回目 undo テキスト不一致")?;
    ensure(!doc.can_undo(), "全巻き戻し後は can_undo=false 期待")?;

    ensure(doc.redo(), "1 回目 redo 失敗")?;
    ensure_eq(
        doc.text().as_str(),
        state1.as_str(),
        "1 回目 redo テキスト不一致",
    )?;
    ensure_eq(doc.selection(), sel1, "1 回目 redo 選択復元不一致")?;

    ensure(doc.redo(), "2 回目 redo 失敗")?;
    ensure_eq(
        doc.text().as_str(),
        state2.as_str(),
        "2 回目 redo テキスト不一致",
    )?;
    ensure_eq(doc.selection(), sel2, "2 回目 redo 選択復元不一致")?;
    ensure(!doc.can_redo(), "全再適用後は can_redo=false 期待")?;

    ensure(doc.undo(), "Redo クリア前 undo 失敗")?;
    ensure(doc.can_redo(), "undo 後は can_redo=true 期待")?;
    doc.try_replace_range(0, 0, "★")
        .map_err(|_| "新規編集失敗")?;
    ensure(!doc.can_redo(), "新規編集後に Redo スタックが未消去")
}

fn v03_text_doc_color_spans_and_signal_delegation() -> TestResult {
    let doc = TextDoc::from_text("abcdef");
    let spans = vec![
        TextColorSpan {
            start_byte: 4,
            end_byte: 6,
            fg_bgra8: [0, 0, 255, 255],
        },
        TextColorSpan {
            start_byte: 3,
            end_byte: 3,
            fg_bgra8: [255, 0, 0, 255],
        },
        TextColorSpan {
            start_byte: 5,
            end_byte: 2,
            fg_bgra8: [0, 255, 0, 255],
        },
        TextColorSpan {
            start_byte: 0,
            end_byte: 2,
            fg_bgra8: [255, 255, 255, 255],
        },
    ];
    doc.set_color_spans(spans);
    let sorted_ok = doc.with_color_spans(|list| {
        list.len() == 2
            && list.first().map(|s| s.start_byte) == Some(0)
            && list.get(1).map(|s| s.start_byte) == Some(4)
    });
    ensure(
        sorted_ok,
        "多色スパンの逆転除外・開始バイト昇順ソート不一致",
    )?;

    let rect_sel = TextSelection {
        anchor_byte: 1,
        active_byte: 5,
        is_rectangular: true,
    };
    doc.set_selection(rect_sel);
    ensure_eq(doc.selection(), rect_sel, "矩形選択保持不一致")?;
    ensure_eq(
        doc.selection().ordered_range(),
        (1, 5),
        "ordered_range 不一致",
    )?;

    let normal_sel = TextSelection {
        anchor_byte: 4,
        active_byte: 2,
        is_rectangular: false,
    };
    doc.set_selection(normal_sel);
    ensure_eq(doc.selection(), normal_sel, "通常選択保持不一致")?;
    ensure_eq(
        doc.selection().ordered_range(),
        (2, 4),
        "逆向き通常選択の ordered_range 不一致",
    )?;

    let sig_doc = Signal::new(doc.clone());
    let g0 = sig_doc.generation();
    sig_doc.set_text("更新後");
    ensure_eq(
        sig_doc.text().as_str(),
        "更新後",
        "Signal<TextDoc>::set_text 委譲失敗",
    )?;
    ensure_eq(doc.text().as_str(), "更新後", "委譲先の TextDoc が未更新")?;
    let g1 = sig_doc.generation();
    ensure(g1 > g0, "Signal<TextDoc>::set_text で世代が進みません")?;

    sig_doc.clear();
    ensure_eq(
        sig_doc.text().as_str(),
        "",
        "Signal<TextDoc>::clear 委譲失敗",
    )?;
    ensure(
        sig_doc.generation() > g1,
        "Signal<TextDoc>::clear で世代が進みません",
    )
}
