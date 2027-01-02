//! `v0.4.5` の `DialogHost` / `MessageBox` / `ColorPicker` 結合テスト群。

use alloc::string::String;
use alloc::vec::Vec;
use dotrs_gui::{
    AsyncAction, Button, ColorDragPart, ColorPicker, ColorPickerState, DEFAULT_COLOR_SWATCHES,
    DialogButtons, DialogHost, DialogResult, DialogState, HexAlphaOrder, HsvaInt, MessageBox,
    MessageBoxKind, Rgba8Straight, Sense, Signal, SizeSpec, Theme, Ui, UiCmd, UiFrameOutput,
    UiMemory,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId};

use crate::{TestCase, TestResult, ensure, ensure_eq};

macro_rules! tc {
    ($f:ident) => {
        (stringify!($f), $f)
    };
}

pub const CASES: &[TestCase] = &[
    tc!(test_dialog_host_modal_blocks_background_hit_and_wheel),
    tc!(test_dialog_buttons_and_keyboard_navigation),
    tc!(test_message_box_kinds_wrapping_and_async_guard),
    tc!(test_rgba8_premul_bgra8_and_hsva_pure_integer_math),
    tc!(test_hex_color_format_and_parser_variants),
    tc!(test_color_picker_interactive_drags_swatches_and_hex_commit),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ev {
    Bg,
    Body,
    Res(DialogResult),
    Cancel,
    Clr(Rgba8Straight),
}
impl UiCmd for Ev {}

const N: KeyMod = KeyMod::NONE;
fn w0() -> PalWindowId {
    PalWindowId::from_parts(0, 1)
}
fn mv(x: i32, y: i32) -> PalEvent {
    PalEvent::MouseMove {
        window: w0(),
        x_px: x,
        y_px: y,
        modifiers: N,
    }
}
fn mb(down: bool, x: i32, y: i32) -> PalEvent {
    let (window, button, x_px, y_px, modifiers) = (w0(), MouseButton::Left, x, y, N);
    if down {
        PalEvent::MouseDown {
            window,
            button,
            x_px,
            y_px,
            modifiers,
        }
    } else {
        PalEvent::MouseUp {
            window,
            button,
            x_px,
            y_px,
            modifiers,
        }
    }
}
fn clk(x: i32, y: i32) -> [PalEvent; 3] {
    [mv(x, y), mb(true, x, y), mb(false, x, y)]
}
fn kd(key: KeyCode) -> [PalEvent; 1] {
    [PalEvent::KeyDown {
        window: w0(),
        key,
        modifiers: N,
        repeat: false,
    }]
}
fn wh(x: i32, y: i32) -> [PalEvent; 2] {
    [
        mv(x, y),
        PalEvent::MouseWheel {
            window: w0(),
            delta_x_q8: 0,
            delta_y_q8: -256,
            modifiers: N,
        },
    ]
}
fn rf(
    m: &mut UiMemory,
    w: u32,
    h: u32,
    ev: &[PalEvent],
    ts: u64,
    f: impl FnOnce(&mut Ui<Ev>),
) -> Result<UiFrameOutput<Ev>, &'static str> {
    Ui::try_run_frame(m, w, h, DPI_SCALE_100_Q8_8, Theme::dark(), ev, ts, f).map_err(|_| "UI失敗")
}

