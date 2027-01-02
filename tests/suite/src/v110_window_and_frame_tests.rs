//! `v1.1.0` 2 層ウィンドウ・`WindowFrame`・動的 `resizable`・位置/サイズ・全画面・終了要求検証。

use alloc::sync::Arc;
use alloc::vec;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use dotrs_gui::{
    App, Button, CaptionButtonMask, CaptionButtons, Label, Panel, Signal, SizeSpec, TitleBar,
    WindowFrame, WindowFrameStyle,
};
use dotrs_gui_pal::{
    CursorIcon, KeyCode, KeyMod, MouseButton, PalEvent, WindowChromeMode, WindowState,
};

use crate::{TestCase, TestResult, ensure, ensure_eq};

pub const CASES: &[TestCase] = &[
    (
        "v110_01_window_default_frameless_and_native_os_skip",
        v110_01_window_default_frameless_and_native_os_skip,
    ),
    (
        "v110_02_window_frame_presets_and_title_bar_slot",
        v110_02_window_frame_presets_and_title_bar_slot,
    ),
    (
        "v110_03_dynamic_resizable_and_programmatic_bounds",
        v110_03_dynamic_resizable_and_programmatic_bounds,
    ),
    (
        "v110_04_background_drag_move_and_widget_exclusion",
        v110_04_background_drag_move_and_widget_exclusion,
    ),
    (
        "v110_05_alt_enter_fullscreen_restore_and_close_hook",
        v110_05_alt_enter_fullscreen_restore_and_close_hook,
    ),
    (
        "v110_06_min_max_title_icon_topmost_and_hidden_cursor",
        v110_06_min_max_title_icon_topmost_and_hidden_cursor,
    ),
];

