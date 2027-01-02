//! `v0.4.3` の `TabControl`・`SplitContainer`・`FloatingWindow` 単体・境界・Z 順遮断テスト群。

use alloc::string::String;
use dotrs_gui::{
    Button, DecodedCommand, DisplayList, FloatingWindow, FloatingWindowState, RectPx, Signal,
    SizeSpec, SplitAxis, SplitContainer, TabControl, TabItem, TabStripSide, TextBox, Theme, Ui,
    UiCmd, UiFrameOutput, UiMemory,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId};

use crate::{TestCase, TestResult, ensure, ensure_eq};

macro_rules! tc {
    ($f:ident) => {
        (stringify!($f), $f)
    };
}

pub const CASES: &[TestCase] = &[
    tc!(w043_tab_select_keyboard_bottom_and_scope_isolation),
    tc!(w043_tab_close_middle_click_and_modified_dot),
    tc!(w043_tab_drag_reorder_overlay_and_scroll),
    tc!(w043_split_container_px_ratio_hidpi_clamp_and_reset),
    tc!(w043_floating_collapse_close_and_8dir_resize),
    tc!(w043_floating_z_order_raise_and_blocks_behind),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CtlCmd {
    Base,
    WinA,
    WinB,
}
impl UiCmd for CtlCmd {}

const N: KeyMod = KeyMod::NONE;
const SZ: (u32, u32) = (400, 300);

fn w0() -> PalWindowId {
    PalWindowId::from_parts(0, 1)
}
fn mv(x_px: i32, y_px: i32) -> PalEvent {
    PalEvent::MouseMove {
        window: w0(),
        x_px,
        y_px,
        modifiers: N,
    }
}
fn mb(button: MouseButton, down: bool, x_px: i32, y_px: i32) -> PalEvent {
    if down {
        PalEvent::MouseDown {
            window: w0(),
            button,
            x_px,
            y_px,
            modifiers: N,
        }
    } else {
        PalEvent::MouseUp {
            window: w0(),
            button,
            x_px,
            y_px,
            modifiers: N,
        }
    }
}
fn md(x: i32, y: i32) -> PalEvent {
    mb(MouseButton::Left, true, x, y)
}
fn mu(x: i32, y: i32) -> PalEvent {
    mb(MouseButton::Left, false, x, y)
}
fn clk(x: i32, y: i32) -> [PalEvent; 3] {
    [mv(x, y), md(x, y), mu(x, y)]
}
fn mclk(x: i32, y: i32) -> [PalEvent; 3] {
    [
        mv(x, y),
        mb(MouseButton::Middle, true, x, y),
        mb(MouseButton::Middle, false, x, y),
    ]
}
fn kd(key: KeyCode) -> [PalEvent; 1] {
    [PalEvent::KeyDown {
        window: w0(),
        key,
        modifiers: N,
        repeat: false,
    }]
}
fn txt(s: &str) -> alloc::vec::Vec<PalEvent> {
    s.chars()
        .map(|ch| PalEvent::TextInput { window: w0(), ch })
        .collect()
}
fn wh(delta_y_q8: i32) -> [PalEvent; 1] {
    [PalEvent::MouseWheel {
        window: w0(),
        delta_x_q8: 0,
        delta_y_q8,
        modifiers: N,
    }]
}
fn run<R>(
    m: &mut UiMemory,
    sz: (u32, u32),
    ev: &[PalEvent],
    ts: u64,
    f: impl FnMut(&mut Ui<CtlCmd>) -> R,
) -> Result<(UiFrameOutput<CtlCmd>, R), &'static str> {
    run_dpi(m, sz, DPI_SCALE_100_Q8_8, ev, ts, f)
}
fn run_dpi<R>(
    m: &mut UiMemory,
    sz: (u32, u32),
    dpi: u16,
    ev: &[PalEvent],
    ts: u64,
    mut f: impl FnMut(&mut Ui<CtlCmd>) -> R,
) -> Result<(UiFrameOutput<CtlCmd>, R), &'static str> {
    let mut out = None;
    let fr = Ui::try_run_frame(m, sz.0, sz.1, dpi, Theme::dark(), ev, ts, |u| {
        out = Some(f(u))
    })
    .map_err(|_| "UI 失敗")?;
    Ok((fr, out.ok_or("結果なし")?))
}

fn tab_width(label: &str, modified: bool, closable: bool) -> i32 {
    let tw = (label.len() as i32).saturating_mul(8);
    let ex = (if modified { 10 } else { 0 }) + (if closable { 18 } else { 0 });
    (20 + tw + ex).clamp(56, 220)
}

