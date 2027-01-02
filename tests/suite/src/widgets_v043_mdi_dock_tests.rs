//! `v0.4.3` の `MdiWorkspace`・`DockWorkspace` 遮断・カリング・固定 ID 状態保持テスト群。

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use dotrs_gui::{
    Button, DecodedCommand, DisplayList, DockDropZone, DockNode, DockState, DockWorkspace,
    MdiState, MdiWindowEntry, MdiWindowMode, MdiWorkspace, RectPx, Sense, Signal, SizeSpec,
    TextBox, Theme, Ui, UiCmd, UiFrameOutput, UiMemory,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId};

use crate::{TestCase, TestResult, ensure, ensure_eq};

macro_rules! tc {
    ($f:ident) => {
        (stringify!($f), $f)
    };
}

pub const CASES: &[TestCase] = &[
    tc!(w043_mdi_z_order_blocks_behind_and_raises_exposed),
    tc!(w043_mdi_opaque_culling_and_canvas_clip),
    tc!(w043_mdi_arrange_modes_min_max_restore_and_tabs),
    tc!(w043_dock_five_zone_dnd_preview_and_overlay),
    tc!(w043_dock_stable_id_preserves_textbox_and_scroll_state),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum CtlCmd {
    WinBtn(u32),
}
impl UiCmd for CtlCmd {}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ChartId {
    Chart(u32),
}

// 仕様どおり `#[derive(Debug)]` を持たないペイン識別型
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum TestPane {
    Explorer,
    Editor(u32),
    Terminal,
}

const N: KeyMod = KeyMod::NONE;
const SZ: (u32, u32) = (480, 320);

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
fn md(x_px: i32, y_px: i32) -> PalEvent {
    PalEvent::MouseDown {
        window: w0(),
        button: MouseButton::Left,
        x_px,
        y_px,
        modifiers: N,
    }
}
fn mu(x_px: i32, y_px: i32) -> PalEvent {
    PalEvent::MouseUp {
        window: w0(),
        button: MouseButton::Left,
        x_px,
        y_px,
        modifiers: N,
    }
}
fn clk(x: i32, y: i32) -> [PalEvent; 3] {
    [mv(x, y), md(x, y), mu(x, y)]
}
fn kd(key: KeyCode, modifiers: KeyMod) -> [PalEvent; 1] {
    [PalEvent::KeyDown {
        window: w0(),
        key,
        modifiers,
        repeat: false,
    }]
}
fn txt(s: &str) -> Vec<PalEvent> {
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
    mut f: impl FnMut(&mut Ui<CtlCmd>) -> R,
) -> Result<(UiFrameOutput<CtlCmd>, R), &'static str> {
    let mut out = None;
    let fr = Ui::try_run_frame(
        m,
        sz.0,
        sz.1,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        ev,
        ts,
        |u| out = Some(f(u)),
    )
    .map_err(|_| "UI 失敗")?;
    Ok((fr, out.ok_or("結果なし")?))
}

fn has_overlay_preview(dl: &DisplayList) -> bool {
    let th = Theme::dark();
    let mut fill_ok = false;
    let mut bord_ok = false;
    for cmd in dl.commands() {
        match cmd.try_decode() {
            Ok(DecodedCommand::FillRect { fill, .. }) if fill == th.overlay_preview_fill => {
                fill_ok = true;
            }
            Ok(DecodedCommand::BorderRect { color, .. }) if color == th.overlay_preview_border => {
                bord_ok = true;
            }
            _ => {}
        }
    }
    fill_ok && bord_ok
}

fn node_depth<P>(node: Option<&DockNode<P>>) -> usize {
    match node {
        None | Some(DockNode::Leaf { .. }) => 0,
        Some(DockNode::Split { first, second, .. }) => {
            1 + node_depth(Some(first)).max(node_depth(Some(second)))
        }
    }
}

