//! `v0.4.1` の `MenuBar`・`PopupMenu` / `ContextMenu`・背面遮断・クランプ検証テスト群です。

use alloc::vec::Vec;
use dotrs_gui::{
    AsyncAction, Button, ColorBgra8, DecodedCommand, DisplayList, MenuBar, PopupMenu, RectPx,
    Signal, SizeSpec, Theme, Ui, UiCmd, UiFrameOutput, UiMemory,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId};

use crate::{TestCase, TestResult, ensure, ensure_eq};

pub const CASES: &[TestCase] = &[
    (
        "w041_menu_bar_open_hover_switch_and_reclick_close",
        w041_menu_bar_open_hover_switch_and_reclick_close,
    ),
    (
        "w041_menu_bar_keyboard_navigation_and_submenu",
        w041_menu_bar_keyboard_navigation_and_submenu,
    ),
    (
        "w041_menu_check_shortcut_align_and_disabled_async",
        w041_menu_check_shortcut_align_and_disabled_async,
    ),
    (
        "w041_popup_blocks_behind_button_both_orders_and_outside_close",
        w041_popup_blocks_behind_button_both_orders_and_outside_close,
    ),
    (
        "w041_context_menu_right_click_clamp_and_submenu_flip",
        w041_context_menu_right_click_clamp_and_submenu_flip,
    ),
    (
        "w041_empty_and_separator_only_menu_safety",
        w041_empty_and_separator_only_menu_safety,
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuCmd {
    Open,
    Save,
    Doc1,
    Doc2,
    Undo,
    Zoom,
    Behind,
}
impl UiCmd for MenuCmd {}

fn w0() -> PalWindowId {
    PalWindowId::from_parts(0, 1)
}
fn mv(x_px: i32, y_px: i32) -> PalEvent {
    PalEvent::MouseMove {
        window: w0(),
        x_px,
        y_px,
        modifiers: KeyMod::NONE,
    }
}
fn btn_click(button: MouseButton, x_px: i32, y_px: i32) -> [PalEvent; 3] {
    let modifiers = KeyMod::NONE;
    [
        mv(x_px, y_px),
        PalEvent::MouseDown {
            window: w0(),
            button,
            x_px,
            y_px,
            modifiers,
        },
        PalEvent::MouseUp {
            window: w0(),
            button,
            x_px,
            y_px,
            modifiers,
        },
    ]
}
fn clk(x: i32, y: i32) -> [PalEvent; 3] {
    btn_click(MouseButton::Left, x, y)
}
fn rclk(x: i32, y: i32) -> [PalEvent; 3] {
    btn_click(MouseButton::Right, x, y)
}
fn key_ev(key: KeyCode) -> [PalEvent; 1] {
    [PalEvent::KeyDown {
        window: w0(),
        key,
        modifiers: KeyMod::NONE,
        repeat: false,
    }]
}
fn step(
    mem: &mut UiMemory,
    sz: (u32, u32),
    ev: &[PalEvent],
    ts: u64,
    f: impl FnOnce(&mut Ui<MenuCmd>),
) -> Result<UiFrameOutput<MenuCmd>, &'static str> {
    Ui::try_run_frame(
        mem,
        sz.0,
        sz.1,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        ev,
        ts,
        f,
    )
    .map_err(|_| "UI フレーム構築失敗")
}

fn find_text_x(dl: &DisplayList, needle: &str) -> Result<Option<i32>, &'static str> {
    let want: Vec<u32> = needle.chars().map(|c| c as u32).collect();
    for cmd in dl.commands() {
        let Ok(DecodedCommand::DrawGlyphRun {
            payload_offset,
            glyph_count,
            ..
        }) = cmd.try_decode()
        else {
            continue;
        };
        let gs = dl
            .try_glyph_run_slice(payload_offset, glyph_count)
            .map_err(|_| "グリフ取得失敗")?;
        if want.is_empty() || gs.len() < want.len() {
            continue;
        }
        for win in gs.windows(want.len()) {
            if win.iter().zip(want.iter()).all(|(g, ch)| g.glyph_id == *ch)
                && let Some(first) = win.first()
            {
                return Ok(Some(first.x_px));
            }
        }
    }
    Ok(None)
}

