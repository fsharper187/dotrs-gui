//! `v1.1.0` 4 辺 `Insets` / `DockStyle`・伸縮統一・`Tab` / `Esc` / IME・`FilesDropped` 検証。

use alloc::string::String;
use alloc::vec;

use dotrs_gui::{
    Button, CanvasState, CanvasView, ColorPicker, ColorPickerState, DockStyle, GroupBox, Insets,
    Margin, Padding, Panel, PropertyEntry, PropertyGrid, PropertyGridState, Signal, SizeSpec,
    TextArea, TextBox, TextDoc, Theme, Ui, UiMemory,
};
use dotrs_gui_pal::{
    DPI_SCALE_100_Q8_8, FileDropQuota, GuiPal, KeyCode, KeyMod, PalEvent, PalWindowId,
};

use crate::{TestCase, TestResult, ensure, ensure_eq};

pub const CASES: &[TestCase] = &[
    (
        "v110_layout_01_insets_dock_auto_stretch_and_resize",
        v110_layout_01_insets_dock_auto_stretch_and_resize,
    ),
    (
        "v110_input_02_tab_hierarchy_escape_and_focus_clear",
        v110_input_02_tab_hierarchy_escape_and_focus_clear,
    ),
    (
        "v110_ime_03_preedit_non_destructive_and_key_pass_through",
        v110_ime_03_preedit_non_destructive_and_key_pass_through,
    ),
    (
        "v110_drop_04_file_drop_quota_and_dropped_files_here",
        v110_drop_04_file_drop_quota_and_dropped_files_here,
    ),
];