fn w043_mdi_z_order_blocks_behind_and_raises_exposed() -> TestResult {
    let mut st = MdiState::new();
    st.open_window(MdiWindowEntry::new(ChartId::Chart(1), "C1", 0, 0, 220, 160));
    st.open_window(MdiWindowEntry::new(
        ChartId::Chart(2),
        "C2",
        60,
        30,
        220,
        160,
    ));
    st.open_window(MdiWindowEntry::new(
        ChartId::Chart(3),
        "C3",
        110,
        60,
        220,
        160,
    ));
    let sig = Signal::new(st);
    let mut m = UiMemory::new();
    let draw = |u: &mut Ui<CtlCmd>| {
        MdiWorkspace::new(&sig).show(u, "mdi-z", |ChartId::Chart(id), ui| {
            let _ = Button::new("Act", CtlCmd::WinBtn(id))
                .size(SizeSpec::FILL)
                .show(ui);
        })
    };
    run(&mut m, SZ, &[], 1_000, draw)?;
    // Chart(3) が Chart(2) のボタン上を覆う (150, 110) をクリック -> Chart(3) のみ反応
    let (f1, r1) = run(&mut m, SZ, &clk(150, 110), 2_000, draw)?;
    ensure(
        r1.active_id == Some(ChartId::Chart(3))
            && f1.emitted_cmds.as_slice() == [CtlCmd::WinBtn(3)],
        "背面Chart(2)へ非貫通",
    )?;
    // 露出端 (12, 48) をクリック -> Chart(1) が最前面へ昇格
    let (_, r2) = run(&mut m, SZ, &clk(12, 48), 3_000, draw)?;
    ensure(r2.active_id == Some(ChartId::Chart(1)), "露出Chart(1)昇格")
}

fn w043_mdi_opaque_culling_and_canvas_clip() -> TestResult {
    let mut st = MdiState::new();
    st.open_window(MdiWindowEntry::new(
        ChartId::Chart(1),
        "Back",
        20,
        20,
        160,
        110,
    ));
    st.open_window(MdiWindowEntry::new(
        ChartId::Chart(2),
        "Front",
        10,
        10,
        240,
        180,
    ));
    let sig = Signal::new(st);
    let mut m = UiMemory::new();
    let mut built = Vec::new();
    let (_, r1) = run(&mut m, SZ, &[], 1_000, |u| {
        MdiWorkspace::new(&sig).show(u, "mdi-cull", |ChartId::Chart(id), ui| {
            built.push(id);
            let _ = Button::new("B", CtlCmd::WinBtn(id)).show(ui);
        })
    })?;
    ensure(
        r1.culled_count == 1 && !built.contains(&1),
        "完全被覆カリング0回構築",
    )?;
    // 最大化時は残り全背面窓がカリングされる
    sig.update(|s| {
        s.open_window(MdiWindowEntry::new(
            ChartId::Chart(3),
            "C3",
            40,
            40,
            160,
            110,
        ));
        let _ = s.maximize(&ChartId::Chart(1));
    });
    built.clear();
    let (_, r2) = run(&mut m, SZ, &[], 2_000, |u| {
        MdiWorkspace::new(&sig).show(u, "mdi-cull", |ChartId::Chart(id), ui| {
            built.push(id);
            let _ = Button::new("B", CtlCmd::WinBtn(id)).show(ui);
        })
    })?;
    ensure(
        r2.culled_count == 2 && built.as_slice() == [1],
        "最大化時背面カリング2枚",
    )?;
    // 右下へはみ出す窓でも出力クリップ矩形が canvas_rect を越えない
    sig.update(|s| {
        let _ = s.restore(&ChartId::Chart(1));
        if let Some(w) = s.window_mut(&ChartId::Chart(1)) {
            (w.x_logical, w.y_logical, w.w_logical, w.h_logical) = (360, 220, 220, 160);
        }
        let _ = s.close_window(&ChartId::Chart(2));
        let _ = s.close_window(&ChartId::Chart(3));
    });
    let (f3, r3) = run(&mut m, SZ, &[], 3_000, |u| {
        MdiWorkspace::new(&sig).show_bottom_tabs(false).show(
            u,
            "mdi-cull",
            |ChartId::Chart(id), ui| {
                let _ = Button::new("Out", CtlCmd::WinBtn(id))
                    .size(SizeSpec::fixed(200, 140))
                    .show(ui);
            },
        )
    })?;
    let cv = r3.canvas_rect;
    for cl in f3.display_list.clips().iter().skip(1) {
        let cr = cl.to_rect_px();
        ensure(
            cr.x >= cv.x && cr.y >= cv.y && cr.right() <= cv.right() && cr.bottom() <= cv.bottom(),
            "canvas_rect 厳密クリップ",
        )?;
    }
    Ok(())
}