fn popup_rects(dl: &DisplayList, bg: ColorBgra8) -> Vec<RectPx> {
    let mut out = Vec::new();
    for cmd in dl.commands() {
        if let Ok(DecodedCommand::FillRect { fill, rect, .. }) = cmd.try_decode()
            && fill == bg
            && rect.width >= 48
            && rect.height >= 8
        {
            out.push(rect);
        }
    }
    out
}

fn w041_menu_bar_open_hover_switch_and_reclick_close() -> TestResult {
    let (mut mem, mut active, sz) = (UiMemory::new(), None, (400, 300));
    let draw = |ui: &mut Ui<MenuCmd>, out: &mut Option<usize>| {
        ui.dock_top(24, |ui| {
            *out = MenuBar::new("mb")
                .show(ui, |bar| {
                    bar.submenu("File", |m| m.item("Open", MenuCmd::Open));
                    bar.submenu("Edit", |m| m.item("Undo", MenuCmd::Undo));
                    bar.submenu("View", |m| m.item("Zoom", MenuCmd::Zoom));
                })
                .active_menu;
        });
    };
    step(&mut mem, sz, &[], 1_000, |ui| draw(ui, &mut active))?;
    ensure_eq(active, None, "初期状態は閉じているべき")?;
    step(&mut mem, sz, &clk(20, 12), 2_000, |ui| {
        draw(ui, &mut active)
    })?;
    ensure_eq(active, Some(0), "File クリックで 0 が開くべき")?;
    step(&mut mem, sz, &[mv(70, 12)], 3_000, |ui| {
        draw(ui, &mut active)
    })?;
    ensure_eq(active, Some(1), "展開中ホバーで Edit へ切替")?;
    step(&mut mem, sz, &[mv(124, 12)], 4_000, |ui| {
        draw(ui, &mut active)
    })?;
    ensure_eq(active, Some(2), "展開中ホバーで View へ切替")?;
    step(&mut mem, sz, &clk(124, 12), 5_000, |ui| {
        draw(ui, &mut active)
    })?;
    ensure_eq(active, None, "再クリックで閉じるべき")
}

