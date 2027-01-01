//! `v0.4.2` の `ComboBox`・`NumericUpDown`・`ToggleSwitch` 単体・境界・遮断検証テスト群です。

use alloc::vec::Vec;
use dotrs_gui::{
    Button, ComboBox, ComboOption, DecodedCommand, DisplayList, NumericUpDown, RectPx, Signal,
    SizeSpec, Theme, ToggleLabelPlacement, ToggleSwitch, Ui, UiCmd, UiFrameOutput, UiMemory,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId};

use crate::{TestCase, TestResult, ensure, ensure_eq};

macro_rules! tc {
    ($f:ident) => {
        (stringify!($f), $f)
    };
}
pub const CASES: &[TestCase] = &[
    tc!(w042_combo_box_value_index_disabled_and_empty),
    tc!(w042_combo_box_keyboard_scroll_scrollbar_and_flip),
    tc!(w042_combo_box_popup_blocks_behind_both_orders_and_outside_close),
    tc!(w042_numeric_up_down_spin_repeat_and_overflow_bounds),
    tc!(w042_numeric_up_down_inline_edit_clamp_escape_blur_and_readonly),
    tc!(w042_toggle_switch_click_key_drag_and_label_placement),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CtlCmd {
    Combo,
    Num,
    Toggle,
    Behind,
    Other,
}
impl UiCmd for CtlCmd {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tf {
    M1,
    M5,
    H1,
    D1,
}

const N: KeyMod = KeyMod::NONE;
const SZ: (u32, u32) = (360, 260);
fn w0() -> PalWindowId {
    PalWindowId::from_parts(0, 1)
}
fn mv(x_px: i32, y_px: i32) -> PalEvent {
    let (window, modifiers) = (w0(), N);
    PalEvent::MouseMove {
        window,
        x_px,
        y_px,
        modifiers,
    }
}
fn mb(down: bool, x_px: i32, y_px: i32) -> PalEvent {
    let (window, button, modifiers) = (w0(), MouseButton::Left, N);
    match down {
        true => PalEvent::MouseDown {
            window,
            button,
            x_px,
            y_px,
            modifiers,
        },
        false => PalEvent::MouseUp {
            window,
            button,
            x_px,
            y_px,
            modifiers,
        },
    }
}
fn md(x: i32, y: i32) -> PalEvent {
    mb(true, x, y)
}
fn mu(x: i32, y: i32) -> PalEvent {
    mb(false, x, y)
}
fn clk(x: i32, y: i32) -> [PalEvent; 3] {
    [mv(x, y), md(x, y), mu(x, y)]
}
fn wh(delta_y_q8: i32) -> [PalEvent; 1] {
    let (window, delta_x_q8, modifiers) = (w0(), 0, N);
    [PalEvent::MouseWheel {
        window,
        delta_x_q8,
        delta_y_q8,
        modifiers,
    }]
}
fn kd(key: KeyCode, modifiers: KeyMod) -> [PalEvent; 1] {
    let (window, repeat) = (w0(), false);
    [PalEvent::KeyDown {
        window,
        key,
        modifiers,
        repeat,
    }]
}
fn txt(s: &str) -> Vec<PalEvent> {
    s.chars()
        .map(|ch| PalEvent::TextInput { window: w0(), ch })
        .collect()
}
fn rf(
    m: &mut UiMemory,
    ev: &[PalEvent],
    ts: u64,
    f: impl FnOnce(&mut Ui<CtlCmd>),
) -> Result<UiFrameOutput<CtlCmd>, &'static str> {
    Ui::try_run_frame(m, SZ.0, SZ.1, DPI_SCALE_100_Q8_8, Theme::dark(), ev, ts, f).map_err(|_| "UI")
}
fn run<R>(
    m: &mut UiMemory,
    ev: &[PalEvent],
    ts: u64,
    mut f: impl FnMut(&mut Ui<CtlCmd>) -> R,
) -> Result<(UiFrameOutput<CtlCmd>, R), &'static str> {
    let mut out = None;
    let frame = rf(m, ev, ts, |u| out = Some(f(u)))?;
    Ok((frame, out.ok_or("no res")?))
}
fn ctr(r: RectPx) -> (i32, i32) {
    (r.x + (r.width / 2) as i32, r.y + (r.height / 2) as i32)
}
fn pop_r(dl: &DisplayList) -> Option<RectPx> {
    let bg = Theme::dark().popup_bg;
    dl.commands()
        .iter()
        .rev()
        .find_map(|c| match c.try_decode() {
            Ok(DecodedCommand::FillRect { fill, rect, .. })
                if fill == bg && rect.width >= 40 && rect.height >= 16 =>
            {
                Some(rect)
            }
            _ => None,
        })
}
fn sb_x(p: RectPx) -> i32 {
    (p.right() as i32) - 1 - (Theme::dark().scrollbar_thickness_logical.max(8) / 2)
}
fn text_x(dl: &DisplayList, s: &str) -> Result<Option<i32>, &'static str> {
    let want: Vec<u32> = s.chars().map(|c| c as u32).collect();
    for cmd in dl.commands() {
        let Ok(DecodedCommand::DrawGlyphRun {
            payload_offset: o,
            glyph_count: n,
            ..
        }) = cmd.try_decode()
        else {
            continue;
        };
        let gs = dl.try_glyph_run_slice(o, n).map_err(|_| "glyph")?;
        for w in gs.windows(want.len().max(1)) {
            if !want.is_empty()
                && w.iter().zip(&want).all(|(g, c)| g.glyph_id == *c)
                && let Some(f) = w.first()
            {
                return Ok(Some(f.x_px));
            }
        }
    }
    Ok(None)
}