fn w043_mdi_arrange_modes_min_max_restore_and_tabs() -> TestResult {
    let mut st = MdiState::new();
    for i in 1..=3u32 {
        st.open_window(MdiWindowEntry::new(
            ChartId::Chart(i),
            "W",
            10,
            10,
            150,
            100,
        ));
    }
    st.arrange_cascade(333, 221);
    let c0 = st.windows_in_z_order().first().ok_or("c0")?;
    let c1 = st.windows_in_z_order().get(1).ok_or("c1")?;
    ensure(
        c1.x_logical > c0.x_logical && c1.y_logical > c0.y_logical,
        "カスケード段差",
    )?;

    st.arrange_tile_horizontal(333, 221);
    let (mut y_acc, mut sum_h) = (0i32, 0i32);
    for w in st.windows_in_z_order() {
        ensure(
            w.x_logical == 0 && w.w_logical == 333 && w.y_logical == y_acc,
            "水平隙間0",
        )?;
        y_acc = y_acc.saturating_add(w.h_logical);
        sum_h = sum_h.saturating_add(w.h_logical);
    }
    ensure_eq(sum_h, 221, "水平合計高さ一致")?;

    st.arrange_tile_vertical(333, 221);
    let (mut x_acc, mut sum_w) = (0i32, 0i32);
    for w in st.windows_in_z_order() {
        ensure(
            w.y_logical == 0 && w.h_logical == 221 && w.x_logical == x_acc,
            "垂直隙間0",
        )?;
        x_acc = x_acc.saturating_add(w.w_logical);
        sum_w = sum_w.saturating_add(w.w_logical);
    }
    ensure_eq(sum_w, 333, "垂直合計幅一致")?;

    let orig = st.window(&ChartId::Chart(1)).ok_or("w1")?.clone();
    ensure(st.maximize(&ChartId::Chart(1)), "max")?;
    ensure(st.restore(&ChartId::Chart(1)), "restore")?;
    let rest = st.window(&ChartId::Chart(1)).ok_or("w1r")?;
    ensure(
        rest.mode == MdiWindowMode::Normal
            && rest.x_logical == orig.x_logical
            && rest.w_logical == orig.w_logical,
        "max->restore 矩形復元",
    )?;
    ensure(st.minimize(&ChartId::Chart(1)), "min")?;
    let sig = Signal::new(st);
    let mut m = UiMemory::new();
    let draw = |u: &mut Ui<CtlCmd>| MdiWorkspace::new(&sig).show(u, "mdi-arr", |_, _| {});
    run(&mut m, SZ, &[], 1_000, draw)?;
    // Chart(1) は直前の maximize/restore で Z 順末尾に移ったためタブ順は [2, 3, 1]（3 番目 x: 320..480）
    let (_, r_rest) = run(&mut m, SZ, &clk(360, 307), 2_000, draw)?;
    ensure(
        r_rest.active_id == Some(ChartId::Chart(1))
            && sig
                .get()
                .window(&ChartId::Chart(1))
                .is_some_and(|w| w.mode == MdiWindowMode::Normal),
        "下部タブクリック復元",
    )?;
    // 下部タブ Chart(1) の [×] クリック（右端 10px 内側）でクローズ
    let (_, r_cl) = run(&mut m, SZ, &clk(470, 307), 3_000, draw)?;
    ensure(
        r_cl.closed_id == Some(ChartId::Chart(1)),
        "下部タブ[×]クローズ",
    )
}