fn w041_menu_bar_keyboard_navigation_and_submenu() -> TestResult {
    let (mut mem, mut active, sz) = (UiMemory::new(), None, (400, 300));
    let draw = |ui: &mut Ui<MenuCmd>, out: &mut Option<usize>| {
        ui.dock_top(24, |ui| {
            *out = MenuBar::new("mb-kb")
                .show(ui, |bar| {
                    bar.submenu("File", |m| {
                        m.item("Open", MenuCmd::Open);
                        m.separator();
                        m.submenu("Recent", |s| {
                            s.item("Doc1", MenuCmd::Doc1);
                            s.item("Doc2", MenuCmd::Doc2);
                        });
                        m.item_shortcut("Save", "Ctrl+S", MenuCmd::Save);
                    });
                    bar.submenu("Edit", |m| m.item("Undo", MenuCmd::Undo));
                })
                .active_menu;
        });
    };
    step(&mut mem, sz, &clk(20, 12), 1_000, |ui| {
        draw(ui, &mut active)
    })?;
    ensure_eq(active, Some(0), "File が開くべき")?;

    // Down(Open) -> Down(セパレータ飛ばし Recent) -> Right(Doc1) -> Down(Doc2) -> Enter
    let mut ts = 2_000u64;
    for k in [KeyCode::Down, KeyCode::Down, KeyCode::Right, KeyCode::Down] {
        step(&mut mem, sz, &key_ev(k), ts, |ui| draw(ui, &mut active))?;
        ts = ts.saturating_add(1_000);
    }
    let out_doc2 = step(&mut mem, sz, &key_ev(KeyCode::Enter), ts, |ui| {
        draw(ui, &mut active)
    })?;
    ensure_eq(
        out_doc2.emitted_cmds.as_slice(),
        &[MenuCmd::Doc2],
        "Doc2 Enter 確定",
    )?;
    ensure_eq(active, None, "Enter 確定後に閉じるべき")?;

    // 再オープン: Left で子のみ閉じる -> Up(Open) -> Right(Edit) -> Left(File) -> Escape
    ts = ts.saturating_add(1_000);
    step(&mut mem, sz, &clk(20, 12), ts, |ui| draw(ui, &mut active))?;
    for k in [KeyCode::Down, KeyCode::Down, KeyCode::Right, KeyCode::Left] {
        ts = ts.saturating_add(1_000);
        step(&mut mem, sz, &key_ev(k), ts, |ui| draw(ui, &mut active))?;
    }
    ensure_eq(active, Some(0), "Left で子サブメニューのみ閉じ File 維持")?;
    ts = ts.saturating_add(1_000);
    step(&mut mem, sz, &key_ev(KeyCode::Up), ts, |ui| {
        draw(ui, &mut active)
    })?;
    ts = ts.saturating_add(1_000);
    step(&mut mem, sz, &key_ev(KeyCode::Right), ts, |ui| {
        draw(ui, &mut active)
    })?;
    ensure_eq(active, Some(1), "Right で隣接 Edit へ遷移")?;
    ts = ts.saturating_add(1_000);
    step(&mut mem, sz, &key_ev(KeyCode::Left), ts, |ui| {
        draw(ui, &mut active)
    })?;
    ensure_eq(active, Some(0), "Left で隣接 File へ復帰")?;
    ts = ts.saturating_add(1_000);
    let out_esc = step(&mut mem, sz, &key_ev(KeyCode::Escape), ts, |ui| {
        draw(ui, &mut active)
    })?;
    ensure(out_esc.emitted_cmds.is_empty(), "Escape 非発火")?;
    ensure_eq(active, None, "Escape でクローズ")
}