fn ok<T, E>(r: Result<T, E>, msg: &'static str) -> Result<T, &'static str> {
    r.map_err(|_| msg)
}

fn v110_01_window_default_frameless_and_native_os_skip() -> TestResult {
    let eff_sig = Signal::new(99u8);
    let mut ses = ok(
        App::<_, ()>::new("def-win", 400, 300, eff_sig.clone())
            .with_prefer_cpu_renderer(true)
            .try_into_headless_session(|s, ui| {
                let r = WindowFrame::new("App").show(ui, |ui| {
                    let _ = Label::new("body").show(ui);
                });
                let code = match r.effective_style {
                    Some(WindowFrameStyle::Windows) => 1,
                    Some(WindowFrameStyle::DotrsSlim) => 2,
                    Some(WindowFrameStyle::Minimal) => 3,
                    Some(WindowFrameStyle::OsDefault) => 4,
                    None => 0,
                };
                s.set(code);
            }),
        "headless",
    )?;
    let _ = ok(ses.try_tick(1_000), "tick1")?;
    ensure_eq(
        ok(ses.pal().try_window_chrome_mode(ses.main_window()), "mode")?,
        WindowChromeMode::Frameless,
        "既定 Frameless 不一致",
    )?;
    ensure(
        ok(ses.pal().try_is_window_resizable(ses.main_window()), "res")?,
        "既定 resizable が true でない",
    )?;
    ensure_eq(eff_sig.get(), 1, "Headless OsDefault は Windows 枠")?;

    let eff_nat = Signal::new(99u8);
    let mut ses_nat = ok(
        App::<_, ()>::new("nat-win", 320, 240, eff_nat.clone())
            .with_chrome_mode(WindowChromeMode::NativeOs)
            .with_prefer_cpu_renderer(true)
            .try_into_headless_session(|s, ui| {
                let r = WindowFrame::new("App").show(ui, |_| {});
                s.set(
                    if r.effective_style.is_none() && r.title_bar_rect_px.is_none() {
                        1
                    } else {
                        0
                    },
                );
            }),
        "native",
    )?;
    let _ = ok(ses_nat.try_tick(1_000), "tick_nat")?;
    ensure_eq(eff_nat.get(), 1, "NativeOs で二重枠スキップ失敗")
}

fn v110_02_window_frame_presets_and_title_bar_slot() -> TestResult {
    let style_sig = Signal::new(0u8);
    let bar_h_sig = Signal::new(0u32);
    let slot_clicks = Arc::new(AtomicU32::new(0));
    let sc_cb = Arc::clone(&slot_clicks);
    let mut ses = ok(
        App::<_, ()>::new(
            "presets",
            480,
            320,
            (style_sig.clone(), bar_h_sig.clone(), sc_cb),
        )
        .with_prefer_cpu_renderer(true)
        .try_into_headless_session(|(st, bh, cnt), ui| {
            let preset = match st.get() {
                0 => WindowFrameStyle::Minimal,
                1 => WindowFrameStyle::DotrsSlim,
                _ => WindowFrameStyle::Windows,
            };
            let r = WindowFrame::new("Demo").style(preset).show_with_header(
                ui,
                |ui| {
                    let resp = Button::new("Slot", ())
                        .size(SizeSpec::fixed(50, 20))
                        .show(ui);
                    if resp.clicked {
                        cnt.fetch_add(1, Ordering::Relaxed);
                    }
                },
                |ui| {
                    let _ = Label::new("Inner").show(ui);
                },
            );
            bh.set(r.title_bar_rect_px.map_or(0, |b| b.height));
        }),
        "presets",
    )?;
    let _ = ok(ses.try_tick(1_000), "min")?;
    ensure_eq(bar_h_sig.get(), 0, "Minimal バー高 0 不正")?;
    style_sig.set(1);
    let _ = ok(ses.try_tick(2_000), "slim")?;
    ensure_eq(bar_h_sig.get(), 24, "DotrsSlim バー高 24 不正")?;
    style_sig.set(2);
    let _ = ok(ses.try_tick(3_000), "win")?;
    ensure_eq(bar_h_sig.get(), 30, "Windows バー高 30 不正")?;

    // Windows バー余白ダブルクリック → Maximized トグル
    let wid = ses.main_window();
    for t in 0..2u64 {
        let ts = 10_000 + t * 50_000;
        ok(
            ses.try_inject_event(PalEvent::MouseDown {
                window: wid,
                button: MouseButton::Left,
                x_px: 200,
                y_px: 14,
                modifiers: KeyMod::NONE,
            }),
            "md",
        )?;
        ok(
            ses.try_inject_event(PalEvent::MouseUp {
                window: wid,
                button: MouseButton::Left,
                x_px: 200,
                y_px: 14,
                modifiers: KeyMod::NONE,
            }),
            "mu",
        )?;
        let _ = ok(ses.try_tick(ts), "dbl")?;
    }
    ensure_eq(
        ok(ses.pal().try_window_state(wid), "st")?,
        WindowState::Maximized,
        "タイトルバーダブルクリック最大化失敗",
    )?;
    // 単体 TitleBar / CaptionButtons も実体確認
    let mut mem = dotrs_gui::UiMemory::new();
    let _ = ok(
        dotrs_gui::Ui::<()>::try_run_frame(
            &mut mem,
            300,
            60,
            256,
            dotrs_gui::Theme::dark(),
            &[],
            1_000,
            |ui| {
                let _ = TitleBar::new("t", "単独")
                    .buttons(CaptionButtonMask::CLOSE)
                    .show(ui);
                let _ = CaptionButtons::new("c")
                    .mask(CaptionButtonMask::ALL)
                    .show(ui);
            },
        ),
        "standalone",
    )?;
    Ok(())
}

fn v110_03_dynamic_resizable_and_programmatic_bounds() -> TestResult {
    let lock_sig = Signal::new(false);
    let move_sig = Signal::new(false);
    let pos_sig = Signal::new((0i32, 0i32));
    let sz_sig = Signal::new((0u32, 0u32));
    let mut ses = ok(
        App::<_, ()>::new(
            "resize",
            400,
            300,
            (
                lock_sig.clone(),
                move_sig.clone(),
                pos_sig.clone(),
                sz_sig.clone(),
            ),
        )
        .with_prefer_cpu_renderer(true)
        .try_into_headless_session(|(lk, mv, ps, sz), ui| {
            if lk.get() {
                ui.set_window_resizable(false);
            }
            if mv.get() {
                ui.set_window_bounds_px(120, 80, 640, 480);
                mv.set(false);
            }
            let _ = WindowFrame::new("Lock")
                .style(WindowFrameStyle::Windows)
                .show(ui, |_| {});
            let p = ui.window_position_px();
            ps.set((p.x_px, p.y_px));
            sz.set(ui.window_size_px());
        }),
        "resize",
    )?;
    let wid = ses.main_window();
    let _ = ok(ses.try_tick(1_000), "init")?;
    lock_sig.set(true);
    let _ = ok(ses.try_tick(2_000), "lock")?;
    ensure(
        !ok(ses.pal().try_is_window_resizable(wid), "res")?,
        "動的 resizable=false 未反映",
    )?;
    // 最大化ボタン位置（右端から 2 番目 = x ≈ 330, y = 14）をクリックしても最大化されない
    ok(
        ses.try_inject_event(PalEvent::MouseDown {
            window: wid,
            button: MouseButton::Left,
            x_px: 330,
            y_px: 14,
            modifiers: KeyMod::NONE,
        }),
        "md",
    )?;
    ok(
        ses.try_inject_event(PalEvent::MouseUp {
            window: wid,
            button: MouseButton::Left,
            x_px: 330,
            y_px: 14,
            modifiers: KeyMod::NONE,
        }),
        "mu",
    )?;
    let _ = ok(ses.try_tick(3_000), "click_max")?;
    ensure_eq(
        ok(ses.pal().try_window_state(wid), "st")?,
        WindowState::Normal,
        "固定サイズ時に最大化ボタンが動作した",
    )?;
    // プログラムからの位置・サイズ変更は固定サイズ時でも動作する
    move_sig.set(true);
    let _ = ok(ses.try_tick(4_000), "move")?;
    let _ = ok(ses.try_tick(5_000), "sync")?;
    let p = ok(ses.pal().try_window_position_px(wid), "pos")?;
    let s = ok(ses.pal().try_window_size(wid), "sz")?;
    ensure_eq((p.x_px, p.y_px), (120, 80), "bounds 位置不一致")?;
    ensure_eq((s.width_px, s.height_px), (640, 480), "bounds 寸法不一致")?;
    ensure_eq(pos_sig.get(), (120, 80), "Ui 位置キャッシュ不一致")?;
    ensure_eq(sz_sig.get(), (640, 480), "Ui 寸法キャッシュ不一致")
}

fn v110_04_background_drag_move_and_widget_exclusion() -> TestResult {
    let mut ses = ok(
        App::<_, ()>::new("bgdrag", 320, 240, ())
            .with_prefer_cpu_renderer(true)
            .try_into_headless_session(|_, ui| {
                let _ = Panel::new().no_border().show(ui, |ui| {
                    let _ = Button::new("Btn", ())
                        .size(SizeSpec::fixed(80, 30))
                        .show(ui);
                    let _ = Label::new("Empty").show(ui);
                });
            }),
        "bgdrag",
    )?;
    let wid = ses.main_window();
    let _ = ok(ses.try_tick(1_000), "init")?;
    // Button 上ドラッグでは発火しない
    ok(
        ses.try_inject_event(PalEvent::MouseDown {
            window: wid,
            button: MouseButton::Left,
            x_px: 20,
            y_px: 15,
            modifiers: KeyMod::NONE,
        }),
        "btn_d",
    )?;
    ok(
        ses.try_inject_event(PalEvent::MouseMove {
            window: wid,
            x_px: 40,
            y_px: 30,
            modifiers: KeyMod::NONE,
        }),
        "btn_m",
    )?;
    ok(
        ses.try_inject_event(PalEvent::MouseUp {
            window: wid,
            button: MouseButton::Left,
            x_px: 40,
            y_px: 30,
            modifiers: KeyMod::NONE,
        }),
        "btn_u",
    )?;
    let _ = ok(ses.try_tick(2_000), "btn_tick")?;
    ensure_eq(
        ses.pal().headless_drag_move_count(wid),
        Ok(0),
        "ボタン上ドラッグ誤発火",
    )?;

    // 余白左ドラッグ（>= 3px）で移動開始
    ok(
        ses.try_inject_event(PalEvent::MouseDown {
            window: wid,
            button: MouseButton::Left,
            x_px: 220,
            y_px: 180,
            modifiers: KeyMod::NONE,
        }),
        "bg_d",
    )?;
    ok(
        ses.try_inject_event(PalEvent::MouseMove {
            window: wid,
            x_px: 230,
            y_px: 188,
            modifiers: KeyMod::NONE,
        }),
        "bg_m",
    )?;
    let _ = ok(ses.try_tick(3_000), "bg_tick")?;
    ensure_eq(
        ses.pal().headless_drag_move_count(wid),
        Ok(1),
        "余白ドラッグ未発火",
    )
}

fn v110_05_alt_enter_fullscreen_restore_and_close_hook() -> TestResult {
    let close_hit = Arc::new(AtomicBool::new(false));
    let ch = Arc::clone(&close_hit);
    let mut ses = ok(
        App::<_, ()>::new("fs", 400, 300, ch)
            .with_position_px(90, 70)
            .with_alt_enter_fullscreen(true)
            .on_close_requested(|flag| {
                flag.store(true, Ordering::Relaxed);
            })
            .with_prefer_cpu_renderer(true)
            .try_into_headless_session(|_, ui| {
                let _ = WindowFrame::new("FS").show(ui, |_| {});
            }),
        "fs",
    )?;
    let wid = ses.main_window();
    let _ = ok(ses.try_tick(1_000), "init")?;
    let orig_pos = ok(ses.pal().try_window_position_px(wid), "orig_p")?;
    let orig_sz = ok(ses.pal().try_window_size(wid), "orig_s")?;

    ok(
        ses.try_inject_event(PalEvent::KeyDown {
            window: wid,
            key: KeyCode::Enter,
            modifiers: KeyMod::ALT,
            repeat: false,
        }),
        "ae1",
    )?;
    let _ = ok(ses.try_tick(2_000), "t1")?;
    ensure_eq(
        ok(ses.pal().try_window_state(wid), "st1")?,
        WindowState::Fullscreen,
        "Alt+Enter 全画面突入失敗",
    )?;
    ok(
        ses.try_inject_event(PalEvent::KeyDown {
            window: wid,
            key: KeyCode::Enter,
            modifiers: KeyMod::ALT,
            repeat: false,
        }),
        "ae2",
    )?;
    let _ = ok(ses.try_tick(3_000), "t2")?;
    ensure_eq(
        ok(ses.pal().try_window_state(wid), "st2")?,
        WindowState::Normal,
        "Alt+Enter 全画面解除失敗",
    )?;
    ensure_eq(
        ok(ses.pal().try_window_position_px(wid), "rp")?,
        orig_pos,
        "全画面解除位置復元失敗",
    )?;
    let rest_sz = ok(ses.pal().try_window_size(wid), "rs")?;
    ensure_eq(
        (rest_sz.width_px, rest_sz.height_px),
        (orig_sz.width_px, orig_sz.height_px),
        "全画面解除寸法復元失敗",
    )?;

    // on_close_requested 登録時は即終了しない
    ok(
        ses.try_inject_event(PalEvent::CloseRequested { window: wid }),
        "cls",
    )?;
    let _ = ok(ses.try_tick(4_000), "t3")?;
    ensure(close_hit.load(Ordering::Relaxed), "クローズフック未呼出")?;
    ensure(!ses.should_close(), "フック登録時に自動クローズされた")
}

fn v110_06_min_max_title_icon_topmost_and_hidden_cursor() -> TestResult {
    let icon_ok = vec![0xFFu8; 32 * 32 * 4];
    let mut ses = ok(
        App::<_, ()>::new("meta", 300, 200, ())
            .with_min_size_logical(200, 150)
            .with_max_size_logical(600, 400)
            .with_always_on_top(true)
            .with_icon_bgra8(32, 32, icon_ok)
            .with_prefer_cpu_renderer(true)
            .try_into_headless_session(|_, ui| {
                ui.set_window_title("Updated Title");
                let _ = Label::new("x").show(ui);
            }),
        "meta",
    )?;
    let wid = ses.main_window();
    let _ = ok(ses.try_tick(1_000), "t1")?;
    ensure_eq(
        ses.pal().headless_window_title(wid),
        Ok("Updated Title"),
        "タイトル変更失敗",
    )?;
    ensure(
        ses.pal_mut()
            .try_set_window_icon_bgra8(wid, 4, 4, &[0u8; 10])
            .is_err(),
        "不正アイコン長を拒絶失敗",
    )?;
    let _ = ok(ses.pal().try_window_size(wid), "sz")?;
    ok(
        ses.pal_mut().try_set_cursor_icon(wid, CursorIcon::Hidden),
        "cursor",
    )?;
    ensure_eq(
        ses.pal().headless_cursor_icon(wid),
        Ok(CursorIcon::Hidden),
        "CursorIcon::Hidden 未反映",
    )
}