fn w043_dock_five_zone_dnd_preview_and_overlay() -> TestResult {
    let mut d = DockState::new(vec![TestPane::Explorer, TestPane::Editor(1)]);
    d.set_pane_title(TestPane::Explorer, "Files");
    d.set_pane_title(TestPane::Editor(1), "Main");
    let root_id = d.first_leaf_id().ok_or("root")?;
    let sig = Signal::new(d);
    let mut m = UiMemory::new();
    let draw = |u: &mut Ui<CtlCmd>| DockWorkspace::new(&sig).show(u, "dk-dnd", |_, _| {});
    run(&mut m, SZ, &[], 1_000, draw)?;
    // タブ 1 (Editor(1): x 180..360, y 0..26) を掴んでドラッグ開始
    run(&mut m, SZ, &[mv(240, 13), md(240, 13)], 2_000, draw)?;
    let zones = [
        ((20, 160), DockDropZone::Left, RectPx::new(0, 0, 240, 320)),
        (
            (460, 160),
            DockDropZone::Right,
            RectPx::new(240, 0, 240, 320),
        ),
        ((240, 20), DockDropZone::Top, RectPx::new(0, 0, 480, 160)),
        (
            (240, 300),
            DockDropZone::Bottom,
            RectPx::new(0, 160, 480, 160),
        ),
        (
            (240, 160),
            DockDropZone::Center,
            RectPx::new(0, 0, 480, 320),
        ),
    ];
    for (idx, ((px, py), want_z, want_r)) in zones.into_iter().enumerate() {
        let (fr, rd) = run(&mut m, SZ, &[mv(px, py)], 2_500 + (idx as u64) * 100, draw)?;
        ensure(
            rd.preview_zone == Some((root_id, want_z, want_r))
                && has_overlay_preview(&fr.display_list),
            "5ゾーン preview_zone & Overlay",
        )?;
    }
    // Right へ移動してドロップ確定
    run(&mut m, SZ, &[mv(460, 160)], 3_500, draw)?;
    let (_, rdrop) = run(&mut m, SZ, &[mu(460, 160)], 4_000, draw)?;
    ensure(
        rdrop.docked_event == Some((TestPane::Editor(1), root_id, DockDropZone::Right))
            && sig.get().leaf_count() == 2,
        "Right ドロップ分割",
    )
}