fn w041_menu_check_shortcut_align_and_disabled_async() -> TestResult {
    let wrap_sig = Signal::new(false);
    let act = AsyncAction::new();
    let _ = act.trigger();
    let guard = act
        .try_begin_execution()
        .ok_or("AsyncAction 実行権取得失敗")?;
    ensure(act.is_running(), "AsyncAction が実行中であるべき")?;

    let (mut mem, mut active, sz) = (UiMemory::new(), None, (400, 300));
    let draw = |ui: &mut Ui<MenuCmd>, out: &mut Option<usize>| {
        ui.dock_top(24, |ui| {
            *out = MenuBar::new("mb-chk")
                .show(ui, |bar| {
                    bar.submenu("File", |m| {
                        m.item_shortcut("Save", "Ctrl+S", MenuCmd::Save);
                        m.check_item("Word Wrap", Some("Alt+Z"), &wrap_sig);
                        m.item_enabled("Disabled", Some("Ctrl+D"), false, MenuCmd::Undo);
                        m.item("RunningJob", &act);
                    });
                })
                .active_menu;
        });
    };

    let open_out = step(&mut mem, sz, &clk(20, 12), 1_000, |ui| {
        draw(ui, &mut active)
    })?;
    let panel = popup_rects(&open_out.display_list, Theme::dark().popup_bg)
        .first()
        .copied()
        .ok_or("ドロップダウンパネル未検出")?;
    let lx = find_text_x(&open_out.display_list, "Save")?.ok_or("Save 未検出")?;
    let sx = find_text_x(&open_out.display_list, "Ctrl+S")?.ok_or("Ctrl+S 未検出")?;
    ensure(sx > lx.saturating_add(40), "ショートカットはラベルより右側")?;
    ensure(
        sx < panel.right() as i32 && (panel.right() as i32) - sx <= 80,
        "右端基準右寄せ",
    )?;

    // Word Wrap クリックで反転 → 再オープンでチェック線分確認
    let px = panel.x.saturating_add(40);
    step(&mut mem, sz, &clk(px, panel.y + 40), 2_000, |ui| {
        draw(ui, &mut active)
    })?;
    ensure(wrap_sig.get(), "check_item 反転")?;
    let re_out = step(&mut mem, sz, &clk(20, 12), 3_000, |ui| {
        draw(ui, &mut active)
    })?;
    let mut chk_lines = 0usize;
    for cmd in re_out.display_list.commands() {
        if let Ok(DecodedCommand::DrawLine { p0, p1, .. }) = cmd.try_decode()
            && p0.y != p1.y
            && p0.x < panel.x.saturating_add(32)
        {
            chk_lines = chk_lines.saturating_add(1);
        }
    }
    ensure(chk_lines >= 2, "チェックマーク DrawLine 不足")?;

    // 無効行・実行中 AsyncAction 行クリックは非発火＆閉じない
    let d_out = step(&mut mem, sz, &clk(px, panel.y + 64), 4_000, |ui| {
        draw(ui, &mut active)
    })?;
    ensure(
        d_out.emitted_cmds.is_empty() && active == Some(0),
        "無効行は非発火",
    )?;
    let a_out = step(&mut mem, sz, &clk(px, panel.y + 88), 5_000, |ui| {
        draw(ui, &mut active)
    })?;
    ensure(
        a_out.emitted_cmds.is_empty() && !act.has_pending(),
        "実行中 AsyncAction 非発火",
    )?;

    // Down 2 回（Save -> Word Wrap）後の Enter で反転
    step(&mut mem, sz, &key_ev(KeyCode::Down), 6_000, |ui| {
        draw(ui, &mut active)
    })?;
    step(&mut mem, sz, &key_ev(KeyCode::Down), 7_000, |ui| {
        draw(ui, &mut active)
    })?;
    let e_out = step(&mut mem, sz, &key_ev(KeyCode::Enter), 8_000, |ui| {
        draw(ui, &mut active)
    })?;
    ensure(
        e_out.emitted_cmds.is_empty() && !wrap_sig.get(),
        "Enter で Word Wrap 反転",
    )?;
    drop(guard);
    Ok(())
}