fn test_dialog_host_modal_blocks_background_hit_and_wheel() -> TestResult {
    let dlg = Signal::new(DialogState::open_default());
    let mut mem = UiMemory::new();
    let mut wheel_hits = 0usize;
    let draw = |u: &mut Ui<Ev>, wh_hits: &mut usize| {
        let _ = Button::new("BGTop", Ev::Bg)
            .size(SizeSpec::fixed(100, 32))
            .show(u);
        let r = u.control("Wh", SizeSpec::fixed(100, 32), Sense::SCROLL, |_, _| {});
        if r.scroll_delta_px.y != 0 {
            *wh_hits = wh_hits.saturating_add(1);
        }
        DialogHost::new(&dlg, "Confirm")
            .buttons(DialogButtons::Ok)
            .width(240)
            .min_height(120)
            .show(u, |bui| {
                let _ = Button::new("In", Ev::Body)
                    .size(SizeSpec::fixed(80, 28))
                    .show(bui);
            })
    };
    let _ = rf(&mut mem, 480, 360, &[], 1_000, |u| {
        let _ = draw(u, &mut wheel_hits);
    })?;
    let mut r_bd = None;
    let o_bd = rf(&mut mem, 480, 360, &clk(30, 16), 2_000, |u| {
        r_bd = Some(draw(u, &mut wheel_hits));
    })?;
    let o_wh = rf(&mut mem, 480, 360, &wh(30, 48), 2_500, |u| {
        let _ = draw(u, &mut wheel_hits);
    })?;
    ensure(
        o_bd.emitted_cmds.is_empty() && o_wh.emitted_cmds.is_empty() && wheel_hits == 0,
        "背面クリック/ホイール遮断",
    )?;
    ensure(r_bd.is_some_and(|r| r.backdrop_clicked), "暗幕クリック")?;
    let mut r_cd = None;
    let o_cd = rf(&mut mem, 480, 360, &clk(240, 180), 2_800, |u| {
        r_cd = Some(draw(u, &mut wheel_hits));
    })?;
    ensure(
        o_cd.emitted_cmds.is_empty() && r_cd.is_some_and(|r| !r.backdrop_clicked),
        "カード直下遮断",
    )?;
    let o_in = rf(&mut mem, 480, 360, &clk(160, 170), 3_000, |u| {
        let _ = draw(u, &mut wheel_hits);
    })?;
    ensure_eq(
        o_in.emitted_cmds.as_slice(),
        [Ev::Body].as_slice(),
        "本文ボタン有効",
    )?;
    // カード=(120,120,240,120), OK=(272,204,76,28)
    let mut r_ok = None;
    let _ = rf(&mut mem, 480, 360, &clk(310, 218), 4_000, |u| {
        r_ok = Some(draw(u, &mut wheel_hits));
    })?;
    let rok = r_ok.ok_or("r_ok")?;
    ensure(
        rok.closed_this_frame && rok.result == Some(DialogResult::Ok),
        "OKクローズ",
    )?;
    let o_after = rf(&mut mem, 480, 360, &clk(30, 16), 5_000, |u| {
        let _ = draw(u, &mut wheel_hits);
    })?;
    ensure_eq(
        o_after.emitted_cmds.as_slice(),
        [Ev::Bg].as_slice(),
        "閉鎖後背面復帰",
    )?;

    dlg.set(DialogState::open_default());
    let mut m2 = UiMemory::new();
    let dm = |u: &mut Ui<Ev>| {
        DialogHost::new(&dlg, "M")
            .width(240)
            .min_height(120)
            .show_modal(
                u,
                |bu| {
                    let _ = Button::new("BG", Ev::Bg)
                        .size(SizeSpec::fixed(100, 32))
                        .show(bu);
                },
                |bui| {
                    let _ = Button::new("Body", Ev::Body)
                        .size(SizeSpec::fixed(80, 28))
                        .show(bui);
                },
            );
    };
    let _ = rf(&mut m2, 480, 360, &[], 1_000, dm)?;
    let om1 = rf(&mut m2, 480, 360, &clk(30, 16), 2_000, dm)?;
    let om2 = rf(&mut m2, 480, 360, &clk(160, 170), 3_000, dm)?;
    ensure(om1.emitted_cmds.is_empty(), "show_modal背面無効")?;
    ensure_eq(
        om2.emitted_cmds.as_slice(),
        [Ev::Body].as_slice(),
        "show_modal本文有効",
    )
}

