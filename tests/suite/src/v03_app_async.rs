//! `v0.3.0` 3 スタイル統合 `App` 非同期ランタイム・2 モードループ・単調増加 PTS テスト群です。

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use dotrs::System::Threading::Mutex;
use dotrs_gui::{
    App, AsyncAction, AsyncExecutionPolicy, ColorBgra8, FrameCaptureInfo, FrameCaptureTap,
    LoopMode, Select2Choice, Sense, Signal, SizeSpec, TextDoc, Trigger, UiCmd, yield_now_async,
};
use dotrs_gui_pal::{KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId};

use crate::{TestCase, TestResult, ensure, ensure_eq, max_buffer_diff};

pub const CASES: &[TestCase] = &[
    (
        "v03_app_style1_bind_async_with_running_disable",
        v03_app_style1_bind_async_with_running_disable,
    ),
    (
        "v03_app_style2_on_cmd_async_shared_shortcut_and_click",
        v03_app_style2_on_cmd_async_shared_shortcut_and_click,
    ),
    (
        "v03_app_style3_spawn_async_wizard_and_mixed_coexistence",
        v03_app_style3_spawn_async_wizard_and_mixed_coexistence,
    ),
    (
        "v03_app_cooperative_fallback_vs_auto_parity",
        v03_app_cooperative_fallback_vs_auto_parity,
    ),
    (
        "v03_app_loop_mode_event_driven_zero_idle_and_continuous_switch",
        v03_app_loop_mode_event_driven_zero_idle_and_continuous_switch,
    ),
    (
        "v03_app_monotonic_pts_and_frame_capture_tap",
        v03_app_monotonic_pts_and_frame_capture_tap,
    ),
];

fn inject_click(
    session: &mut dotrs_gui::AppSession<impl Clone + Send + Sync + 'static, impl UiCmd>,
    x: i32,
    y: i32,
) -> TestResult {
    let win: PalWindowId = session.main_window();
    session
        .try_inject_event(PalEvent::MouseDown {
            window: win,
            button: MouseButton::Left,
            x_px: x,
            y_px: y,
            modifiers: KeyMod::NONE,
        })
        .map_err(|_| "MouseDown 注入失敗")?;
    session
        .try_inject_event(PalEvent::MouseUp {
            window: win,
            button: MouseButton::Left,
            x_px: x,
            y_px: y,
            modifiers: KeyMod::NONE,
        })
        .map_err(|_| "MouseUp 注入失敗")
}

#[derive(Clone)]
struct CalcModel {
    calc_btn: AsyncAction,
    result: Signal<i32>,
    invocations: Signal<u32>,
    saw_disabled_during_run: Arc<AtomicBool>,
}