const OPTS: [ComboOption<'static, Tf>; 4] = [
    ComboOption::new(Tf::M1, "M1"),
    ComboOption::new(Tf::M5, "M5"),
    ComboOption::new(Tf::H1, "H1").enabled(false),
    ComboOption::new(Tf::D1, "D1"),
];
fn w042_combo_box_value_index_disabled_and_empty() -> TestResult {
    let (tf, mut m) = (Signal::new(Tf::M1), UiMemory::new());
    let dr = |u: &mut Ui<CtlCmd>| {
        ComboBox::new(&tf, &OPTS)
            .placeholder("TF")
            .on_change(CtlCmd::Combo)
            .show(u)
    };
    let r0 = run(&mut m, &[], 1_000, dr)?.1;
    ensure(!r0.is_open && r0.selected_index == Some(0), "初期")?;
    let (hx, hy) = ctr(r0.control.rect);
    let (o1, r1) = run(&mut m, &clk(hx, hy), 2_000, dr)?;
    ensure(r1.is_open, "ヘッダ展開")?;
    let pop = pop_r(&o1.display_list).ok_or("popup")?;
    let rh = (pop.height.saturating_sub(2) / 4) as i32;
    let (od, rd) = run(
        &mut m,
        &clk(pop.x + 24, pop.y + 1 + rh * 2 + rh / 2),
        3_000,
        dr,
    )?;
    ensure(
        rd.is_open && !rd.changed && tf.get() == Tf::M1 && od.emitted_cmds.is_empty(),
        "無効無変化",
    )?;
    let (ok, rok) = run(&mut m, &clk(pop.x + 24, pop.y + 1 + rh + rh / 2), 4_000, dr)?;
    ensure(
        !rok.is_open && rok.changed && rok.selected_index == Some(1) && tf.get() == Tf::M5,
        "有効確定",
    )?;
    ensure_eq(ok.emitted_cmds.as_slice(), &[CtlCmd::Combo], "on_change")?;
    let (oob, empty, mut m2) = (Signal::new(99usize), [] as [&str; 0], UiMemory::new());
    let de = |u: &mut Ui<CtlCmd>| {
        ComboBox::from_index(&oob, &empty)
            .placeholder("Empty")
            .show(u)
    };
    let (oe, re) = run(&mut m2, &[], 1_000, de)?;
    ensure(
        re.selected_index.is_none() && text_x(&oe.display_list, "Empty")?.is_some(),
        "空 PH",
    )?;
    let (ex, ey) = ctr(re.control.rect);
    ensure(run(&mut m2, &clk(ex, ey), 2_000, de)?.1.is_open, "展開")?;
    ensure(
        !run(&mut m2, &kd(KeyCode::Escape, N), 3_000, de)?.1.is_open,
        "閉",
    )?;
    let (ps, pr, is, it) = (
        Signal::new(Tf::D1),
        [(Tf::M1, "M1"), (Tf::D1, "D1")],
        Signal::new(1usize),
        ["A", "B"],
    );
    rf(&mut m2, &[], 4_000, |u| {
        let _ = (u.combo_box(&ps, &pr), u.combo_box_index(&is, &it));
    })?;
    Ok(())
}