fn test_dialog_buttons_and_keyboard_navigation() -> TestResult {
    ensure_eq(DialogButtons::None.button_count(), 0, "None数")?;
    ensure_eq(DialogButtons::Ok.button_label(0), Some("OK"), "OK名")?;
    ensure_eq(
        DialogButtons::OkCancel.button_result(1),
        Some(DialogResult::Cancel),
        "Cancel結果",
    )?;
    ensure_eq(DialogButtons::YesNo.button_count(), 2, "YesNo数")?;
    ensure_eq(DialogButtons::YesNoCancel.button_count(), 3, "YNC数")?;
    ensure_eq(
        DialogButtons::RetryCancel.button_result(0),
        Some(DialogResult::Retry),
        "Retry結果",
    )?;
    ensure(
        DialogResult::Ok.is_affirmative()
            && DialogResult::Yes.is_affirmative()
            && DialogResult::Retry.is_affirmative()
            && !DialogResult::No.is_affirmative()
            && !DialogResult::Cancel.is_affirmative()
            && !DialogResult::Closed.is_affirmative(),
        "is_affirmative",
    )?;

    let dlg = Signal::new(DialogState::open_default());
    let mut mem = UiMemory::new();
    let draw = |u: &mut Ui<Ev>, esc: bool| {
        DialogHost::new(&dlg, "Nav")
            .buttons(DialogButtons::YesNoCancel)
            .close_on_escape(esc)
            .on_result(Ev::Res)
            .on_cancel(Ev::Cancel)
            .show(u, |_| {})
    };
    let _ = rf(&mut mem, 480, 360, &[], 1_000, |u| {
        let _ = draw(u, true);
    })?;
    for (k, exp) in [
        (KeyCode::Tab, 1usize),
        (KeyCode::Right, 2),
        (KeyCode::Right, 0),
        (KeyCode::Left, 2),
        (KeyCode::Left, 1),
    ] {
        let _ = rf(&mut mem, 480, 360, &kd(k), 2_000, |u| {
            let _ = draw(u, true);
        })?;
        ensure_eq(dlg.get().focused_button_index(), exp, "フォーカス循環")?;
    }
    let mut r_ent = None;
    let o_ent = rf(&mut mem, 480, 360, &kd(KeyCode::Enter), 3_000, |u| {
        r_ent = Some(draw(u, true));
    })?;
    ensure(
        r_ent.is_some_and(|r| r.closed_this_frame && r.result == Some(DialogResult::No)),
        "Enter確定No",
    )?;
    ensure_eq(
        o_ent.emitted_cmds.as_slice(),
        [Ev::Res(DialogResult::No), Ev::Cancel].as_slice(),
        "コマンド送出",
    )?;

    dlg.set(DialogState::open_default());
    let _ = rf(&mut mem, 480, 360, &[], 4_000, |u| {
        let _ = draw(u, false);
    })?;
    let _ = rf(&mut mem, 480, 360, &kd(KeyCode::Escape), 5_000, |u| {
        let _ = draw(u, false);
    })?;
    ensure(dlg.get().is_open(), "Esc無効時は維持")?;
    let mut r_esc = None;
    let _ = rf(&mut mem, 480, 360, &kd(KeyCode::Escape), 6_000, |u| {
        r_esc = Some(draw(u, true));
    })?;
    ensure(
        r_esc.is_some_and(|r| r.closed_this_frame && r.result == Some(DialogResult::Cancel)),
        "EscでCancel",
    )
}

fn test_message_box_kinds_wrapping_and_async_guard() -> TestResult {
    let kinds = [
        MessageBoxKind::None,
        MessageBoxKind::Info,
        MessageBoxKind::Warning,
        MessageBoxKind::Error,
        MessageBoxKind::Question,
    ];
    let msg = "1行目\nこれは狭い幅で自動的に折り返される確認メッセージ本文です。";
    let mut mem = UiMemory::new();
    for k in kinds {
        for width in [220u32, 380u32] {
            let st = Signal::new(DialogState::open_default());
            let o = rf(&mut mem, 480, 360, &[], 1_000, |u| {
                let _ = MessageBox::new(&st, "Title", msg)
                    .kind(k)
                    .buttons(DialogButtons::YesNoCancel)
                    .width(width)
                    .show(u);
            })?;
            ensure(!o.display_list.commands().is_empty(), "DL非空")?;
        }
    }

    let act = AsyncAction::new();
    let dlg = Signal::new(DialogState::open_default());
    let mut m2 = UiMemory::new();
    let draw = |u: &mut Ui<Ev>| {
        MessageBox::new(&dlg, "Async", "実行中ガード確認")
            .kind(MessageBoxKind::Warning)
            .buttons(DialogButtons::OkCancel)
            .bind_async(&act)
            .show(u)
    };
    let _ = rf(&mut m2, 480, 360, &[], 1_000, |u| {
        let _ = draw(u);
    })?;
    let gen0 = dlg.generation();
    let _ = rf(&mut m2, 480, 360, &[], 1_500, |u| {
        let _ = draw(u);
    })?;
    ensure_eq(dlg.generation(), gen0, "無操作世代不変")?;

    ensure(act.trigger(), "trigger開始")?;
    let _guard = act.try_begin_execution().ok_or("実行ガード取得")?;
    ensure(act.is_running(), "実行中")?;
    let _ = rf(&mut m2, 480, 360, &kd(KeyCode::Enter), 2_000, |u| {
        let _ = draw(u);
    })?;
    ensure(dlg.get().is_open(), "Enter二重確定抑止")?;
    // OkCancel(width=380, min_h=156, vp=480x360): card=(50,102), OK=(258,222,76,28)
    let _ = rf(&mut m2, 480, 360, &clk(296, 236), 3_000, |u| {
        let _ = draw(u);
    })?;
    ensure(dlg.get().is_open(), "OKクリック抑止")
}