fn w043_dock_stable_id_preserves_textbox_and_scroll_state() -> TestResult {
    let mut d = DockState::new(vec![
        TestPane::Explorer,
        TestPane::Editor(1),
        TestPane::Terminal,
    ]);
    let root_id = d.first_leaf_id().ok_or("root")?;
    let _ = d.activate_pane(&TestPane::Editor(1));
    let dock_sig = Signal::new(d);
    let ed_text = Signal::new(String::from("hello"));
    let mut m = UiMemory::new();
    let draw = |u: &mut Ui<CtlCmd>| {
        let mut st = (RectPx::default(), RectPx::default(), 0usize, 0i32);
        let resp = DockWorkspace::new(&dock_sig)
            .min_leaf_size_logical(40, 40)
            .show(u, "dk-sid", |pane, ui| {
                if pane == TestPane::Editor(1) {
                    let tb = TextBox::new(&ed_text).key("ed-tb").show(ui);
                    st.0 = tb.response.rect;
                    st.2 = tb.caret_byte;
                    let sr = ui.control(
                        "editor_scroll",
                        SizeSpec::fixed(160, 40),
                        Sense::SCROLL,
                        |ctx, _| {
                            let dy = ctx.scroll_delta_px().y;
                            let v = ctx.with_state_default(|off: &mut i32| {
                                if dy != 0 {
                                    *off = off.saturating_add(dy);
                                }
                                *off
                            });
                            st.3 = v;
                        },
                    );
                    st.1 = sr.rect;
                } else {
                    let _ = Button::new("Other", CtlCmd::WinBtn(0)).show(ui);
                }
            });
        (resp, st)
    };
    let (_, (_, (tbr, scr, _, _))) = run(&mut m, SZ, &[], 1_000, draw)?;
    // TextBox 入力・キャレット移動・Undo 履歴作成
    run(&mut m, SZ, &clk(tbr.x + 8, tbr.y + 8), 2_000, draw)?;
    run(&mut m, SZ, &kd(KeyCode::End, N), 2_200, draw)?;
    run(&mut m, SZ, &kd(KeyCode::Left, N), 2_300, draw)?;
    run(&mut m, SZ, &kd(KeyCode::Left, N), 2_400, draw)?;
    let (_, (_, (_, _, caret_before, _))) = run(&mut m, SZ, &txt("!"), 2_500, draw)?;
    ensure_eq(ed_text.get().as_str(), "hel!lo", "編集前文字列")?;
    // ローカル文字列キー "editor_scroll" を非ゼロオフセットへ
    run(&mut m, SZ, &[mv(scr.x + 20, scr.y + 10)], 2_600, draw)?;
    let (_, (_, (_, _, _, off_before))) = run(&mut m, SZ, &wh(-512), 2_700, draw)?;
    ensure(off_before > 0, "editor_scroll 非ゼロ")?;
    // Right 水平分割 -> Bottom 垂直分割（深さ 2）-> Center 合流 & 自動畳み込み
    dock_sig.update(|s| {
        let _ = s.dock_pane_to_zone(TestPane::Editor(1), root_id, DockDropZone::Right);
    });
    let r_leaf = dock_sig
        .get()
        .find_pane_leaf(&TestPane::Editor(1))
        .ok_or("rl")?
        .0;
    ensure_eq(node_depth(dock_sig.get().root()), 1, "深さ1水平分割")?;
    dock_sig.update(|s| {
        let _ = s.dock_pane_to_zone(TestPane::Terminal, r_leaf, DockDropZone::Bottom);
    });
    ensure_eq(node_depth(dock_sig.get().root()), 2, "深さ2垂直分割")?;
    dock_sig.update(|s| {
        let _ = s.dock_pane_to_zone(TestPane::Editor(1), root_id, DockDropZone::Center);
    });
    ensure_eq(node_depth(dock_sig.get().root()), 1, "自動畳み込み深さ1")?;
    let (_, (_, (tbr_after, _, caret_after, off_after))) = run(&mut m, SZ, &[], 3_000, draw)?;
    ensure(
        ed_text.get() == "hel!lo" && caret_after == caret_before && off_after == off_before,
        "移動後の文字列・キャレット・scroll保持",
    )?;
    // Undo 履歴保持確認（Ctrl+Z で "hello" に戻る）
    run(
        &mut m,
        SZ,
        &clk(tbr_after.x + 8, tbr_after.y + 8),
        3_200,
        draw,
    )?;
    run(&mut m, SZ, &kd(KeyCode::Z, KeyMod::CTRL), 3_300, draw)?;
    ensure_eq(ed_text.get().as_str(), "hello", "Undo履歴完全保持")?;
    // スプリッタドラッグによる ratio_bp 更新 & タブ [×] クローズ自動畳み込み
    run(&mut m, SZ, &[mv(240, 120), md(240, 120)], 4_000, draw)?;
    run(&mut m, SZ, &[mv(290, 120)], 4_200, draw)?;
    run(&mut m, SZ, &[mu(290, 120)], 4_400, draw)?;
    let moved_bp = match dock_sig.get().root() {
        Some(DockNode::Split { ratio_bp, .. }) => *ratio_bp,
        _ => 0,
    };
    ensure(moved_bp != 5_000 && moved_bp > 5_000, "スプリッタ比率更新")?;
    let (_, (r_close, _)) = run(&mut m, SZ, &clk(462, 12), 5_000, draw)?;
    ensure(
        r_close.closed_pane == Some(TestPane::Terminal) && node_depth(dock_sig.get().root()) == 0,
        "タブ[×]自動畳み込み",
    )
}