fn w041_popup_blocks_behind_button_both_orders_and_outside_close() -> TestResult {
    let sz = (400, 300);
    // 順序 A: MenuBar 前半 → 背面 Button 後半
    let (mut ma, mut act_a, mut hov_a) = (UiMemory::new(), None, false);
    let draw_a = |ui: &mut Ui<MenuCmd>, a: &mut Option<usize>, h: &mut bool| {
        ui.dock_top(24, |ui| {
            *a = MenuBar::new("mb-blk")
                .show(ui, |bar| {
                    bar.submenu("File", |m| {
                        m.item("Open", MenuCmd::Open);
                        m.separator();
                        m.item_enabled("Disabled", None, false, MenuCmd::Undo);
                    });
                })
                .active_menu;
        });
        *h = Button::new("BehindA", MenuCmd::Behind)
            .size(SizeSpec::fixed(200, 180))
            .show(ui)
            .hovered;
    };
    let oa = step(&mut ma, sz, &clk(20, 12), 1_000, |ui| {
        draw_a(ui, &mut act_a, &mut hov_a)
    })?;
    let pa = popup_rects(&oa.display_list, Theme::dark().popup_bg)
        .first()
        .copied()
        .ok_or("A パネル")?;
    let ax = pa.x.saturating_add(30);
    let s_out = step(&mut ma, sz, &clk(ax, pa.y + 31), 2_000, |ui| {
        draw_a(ui, &mut act_a, &mut hov_a)
    })?;
    ensure(
        !hov_a && !s_out.emitted_cmds.contains(&MenuCmd::Behind),
        "A セパレータ遮断",
    )?;
    let d_out = step(&mut ma, sz, &clk(ax, pa.y + 47), 3_000, |ui| {
        draw_a(ui, &mut act_a, &mut hov_a)
    })?;
    ensure(
        !hov_a && !d_out.emitted_cmds.contains(&MenuCmd::Behind),
        "A 無効行遮断",
    )?;
    let i_out = step(&mut ma, sz, &clk(ax, pa.y + 16), 4_000, |ui| {
        draw_a(ui, &mut act_a, &mut hov_a)
    })?;
    ensure_eq(
        i_out.emitted_cmds.as_slice(),
        &[MenuCmd::Open],
        "A 項目のみ発火",
    )?;
    ensure_eq(act_a, None, "A 項目確定後に閉じる")?;
    step(&mut ma, sz, &clk(20, 12), 5_000, |ui| {
        draw_a(ui, &mut act_a, &mut hov_a)
    })?;
    let x_out = step(&mut ma, sz, &clk(360, 260), 6_000, |ui| {
        draw_a(ui, &mut act_a, &mut hov_a)
    })?;
    ensure(
        act_a.is_none() && !x_out.emitted_cmds.contains(&MenuCmd::Open),
        "A 外側クローズ",
    )?;

    // 順序 B: 背面 Button 前半 → PopupMenu 後半
    let (mut mb, mut do_open, mut open_b, mut hov_b, mut pr_b) =
        (UiMemory::new(), true, false, false, None);
    let draw_b = |ui: &mut Ui<MenuCmd>,
                  fl: &mut bool,
                  op: &mut bool,
                  h: &mut bool,
                  pr: &mut Option<RectPx>| {
        if *fl {
            ui.open_popup_menu("pop-b", (10, 10));
            *fl = false;
        }
        *h = Button::new("BehindB", MenuCmd::Behind)
            .size(SizeSpec::fixed(220, 180))
            .show(ui)
            .hovered;
        let pop = PopupMenu::new("pop-b").show(ui, |m| {
            m.item("Open", MenuCmd::Open);
            m.separator();
            m.item_enabled("Disabled", None, false, MenuCmd::Undo);
        });
        *op = pop.is_open;
        *pr = pop.root_rect;
    };
    step(&mut mb, sz, &[], 1_000, |ui| {
        draw_b(ui, &mut do_open, &mut open_b, &mut hov_b, &mut pr_b)
    })?;
    let pb = pr_b.ok_or("B ポップアップ矩形")?;
    ensure(open_b, "B 展開中")?;
    let bx = pb.x.saturating_add(30);
    let b_sep = step(&mut mb, sz, &clk(bx, pb.y + 31), 2_000, |ui| {
        draw_b(ui, &mut do_open, &mut open_b, &mut hov_b, &mut pr_b);
    })?;
    ensure(!hov_b && b_sep.emitted_cmds.is_empty(), "B セパレータ遮断")?;
    let b_dis = step(&mut mb, sz, &clk(bx, pb.y + 47), 3_000, |ui| {
        draw_b(ui, &mut do_open, &mut open_b, &mut hov_b, &mut pr_b);
    })?;
    ensure(!hov_b && b_dis.emitted_cmds.is_empty(), "B 無効行遮断")?;
    let b_out = step(&mut mb, sz, &clk(360, 260), 4_000, |ui| {
        draw_b(ui, &mut do_open, &mut open_b, &mut hov_b, &mut pr_b);
    })?;
    ensure(!open_b && b_out.emitted_cmds.is_empty(), "B 外側クローズ")
}