fn ok<T, E>(r: Result<T, E>, msg: &'static str) -> Result<T, &'static str> {
    r.map_err(|_| msg)
}

fn v110_layout_01_insets_dock_auto_stretch_and_resize() -> TestResult {
    let mut mem = UiMemory::new();
    let cnv_sig = Signal::new(CanvasState::new());
    let pg_sig = Signal::new(PropertyGridState::new());
    let props = Signal::new(vec![PropertyEntry::bool(1, "G", "B", true)]);
    let clr_sig = Signal::new(ColorPickerState::default());
    let mut got_panel = dotrs_gui::RectPx::default();
    let mut got_group = dotrs_gui::RectPx::default();
    let mut got_canvas = dotrs_gui::RectPx::default();
    let mut got_pg = dotrs_gui::RectPx::default();
    let mut got_clr = dotrs_gui::RectPx::default();

    let _ = ok(
        Ui::<()>::try_run_frame(
            &mut mem,
            800,
            600,
            DPI_SCALE_100_Q8_8,
            Theme::dark(),
            &[],
            1_000,
            |ui| {
                ui.pad(Padding::ltrb(12, 8, 16, 10), |ui| {
                    // 利用可能領域: (12, 8, 772, 582)
                    ui.dock(DockStyle::Left(180), Margin::only_right(8), |ui| {
                        let r = Panel::new().padding_insets((10, 4, 14, 6)).show(ui, |ui| {
                            let g = GroupBox::new("G")
                                .padding_insets(Insets::ltrb(4, 2, 6, 4))
                                .show(ui, |_| {});
                            got_group = g.inner_rect_px;
                        });
                        got_panel = r.inner_rect_px;
                    });
                    ui.dock(DockStyle::Right(220), Margin::only_left(4), |ui| {
                        // .size(SizeSpec::FILL) 無しで自動伸長
                        let _ = PropertyGrid::new(&pg_sig, &props).show(ui);
                        got_pg = ui.avail_rect();
                    });
                    ui.dock(DockStyle::Bottom(140), Margin::ZERO, |ui| {
                        let _ = ColorPicker::new(&clr_sig).show(ui);
                        got_clr = ui.avail_rect();
                    });
                    ui.dock(DockStyle::Fill, Margin::ZERO, |ui| {
                        let r = CanvasView::new(&cnv_sig).show(ui, |_| {});
                        got_canvas = dotrs_gui::RectPx::new(
                            r.transform.viewport_origin_px().0,
                            r.transform.viewport_origin_px().1,
                            r.transform.viewport_size_px().0,
                            r.transform.viewport_size_px().1,
                        );
                    });
                });
            },
        ),
        "layout",
    )?;
    ensure_eq(
        got_panel,
        dotrs_gui::RectPx::new(22, 12, 156, 572),
        "Panel 4 辺控除不正",
    )?;
    ensure(
        got_group.width > 0 && got_group.height > 0,
        "GroupBox 内側矩形不正",
    )?;
    ensure(
        got_canvas.width > 300 && got_canvas.height > 350,
        "CanvasView 自動伸長失敗",
    )?;
    ensure_eq(got_pg.width, 220, "PropertyGrid 自動伸長幅不正")?;
    ensure_eq(got_clr.height, 140, "ColorPicker 自動伸長高不正")
}

fn v110_input_02_tab_hierarchy_escape_and_focus_clear() -> TestResult {
    let mut mem = UiMemory::new();
    let wid = PalWindowId::from_parts(0, 1);
    let tb_sig = Signal::new(String::from("ab"));
    let doc = TextDoc::from_text("xy");
    let build = |ui: &mut Ui<()>, accepts_tab: bool| {
        let _ = TextBox::new(&tb_sig).key("tb").show(ui);
        let _ = Button::new("Btn", ()).key("bt").show(ui);
        let _ = TextArea::new(&doc)
            .key("ta")
            .accepts_tab(accepts_tab)
            .size(SizeSpec::fixed(120, 60))
            .show(ui);
    };
    let _ = ok(
        Ui::<()>::try_run_frame(&mut mem, 320, 200, 256, Theme::dark(), &[], 1_000, |ui| {
            build(ui, true)
        }),
        "f1",
    )?;
    // Tab 1 回目 → TextBox フォーカス
    let tab_ev = [PalEvent::KeyDown {
        window: wid,
        key: KeyCode::Tab,
        modifiers: KeyMod::NONE,
        repeat: false,
    }];
    let _ = ok(
        Ui::<()>::try_run_frame(
            &mut mem,
            320,
            200,
            256,
            Theme::dark(),
            &tab_ev,
            2_000,
            |ui| build(ui, true),
        ),
        "t1",
    )?;
    let f_tb = mem.focused_id().ok_or("tb focus なし")?;
    // Esc でフォーカスが外れない
    let esc_ev = [PalEvent::KeyDown {
        window: wid,
        key: KeyCode::Escape,
        modifiers: KeyMod::NONE,
        repeat: false,
    }];
    let _ = ok(
        Ui::<()>::try_run_frame(
            &mut mem,
            320,
            200,
            256,
            Theme::dark(),
            &esc_ev,
            3_000,
            |ui| build(ui, true),
        ),
        "esc",
    )?;
    ensure_eq(mem.focused_id(), Some(f_tb), "Esc でフォーカスが解除された")?;

    // Tab 2 回目 → Button, 3 回目 → TextArea
    let _ = ok(
        Ui::<()>::try_run_frame(
            &mut mem,
            320,
            200,
            256,
            Theme::dark(),
            &tab_ev,
            4_000,
            |ui| build(ui, true),
        ),
        "t2",
    )?;
    let _ = ok(
        Ui::<()>::try_run_frame(
            &mut mem,
            320,
            200,
            256,
            Theme::dark(),
            &tab_ev,
            5_000,
            |ui| build(ui, true),
        ),
        "t3",
    )?;
    let f_ta = mem.focused_id().ok_or("ta focus なし")?;
    // TextArea (accepts_tab=true) で Tab → '\t' 挿入＆フォーカス維持
    let _ = ok(
        Ui::<()>::try_run_frame(
            &mut mem,
            320,
            200,
            256,
            Theme::dark(),
            &tab_ev,
            6_000,
            |ui| build(ui, true),
        ),
        "ta_tab",
    )?;
    ensure_eq(
        mem.focused_id(),
        Some(f_ta),
        "TextArea Tab でフォーカスが移動した",
    )?;
    ensure(
        doc.text().contains('\t'),
        "TextArea にタブ文字が挿入されていない",
    )?;

    // tab_navigation = false 時は巡回抑止
    let _ = ok(
        Ui::<()>::try_run_frame(&mut mem, 320, 200, 256, Theme::dark(), &[], 6_500, |ui| {
            ui.set_tab_navigation(false);
            build(ui, false);
        }),
        "tab_off_set",
    )?;
    let _ = ok(
        Ui::<()>::try_run_frame(
            &mut mem,
            320,
            200,
            256,
            Theme::dark(),
            &tab_ev,
            7_000,
            |ui| build(ui, false),
        ),
        "tab_off",
    )?;
    ensure_eq(
        mem.focused_id(),
        Some(f_ta),
        "tab_navigation=false で巡回した",
    )?;

    // フォーカス喪失で修飾キー・押下状態クリア
    let mut is_win_foc = true;
    let mut shift_still_down = true;
    let blur = [
        PalEvent::KeyDown {
            window: wid,
            key: KeyCode::ShiftLeft,
            modifiers: KeyMod::SHIFT,
            repeat: false,
        },
        PalEvent::Focused {
            window: wid,
            focused: false,
        },
    ];
    let _ = ok(
        Ui::<()>::try_run_frame(&mut mem, 320, 200, 256, Theme::dark(), &blur, 8_000, |ui| {
            is_win_foc = ui.is_window_focused();
            ui.control(
                "mod_chk",
                SizeSpec::fixed(40, 20),
                dotrs_gui::Sense::HOVER,
                |ctx, _| {
                    shift_still_down = ctx.modifiers().contains(KeyMod::SHIFT);
                },
            );
            build(ui, true)
        }),
        "blur",
    )?;
    ensure(!is_win_foc, "is_window_focused が false にならない")?;
    ensure(!shift_still_down, "フォーカス喪失で修飾キー未クリア")
}

fn v110_ime_03_preedit_non_destructive_and_key_pass_through() -> TestResult {
    let mut mem = UiMemory::new();
    let wid = PalWindowId::from_parts(0, 1);
    let doc = TextDoc::from_text("BASE");
    let _ = ok(
        Ui::<()>::try_run_frame(&mut mem, 320, 200, 256, Theme::dark(), &[], 1_000, |ui| {
            let _ = TextArea::new(&doc)
                .key("ime_ta")
                .size(SizeSpec::FILL)
                .show(ui);
        }),
        "init",
    )?;
    let _ = ok(
        Ui::<()>::try_run_frame(
            &mut mem,
            320,
            200,
            256,
            Theme::dark(),
            &[PalEvent::KeyDown {
                window: wid,
                key: KeyCode::Tab,
                modifiers: KeyMod::NONE,
                repeat: false,
            }],
            2_000,
            |ui| {
                let _ = TextArea::new(&doc)
                    .key("ime_ta")
                    .size(SizeSpec::FILL)
                    .show(ui);
            },
        ),
        "foc",
    )?;
    let preedit_ev = [
        PalEvent::ImePreedit {
            window: wid,
            text: String::from("へんかんちゅう"),
            target_byte_range: Some((0, 12)),
            cursor_byte: 12,
        },
        PalEvent::KeyDown {
            window: wid,
            key: KeyCode::Escape,
            modifiers: KeyMod::NONE,
            repeat: false,
        },
    ];
    let mut composing = false;
    let out = ok(
        Ui::<()>::try_run_frame(
            &mut mem,
            320,
            200,
            256,
            Theme::dark(),
            &preedit_ev,
            3_000,
            |ui| {
                composing = ui.is_ime_composing();
                let _ = TextArea::new(&doc)
                    .key("ime_ta")
                    .size(SizeSpec::FILL)
                    .show(ui);
            },
        ),
        "preedit",
    )?;
    ensure(composing, "is_ime_composing が true にならない")?;
    ensure_eq(
        doc.text().as_str(),
        "BASE",
        "未確定 IME で確定本文が汚染された",
    )?;
    ensure(
        out.display_list.commands().len() >= 3,
        "IME 下線描画コマンド不足",
    )?;

    // 空 ImePreedit + 確定 TextInput で 1 回だけ挿入される
    let commit = [
        PalEvent::ImePreedit {
            window: wid,
            text: String::new(),
            target_byte_range: None,
            cursor_byte: 0,
        },
        PalEvent::TextInput {
            window: wid,
            ch: '漢',
        },
    ];
    let _ = ok(
        Ui::<()>::try_run_frame(
            &mut mem,
            320,
            200,
            256,
            Theme::dark(),
            &commit,
            4_000,
            |ui| {
                composing = ui.is_ime_composing();
                let _ = TextArea::new(&doc)
                    .key("ime_ta")
                    .size(SizeSpec::FILL)
                    .show(ui);
            },
        ),
        "commit",
    )?;
    ensure(!composing, "確定後に composing が false にならない")?;
    ensure(doc.text().contains('漢'), "確定文字未挿入")
}

fn v110_drop_04_file_drop_quota_and_dropped_files_here() -> TestResult {
    let mut pal = GuiPal::create_headless(256);
    pal.set_file_drop_quota(FileDropQuota::new(2, 64));
    let wid = ok(
        pal.try_create_window(&dotrs_gui_pal::WindowDescriptor::new("d", 200, 100)),
        "cw",
    )?;
    ok(
        pal.try_inject_event(PalEvent::FilesDropped {
            window: wid,
            paths: vec![
                String::from("a.png"),
                String::from("b.png"),
                String::from("c.png"),
            ],
            x_px: 10,
            y_px: 10,
        }),
        "inj",
    )?;
    let Some(PalEvent::FilesDropped { paths, .. }) = ok(pal.try_poll_event(), "poll")? else {
        return Err("FilesDropped イベント欠落");
    };
    ensure_eq(paths.len(), 2, "FileDropQuota 件数上限クランプ失敗")?;
    let mut mem = UiMemory::new();
    let _ = ok(
        Ui::<()>::try_run_frame(&mut mem, 200, 100, 256, Theme::dark(), &[], 500, |ui| {
            ui.control(
                "dz",
                SizeSpec::fixed(80, 40),
                dotrs_gui::Sense::HOVER,
                |_, _| {},
            );
        }),
        "ui_warmup",
    )?;
    let drop_ev = [PalEvent::FilesDropped {
        window: wid,
        paths,
        x_px: 10,
        y_px: 10,
    }];
    let mut global_len = 0usize;
    let mut hit_len = 0usize;
    let _ = ok(
        Ui::<()>::try_run_frame(
            &mut mem,
            200,
            100,
            256,
            Theme::dark(),
            &drop_ev,
            1_000,
            |ui| {
                global_len = ui.dropped_files().len();
                ui.control(
                    "dz",
                    SizeSpec::fixed(80, 40),
                    dotrs_gui::Sense::HOVER,
                    |ctx, _| {
                        hit_len = ctx.dropped_files_here().len();
                    },
                );
            },
        ),
        "ui",
    )?;
    ensure_eq(global_len, 2, "ui.dropped_files 件数不一致")?;
    ensure_eq(hit_len, 2, "dropped_files_here 矩形内検出失敗")
}