fn has_fill(dl: &DisplayList, color: dotrs_gui::ColorBgra8) -> bool {
    dl.commands().iter().any(
        |c| matches!(c.try_decode(), Ok(DecodedCommand::FillRect { fill, .. }) if fill == color),
    )
}

fn has_round_fill(dl: &DisplayList, color: dotrs_gui::ColorBgra8) -> bool {
    dl.commands().iter().any(
        |c| matches!(c.try_decode(), Ok(DecodedCommand::RoundedRect { fill, .. }) if fill == color),
    )
}

fn count_lines(dl: &DisplayList) -> usize {
    dl.commands()
        .iter()
        .filter(|c| matches!(c.try_decode(), Ok(DecodedCommand::DrawLine { .. })))
        .count()
}

fn find_text_x(dl: &DisplayList, s: &str) -> Result<Option<i32>, &'static str> {
    let want: alloc::vec::Vec<u32> = s.chars().map(|c| c as u32).collect();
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

fn w043_tab_select_keyboard_bottom_and_scope_isolation() -> TestResult {
    let tabs = [
        TabItem::new(10, "One").modified(true).closable(true),
        TabItem::new(20, "Skip").enabled(false),
        TabItem::new(30, "Two").closable(true),
        TabItem::new(40, "End"),
    ];
    let (act, mut m) = (Signal::new(0usize), UiMemory::new());
    let (t0, t1, t2) = (
        Signal::new(String::from("alpha")),
        Signal::new(String::from("beta")),
        Signal::new(String::from("gamma")),
    );
    let draw = |u: &mut Ui<CtlCmd>| {
        let mut tb_r = RectPx::default();
        let mut caret = 0usize;
        let r = TabControl::new(&act, &tabs)
            .strip_side(TabStripSide::Bottom)
            .show(u, "tc-main", |idx, ui| {
                let sig = match idx {
                    0 => &t0,
                    2 => &t1,
                    _ => &t2,
                };
                let tb = TextBox::new(sig).key("tab-tb").show(ui);
                tb_r = tb.response.rect;
                caret = tb.caret_byte;
            });
        (r, tb_r, caret)
    };
    let (_, (r0, tb0, _)) = run(&mut m, SZ, &[], 1_000, draw)?;
    ensure(
        r0.response.rect.y as i64 >= r0.body_rect.bottom(),
        "Bottom 配置反転",
    )?;
    // タブ 0 の TextBox をフォーカスしキャレットを末尾へ移動
    run(&mut m, SZ, &clk(tb0.x + 8, tb0.y + 8), 2_000, draw)?;
    run(&mut m, SZ, &kd(KeyCode::End), 2_500, draw)?;
    let (_, (_, _, c0)) = run(&mut m, SZ, &txt("!"), 3_000, draw)?;
    ensure_eq(t0.get().as_str(), "alpha!", "タブ0入力")?;
    // タブ 2 をクリック切替（タブ 1 は無効）
    let w0_t = tab_width("One", true, true);
    let w1_t = tab_width("Skip", false, false);
    let tx2 = w0_t + w1_t + 12;
    let ty = r0.response.rect.y + 14;
    let (_, (r2, tb2, _)) = run(&mut m, SZ, &clk(tx2, ty), 4_000, draw)?;
    ensure(
        r2.selection_changed && r2.active_index == 2 && r2.active_id == Some(30),
        "タブ2クリック選択",
    )?;
    run(&mut m, SZ, &clk(tb2.x + 8, tb2.y + 8), 4_500, draw)?;
    run(&mut m, SZ, &txt("?"), 5_000, draw)?;
    ensure(
        t1.get().contains('?') && !t0.get().contains('?'),
        "スコープ独立",
    )?;
    // タブバーへフォーカス戻し、矢印・Home・End（無効タブ 1 スキップ確認）
    let (_, (rs, _, _)) = run(&mut m, SZ, &clk(tx2, ty), 6_000, draw)?;
    ensure_eq(rs.active_index, 2, "タブ再フォーカス")?;
    let (_, (rl, _, _)) = run(&mut m, SZ, &kd(KeyCode::Left), 6_500, draw)?;
    ensure_eq(rl.active_index, 0, "Left 無効スキップ")?;
    let (_, (rr, _, _)) = run(&mut m, SZ, &kd(KeyCode::Right), 7_000, draw)?;
    ensure_eq(rr.active_index, 2, "Right 無効スキップ")?;
    let (_, (re, _, _)) = run(&mut m, SZ, &kd(KeyCode::End), 7_500, draw)?;
    ensure_eq(re.active_index, 3, "End")?;
    let (_, (rh, _, c_back)) = run(&mut m, SZ, &kd(KeyCode::Home), 8_000, draw)?;
    ensure_eq(rh.active_index, 0, "Home")?;
    ensure_eq(c_back, c0, "タブ0キャレット保持")
}

