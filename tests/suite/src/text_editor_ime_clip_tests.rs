//! `v0.4.0` クリップボード/IME 往復・`TextBox` 編集・水平スクロール検証群です。

use alloc::string::String;
use alloc::vec::Vec;
use core::cell::Cell;

use dotrs_gui::{
    App, AsyncExecutionPolicy, Button, Signal, SizeSpec, TextBox, Theme, Ui, UiMemory,
};
use dotrs_gui_pal::{
    DPI_SCALE_100_Q8_8, GuiPal, KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId,
    WindowVisibility,
};

use crate::{TestCase, TestResult, ensure, ensure_eq};

pub const CASES: &[TestCase] = &[
    (
        "w04_clip_roundtrip_and_ime_rect_lifecycle",
        w04_clip_roundtrip_and_ime_rect_lifecycle,
    ),
    (
        "w04_textbox_editing_word_select_paste_and_history",
        w04_textbox_editing_word_select_paste_and_history,
    ),
    (
        "w04_textbox_narrow_horizontal_scroll_and_home",
        w04_textbox_narrow_horizontal_scroll_and_home,
    ),
];

const WIN: PalWindowId = PalWindowId::from_parts(0, 1);

fn md(w: PalWindowId, x: i32, y: i32, mods: KeyMod) -> PalEvent {
    PalEvent::MouseDown {
        window: w,
        button: MouseButton::Left,
        x_px: x,
        y_px: y,
        modifiers: mods,
    }
}
fn mu(w: PalWindowId, x: i32, y: i32, mods: KeyMod) -> PalEvent {
    PalEvent::MouseUp {
        window: w,
        button: MouseButton::Left,
        x_px: x,
        y_px: y,
        modifiers: mods,
    }
}
fn mv(w: PalWindowId, x: i32, y: i32, mods: KeyMod) -> PalEvent {
    PalEvent::MouseMove {
        window: w,
        x_px: x,
        y_px: y,
        modifiers: mods,
    }
}
fn click_ev(x: i32, y: i32) -> [PalEvent; 3] {
    [
        mv(WIN, x, y, KeyMod::NONE),
        md(WIN, x, y, KeyMod::NONE),
        mu(WIN, x, y, KeyMod::NONE),
    ]
}

fn kd(key: KeyCode, modifiers: KeyMod) -> PalEvent {
    PalEvent::KeyDown {
        window: WIN,
        key,
        modifiers,
        repeat: false,
    }
}

fn type_str(text: &str) -> Vec<PalEvent> {
    text.chars()
        .map(|ch| PalEvent::TextInput { window: WIN, ch })
        .collect()
}

fn check_clip_roundtrip(pal: &mut GuiPal, samples: &[&str], label: &'static str) -> TestResult {
    for &sample in samples {
        pal.try_set_clipboard_text(sample)
            .map_err(|_| "clip 書込失敗")?;
        let got = pal.try_clipboard_text().map_err(|_| "clip 読取失敗")?;
        ensure_eq(got.as_deref(), Some(sample), label)?;
    }
    Ok(())
}

fn w04_clip_roundtrip_and_ime_rect_lifecycle() -> TestResult {
    let samples = [
        "Hello, dotrs-gui!",
        "日本語IMEとクリップボード検証",
        "\u{1F980}\u{20BB7}野家",
    ];
    let mut headless = GuiPal::create_headless(DPI_SCALE_100_Q8_8);
    check_clip_roundtrip(&mut headless, &samples, "Headless クリップボード往復不一致")?;
    let mut default_pal = GuiPal::try_create_default().map_err(|_| "default PAL 失敗")?;
    check_clip_roundtrip(
        &mut default_pal,
        &samples,
        "既定 PAL クリップボード往復不一致",
    )?;

    let tb_sig = Signal::new(String::new());
    let mut session = App::<_, ()>::new("ime-life", 200, 100, tb_sig)
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .try_into_session_with_pal(headless, WindowVisibility::Hidden, |s, ui| {
            TextBox::new(s).size(SizeSpec::fixed(160, 28)).show(ui);
            Button::new("Blur", ())
                .size(SizeSpec::fixed(80, 28))
                .show(ui);
        })
        .map_err(|_| "IME AppSession 失敗")?;

    let _ = session.try_tick(1_000).map_err(|_| "tick1")?;
    let win = session.main_window();
    // TextBox クリックでフォーカス → IME 矩形通知
    for ev in [md(win, 12, 14, KeyMod::NONE), mu(win, 12, 14, KeyMod::NONE)] {
        let _ = session.try_inject_event(ev);
    }
    let _ = session.try_tick(2_000).map_err(|_| "tick2")?;
    let r1 = session.active_ime_cursor_rect().ok_or("IME 矩形未通知")?;
    ensure_eq(
        session.last_ime_cursor_rect(),
        Some(r1),
        "PAL IME 矩形不一致",
    )?;

    // 2 文字入力でキャレット X が 16px (2 * 8px) 増加
    let _ = session.try_inject_event(PalEvent::TextInput {
        window: win,
        ch: 'A',
    });
    let _ = session.try_inject_event(PalEvent::TextInput {
        window: win,
        ch: 'B',
    });
    let _ = session.try_tick(3_000).map_err(|_| "tick3")?;
    let r2 = session
        .active_ime_cursor_rect()
        .ok_or("入力後 IME 矩形消失")?;
    ensure_eq(
        r2.x,
        r1.x.saturating_add(16),
        "IME X 座標のセル幅追従不一致",
    )?;

    // 非テキストの Button へフォーカス移動 → active IME 矩形が None 化
    for ev in [md(win, 12, 40, KeyMod::NONE), mu(win, 12, 40, KeyMod::NONE)] {
        let _ = session.try_inject_event(ev);
    }
    let _ = session.try_tick(4_000).map_err(|_| "tick4")?;
    ensure(
        session.active_ime_cursor_rect().is_none(),
        "非テキスト移動後に IME が None でない",
    )
}

