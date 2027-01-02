//! `v0.4.4` の `VirtualList`・`ListBox`・`TreeView` 仮想スクロール／選択／階層テスト群。

use alloc::vec;
use alloc::vec::Vec;
use dotrs_gui::{
    ColorBgra8, DlOpcode, FlatTreeNode, ListBox, ListOption, RectPx, Signal, SizeSpec, Theme,
    TreeNode, TreeState, TreeView, Ui, UiCmd, UiFrameOutput, UiMemory, VirtualList,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId};

use crate::{TestCase, TestResult, ensure, ensure_eq};

macro_rules! tc {
    ($f:ident) => {
        (stringify!($f), $f)
    };
}

pub const CASES: &[TestCase] = &[
    tc!(v044_01_virtual_list_100k_o_visible_and_i64_scroll),
    tc!(v044_02_listbox_single_options_disabled_skip_and_activate),
    tc!(v044_03_listbox_multi_ctrl_shift_select_all),
    tc!(v044_04_treeview_expand_collapse_chevron_vs_row_select),
    tc!(v044_05_treeview_100k_collapsed_skip_and_flat_tree),
    tc!(v044_06_treeview_keyboard_nav_and_guide_lines_dl),
    tc!(v044_07_fixed_signal_id_persistence_across_layout_move),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EvCmd {
    Changed,
    Activated,
    Selected,
}
impl UiCmd for EvCmd {}

const N: KeyMod = KeyMod::NONE;
fn w0() -> PalWindowId {
    PalWindowId::from_parts(0, 1)
}
fn mv(x: i32, y: i32, m: KeyMod) -> PalEvent {
    PalEvent::MouseMove {
        window: w0(),
        x_px: x,
        y_px: y,
        modifiers: m,
    }
}
fn mb(down: bool, x: i32, y: i32, m: KeyMod) -> PalEvent {
    let (window, button) = (w0(), MouseButton::Left);
    let (x_px, y_px, modifiers) = (x, y, m);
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
fn clk(x: i32, y: i32, m: KeyMod) -> [PalEvent; 3] {
    [mv(x, y, m), mb(true, x, y, m), mb(false, x, y, m)]
}
fn kd(key: KeyCode, modifiers: KeyMod) -> [PalEvent; 1] {
    [PalEvent::KeyDown {
        window: w0(),
        key,
        modifiers,
        repeat: false,
    }]
}
fn rf(
    m: &mut UiMemory,
    w: u32,
    h: u32,
    ev: &[PalEvent],
    ts: u64,
    f: impl FnOnce(&mut Ui<EvCmd>),
) -> Result<UiFrameOutput<EvCmd>, &'static str> {
    Ui::try_run_frame(m, w, h, DPI_SCALE_100_Q8_8, Theme::dark(), ev, ts, f).map_err(|_| "UI失敗")
}

fn v044_01_virtual_list_100k_o_visible_and_i64_scroll() -> TestResult {
    let scroll = Signal::new(0i32);
    let mut mem = UiMemory::new();
    let max_s = (100_000i32 * 24) - 238;
    for (req, exp_sc, total, lo, hi) in [
        (0, 0, 100_000usize, 0usize, 15usize),
        (1_200_000, 1_200_000, 100_000, 49_999, 50_015),
        (2_400_000, max_s, 100_000, 99_988, 99_999),
        (100, 0, 0, 0, 0),
    ] {
        scroll.set(req);
        let (mut calls, mut min_i, mut max_i, mut resp) = (0usize, usize::MAX, 0usize, None);
        let _ = rf(&mut mem, 240, 240, &[], 1_000, |ui| {
            let vl = VirtualList::new(total)
                .scroll_offset(&scroll)
                .row_height(24)
                .striped(true);
            resp = Some(vl.show(ui, |row, p| {
                calls = calls.saturating_add(1);
                min_i = min_i.min(row.index);
                max_i = max_i.max(row.index);
                row.paint_background(p);
                row.paint_text(p, "R");
            }));
        })?;
        let r = resp.ok_or("resp欠落")?;
        ensure_eq(calls, r.visible_rendered_count, "可視行数==呼出回数")?;
        ensure(calls <= 20, "10万件で呼出<=20")?;
        ensure_eq(r.scroll_offset_px, exp_sc, "スクロール位置クランプ")?;
        if total == 0 {
            ensure_eq(calls, 0, "空リストは0回")?;
        } else {
            ensure(min_i >= lo && max_i <= hi, "可視インデックス範囲")?;
        }
    }
    scroll.set(0);
    let draw = |u: &mut Ui<EvCmd>, c: &mut usize, mx: &mut usize| {
        let vl = VirtualList::new(100_000)
            .scroll_offset(&scroll)
            .row_height(24);
        vl.show(u, |row, p| {
            *c = c.saturating_add(1);
            *mx = (*mx).max(row.index);
            row.paint_background(p);
        })
    };
    let (mut c, mut mx, mut c2, mut mx2, mut c3, mut mx3, mut r_end) = (0, 0, 0, 0, 0, 0, None);
    let drag = [mv(233, 8, N), mb(true, 233, 8, N)];
    let _ = rf(&mut mem, 240, 240, &[], 2_000, |u| {
        let _ = draw(u, &mut c, &mut mx);
    })?;
    let _ = rf(&mut mem, 240, 240, &drag, 3_000, |u| {
        let _ = draw(u, &mut c, &mut mx);
    })?;
    let _ = rf(&mut mem, 240, 240, &[mv(233, 239, N)], 4_000, |u| {
        r_end = Some(draw(u, &mut c2, &mut mx2));
    })?;
    let _ = rf(&mut mem, 240, 240, &[mb(false, 233, 239, N)], 5_000, |u| {
        let _ = draw(u, &mut c3, &mut mx3);
    })?;
    let end_sc = r_end.ok_or("r_end")?.scroll_offset_px;
    ensure_eq(end_sc, max_s, "サムドラッグ末尾ジャンプ")?;
    ensure(
        c2 <= 20 && c3 <= 20 && mx2 == 99_999,
        "末尾到達とO(可視)維持",
    )
}

fn v044_02_listbox_single_options_disabled_skip_and_activate() -> TestResult {
    let (basic_sel, pair_sel, opt_sel) = (
        Signal::new(Some(0usize)),
        Signal::new(10u32),
        Signal::new(0u32),
    );
    let (basic_items, pairs) = (["A", "B", "C"], [(10u32, "P1"), (20u32, "P2")]);
    let opts = [
        ListOption::new(0u32, "Zero").enabled(true),
        ListOption::new(1u32, "OneDis").enabled(false),
        ListOption::new(2u32, "Two").enabled(true),
        ListOption::new(3u32, "ThreeDis").enabled(false),
        ListOption::new(4u32, "Four").enabled(true),
    ];
    let mut mem = UiMemory::new();
    let _ = rf(&mut mem, 240, 200, &[], 100, |u| {
        let _ = ListBox::new(&basic_sel, &basic_items)
            .size(SizeSpec::fixed(100, 48))
            .show(u);
        let _ = ListBox::from_pairs(&pair_sel, &pairs)
            .size(SizeSpec::fixed(100, 48))
            .show(u);
    })?;
    let (mut m, mut r1, mut r2, mut rd, mut rk, mut re) =
        (UiMemory::new(), None, None, None, None, None);
    let draw = |u: &mut Ui<EvCmd>| {
        ListBox::from_options(&opt_sel, &opts)
            .size(SizeSpec::fixed(180, 72))
            .on_change(EvCmd::Changed)
            .on_activate(EvCmd::Activated)
            .show(u)
    };
    let _ = rf(&mut m, 240, 120, &[], 500, |u| {
        let _ = draw(u);
    })?;
    let o1 = rf(&mut m, 240, 120, &clk(40, 12, N), 1_000, |u| {
        r1 = Some(draw(u))
    })?;
    ensure(
        r1.is_some_and(|r| r.activated_index.is_none()) && o1.emitted_cmds.is_empty(),
        "1回目非確定",
    )?;
    let o2 = rf(&mut m, 240, 120, &clk(40, 12, N), 50_000, |u| {
        r2 = Some(draw(u))
    })?;
    ensure(
        r2.and_then(|r| r.activated_index) == Some(0) && o2.emitted_cmds == [EvCmd::Activated],
        "ダブルクリック確定",
    )?;
    let od = rf(&mut m, 240, 120, &clk(40, 36, N), 60_000, |u| {
        rd = Some(draw(u))
    })?;
    ensure(
        !rd.is_some_and(|r| r.changed) && od.emitted_cmds.is_empty() && opt_sel.get() == 0,
        "無効行遮断",
    )?;
    for (key, exp, chk_sc, ts) in [
        (KeyCode::Down, 2u32, true, 70_000u64),
        (KeyCode::Down, 4, true, 80_000),
        (KeyCode::Up, 2, false, 90_000),
        (KeyCode::Home, 0, false, 100_000),
        (KeyCode::End, 4, true, 110_000),
    ] {
        let _ = rf(&mut m, 240, 120, &kd(key, N), ts, |u| rk = Some(draw(u)))?;
        ensure_eq(opt_sel.get(), exp, "無効スキップ選択値")?;
        if chk_sc {
            ensure(rk.is_some_and(|r| r.scroll_offset_px > 0), "追従スクロール")?;
        }
    }
    let oe = rf(&mut m, 240, 120, &kd(KeyCode::Enter, N), 120_000, |u| {
        re = Some(draw(u));
    })?;
    ensure(
        re.and_then(|r| r.activated_index) == Some(4) && oe.emitted_cmds == [EvCmd::Activated],
        "Enter確定",
    )
}

fn v044_03_listbox_multi_ctrl_shift_select_all() -> TestResult {
    let sel = Signal::new(Vec::<usize>::new());
    let items = ["I0", "I1", "I2", "I3", "I4", "I5"];
    let mut mem = UiMemory::new();
    let draw = |u: &mut Ui<EvCmd>| {
        ListBox::multi(&sel, &items)
            .size(SizeSpec::fixed(180, 200))
            .on_change(EvCmd::Changed)
            .show(u)
    };
    let _ = rf(&mut mem, 240, 220, &[], 500, |u| {
        let _ = draw(u);
    })?;
    let steps: &[(&[PalEvent], &[usize], u64)] = &[
        (&clk(40, 36, N), &[1], 1_000),
        (&clk(40, 84, KeyMod::CTRL), &[1, 3], 2_000),
        (&clk(40, 36, KeyMod::CTRL), &[3], 3_000),
        (&clk(40, 108, KeyMod::SHIFT), &[1, 2, 3, 4], 4_000),
        (&kd(KeyCode::Down, KeyMod::SHIFT), &[1, 2, 3, 4, 5], 5_000),
        (&kd(KeyCode::A, KeyMod::CTRL), &[0, 1, 2, 3, 4, 5], 6_000),
    ];
    for &(evs, exp, ts) in steps {
        let mut resp = None;
        let _ = rf(&mut mem, 240, 220, evs, ts, |u| {
            resp = Some(draw(u));
        })?;
        ensure(resp.is_some_and(|r| r.changed), "選択変更フラグ")?;
        ensure_eq(sel.get().as_slice(), exp, "複数選択状態一致")?;
    }
    let (vsel, mut m2) = (Signal::new(Vec::<usize>::new()), UiMemory::new());
    let vd = |u: &mut Ui<EvCmd>| {
        VirtualList::with_multi_selected(4, &vsel)
            .size(SizeSpec::fixed(160, 120))
            .show(u, |row, p| row.paint_background(p))
    };
    let _ = rf(&mut m2, 200, 140, &[], 500, |u| {
        let _ = vd(u);
    })?;
    let _ = rf(&mut m2, 200, 140, &clk(30, 12, N), 1_000, |u| {
        let _ = vd(u);
    })?;
    let _ = rf(&mut m2, 200, 140, &clk(30, 60, KeyMod::CTRL), 2_000, |u| {
        let _ = vd(u);
    })?;
    ensure_eq(
        vsel.get().as_slice(),
        [0usize, 2].as_slice(),
        "VirtualList複数選択",
    )
}

fn v044_04_treeview_expand_collapse_chevron_vs_row_select() -> TestResult {
    let leaf = [TreeNode::leaf(3u32, "Leaf").fg_color(ColorBgra8::from_rgb(100, 220, 120))];
    let mid = [TreeNode::branch(2u32, "Mid", &leaf).badge("1")];
    let roots = [TreeNode::branch(1u32, "Root", &mid).badge("2")];
    let state = Signal::new(TreeState::<u32>::new());
    let mut mem = UiMemory::new();
    let draw = |u: &mut Ui<EvCmd>| {
        TreeView::new(&state, &roots)
            .size(SizeSpec::fixed(220, 200))
            .on_select(EvCmd::Selected)
            .show(u)
    };
    let (mut r0, mut r1, mut r2) = (None, None, None);
    let _ = rf(&mut mem, 240, 220, &[], 1_000, |u| r0 = Some(draw(u)))?;
    ensure_eq(r0.map(|r| r.total_visible_nodes), Some(1), "初期折畳")?;
    let o1 = rf(&mut mem, 240, 220, &clk(12, 12, N), 2_000, |u| {
        r1 = Some(draw(u))
    })?;
    let r1v = r1.ok_or("r1")?;
    ensure(
        r1v.toggled_node == Some((1, true))
            && r1v.selected.is_none()
            && !r1v.selection_changed
            && o1.emitted_cmds.is_empty()
            && r1v.total_visible_nodes == 2,
        "シェブロン同一フレーム展開＆選択不変",
    )?;
    let o2 = rf(&mut mem, 240, 220, &clk(70, 12, N), 3_000, |u| {
        r2 = Some(draw(u))
    })?;
    let r2v = r2.ok_or("r2")?;
    ensure(
        r2v.selection_changed
            && r2v.selected == Some(1)
            && r2v.toggled_node.is_none()
            && o2.emitted_cmds == [EvCmd::Selected],
        "選択＆展開維持＆on_select",
    )?;
    let gen_before = state.generation();
    let _ = rf(&mut mem, 240, 220, &[], 4_000, |u| {
        let _ = draw(u);
    })?;
    ensure_eq(state.generation(), gen_before, "無操作世代非増加")
}

fn v044_05_treeview_100k_collapsed_skip_and_flat_tree() -> TestResult {
    let mut kids = Vec::with_capacity(100_000);
    for i in 0..100_000u32 {
        kids.push(TreeNode::leaf(10 + i, "K"));
    }
    let roots = [
        TreeNode::branch(1u32, "Huge", &kids),
        TreeNode::leaf(2u32, "Tail"),
    ];
    let state = Signal::new(TreeState::<u32>::new());
    let mut mem = UiMemory::new();
    let mut r_col = None;
    let _ = rf(&mut mem, 240, 240, &[], 1_000, |u| {
        r_col = Some(TreeView::new(&state, &roots).show(u));
    })?;
    let rc = r_col.ok_or("rc")?;
    ensure(
        rc.total_visible_nodes == 2 && rc.visible_rendered_count <= 20,
        "折畳時ルート数＆<=20",
    )?;
    state.update(|s| {
        let _ = s.set_expanded(1, true);
    });
    let mut r_exp = None;
    let _ = rf(&mut mem, 240, 240, &[], 2_000, |u| {
        r_exp = Some(TreeView::new(&state, &roots).show(u));
    })?;
    let re = r_exp.ok_or("re")?;
    ensure(
        re.total_visible_nodes == 100_002 && re.visible_rendered_count <= 25,
        "展開時10万+2＆<=25",
    )?;
    let flat = [
        FlatTreeNode::new(100u32, 0, "FRoot").has_children(true),
        FlatTreeNode::new(101u32, 1, "FChild").parent(100u32),
        FlatTreeNode::new(102u32, 0, "FLeaf"),
    ];
    let (fst, mut fm, mut rf1, mut rf2) = (
        Signal::new(TreeState::<u32>::new()),
        UiMemory::new(),
        None,
        None,
    );
    let _ = rf(&mut fm, 200, 160, &[], 1_000, |u| {
        rf1 = Some(TreeView::from_flat(&fst, &flat).show(u));
    })?;
    ensure_eq(rf1.map(|r| r.total_visible_nodes), Some(2), "flat折畳")?;
    fst.update(|s| {
        let _ = s.set_expanded(100, true);
    });
    let _ = rf(&mut fm, 200, 160, &[], 2_000, |u| {
        rf2 = Some(TreeView::from_flat(&fst, &flat).show(u));
    })?;
    ensure_eq(rf2.map(|r| r.total_visible_nodes), Some(3), "flat展開")
}

fn count_dl_op(dl: &dotrs_gui::DisplayList, target: DlOpcode) -> usize {
    dl.commands()
        .iter()
        .filter(|c| DlOpcode::from_u8(c.opcode_raw()) == Some(target))
        .count()
}

fn v044_06_treeview_keyboard_nav_and_guide_lines_dl() -> TestResult {
    let kids = [
        TreeNode::leaf(2u32, "C1"),
        TreeNode::leaf(3u32, "C2Dis").enabled(false),
        TreeNode::leaf(4u32, "C3"),
    ];
    let roots = [TreeNode::branch(1u32, "Root", &kids)];
    let (state, mut mem) = (Signal::new(TreeState::<u32>::new()), UiMemory::new());
    let draw = |u: &mut Ui<EvCmd>, g: bool| {
        TreeView::new(&state, &roots)
            .show_guide_lines(g)
            .size(SizeSpec::fixed(220, 200))
            .show(u)
    };
    let _ = rf(&mut mem, 240, 220, &[], 500, |u| {
        let _ = draw(u, true);
    })?;
    let _ = rf(&mut mem, 240, 220, &clk(70, 12, N), 1_000, |u| {
        let _ = draw(u, true);
    })?;
    let seq: &[(KeyCode, Option<u32>, Option<(u32, bool)>, Option<u32>, u64)] = &[
        (KeyCode::Right, Some(1), Some((1, true)), None, 2_000),
        (KeyCode::Right, Some(2), None, None, 3_000),
        (KeyCode::Down, Some(4), None, None, 4_000),
        (KeyCode::Left, Some(1), None, None, 5_000),
        (KeyCode::Left, Some(1), Some((1, false)), None, 6_000),
        (KeyCode::Enter, Some(1), None, Some(1), 7_000),
    ];
    for &(key, es, et, ea, ts) in seq {
        let mut resp = None;
        let _ = rf(&mut mem, 240, 220, &kd(key, N), ts, |u| {
            resp = Some(draw(u, true));
        })?;
        let r = resp.ok_or("resp")?;
        ensure_eq(r.selected, es, "ツリーキー選択")?;
        ensure_eq(r.toggled_node, et, "ツリーキー開閉")?;
        ensure_eq(r.activated_node, ea, "ツリーキー確定")?;
    }
    state.update(|s| {
        let _ = s.set_expanded(1, true);
    });
    let o_on = rf(&mut mem, 240, 220, &[], 8_000, |u| {
        let _ = draw(u, true);
    })?;
    let o_off = rf(&mut mem, 240, 220, &[], 9_000, |u| {
        let _ = draw(u, false);
    })?;
    ensure(
        count_dl_op(&o_on.display_list, DlOpcode::DrawLine) > 0
            && count_dl_op(&o_on.display_list, DlOpcode::FillTriangle) > 0,
        "ガイド線有効でDrawLine/FillTriangle発行",
    )?;
    ensure_eq(
        count_dl_op(&o_off.display_list, DlOpcode::DrawLine),
        0,
        "ガイド線無効でDrawLine 0件",
    )
}

fn v044_07_fixed_signal_id_persistence_across_layout_move() -> TestResult {
    let (lb_sel, lb_sc) = (Signal::new(Vec::<usize>::new()), Signal::new(24i32));
    let items = ["R0", "R1", "R2", "R3", "R4", "R5", "R6"];
    let kids = [TreeNode::leaf(2u32, "K1"), TreeNode::leaf(3u32, "K2")];
    let roots = [TreeNode::branch(1u32, "P", &kids)];
    let mut tinit = TreeState::with_expanded(vec![1u32]);
    tinit.set_scroll_offset_px(12);
    let (tv_st, mut mem, mut lb_r) = (Signal::new(tinit), UiMemory::new(), RectPx::default());
    let (mut id1, mut id2) = (None, None);
    let draw_in = |u: &mut Ui<EvCmd>, right: bool, out_r: &mut RectPx| {
        let mut out_id = None;
        u.with_id(if right { "scope-r" } else { "scope-l" }, |ui| {
            let mut build = |p: &mut Ui<EvCmd>| {
                let lb = ListBox::multi(&lb_sel, &items)
                    .scroll_offset(&lb_sc)
                    .size(SizeSpec::fixed(160, 96))
                    .show(p);
                let tv = TreeView::new(&tv_st, &roots)
                    .size(SizeSpec::fixed(160, 48))
                    .show(p);
                *out_r = lb.control.rect;
                (
                    lb.control.id,
                    tv.control.id,
                    lb.scroll_offset_px,
                    tv.scroll_offset_px,
                )
            };
            if right {
                ui.dock_right(170, |p| out_id = Some(build(p)));
            } else {
                ui.dock_left(170, |p| out_id = Some(build(p)));
            }
        });
        out_id
    };
    let _ = rf(&mut mem, 400, 200, &[], 500, |u| {
        id1 = draw_in(u, false, &mut lb_r);
    })?;
    let _ = rf(
        &mut mem,
        400,
        200,
        &clk(lb_r.x + 30, lb_r.y + 12, N),
        1_000,
        |u| {
            id1 = draw_in(u, false, &mut lb_r);
        },
    )?;
    ensure_eq(
        lb_sel.get().as_slice(),
        [1usize].as_slice(),
        "移動前アンカー",
    )?;
    let _ = rf(&mut mem, 400, 200, &[], 2_000, |u| {
        id2 = draw_in(u, true, &mut lb_r);
    })?;
    let (a, b) = (id1.ok_or("id1")?, id2.ok_or("id2")?);
    ensure(
        a.0 == b.0 && a.1 == b.1 && b.2 == 24 && b.3 == 12 && tv_st.get().is_expanded(&1),
        "恒久ID維持",
    )?;
    let ev = clk(lb_r.x + 30, lb_r.y + 60, KeyMod::SHIFT);
    let _ = rf(&mut mem, 400, 200, &ev, 3_000, |u| {
        let _ = draw_in(u, true, &mut lb_r);
    })?;
    ensure_eq(
        lb_sel.get().as_slice(),
        [1usize, 2, 3].as_slice(),
        "移動後アンカー維持",
    )
}