fn w042_combo_box_keyboard_scroll_scrollbar_and_flip() -> TestResult {
    let (tf, mut m) = (Signal::new(Tf::M5), UiMemory::new());
    let dr = |u: &mut Ui<CtlCmd>| ComboBox::new(&tf, &OPTS).show(u);
    let (hx, hy) = ctr(run(&mut m, &[], 1_000, dr)?.1.control.rect);
    run(&mut m, &clk(hx, hy), 2_000, dr)?;
    run(&mut m, &kd(KeyCode::Escape, N), 3_000, dr)?;
    for (k, w) in [
        (KeyCode::Down, Tf::D1),
        (KeyCode::Up, Tf::M5),
        (KeyCode::Home, Tf::M1),
        (KeyCode::End, Tf::D1),
    ] {
        run(&mut m, &kd(k, N), 4_000, dr)?;
        ensure_eq(tf.get(), w, "閉無効スキップ")?;
    }
    ensure(
        run(&mut m, &kd(KeyCode::Down, KeyMod::ALT), 5_000, dr)?
            .1
            .is_open,
        "Alt",
    )?;
    let mut op = true;
    for k in [KeyCode::Home, KeyCode::PageDown, KeyCode::Enter] {
        op = run(&mut m, &kd(k, N), 6_000, dr)?.1.is_open;
    }
    ensure(!op && tf.get() == Tf::D1, "Enter 確定")?;
    let lb = [
        "I00", "I01", "I02", "I03", "I04", "I05", "I06", "I07", "I08", "I09", "I10", "I11", "I12",
        "I13", "I14", "I15", "I16", "I17", "I18", "I19", "I20", "I21", "I22", "I23", "I24",
    ];
    let (idx, mut m2) = (Signal::new(0usize), UiMemory::new());
    let d2 = |u: &mut Ui<CtlCmd>| ComboBox::from_index(&idx, &lb).max_visible_items(5).show(u);
    let (cx, cy) = ctr(run(&mut m2, &[], 1_000, d2)?.1.control.rect);
    let pop = pop_r(&run(&mut m2, &clk(cx, cy), 2_000, d2)?.0.display_list).ok_or("p25")?;
    run(&mut m2, &[mv(pop.x + 20, pop.y + 20)], 3_000, d2)?;
    ensure(
        run(&mut m2, &wh(-256), 4_000, d2)?.1.is_open,
        "ホイール維持",
    )?;
    let (sx, ty0, by0) = (sb_x(pop), pop.y + 12, (pop.bottom() as i32) - 2);
    ensure(
        run(&mut m2, &[mv(sx, ty0), md(sx, ty0)], 5_000, d2)?
            .1
            .is_open,
        "サム押下",
    )?;
    ensure(
        run(&mut m2, &[mv(sx, by0)], 5_500, d2)?.1.is_open,
        "サム移動",
    )?;
    ensure(
        run(&mut m2, &[mu(sx, by0)], 5_800, d2)?.1.is_open,
        "サム解放",
    )?;
    let rh = (pop.height.saturating_sub(2) / 5) as i32;
    run(
        &mut m2,
        &clk(pop.x + 24, pop.y + 1 + rh * 4 + rh / 2),
        6_000,
        d2,
    )?;
    ensure_eq(idx.get(), 24, "末尾24")?;
    let mut m3 = UiMemory::new();
    let db = |u: &mut Ui<CtlCmd>| {
        let mut x = None;
        u.dock_bottom(32, |u| x = Some(dr(u).control.rect));
        x
    };
    let br = run(&mut m3, &[], 1_000, db)?.1.ok_or("br")?;
    let (bx, by) = ctr(br);
    let bp = pop_r(&run(&mut m3, &clk(bx, by), 2_000, db)?.0.display_list).ok_or("bot")?;
    ensure(
        bp.bottom() <= br.y as i64 && bp.y >= 0 && bp.right() <= SZ.0 as i64,
        "Flip クランプ",
    )
}