fn test_rgba8_premul_bgra8_and_hsva_pure_integer_math() -> TestResult {
    let z = Rgba8Straight::rgba(123, 234, 56, 0).to_premul_bgra8();
    ensure_eq((z.r, z.g, z.b, z.a), (0, 0, 0, 0), "alpha=0ゼロ")?;
    let z_back = Rgba8Straight::from_premul_bgra8(z);
    ensure_eq(z_back, Rgba8Straight::rgba(0, 0, 0, 0), "alpha=0復元")?;
    let opq = Rgba8Straight::rgba(45, 130, 210, 255);
    ensure_eq(
        Rgba8Straight::from_premul_bgra8(opq.to_premul_bgra8()),
        opq,
        "alpha=255完全一致",
    )?;
    for a in [128u8, 64u8] {
        let src = Rgba8Straight::rgba(200, 120, 60, a);
        let rt = Rgba8Straight::from_premul_bgra8(src.to_premul_bgra8());
        ensure(
            rt.r.abs_diff(src.r) <= 2
                && rt.g.abs_diff(src.g) <= 2
                && rt.b.abs_diff(src.b) <= 2
                && rt.a == a,
            "半透明往復<=2",
        )?;
    }

    for h in [0u16, 35, 60, 120, 180, 215, 240, 300] {
        let orig = HsvaInt::new(h, 200, 220, 255);
        let rgb = orig.to_rgba();
        let rt = HsvaInt::from_rgba(rgb).to_rgba();
        ensure(
            rt.r.abs_diff(rgb.r) <= 2 && rt.g.abs_diff(rgb.g) <= 2 && rt.b.abs_diff(rgb.b) <= 2,
            "HSVA 6セクタ往復<=2",
        )?;
    }
    let white = HsvaInt::from_rgba(Rgba8Straight::rgb(255, 255, 255));
    let black = HsvaInt::from_rgba(Rgba8Straight::rgb(0, 0, 0));
    ensure(white.s == 0 && white.v == 255 && black.v == 0, "白黒HSV")?;

    let mut st = ColorPickerState::new(HsvaInt::new(215, 220, 230, 255).to_rgba());
    ensure_eq(st.hsv().h_deg, 215, "初期色相215")?;
    st.set_rgba(Rgba8Straight::rgb(255, 255, 255));
    ensure_eq(st.hsv().h_deg, 215, "白でも色相215保持")?;
    st.set_rgba(Rgba8Straight::rgb(0, 0, 0));
    ensure_eq(st.hsv().h_deg, 215, "黒でも色相215保持")
}

fn test_hex_color_format_and_parser_variants() -> TestResult {
    let c = Rgba8Straight::rgba(0x1A, 0x2B, 0x3C, 0x80);
    let mut b7 = [0u8; 7];
    let mut b9 = [0u8; 9];
    ensure_eq(c.write_hex_rgb(&mut b7), "#1A2B3C", "write_hex_rgb")?;
    ensure_eq(c.write_hex_argb(&mut b9), "#801A2B3C", "write_hex_argb")?;
    ensure_eq(
        c.to_hex_string(false),
        String::from("#1A2B3C"),
        "to_hex rgb",
    )?;
    ensure_eq(
        c.to_hex_string(true),
        String::from("#801A2B3C"),
        "to_hex argb",
    )?;

    let ok_cases = [
        ("#369", Rgba8Straight::rgb(0x33, 0x66, 0x99)),
        ("#8369", Rgba8Straight::rgba(0x33, 0x66, 0x99, 0x88)),
        ("#1A2B3C", Rgba8Straight::rgb(0x1A, 0x2B, 0x3C)),
        ("#801A2B3C", c),
        ("1a2b3c", Rgba8Straight::rgb(0x1A, 0x2B, 0x3C)),
        ("  #1A2B3C  ", Rgba8Straight::rgb(0x1A, 0x2B, 0x3C)),
    ];
    for (txt, exp) in ok_cases {
        ensure_eq(Rgba8Straight::try_parse_hex(txt), Some(exp), "hex正常")?;
    }
    ensure_eq(
        Rgba8Straight::try_parse_hex_with_order("#1A2B3C80", HexAlphaOrder::Rgba),
        Some(c),
        "hex RGBA順",
    )?;
    for bad in ["", "#12", "#12345", "#1234567", "#GG0000"] {
        ensure_eq(Rgba8Straight::try_parse_hex(bad), None, "hex不正")?;
    }
    Ok(())
}