fn w043_tab_close_middle_click_and_modified_dot() -> TestResult {
    let tabs = [
        TabItem::new(1, "T0").modified(true).closable(true),
        TabItem::new(2, "T1").closable(true),
        TabItem::new(3, "T2").closable(true),
    ];
    let (act, mut m) = (Signal::new(0usize), UiMemory::new());
    let draw = |u: &mut Ui<CtlCmd>| TabControl::new(&act, &tabs).show_bar(u, "tc-close");
    let (f0, _) = run(&mut m, SZ, &[], 1_000, draw)?;
    ensure(
        has_round_fill(&f0.display_list, Theme::dark().accent)
            && count_lines(&f0.display_list) >= 6,
        "未保存●と[×]同時描画",
    )?;
    let w0_t = tab_width("T0", true, true);
    let w1_t = tab_width("T1", false, true);
    let close_x1 = w0_t + w1_t - 14;
    let (_, rc) = run(&mut m, SZ, &clk(close_x1, 14), 2_000, draw)?;
    ensure(
        rc.closed_index == Some(1) && rc.closed_id == Some(2) && rc.active_index == 0,
        "非アクティブ[×]クローズ非切替",
    )?;
    let mid_x2 = w0_t + w1_t + 16;
    let (_, rm) = run(&mut m, SZ, &mclk(mid_x2, 14), 3_000, draw)?;
    ensure(
        rm.closed_index == Some(2) && rm.closed_id == Some(3),
        "中クリッククローズ",
    )
}

fn w043_tab_drag_reorder_overlay_and_scroll() -> TestResult {
    let tabs = [
        TabItem::new(1, "TabA").closable(true),
        TabItem::new(2, "TabB").closable(true),
        TabItem::new(3, "TabC").closable(true),
    ];
    let (act, mut m) = (Signal::new(0usize), UiMemory::new());
    let draw = |u: &mut Ui<CtlCmd>| TabControl::new(&act, &tabs).show_bar(u, "tc-dnd");
    let tw = tab_width("TabA", false, true);
    run(&mut m, SZ, &[], 1_000, draw)?;
    run(&mut m, SZ, &[mv(18, 14), md(18, 14)], 2_000, draw)?;
    run(&mut m, SZ, &[mv(40, 14)], 2_500, draw)?;
    let dest_x = tw * 2 + tw - 8;
    let (f_ov, _) = run(&mut m, SZ, &[mv(dest_x, 14)], 3_000, draw)?;
    ensure(
        has_round_fill(&f_ov.display_list, Theme::dark().overlay_preview_fill)
            && has_fill(&f_ov.display_list, Theme::dark().accent),
        "ドラッグ中 Overlay ガイド",
    )?;
    let (_, rd) = run(&mut m, SZ, &[mu(dest_x, 14)], 3_500, draw)?;
    ensure(
        rd.reordered == Some((0, 2)) && rd.active_index == 2 && act.get() == 2,
        "並替確定と active 追従",
    )?;

    // 狭幅スクロール検証（‹ / › クリック & ホイール）
    let many = [
        TabItem::new(1, "One1"),
        TabItem::new(2, "Two2"),
        TabItem::new(3, "Thr3"),
        TabItem::new(4, "Fou4"),
        TabItem::new(5, "Fiv5"),
        TabItem::new(6, "Six6"),
    ];
    let (as2, mut m2) = (Signal::new(0usize), UiMemory::new());
    let ds = |u: &mut Ui<CtlCmd>| TabControl::new(&as2, &many).show_bar(u, "tc-scr");
    let (s0, _) = run(&mut m2, (200, 60), &[], 1_000, ds)?;
    let x0 = find_text_x(&s0.display_list, "Thr3")?.ok_or("g0")?;
    let (s1, _) = run(&mut m2, (200, 60), &clk(190, 14), 2_000, ds)?;
    let x1 = find_text_x(&s1.display_list, "Thr3")?.ok_or("g1")?;
    ensure(x1 < x0, "› スクロール左移動")?;
    let (s2, _) = run(&mut m2, (200, 60), &clk(170, 14), 3_000, ds)?;
    let x2 = find_text_x(&s2.display_list, "Thr3")?.ok_or("g2")?;
    ensure(x2 > x1, "‹ スクロール右復帰")?;
    run(&mut m2, (200, 60), &[mv(40, 14)], 4_000, ds)?;
    let (s3, _) = run(&mut m2, (200, 60), &wh(-256), 4_500, ds)?;
    let x3 = find_text_x(&s3.display_list, "Thr3")?.ok_or("g3")?;
    ensure(x3 < x2, "ホイール純整数スクロール")
}