fn w042_combo_box_popup_blocks_behind_both_orders_and_outside_close() -> TestResult {
    let items = [
        ComboOption::new(0usize, "R0"),
        ComboOption::new(1usize, "R1").enabled(false),
        ComboOption::new(2usize, "R2"),
        ComboOption::new(3usize, "R3"),
        ComboOption::new(4usize, "R4"),
        ComboOption::new(5usize, "R5"),
    ];
    for cf in [true, false] {
        let (sel, mut m) = (Signal::new(0usize), UiMemory::new());
        let dr = |u: &mut Ui<CtlCmd>| {
            let cb = |u: &mut Ui<CtlCmd>| {
                let c = ComboBox::new(&sel, &items)
                    .max_visible_items(4)
                    .on_change(CtlCmd::Combo)
                    .show(u);
                (c.control.rect, c.is_open)
            };
            let bt = |u: &mut Ui<CtlCmd>| {
                Button::new("Behind", CtlCmd::Behind)
                    .size(SizeSpec::fixed(200, 140))
                    .show(u)
                    .hovered
            };
            if cf {
                let (r, o) = cb(u);
                (r, o, bt(u))
            } else {
                let mut res = (RectPx::default(), false, false);
                u.dock_top(160, |u| {
                    let h = bt(u);
                    let (r, o) = u.scope_rect(RectPx::new(0, 0, 160, 28), false, cb);
                    res = (r, o, h);
                });
                res
            }
        };
        let (hx, hy) = ctr(run(&mut m, &[], 1_000, dr)?.1.0);
        let pop = pop_r(&run(&mut m, &clk(hx, hy), 2_000, dr)?.0.display_list).ok_or("b")?;
        let rh = (pop.height.saturating_sub(2) / 4) as i32;
        for p in [
            (pop.x + 24, pop.y + 1 + rh + rh / 2),
            (sb_x(pop), pop.y + 10),
        ] {
            let (oo, (_, _, hov)) = run(&mut m, &clk(p.0, p.1), 3_000, dr)?;
            ensure(!hov && !oo.emitted_cmds.contains(&CtlCmd::Behind), "遮断")?;
        }
        let (oh, (_, _, hv)) = run(
            &mut m,
            &clk(pop.x + 24, pop.y + 1 + rh * 2 + rh / 2),
            4_000,
            dr,
        )?;
        ensure(
            !hv && !oh.emitted_cmds.contains(&CtlCmd::Behind) && sel.get() == 2,
            "行",
        )?;
        run(&mut m, &clk(hx, hy), 5_000, dr)?;
        let (xo, (_, op, _)) = run(&mut m, &clk(340, 240), 6_000, dr)?;
        ensure(!op && sel.get() == 2 && xo.emitted_cmds.is_empty(), "外")?;
    }
    Ok(())
}