fn v03_app_style1_bind_async_with_running_disable() -> TestResult {
    let model = CalcModel {
        calc_btn: AsyncAction::new(),
        result: Signal::new(0),
        invocations: Signal::new(0),
        saw_disabled_during_run: Arc::new(AtomicBool::new(false)),
    };
    let mut session = App::<_, ()>::new("calc", 160, 80, model)
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .bind_async(
            |m| &m.calc_btn,
            |m| async move {
                m.invocations.update(|n| *n = n.saturating_add(1));
                yield_now_async().await;
                m.result.set(123);
                Ok(())
            },
        )
        .try_into_headless_session(|m, ui| {
            let enabled = !m.calc_btn.is_running();
            if !enabled {
                m.saw_disabled_during_run.store(true, Ordering::Release);
            }
            ui.control_enabled(
                &m.calc_btn,
                SizeSpec::fixed(120, 32),
                Sense::CLICK,
                enabled,
                |ctx, p| {
                    let color = if ctx.is_disabled() {
                        ctx.theme().surface_disabled
                    } else {
                        ctx.theme().accent
                    };
                    p.fill_rect(ctx.rect(), color);
                    if ctx.clicked() {
                        let _ = ctx.trigger(&m.calc_btn);
                    }
                },
            );
            let _ = m.result.get();
        })
        .map_err(|_| "Calc AppSession 生成失敗")?;

    let _ = session.try_tick(1_000).map_err(|_| "初回描画失敗")?;
    ensure_eq(session.model().invocations.get(), 0, "未クリックで起動不可")?;

    // クリック注入 → ハンドラが yield_now_async().await で一時停止する
    inject_click(&mut session, 20, 16)?;
    let _ = session
        .try_tick(2_000)
        .map_err(|_| "クリック処理ティック失敗")?;
    ensure_eq(session.model().invocations.get(), 1, "初回起動回数 1 期待")?;
    ensure(
        session.model().calc_btn.is_running(),
        "一時停止中は is_running=true 期待",
    )?;
    ensure_eq(session.model().result.get(), 0, "完了前は結果未反映期待")?;

    // 実行中に再クリック注入 → disabled により二重起動が完全阻止される
    inject_click(&mut session, 20, 16)?;
    let _ = session.try_tick(3_000).map_err(|_| "実行中ティック失敗")?;
    ensure(
        session
            .model()
            .saw_disabled_during_run
            .load(Ordering::Acquire),
        "実行中フレームでボタンが disabled になっていません",
    )?;
    ensure_eq(
        session.model().invocations.get(),
        1,
        "実行中の再クリックで二重起動しました",
    )?;

    // 次ティックで結果反映＆有効復帰を確認
    let _ = session
        .try_tick(4_000)
        .map_err(|_| "完了反映ティック失敗")?;
    ensure_eq(
        session.model().result.get(),
        123,
        "完了後の結果 Signal 不一致",
    )?;
    ensure(
        !session.model().calc_btn.is_running(),
        "完了後にボタンが有効状態へ復帰していません",
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditorCmd {
    Save,
}

impl UiCmd for EditorCmd {}

#[derive(Clone)]
struct EditorModel {
    doc: TextDoc,
    save_count: Signal<u32>,
}

fn v03_app_style2_on_cmd_async_shared_shortcut_and_click() -> TestResult {
    let model = EditorModel {
        doc: TextDoc::from_text("draft"),
        save_count: Signal::new(0),
    };
    let mut session = App::new("editor", 160, 80, model)
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .on_cmd_async(|m, cmd| async move {
            match cmd {
                EditorCmd::Save => {
                    let count = m.save_count.get().saturating_add(1);
                    m.save_count.set(count);
                    if count == 1 {
                        m.doc.set_text("saved-1");
                    } else {
                        m.doc.set_text("saved-2");
                    }
                }
            }
            Ok(())
        })
        .try_into_headless_session(|_m, ui: &mut dotrs_gui::Ui<EditorCmd>| {
            ui.shortcut(KeyMod::CTRL, KeyCode::S, EditorCmd::Save);
            ui.control(
                "save_btn",
                SizeSpec::fixed(100, 30),
                Sense::CLICK,
                |ctx, p| {
                    p.fill_rect(ctx.rect(), ctx.theme().accent);
                    if ctx.clicked() {
                        let _ = ctx.trigger(EditorCmd::Save);
                    }
                },
            );
        })
        .map_err(|_| "Editor AppSession 生成失敗")?;

    let _ = session.try_tick(1_000).map_err(|_| "初回ティック失敗")?;
    inject_click(&mut session, 20, 15)?;
    let _ = session
        .try_tick(2_000)
        .map_err(|_| "クリック保存ティック失敗")?;
    ensure_eq(
        session.model().save_count.get(),
        1,
        "クリック保存回数 1 期待",
    )?;
    ensure_eq(
        session.model().doc.text().as_str(),
        "saved-1",
        "クリック保存テキスト不一致",
    )?;

    let win = session.main_window();
    session
        .try_inject_event(PalEvent::KeyDown {
            window: win,
            key: KeyCode::S,
            modifiers: KeyMod::CTRL,
            repeat: false,
        })
        .map_err(|_| "Ctrl+S 注入失敗")?;
    let _ = session
        .try_tick(3_000)
        .map_err(|_| "ショートカット保存失敗")?;
    ensure_eq(
        session.model().save_count.get(),
        2,
        "ショートカット保存回数 2 期待",
    )?;
    ensure_eq(
        session.model().doc.text().as_str(),
        "saved-2",
        "ショートカット保存テキスト不一致",
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MixCmd {
    Ping,
}

impl UiCmd for MixCmd {}

#[derive(Clone)]
struct WizardModel {
    start: Trigger,
    yes: Trigger,
    no: Trigger,
    confirming: Signal<bool>,
    outcome: Signal<u32>,
    bind_hits: Signal<u32>,
    cmd_hits: Signal<u32>,
    aux_trigger: Trigger,
}

fn build_mixed_wizard_app(
    policy: AsyncExecutionPolicy,
    model: WizardModel,
) -> dotrs_gui::GuiResult<dotrs_gui::AppSession<WizardModel, MixCmd>> {
    App::new("wizard", 200, 100, model)
        .with_execution_policy(policy)
        .with_prefer_cpu_renderer(true)
        .bind_async(
            |m| &m.aux_trigger,
            |m| async move {
                m.bind_hits.update(|n| *n = n.saturating_add(1));
                Ok(())
            },
        )
        .on_cmd_async(|m, cmd| async move {
            match cmd {
                MixCmd::Ping => m.cmd_hits.update(|n| *n = n.saturating_add(1)),
            }
            Ok(())
        })
        .spawn_async(|m| async move {
            m.start.wait_async().await;
            m.confirming.set(true);
            let choice = Trigger::select2_async(&m.yes, &m.no).await;
            m.confirming.set(false);
            let code = match choice {
                Select2Choice::First => 1,
                Select2Choice::Second => 2,
            };
            m.outcome.set(code);
            Ok(())
        })
        .try_into_headless_session(|m, ui| {
            let confirm = m.confirming.get();
            if confirm {
                ui.control(
                    "yes_btn",
                    SizeSpec::fixed(80, 30),
                    Sense::CLICK,
                    |ctx, p| {
                        p.fill_rect(ctx.rect(), ctx.theme().success);
                        if ctx.clicked() {
                            let _ = ctx.trigger(&m.yes);
                        }
                    },
                );
                ui.control("no_btn", SizeSpec::fixed(80, 30), Sense::CLICK, |ctx, p| {
                    p.fill_rect(ctx.rect(), ctx.theme().danger);
                    if ctx.clicked() {
                        let _ = ctx.trigger(&m.no);
                    }
                });
            } else {
                ui.control(
                    "start_btn",
                    SizeSpec::fixed(80, 30),
                    Sense::CLICK,
                    |ctx, p| {
                        p.fill_rect(ctx.rect(), ctx.theme().accent);
                        if ctx.clicked() {
                            let _ = ctx.trigger(&m.start);
                        }
                    },
                );
                ui.control(
                    "ping_btn",
                    SizeSpec::fixed(80, 30),
                    Sense::CLICK,
                    |ctx, p| {
                        p.fill_rect(ctx.rect(), ctx.theme().surface_hover);
                        if ctx.clicked() {
                            let _ = ctx.trigger(MixCmd::Ping);
                        }
                    },
                );
            }
            let out_color = match m.outcome.get() {
                1 => ColorBgra8::from_rgb(40, 220, 80),
                2 => ColorBgra8::from_rgb(220, 60, 60),
                _ => ColorBgra8::from_rgb(120, 120, 120),
            };
            ui.control("badge", SizeSpec::fixed(40, 20), Sense::NONE, |ctx, p| {
                p.fill_rect(ctx.rect(), out_color);
            });
        })
}

fn new_wizard_model() -> WizardModel {
    WizardModel {
        start: Trigger::new(),
        yes: Trigger::new(),
        no: Trigger::new(),
        confirming: Signal::new(false),
        outcome: Signal::new(0),
        bind_hits: Signal::new(0),
        cmd_hits: Signal::new(0),
        aux_trigger: Trigger::new(),
    }
}

fn run_wizard_sequence(
    session: &mut dotrs_gui::AppSession<WizardModel, MixCmd>,
    choose_yes: bool,
) -> TestResult {
    let _ = session.try_tick(1_000).map_err(|_| "初回ティック失敗")?;
    // bind_async と on_cmd_async を混在発火
    session.model().aux_trigger.fire();
    inject_click(session, 20, 45)?;
    let _ = session
        .try_tick(2_000)
        .map_err(|_| "混在発火ティック失敗")?;
    for step in 0..4u64 {
        if session.model().bind_hits.get() == 1 && session.model().cmd_hits.get() == 1 {
            break;
        }
        let _ = session
            .try_tick(2_100u64.saturating_add(step.saturating_mul(100)))
            .map_err(|_| "混在待機ティック失敗")?;
    }
    ensure_eq(session.model().bind_hits.get(), 1, "bind_async 未発火")?;
    ensure_eq(session.model().cmd_hits.get(), 1, "on_cmd_async 未発火")?;

    // ウィザード開始 → confirming 画面へ切替
    inject_click(session, 20, 15)?;
    let _ = session
        .try_tick(3_000)
        .map_err(|_| "ウィザード開始ティック失敗")?;
    for step in 0..4u64 {
        if session.model().confirming.get() {
            break;
        }
        let _ = session
            .try_tick(3_100u64.saturating_add(step.saturating_mul(100)))
            .map_err(|_| "confirming 待機失敗")?;
    }
    ensure(
        session.model().confirming.get(),
        "confirming 画面に遷移せず",
    )?;
    let _ = session.try_tick(4_000).map_err(|_| "confirming 描画失敗")?;

    let click_y = if choose_yes { 15 } else { 45 };
    inject_click(session, 20, click_y)?;
    let _ = session
        .try_tick(5_000)
        .map_err(|_| "選択クリックティック失敗")?;
    for step in 0..4u64 {
        if session.model().outcome.get() != 0 {
            break;
        }
        let _ = session
            .try_tick(5_100u64.saturating_add(step.saturating_mul(100)))
            .map_err(|_| "outcome 待機失敗")?;
    }
    let _ = session
        .try_tick(6_000)
        .map_err(|_| "最終描画ティック失敗")?;
    ensure(
        !session.model().confirming.get(),
        "選択後に confirming 解除されず",
    )?;
    let expected = if choose_yes { 1 } else { 2 };
    ensure_eq(
        session.model().outcome.get(),
        expected,
        "ウィザード分岐結果不一致",
    )
}

fn v03_app_style3_spawn_async_wizard_and_mixed_coexistence() -> TestResult {
    let mut session = build_mixed_wizard_app(
        AsyncExecutionPolicy::SingleThreadCooperative,
        new_wizard_model(),
    )
    .map_err(|_| "Wizard セッション生成失敗")?;
    run_wizard_sequence(&mut session, true)
}

fn v03_app_cooperative_fallback_vs_auto_parity() -> TestResult {
    let mut coop = build_mixed_wizard_app(
        AsyncExecutionPolicy::SingleThreadCooperative,
        new_wizard_model(),
    )
    .map_err(|_| "Cooperative セッション生成失敗")?;
    run_wizard_sequence(&mut coop, false)?;
    let coop_fb = coop
        .try_read_headless_pixels()
        .map_err(|_| "Cooperative ピクセル読取失敗")?
        .to_vec();

    let mut auto = build_mixed_wizard_app(AsyncExecutionPolicy::Auto, new_wizard_model())
        .map_err(|_| "Auto セッション生成失敗")?;
    run_wizard_sequence(&mut auto, false)?;
    let auto_fb = auto
        .try_read_headless_pixels()
        .map_err(|_| "Auto ピクセル読取失敗")?
        .to_vec();

    ensure_eq(
        auto.model().outcome.get(),
        coop.model().outcome.get(),
        "Auto と Cooperative の最終モデル状態が不一致",
    )?;
    ensure_eq(
        max_buffer_diff(&coop_fb, &auto_fb)?,
        0,
        "Auto と Cooperative の描画ピクセルが不一致",
    )
}

fn v03_app_loop_mode_event_driven_zero_idle_and_continuous_switch() -> TestResult {
    let value = Signal::new(0u32);
    let mut session = App::<_, ()>::new("loop", 64, 64, value.clone())
        .with_loop_mode(LoopMode::EventDriven)
        .with_continuous_interval_micros(16_667)
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .try_into_headless_session(|sig, ui| {
            let v = sig.get();
            let c = if v == 0 {
                ColorBgra8::from_rgb(10, 10, 10)
            } else {
                ColorBgra8::from_rgb(10, 200, 10)
            };
            ui.control("bg", SizeSpec::FILL, Sense::NONE, |ctx, p| {
                p.fill_rect(ctx.rect(), c);
            });
        })
        .map_err(|_| "Loop セッション生成失敗")?;

    ensure(
        session.try_tick(10_000).map_err(|_| "初回描画失敗")?,
        "初回フレームは必ず描画期待",
    )?;
    ensure_eq(session.rendered_frame_count(), 1, "初回フレーム数 1 期待")?;

    for i in 1..=10u64 {
        let did = session
            .try_tick(10_000u64.saturating_add(i.saturating_mul(20_000)))
            .map_err(|_| "アイドルティック失敗")?;
        ensure(!did, "EventDriven アイドル時は描画しない期待")?;
    }
    ensure_eq(
        session.rendered_frame_count(),
        1,
        "アイドル後は 1 枚維持期待",
    )?;

    value.set(1);
    ensure(
        session
            .try_tick(300_000)
            .map_err(|_| "Signal 起床ティック失敗")?,
        "Signal 変更直後は再描画期待",
    )?;
    ensure_eq(session.rendered_frame_count(), 2, "起床後フレーム数 2 期待")?;
    ensure(
        !session
            .try_tick(350_000)
            .map_err(|_| "再待機ティック失敗")?,
        "再待機中は描画しない期待",
    )?;

    session.set_loop_mode(LoopMode::Continuous);
    ensure(
        session
            .try_tick(350_000)
            .map_err(|_| "Continuous 切替描画失敗")?,
        "Continuous 間隔超過時は連続描画期待",
    )?;
    ensure_eq(
        session.rendered_frame_count(),
        3,
        "連続描画フレーム数 3 期待",
    )?;
    ensure(
        !session
            .try_tick(355_000)
            .map_err(|_| "Continuous 未満待機失敗")?,
        "Continuous 間隔未満は描画しない期待",
    )?;
    ensure(
        session
            .try_tick(366_667)
            .map_err(|_| "Continuous 次フレーム失敗")?,
        "Continuous 間隔到達で次フレーム描画期待",
    )?;
    ensure_eq(
        session.rendered_frame_count(),
        4,
        "連続描画フレーム数 4 期待",
    )?;

    session.set_loop_mode(LoopMode::EventDriven);
    ensure(
        !session
            .try_tick(500_000)
            .map_err(|_| "EventDriven 復帰待機失敗")?,
        "EventDriven 復帰後は再び省電力待機期待",
    )?;
    ensure_eq(
        session.rendered_frame_count(),
        4,
        "省電力復帰後のフレーム数維持",
    )
}

struct RecordingTap {
    log: Arc<Mutex<Vec<(FrameCaptureInfo, usize)>>>,
}

impl FrameCaptureTap for RecordingTap {
    fn on_frame_presented(
        &mut self,
        info: &FrameCaptureInfo,
        cpu_bgra8_if_available: Option<&[u8]>,
    ) {
        let px_len = cpu_bgra8_if_available.map_or(0, |s| s.len());
        self.log.lock().push((*info, px_len));
    }
}

fn v03_app_monotonic_pts_and_frame_capture_tap() -> TestResult {
    let tick_sig = Signal::new(0u32);
    let log = Arc::new(Mutex::new(Vec::new()));
    let tap = RecordingTap {
        log: Arc::clone(&log),
    };
    let mut session = App::<_, ()>::new("pts", 32, 32, tick_sig.clone())
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .with_capture_tap(Box::new(tap))
        .try_into_headless_session(|sig, ui| {
            let v = sig.get();
            ui.control("box", SizeSpec::FILL, Sense::NONE, |ctx, p| {
                p.fill_rect(ctx.rect(), ColorBgra8::from_rgb((v & 0xFF) as u8, 60, 120));
            });
        })
        .map_err(|_| "PTS セッション生成失敗")?;

    let input_times = [1_000u64, 1_000, 900, 2_000];
    for (idx, ts) in input_times.into_iter().enumerate() {
        tick_sig.set(idx as u32);
        ensure(
            session.try_tick(ts).map_err(|_| "PTS ティック失敗")?,
            "Signal 更新後の描画がスキップされました",
        )?;
    }

    let entries = log.lock();
    ensure_eq(entries.len(), 4, "キャプチャタップ呼出回数 4 期待")?;
    for (info, px_len) in entries.iter() {
        ensure_eq(*px_len, 32 * 32 * 4, "ヘッドレス BGRA8 バイト長不一致")?;
        ensure_eq(info.width_px, 32, "タップ通知幅不一致")?;
        ensure_eq(info.height_px, 32, "タップ通知高さ不一致")?;
    }
    for pair in entries.windows(2) {
        if let (Some((prev, _)), Some((next, _))) = (pair.first(), pair.get(1)) {
            ensure(
                prev.pts_micros < next.pts_micros,
                "PTS が厳密単調増加していません",
            )?;
            ensure_eq(
                prev.frame_seq.saturating_add(1),
                next.frame_seq,
                "frame_seq が連続していません",
            )?;
        }
    }
    Ok(())
}