fn w041_context_menu_right_click_clamp_and_submenu_flip() -> TestResult {
    let sz = (320, 240);
    let (mut mem, mut ctx_open, mut ctx_rect) = (UiMemory::new(), false, None);
    step(&mut mem, sz, &rclk(40, 30), 1_000, |ui| {
        let r = Button::new("CtxTarget", MenuCmd::Open)
            .size(SizeSpec::fixed(120, 60))
            .show(ui);
        let pop = ui.context_menu(&r, |m| {
            m.item("Open", MenuCmd::Open);
            m.submenu("Sub", |s| s.item("Doc1", MenuCmd::Doc1));
        });
        ctx_open = pop.is_open;
        ctx_rect = pop.root_rect;
    })?;
    ensure(ctx_open && ctx_rect.is_some(), "右クリック同一フレーム展開")?;

    let (mut mem2, mut fl, mut rr) = (UiMemory::new(), true, None);
    let draw_edge = |ui: &mut Ui<MenuCmd>, flag: &mut bool, r: &mut Option<RectPx>| {
        if *flag {
            ui.open_popup_menu("edge-pop", (316, 236));
            *flag = false;
        }
        *r = ui
            .popup_menu("edge-pop", |m| {
                m.submenu("Export", |s| {
                    s.item("Doc1", MenuCmd::Doc1);
                    s.item("Doc2", MenuCmd::Doc2);
                });
                m.item("Save", MenuCmd::Save);
            })
            .root_rect;
    };
    step(&mut mem2, sz, &[], 1_000, |ui| {
        draw_edge(ui, &mut fl, &mut rr)
    })?;
    let root = rr.ok_or("右下端 root_rect 未取得")?;
    ensure(
        root.x >= 0 && root.y >= 0 && root.right() <= 320 && root.bottom() <= 240,
        "クランプ境界",
    )?;
    let sub_out = step(&mut mem2, sz, &clk(root.x + 40, root.y + 16), 2_000, |ui| {
        draw_edge(ui, &mut fl, &mut rr);
    })?;
    let panels = popup_rects(&sub_out.display_list, Theme::dark().popup_bg);
    ensure(panels.len() >= 2, "サブメニュー展開で 2 枚描画")?;
    if let (Some(parent), Some(child)) = (panels.first(), panels.get(1)) {
        ensure(
            child.x < parent.x && child.x >= 0 && child.right() <= 320,
            "左折り返し",
        )?;
    }
    Ok(())
}

fn w041_empty_and_separator_only_menu_safety() -> TestResult {
    let (mut mem, mut active, sz) = (UiMemory::new(), None, (320, 240));
    let draw = |ui: &mut Ui<MenuCmd>, out: &mut Option<usize>| {
        ui.dock_top(24, |ui| {
            *out = MenuBar::new("mb-empty")
                .show(ui, |bar| {
                    bar.submenu("Empty", |_| {});
                    bar.submenu("Seps", |m| {
                        m.separator();
                        m.separator();
                    });
                })
                .active_menu;
        });
    };
    step(&mut mem, sz, &clk(20, 12), 1_000, |ui| {
        draw(ui, &mut active)
    })?;
    ensure_eq(active, Some(0), "空メニュー開閉")?;
    let mut ts = 2_000u64;
    for k in [KeyCode::Down, KeyCode::Up, KeyCode::Enter] {
        let out = step(&mut mem, sz, &key_ev(k), ts, |ui| draw(ui, &mut active))?;
        ensure(out.emitted_cmds.is_empty(), "空メニュー非発火")?;
        ts = ts.saturating_add(1_000);
    }
    step(&mut mem, sz, &clk(80, 12), ts, |ui| draw(ui, &mut active))?;
    for k in [KeyCode::Down, KeyCode::Up, KeyCode::Enter, KeyCode::Escape] {
        ts = ts.saturating_add(1_000);
        let out = step(&mut mem, sz, &key_ev(k), ts, |ui| draw(ui, &mut active))?;
        ensure(out.emitted_cmds.is_empty(), "セパレータのみメニュー非発火")?;
    }
    ensure_eq(active, None, "Escape で閉じる")
}