fn w04_textbox_editing_word_select_paste_and_history() -> TestResult {
    let text = Signal::new(String::from("ab日本語"));
    let mut mem = UiMemory::new();
    let run = |m: &mut UiMemory, ev: &[PalEvent], t: u64| {
        let out_sel = Cell::new(None);
        let _ =
            Ui::<()>::try_run_frame(m, 240, 60, DPI_SCALE_100_Q8_8, Theme::dark(), ev, t, |ui| {
                let r = TextBox::new(&text).size(SizeSpec::fixed(200, 28)).show(ui);
                out_sel.set(r.selection_bytes);
            })
            .map_err(|_| "TextBox 失敗")?;
        Ok::<_, &'static str>(out_sel.get())
    };
    let _ = run(&mut mem, &[], 1_000)?;
    let _ = run(&mut mem, &click_ev(8, 14), 2_000)?;
    let _ = run(
        &mut mem,
        &[
            kd(KeyCode::End, KeyMod::NONE),
            kd(KeyCode::Backspace, KeyMod::NONE),
        ],
        3_000,
    )?;
    ensure_eq(text.get().as_str(), "ab日本", "日本語 Backspace 不一致")?;
    let _ = run(
        &mut mem,
        &[
            kd(KeyCode::Home, KeyMod::NONE),
            kd(KeyCode::Delete, KeyMod::NONE),
        ],
        4_000,
    )?;
    ensure_eq(text.get().as_str(), "b日本", "Delete 先頭削除不一致")?;

    // Ctrl+A → Ctrl+C → End → 改行入り Ctrl+V 単一行正規化
    let _ = run(
        &mut mem,
        &[kd(KeyCode::A, KeyMod::CTRL), kd(KeyCode::C, KeyMod::CTRL)],
        5_000,
    )?;
    ensure_eq(
        mem.clipboard_text().as_deref(),
        Some("b日本"),
        "Ctrl+C 不一致",
    )?;
    mem.set_clipboard_buffer(Some(String::from("ABC\r\nDEF")));
    let _ = run(
        &mut mem,
        &[kd(KeyCode::End, KeyMod::NONE), kd(KeyCode::V, KeyMod::CTRL)],
        6_000,
    )?;
    ensure_eq(
        text.get().as_str(),
        "b日本ABCDEF",
        "単一行正規化ペースト不一致",
    )?;

    // Undo / Redo
    let _ = run(&mut mem, &[kd(KeyCode::Z, KeyMod::CTRL)], 7_000)?;
    ensure_eq(text.get().as_str(), "b日本", "Ctrl+Z Undo 不一致")?;
    let _ = run(&mut mem, &[kd(KeyCode::Y, KeyMod::CTRL)], 8_000)?;
    ensure_eq(text.get().as_str(), "b日本ABCDEF", "Ctrl+Y Redo 不一致")?;

    // Cut
    let _ = run(
        &mut mem,
        &[kd(KeyCode::A, KeyMod::CTRL), kd(KeyCode::X, KeyMod::CTRL)],
        9_000,
    )?;
    ensure_eq(text.get().as_str(), "", "Ctrl+X カット不一致")?;
    ensure_eq(
        mem.clipboard_text().as_deref(),
        Some("b日本ABCDEF"),
        "Cut クリップ不一致",
    )?;

    // ダブルクリック単語選択
    text.set(String::from("alpha beta"));
    let _ = run(&mut mem, &[], 10_000)?;
    let _ = run(&mut mem, &click_ev(16, 14), 100_000)?;
    let sel = run(&mut mem, &click_ev(16, 14), 200_000)?;
    ensure_eq(sel, Some((0, 5)), "ダブルクリック単語選択不一致")
}

fn w04_textbox_narrow_horizontal_scroll_and_home() -> TestResult {
    let text = Signal::new(String::new());
    let mut mem = UiMemory::new();
    let run = |m: &mut UiMemory, ev: &[PalEvent], t: u64| {
        Ui::<()>::try_run_frame(m, 100, 48, DPI_SCALE_100_Q8_8, Theme::dark(), ev, t, |ui| {
            TextBox::new(&text).size(SizeSpec::fixed(48, 28)).show(ui);
        })
        .map_err(|_| "狭幅 TextBox 失敗")
    };
    let _ = run(&mut mem, &[], 1_000)?;
    let _ = run(&mut mem, &click_ev(10, 14), 2_000)?;
    let out = run(&mut mem, &type_str("0123456789abcdefghij"), 3_000)?;
    let ime = out.ime_spot_px.ok_or("狭幅 IME 矩形欠落")?;
    ensure(
        ime.x >= 6 && ime.x <= 42,
        "狭幅 TextBox の IME 座標が枠外へ逸脱",
    )?;
    let home_out = run(&mut mem, &[kd(KeyCode::Home, KeyMod::NONE)], 4_000)?;
    let ime_home = home_out.ime_spot_px.ok_or("Home 後 IME 矩形欠落")?;
    ensure_eq(ime_home.x, 6, "Home で scroll_x が 0 へ戻りません")
}