fn w042_numeric_up_down_spin_repeat_and_overflow_bounds() -> TestResult {
    let (val, mut m) = (Signal::new(10i32), UiMemory::new());
    let dr = |u: &mut Ui<CtlCmd>| {
        NumericUpDown::new(&val, 0..=20)
            .step(5)
            .on_change(CtlCmd::Num)
            .show(u)
    };
    let nr = run(&mut m, &[], 1_000, dr)?.1.control.rect;
    let (sx, uy) = ((nr.right() as i32) - 8, nr.y + (nr.height / 4) as i32);
    ensure(
        run(&mut m, &clk(sx, uy), 2_000, dr)?.1.changed && val.get() == 15,
        "Up1",
    )?;
    run(&mut m, &clk(sx, uy), 3_000, dr)?;
    let (ol, rl) = run(&mut m, &clk(sx, uy), 4_000, dr)?;
    ensure(
        !rl.changed && val.get() == 20 && ol.emitted_cmds.is_empty(),
        "上限",
    )?;
    for (dy, w) in [(-256, 15), (256, 20)] {
        run(&mut m, &wh(dy), 5_000, dr)?;
        ensure_eq(val.get(), w, "ホイール")?;
    }
    val.set(0);
    let dp = |u: &mut Ui<CtlCmd>| NumericUpDown::new(&val, 0..=100).step(1).show(u);
    run(&mut m, &[mv(sx, uy), md(sx, uy)], 7_000, dp)?;
    ensure_eq(val.get(), 1, "押下")?;
    for f in 1..=32u64 {
        run(&mut m, &[], 7_000 + f * 16_000, dp)?;
    }
    ensure_eq(val.get(), 4, "24/28/32リピート")?;
    run(&mut m, &[mu(sx, uy)], 600_000, dp)?;
    for f in 1..=8u64 {
        run(&mut m, &[], 600_000 + f * 16_000, dp)?;
    }
    ensure_eq(val.get(), 4, "解放停止")?;
    let (mx, mn, rv) = (
        Signal::new(i32::MAX - 2),
        Signal::new(i32::MIN + 2),
        Signal::new(0i32),
    );
    for (s, q, w) in [(&mx, 1u32, i32::MAX), (&mn, 3u32, i32::MIN)] {
        let mut m2 = UiMemory::new();
        let ds = |u: &mut Ui<CtlCmd>| NumericUpDown::new(s, i32::MIN..=i32::MAX).step(10).show(u);
        let rx = run(&mut m2, &[], 1_000, ds)?.1.control.rect;
        let py = rx.y + (rx.height * q / 4) as i32;
        run(&mut m2, &clk((rx.right() as i32) - 8, py), 2_000, ds)?;
        ensure_eq(s.get(), w, "i32飽和")?;
    }
    rf(&mut m, &[], 9_000, |u| {
        let _ = NumericUpDown::new(&rv, 20..=-20).step(5).show(u);
    })?;
    Ok(())
}