fn w043_split_container_px_ratio_hidpi_clamp_and_reset() -> TestResult {
    let (px_sig, mut m) = (Signal::new(100i32), UiMemory::new());
    let draw_h = |u: &mut Ui<CtlCmd>| ui_split_h(u, &px_sig);
    let (_, rh) = run(&mut m, (300, 120), &[], 1_000, draw_h)?;
    ensure_eq(
        rh.first_rect.width + rh.splitter_rect.width + rh.second_rect.width,
        300,
        "水平隙間0px",
    )?;
    let (_, rv) = run(&mut m, (200, 240), &[], 1_500, |u| {
        u.split_vertical(&px_sig, |_| {}, |_| {})
    })?;
    ensure_eq(
        rv.first_rect.height + rv.splitter_rect.height + rv.second_rect.height,
        240,
        "垂直隙間0px",
    )?;

    // 150% DPI 連続 10 フレームドラッグ累積ドリフトゼロ確認
    let (bp, mut mh) = (Signal::new(5_000u16), UiMemory::new());
    let draw_bp = |u: &mut Ui<CtlCmd>| {
        SplitContainer::with_ratio_bp(SplitAxis::Horizontal, &bp)
            .min_sizes_logical(40, 40)
            .show(u, "sp-hidpi", |_| {}, |_| {})
    };
    let (_, r0) = run_dpi(&mut mh, (450, 120), 384, &[], 1_000, draw_bp)?;
    let sx = r0.splitter_rect.x + 2;
    let sy = r0.splitter_rect.y + 10;
    run_dpi(
        &mut mh,
        (450, 120),
        384,
        &[mv(sx, sy), md(sx, sy)],
        2_000,
        draw_bp,
    )?;
    let mut cur_x = sx;
    for i in 1..=10i32 {
        cur_x += 3;
        run_dpi(
            &mut mh,
            (450, 120),
            384,
            &[mv(cur_x, sy)],
            2_000 + (i as u64) * 100,
            draw_bp,
        )?;
    }
    let (_, rd) = run_dpi(&mut mh, (450, 120), 384, &[mu(cur_x, sy)], 4_000, draw_bp)?;
    ensure_eq(
        rd.first_rect.width,
        r0.first_rect.width.saturating_add(30),
        "150% DPI ドリフト0px",
    )?;
    // 最小クランプ確認（左端へ大きくドラッグ）
    let lx = rd.splitter_rect.x + 2;
    let cl_evs = [mv(lx, sy), md(lx, sy), mv(0, sy), mu(0, sy)];
    run_dpi(&mut mh, (450, 120), 384, &cl_evs, 5_000, draw_bp)?;
    let (_, rc) = run_dpi(&mut mh, (450, 120), 384, &[], 5_500, draw_bp)?;
    ensure_eq(rc.first_rect.width, 60, "min_sizes 150% クランプ")?;
    // ダブルクリック初期値リセット（5000bp）
    let rx = rc.splitter_rect.x + 2;
    run_dpi(&mut mh, (450, 120), 384, &clk(rx, sy), 6_000, draw_bp)?;
    run_dpi(&mut mh, (450, 120), 384, &clk(rx, sy), 6_100, draw_bp)?;
    ensure_eq(bp.get(), 5_000, "ダブルクリック初期リセット")?;
    // 極小親 12×12 パニックゼロ比例配分
    let (_, rt) = run(&mut mh, (12, 12), &[], 7_000, draw_bp)?;
    ensure_eq(
        rt.first_rect.width + rt.splitter_rect.width + rt.second_rect.width,
        12,
        "12x12 比例配分",
    )
}

fn ui_split_h(u: &mut Ui<CtlCmd>, sig: &Signal<i32>) -> dotrs_gui::SplitContainerResponse {
    u.split_horizontal(sig, |_| {}, |_| {})
}