fn test_color_picker_interactive_drags_swatches_and_hex_commit() -> TestResult {
    let sig = Signal::new(ColorPickerState::default());
    let mut mem = UiMemory::new();
    let draw = |u: &mut Ui<Ev>| ColorPicker::new(&sig).on_change(Ev::Clr).show(u);
    let _ = rf(&mut mem, 320, 320, &[], 1_000, |u| {
        let _ = draw(u);
    })?;
    let gen0 = sig.generation();
    let _ = rf(&mut mem, 320, 320, &[], 1_500, |u| {
        let _ = draw(u);
    })?;
    ensure_eq(sig.generation(), gen0, "無操作世代不変")?;

    // sv=(6,6,212,132), hue=(224,6,18,132), alpha=(6,144,236,16), hex=(56,166,186,24)
    let drags = [
        ((100, 60), (150, 90), ColorDragPart::SvField),
        ((232, 30), (232, 95), ColorDragPart::HueBar),
        ((120, 152), (40, 152), ColorDragPart::AlphaBar),
    ];
    for ((x0, y0), (x1, y1), part) in drags {
        let mut r1 = None;
        let _ = rf(
            &mut mem,
            320,
            320,
            &[mv(x0, y0), mb(true, x0, y0)],
            2_000,
            |u| {
                r1 = Some(draw(u));
            },
        )?;
        ensure_eq(r1.map(|r| r.active_drag), Some(part), "ドラッグ部位")?;
        let mut r2 = None;
        let o2 = rf(&mut mem, 320, 320, &[mv(x1, y1)], 2_500, |u| {
            r2 = Some(draw(u));
        })?;
        ensure(
            r2.is_some_and(|r| r.changed) && !o2.emitted_cmds.is_empty(),
            "色更新とon_change",
        )?;
        let mut r3 = None;
        let _ = rf(&mut mem, 320, 320, &[mb(false, x1, y1)], 3_000, |u| {
            r3 = Some(draw(u));
        })?;
        ensure_eq(r3.map(|r| r.active_drag), Some(ColorDragPart::None), "解放")?;
    }

    // swatch origin=(6,224), cell=26, sg=3, sh=18 -> index 4: x=6+4*29=122, y=224
    let mut rs = None;
    let _ = rf(&mut mem, 320, 320, &clk(130, 232), 4_000, |u| {
        rs = Some(draw(u));
    })?;
    let sw4 = DEFAULT_COLOR_SWATCHES.get(4).copied().ok_or("sw4")?;
    ensure(
        rs.is_some_and(|r| r.swatch_clicked == Some(4) && r.rgba == sw4),
        "スウォッチ選択",
    )?;

    let _ = rf(&mut mem, 320, 320, &clk(100, 176), 5_000, |u| {
        let _ = draw(u);
    })?;
    for i in 0..9u64 {
        let bs = PalEvent::KeyDown {
            window: w0(),
            key: KeyCode::Backspace,
            modifiers: N,
            repeat: false,
        };
        let _ = rf(&mut mem, 320, 320, &[bs], 5_100 + i * 50, |u| {
            let _ = draw(u);
        })?;
    }
    let mut evs: Vec<PalEvent> = "#33AA55"
        .chars()
        .map(|ch| PalEvent::TextInput { window: w0(), ch })
        .collect();
    evs.push(PalEvent::KeyDown {
        window: w0(),
        key: KeyCode::Enter,
        modifiers: N,
        repeat: false,
    });
    let mut rh = None;
    let _ = rf(&mut mem, 320, 320, &evs, 6_000, |u| {
        rh = Some(draw(u));
    })?;
    ensure(
        rh.is_some_and(|r| r.hex_committed && r.rgba == Rgba8Straight::rgb(0x33, 0xAA, 0x55)),
        "16進入力確定",
    )
}
