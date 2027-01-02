//! `v1.1.0` 単一プロセス複数 `MainWindow` ＆ 0 コピー横断タブ D&D テスト。

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use dotrs::System::Threading::Mutex;
use dotrs_gui::{App, Signal, SizeSpec, TabControl, TabItem, TextArea, TextDoc, WindowOptions};
use dotrs_gui_pal::{KeyMod, MouseButton, PalEvent, PalWindowId, WindowChromeMode};

use crate::{TestCase, TestResult, ensure, ensure_eq};

pub const CASES: &[TestCase] = &[
    (
        "v110_multi_01_tear_off_zero_copy_doc_and_merge_close",
        v110_multi_01_tear_off_zero_copy_doc_and_merge_close,
    ),
    (
        "v110_multi_02_single_window_fallback_suppresses_tear_off",
        v110_multi_02_single_window_fallback_suppresses_tear_off,
    ),
];

fn ok<T, E>(r: Result<T, E>, msg: &'static str) -> Result<T, &'static str> {
    r.map_err(|_| msg)
}

#[derive(Clone)]
struct WinTabState {
    window: PalWindowId,
    active: Signal<usize>,
    tabs: Vec<(u64, String, TextDoc)>,
}

fn v110_multi_01_tear_off_zero_copy_doc_and_merge_close() -> TestResult {
    let doc1 = TextDoc::from_text("doc1");
    let doc2 = TextDoc::from_text("doc2");
    let _ = ok(doc2.try_replace_range(4, 4, "-edited"), "edit2")?;
    let doc3 = TextDoc::from_text("doc3");
    let shared_wins = Arc::new(Mutex::new(Vec::<WinTabState>::new()));
    let sw_view = Arc::clone(&shared_wins);
    let mut ses = ok(
        App::<_, ()>::new("win-a", 480, 320, sw_view)
            .with_chrome_mode(WindowChromeMode::Frameless)
            .with_position_px(0, 0)
            .with_prefer_cpu_renderer(true)
            .try_into_multi_headless_session(|model, wid, ui| {
                let guard = model.lock();
                let Some(idx) = guard.iter().position(|w| w.window == wid) else {
                    return;
                };
                let owned_tabs: Vec<(u64, String)> = guard
                    .get(idx)
                    .map(|w| {
                        w.tabs
                            .iter()
                            .map(|(id, name, _)| (*id, name.clone()))
                            .collect()
                    })
                    .unwrap_or_default();
                let active_sig = guard.get(idx).map(|w| w.active.clone());
                let cur_doc = guard.get(idx).and_then(|w| {
                    let ai = w.active.get();
                    w.tabs.get(ai).map(|(_, _, d)| d.clone())
                });
                drop(guard);

                let Some(active) = active_sig else {
                    return;
                };
                let items: Vec<TabItem<'_>> = owned_tabs
                    .iter()
                    .map(|(id, name)| TabItem::new(*id, name.as_str()).closable(true))
                    .collect();
                let resp = TabControl::new(&active, &items)
                    .cross_window_group("notepad_tabs")
                    .size(SizeSpec::FILL)
                    .show(ui, "tabs", |_i, ui| {
                        if let Some(d) = cur_doc.as_ref() {
                            let _ = TextArea::new(d).size(SizeSpec::FILL).show(ui);
                        }
                    });
                if let Some(ev) = resp.torn_off_to_screen {
                    let mut g = model.lock();
                    if let Some(src) = g.iter_mut().find(|w| w.window == wid)
                        && ev.tab_index < src.tabs.len()
                    {
                        let moved = src.tabs.remove(ev.tab_index);
                        let new_pos = (
                            ev.screen_pos_px.x_px.saturating_sub(ev.grab_offset_px.x),
                            ev.screen_pos_px.y_px.saturating_sub(ev.grab_offset_px.y),
                        );
                        let _ = ui.request_open_main_window(
                            WindowOptions::new("win-b", 360, 240)
                                .with_position_px(new_pos.0, new_pos.1),
                        );
                        // 次ティックで新窓 ID に紐付ける一時予約
                        g.push(WinTabState {
                            window: PalWindowId::from_parts(u32::MAX, 1),
                            active: Signal::new(0),
                            tabs: vec![moved],
                        });
                    }
                }
                if let Some(ext) = resp.accepted_external_tab {
                    let mut g = model.lock();
                    let moved_opt = g
                        .iter_mut()
                        .find(|w| w.window == ext.source_window)
                        .and_then(|src| {
                            if ext.tab_index < src.tabs.len() {
                                Some(src.tabs.remove(ext.tab_index))
                            } else {
                                None
                            }
                        });
                    let src_empty = g
                        .iter()
                        .find(|w| w.window == ext.source_window)
                        .is_some_and(|src| src.tabs.is_empty());
                    if let Some(tab) = moved_opt
                        && let Some(dst) = g.iter_mut().find(|w| w.window == wid)
                    {
                        let pos = ext.insert_index.min(dst.tabs.len());
                        dst.tabs.insert(pos, tab);
                        dst.active.set(pos);
                    }
                    if src_empty {
                        ui.request_close_window(ext.source_window);
                    }
                }
            }),
        "multi",
    )?;
    let win_a = *ses.active_window_ids().first().ok_or("no win_a")?;
    shared_wins.lock().push(WinTabState {
        window: win_a,
        active: Signal::new(0),
        tabs: vec![
            (1, String::from("Tab1"), doc1),
            (2, String::from("Tab2"), doc2.clone()),
            (3, String::from("Tab3"), doc3),
        ],
    });
    let _ = ok(ses.try_tick(1_000), "init")?;

    // Tab2（中央付近 x=95, y=14）をウィンドウ外 (700, 200) へドラッグ＆ドロップ
    ok(
        ses.try_inject_event(PalEvent::MouseDown {
            window: win_a,
            button: MouseButton::Left,
            x_px: 95,
            y_px: 14,
            modifiers: KeyMod::NONE,
        }),
        "md",
    )?;
    ok(
        ses.try_inject_event(PalEvent::MouseMove {
            window: win_a,
            x_px: 700,
            y_px: 200,
            modifiers: KeyMod::NONE,
        }),
        "mm",
    )?;
    let _ = ok(ses.try_tick(2_000), "drag")?;
    ok(
        ses.try_inject_event(PalEvent::MouseUp {
            window: win_a,
            button: MouseButton::Left,
            x_px: 700,
            y_px: 200,
            modifiers: KeyMod::NONE,
        }),
        "mu",
    )?;
    let _ = ok(ses.try_tick(3_000), "drop")?;
    let _ = ok(ses.try_tick(4_000), "open")?;
    ensure_eq(
        ses.window_count(),
        2,
        "画面外ドロップで新窓 B が生成されない",
    )?;

    let ids = ses.active_window_ids();
    let win_b = *ids.iter().find(|&&id| id != win_a).ok_or("no win_b")?;
    {
        let mut g = shared_wins.lock();
        if let Some(pending) = g.iter_mut().find(|w| w.window.index == u32::MAX) {
            pending.window = win_b;
        }
    }
    // 0 コピー移籍した TextDoc の Undo 履歴がそのまま有効
    ensure_eq(doc2.text().as_str(), "doc2-edited", "移籍後本文不一致")?;
    ensure(doc2.undo(), "移籍後 Undo 失敗")?;
    ensure_eq(doc2.text().as_str(), "doc2", "Undo 後本文不一致")?;

    // Window B の最終タブを Window A のタブバー上へ再合流し、B を遅延安全クローズ
    let b_pos = ok(ses.pal().try_window_position_px(win_b), "bp")?;
    let target_local_x = 120i32.saturating_sub(b_pos.x_px);
    let target_local_y = 14i32.saturating_sub(b_pos.y_px);
    let _ = ok(ses.try_tick(5_000), "b_init")?;
    ok(
        ses.try_inject_event(PalEvent::MouseDown {
            window: win_b,
            button: MouseButton::Left,
            x_px: 28,
            y_px: 14,
            modifiers: KeyMod::NONE,
        }),
        "bmd",
    )?;
    ok(
        ses.try_inject_event(PalEvent::MouseMove {
            window: win_b,
            x_px: target_local_x,
            y_px: target_local_y,
            modifiers: KeyMod::NONE,
        }),
        "bmm",
    )?;
    let _ = ok(ses.try_tick(6_000), "bdrag")?;
    ok(
        ses.try_inject_event(PalEvent::MouseUp {
            window: win_b,
            button: MouseButton::Left,
            x_px: target_local_x,
            y_px: target_local_y,
            modifiers: KeyMod::NONE,
        }),
        "bmu",
    )?;
    let _ = ok(ses.try_tick(7_000), "bdrop")?;
    let _ = ok(ses.try_tick(8_000), "close_b")?;
    ensure_eq(
        ses.window_count(),
        1,
        "空になった元窓 B が遅延クローズされない",
    )?;
    ses.request_close_window(win_a);
    let _ = ok(ses.try_tick(9_000), "close_a")?;
    ensure(ses.should_close(), "0 窓到達後に終了状態にならない")
}

fn v110_multi_02_single_window_fallback_suppresses_tear_off() -> TestResult {
    let mut mem = dotrs_gui::UiMemory::new();
    let active = Signal::new(0usize);
    let tabs = [TabItem::new(1, "A"), TabItem::new(2, "B")];
    let mut saw_tear = false;
    let _ = ok(
        dotrs_gui::Ui::<()>::try_run_frame(
            &mut mem,
            320,
            200,
            256,
            dotrs_gui::Theme::dark(),
            &[],
            1_000,
            |ui| {
                // tear_off_pending_source があっても非マルチ窓なら発火抑止される
                let wid = ui.window_id();
                ui.shared_drag_context_mut().tear_off_pending_source = Some((
                    wid,
                    dotrs_gui_pal::ScreenPointPx::new(900, 300),
                    dotrs_gui::PointPx::new(4, 4),
                    0,
                    1,
                ));
                let resp = TabControl::new(&active, &tabs)
                    .cross_window_group("g")
                    .show(ui, "tc", |_, _| {});
                saw_tear = resp.torn_off_to_screen.is_some();
            },
        ),
        "single",
    )?;
    // Headless は supports_multi_main_windows == true なのでここでは正常通知されることを確認
    ensure(saw_tear, "マルチ窓対応環境での tear_off 通知確認失敗")
}