fn w043_floating_collapse_close_and_8dir_resize() -> TestResult {
    let fw = Signal::new(FloatingWindowState::new(40, 40, 180, 120));
    let (mut m, calls) = (UiMemory::new(), core::cell::Cell::new(0usize));
    let mut step = |evs: &[PalEvent], ts: u64| {
        run(&mut m, SZ, evs, ts, |u| {
            FloatingWindow::new("Tool", &fw)
                .show(u, "fw1", |_| calls.set(calls.get().saturating_add(1)))
        })
    };
    let (_, r0) = step(&[], 1_000)?;
    ensure(r0.body_rect.is_some() && calls.get() == 1, "初期ボディ描画")?;
    // 折りたたみボタンクリック（左上 x+12, y+12）
    step(&clk(52, 52), 2_000)?;
    calls.set(0);
    let (_, rcol) = step(&[], 2_500)?;
    ensure(
        rcol.collapsed && rcol.body_rect.is_none() && calls.get() == 0 && fw.get().h_logical == 120,
        "折りたたみスキップ＆h保持",
    )?;
    // タイトルダブルクリックで展開
    step(&clk(120, 52), 3_000)?;
    step(&clk(120, 52), 3_100)?;
    ensure(!fw.get().collapsed, "ダブルクリック展開")?;
    // 左辺・上辺ドラッグで最小サイズ到達時の反対辺 0px 不動検証
    let (orig_r, orig_b) = (r0.outer_rect.right(), r0.outer_rect.bottom());
    step(&[mv(42, 100), md(42, 100)], 4_000)?;
    step(&[mv(200, 100)], 4_200)?;
    step(&[mu(200, 100)], 4_400)?;
    step(&[mv(150, 42), md(150, 42)], 5_000)?;
    step(&[mv(150, 150)], 5_200)?;
    step(&[mu(150, 150)], 5_400)?;
    let (_, rr) = step(&[], 5_500)?;
    ensure(
        rr.outer_rect.right() == orig_r && rr.outer_rect.bottom() == orig_b,
        "左/上辺最小到達で右/下辺不動",
    )?;
    // [×] クローズ
    let (cx, cy) = ((rr.outer_rect.right() as i32) - 12, rr.outer_rect.y + 12);
    let (_, rcl) = step(&clk(cx, cy), 6_000)?;
    ensure(
        !rcl.open && rcl.closed_this_frame && !fw.get().open,
        "[×]クローズ",
    )
}

fn w043_floating_z_order_raise_and_blocks_behind() -> TestResult {
    let fa = Signal::new(FloatingWindowState::new(20, 20, 180, 140));
    let fb = Signal::new(FloatingWindowState::new(80, 50, 180, 140));
    let mut m = UiMemory::new();
    let draw = |u: &mut Ui<CtlCmd>| {
        let _ = Button::new("Base", CtlCmd::Base)
            .size(SizeSpec::FILL)
            .show(u);
        let ra = FloatingWindow::new("A", &fa).show(u, "fwa", |ui| {
            let _ = Button::new("BtnA", CtlCmd::WinA)
                .size(SizeSpec::FILL)
                .show(ui);
        });
        let rb = FloatingWindow::new("B", &fb).show(u, "fwb", |ui| {
            let _ = Button::new("BtnB", CtlCmd::WinB)
                .size(SizeSpec::FILL)
                .show(ui);
        });
        (ra, rb)
    };
    run(&mut m, SZ, &[], 1_000, draw)?;
    // 重なり座標 (130, 110) をクリック: B のみ反応し A・Base は非貫通
    let (f1, _) = run(&mut m, SZ, &clk(130, 110), 2_000, draw)?;
    ensure_eq(f1.emitted_cmds.as_slice(), &[CtlCmd::WinB], "前面Bのみ反応")?;
    // A の露出部 (40, 80) クリックで A を最前面昇格
    let (f2, (ra2, _)) = run(&mut m, SZ, &clk(40, 80), 3_000, draw)?;
    ensure(
        ra2.raised && f2.emitted_cmds.as_slice() == [CtlCmd::WinA],
        "露出A昇格",
    )?;
    // 同じ重なり座標 (130, 110) を再度クリック: 今度は A のみ反応
    let (f3, _) = run(&mut m, SZ, &clk(130, 110), 4_000, draw)?;
    ensure_eq(
        f3.emitted_cmds.as_slice(),
        &[CtlCmd::WinA],
        "昇格後Aのみ反応",
    )
}