fn w042_numeric_up_down_inline_edit_clamp_escape_blur_and_readonly() -> TestResult {
    let (val, mut m) = (Signal::new(10i32), UiMemory::new());
    let dr = |u: &mut Ui<CtlCmd>| {
        (
            NumericUpDown::new(&val, -100..=250)
                .on_change(CtlCmd::Num)
                .show(u),
            Button::new("B", CtlCmd::Other).show(u).rect,
        )
    };
    let (_, (r0, br)) = run(&mut m, &[], 1_000, dr)?;
    let nr = r0.control.rect;
    let (tx, ty) = (nr.x + 16, nr.y + (nr.height / 2) as i32);
    let (oe, (re, _)) = run(&mut m, &clk(tx, ty), 2_000, dr)?;
    ensure(re.is_editing_text && oe.ime_spot_px.is_some(), "IME")?;
    for (i, (s, k, want)) in [
        ("-45", KeyCode::Enter, -45),
        ("99999999999999", KeyCode::Enter, 250),
        ("123", KeyCode::Escape, 250),
    ]
    .into_iter()
    .enumerate()
    {
        if i > 0 {
            run(&mut m, &clk(tx, ty), 3_000, dr)?;
        }
        run(&mut m, &txt(s), 4_000, dr)?;
        let (o, (rx, _)) = run(&mut m, &kd(k, N), 4_500, dr)?;
        ensure(
            !rx.is_editing_text && val.get() == want,
            "編集/クランプ/Esc",
        )?;
        if k == KeyCode::Escape {
            ensure(o.emitted_cmds.is_empty(), "Esc非発火")?;
        }
    }
    run(&mut m, &clk(tx, ty), 8_000, dr)?;
    run(&mut m, &txt("77"), 9_000, dr)?;
    let (bx, by) = ctr(br);
    ensure(
        !run(&mut m, &clk(bx, by), 10_000, dr)?.1.0.is_editing_text && val.get() == 77,
        "離脱確定",
    )?;
    let (ro, mut m2) = (Signal::new(5i32), UiMemory::new());
    let dro = |u: &mut Ui<CtlCmd>| {
        NumericUpDown::new(&ro, 0..=50)
            .step(2)
            .read_only_text(true)
            .show(u)
    };
    let rr = run(&mut m2, &[], 1_000, dro)?.1.control.rect;
    let mut ev = Vec::from(clk(rr.x + 12, rr.y + 10));
    ev.extend(txt("99"));
    run(&mut m2, &ev, 2_000, dro)?;
    ensure_eq(ro.get(), 5, "RO文字無視")?;
    run(&mut m2, &kd(KeyCode::Up, N), 3_000, dro)?;
    ensure_eq(ro.get(), 7, "RO矢印")?;
    run(&mut m2, &wh(256), 4_000, dro)?;
    ensure_eq(ro.get(), 9, "ROホイール")
}

fn w042_toggle_switch_click_key_drag_and_label_placement() -> TestResult {
    let (on, mut m) = (Signal::new(false), UiMemory::new());
    let dr = |u: &mut Ui<CtlCmd>| {
        ToggleSwitch::new("Auto", &on)
            .on_change(CtlCmd::Toggle)
            .show(u)
    };
    let tr = run(&mut m, &[], 1_000, dr)?.1.control.rect;
    let (cx, cy) = ctr(tr);
    let (o1, r1) = run(&mut m, &clk(cx, cy), 2_000, dr)?;
    ensure(
        r1.changed && on.get() && o1.emitted_cmds.as_slice() == [CtlCmd::Toggle],
        "クリック",
    )?;
    for (k, w) in [(KeyCode::Space, false), (KeyCode::Enter, true)] {
        run(&mut m, &kd(k, N), 3_000, dr)?;
        ensure_eq(on.get(), w, "Space/Enter")?;
    }
    let (lx, rx, ty) = (tr.x + 6, tr.x + 30, tr.y + (tr.height / 2) as i32);
    for (a, b, w) in [(rx, lx, false), (lx, rx, true)] {
        run(&mut m, &[mv(a, ty), md(a, ty), mv(b, ty)], 4_000, dr)?;
        ensure_eq(on.get(), w, "ドラッグ中")?;
        run(&mut m, &[mu(b, ty)], 5_000, dr)?;
        ensure_eq(on.get(), w, "解放維持")?;
    }
    let (mut m2, off) = (UiMemory::new(), Signal::new(false));
    let or = rf(&mut m2, &[], 1_000, |u| {
        let _ = ToggleSwitch::new("Mode", &off)
            .label_placement(ToggleLabelPlacement::Right)
            .show(u);
    })?;
    let ol = rf(&mut m2, &[], 2_000, |u| {
        let _ = ToggleSwitch::new("Mode", &off)
            .label_placement(ToggleLabelPlacement::Left)
            .show(u);
    })?;
    ensure(
        text_x(&or.display_list, "Mode")?.ok_or("R")?
            > text_x(&ol.display_list, "Mode")?.ok_or("L")?,
        "左右",
    )?;
    let onl = rf(&mut m2, &[], 3_000, |u| {
        let _ = ToggleSwitch::without_label(&off).show(u);
    })?;
    ensure(text_x(&onl.display_list, "Mode")?.is_none(), "ラベルなし")
}
