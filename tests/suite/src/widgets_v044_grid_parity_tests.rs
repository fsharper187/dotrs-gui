//! `v0.4.4` の `DataGridView` 2D 仮想化・リサイズ・ソート・非同期 Disable・GPU 一致テスト。

#[cfg(feature = "gpu")]
use alloc::vec;
#[cfg(feature = "gpu")]
use alloc::vec::Vec;
use core::fmt::Write as _;
use dotrs_gui::{
    App, AsyncAction, AsyncExecutionPolicy, DataGridColumn, DataGridSort, DataGridState,
    DataGridView, GridSelectionMode, GroupBox, ListBox, RectPx, Signal, SizeSpec, SortDirection,
    Theme, TreeNode, TreeState, TreeView, Trigger, Ui, UiCmd, UiFrameOutput, UiMemory,
};
use dotrs_gui_pal::{
    CursorIcon, DPI_SCALE_100_Q8_8, KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId,
};

#[cfg(feature = "gpu")]
use dotrs_gui::{
    ColorBgra8, CpuBackend, GpuBackend, GpuBackendConfig, GridTextAlign, ResourceStore,
};

use crate::{TestCase, TestResult, ensure, ensure_eq};

macro_rules! tc {
    ($f:ident) => {
        (stringify!($f), $f)
    };
}

pub const CASES: &[TestCase] = &[
    tc!(v044_08_cell_writer_fixed_point_and_zero_panic_edge_cases),
    tc!(v044_09_datagrid_100k_rows_2d_virtual_culling),
    tc!(v044_10_datagrid_column_drag_resize_clamping_and_no_sort_misfire),
    tc!(v044_11_datagrid_header_sort_cycle_and_unsorted_option),
    tc!(v044_12_datagrid_row_selection_keyboard_and_sticky_header),
    tc!(v044_13_v044_async_session_and_groupbox_cascade_disable),
    #[cfg(feature = "gpu")]
    tc!(v044_14_cpu_gpu_pixel_parity_virtual_list_and_tree),
    #[cfg(feature = "gpu")]
    tc!(v044_15_cpu_gpu_pixel_parity_data_grid_view),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GridCmd {
    Sort,
    Activate,
}
impl UiCmd for GridCmd {}

const N: KeyMod = KeyMod::NONE;
fn w0() -> PalWindowId {
    PalWindowId::from_parts(0, 1)
}
fn mv(x: i32, y: i32, m: KeyMod) -> PalEvent {
    mvw(w0(), x, y, m)
}
fn mvw(window: PalWindowId, x_px: i32, y_px: i32, modifiers: KeyMod) -> PalEvent {
    PalEvent::MouseMove {
        window,
        x_px,
        y_px,
        modifiers,
    }
}
fn mb(window: PalWindowId, down: bool, x_px: i32, y_px: i32, modifiers: KeyMod) -> PalEvent {
    let button = MouseButton::Left;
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
    [
        mv(x, y, m),
        mb(w0(), true, x, y, m),
        mb(w0(), false, x, y, m),
    ]
}
fn inj_clk(
    s: &mut dotrs_gui::AppSession<impl Clone + Send + Sync + 'static, ()>,
    w: PalWindowId,
    x: i32,
    y: i32,
) {
    for e in [mvw(w, x, y, N), mb(w, true, x, y, N), mb(w, false, x, y, N)] {
        let _ = s.try_inject_event(e);
    }
}
fn kd(key: KeyCode) -> [PalEvent; 1] {
    [PalEvent::KeyDown {
        window: w0(),
        key,
        modifiers: N,
        repeat: false,
    }]
}
fn rfc<R>(
    m: &mut UiMemory,
    w: u32,
    h: u32,
    ev: &[PalEvent],
    ts: u64,
    f: impl FnOnce(&mut Ui<GridCmd>) -> R,
) -> Result<(UiFrameOutput<GridCmd>, R), &'static str> {
    let mut ret = None;
    let out = Ui::try_run_frame(m, w, h, DPI_SCALE_100_Q8_8, Theme::dark(), ev, ts, |u| {
        ret = Some(f(u));
    })
    .map_err(|_| "UI失敗")?;
    Ok((out, ret.ok_or("ret欠落")?))
}
fn rf(
    m: &mut UiMemory,
    w: u32,
    h: u32,
    ev: &[PalEvent],
    ts: u64,
    f: impl FnOnce(&mut Ui<GridCmd>),
) -> Result<UiFrameOutput<GridCmd>, &'static str> {
    Ok(rfc(m, w, h, ev, ts, f)?.0)
}

fn v044_08_cell_writer_fixed_point_and_zero_panic_edge_cases() -> TestResult {
    let (cols, st, mut mem) = (
        [DataGridColumn::new("V", 120)],
        Signal::new(DataGridState::new()),
        UiMemory::new(),
    );
    let mut check: Result<(), &'static str> = Err("cell_fn未実行");
    let _ = rf(&mut mem, 200, 120, &[], 1_000, |u| {
        let _ = DataGridView::new(&st, &cols, 1).show(u, |_, _, w| {
            let mut run = || -> TestResult {
                for (val, exp) in [
                    (0i64, "0"),
                    (-987_654_321, "-987654321"),
                    (i64::MIN, "-9223372036854775808"),
                ] {
                    w.clear();
                    w.write_i64(val);
                    ensure_eq(w.text(), exp, "write_i64一致")?;
                }
                for (val, dec, exp) in [
                    (154_325i64, 3u8, "154.325"),
                    (-50, 2, "-0.50"),
                    (0, 4, "0.0000"),
                    (42, 0, "42"),
                ] {
                    w.clear();
                    w.write_fixed_point(val, dec);
                    ensure_eq(w.text(), exp, "write_fixed_point一致")?;
                }
                w.clear();
                let _ = write!(w, "P:{}", 123);
                ensure_eq(w.text(), "P:123", "fmt::Write一致")
            };
            check = run();
        });
    })?;
    check
}

fn v044_09_datagrid_100k_rows_2d_virtual_culling() -> TestResult {
    let (cols, st, mut mem) = (
        [DataGridColumn::new("Col", 140); 12],
        Signal::new(DataGridState::new()),
        UiMemory::new(),
    );
    for (sy, exp_row) in [(0i32, 0usize), (50_000 * 24, 50_000), (99_995 * 24, 99_995)] {
        st.update(|s| s.set_scroll_px(0, sy));
        let (mut calls, mut resp) = (0usize, None);
        let _ = rf(&mut mem, 460, 260, &[], 1_000, |u| {
            resp = Some(DataGridView::new(&st, &cols, 100_000).show(u, |_, _, w| {
                calls = calls.saturating_add(1);
                w.write_i64(1);
            }));
        })?;
        let r = resp.ok_or("resp")?;
        ensure_eq(calls, r.evaluated_cell_count, "評価数==呼出数")?;
        ensure(
            calls <= 60 && r.first_visible_row <= exp_row,
            "2D仮想カリング<=60",
        )?;
    }
    st.update(|s| s.set_scroll_px(0, 0));
    let (mut calls_h, mut resp_h) = (0usize, None);
    let evs = [
        mv(100, 100, KeyMod::SHIFT),
        PalEvent::MouseWheel {
            window: w0(),
            delta_x_q8: 0,
            delta_y_q8: -256,
            modifiers: KeyMod::SHIFT,
        },
    ];
    let _ = rf(&mut mem, 460, 260, &evs, 2_000, |u| {
        resp_h = Some(DataGridView::new(&st, &cols, 100_000).show(u, |_, _, w| {
            calls_h = calls_h.saturating_add(1);
            w.write_i64(2);
        }));
    })?;
    let rh = resp_h.ok_or("rh")?;
    ensure(
        rh.scroll_x_px > 0 && calls_h == rh.evaluated_cell_count && calls_h <= 60,
        "Shift+Wheel水平",
    )
}

fn v044_10_datagrid_column_drag_resize_clamping_and_no_sort_misfire() -> TestResult {
    let c0 = DataGridColumn::new("C0", 120).min_width(60).max_width(240);
    let cols = [c0, DataGridColumn::new("C1", 120).resizable(false)];
    let (st, mut mem) = (Signal::new(DataGridState::new()), UiMemory::new());
    let draw = |u: &mut Ui<GridCmd>| {
        DataGridView::new(&st, &cols, 5)
            .on_sort_change(GridCmd::Sort)
            .show(u, |_, _, w| w.set_text("x"))
    };
    let mut step = |ev: &[PalEvent], ts: u64| rfc(&mut mem, 480, 200, ev, ts, draw);
    let _ = step(&[], 500)?;
    let (oh, _) = step(&[mv(121, 14, N)], 1_000)?;
    ensure_eq(oh.requested_cursor, CursorIcon::ResizeEW, "ResizeEW")?;
    let _ = step(&[mb(w0(), true, 121, 14, N)], 2_000)?;
    for (x, exp, ts) in [(201, 200, 3_000), (400, 240, 4_000), (10, 60, 5_000)] {
        ensure_eq(
            step(&[mv(x, 14, N)], ts)?.1.resized_column,
            Some((0, exp)),
            "幅",
        )?;
    }
    let (ou, ru) = step(&[mb(w0(), false, 10, 14, N)], 6_000)?;
    ensure(
        !ru.sort_changed && st.get().sort().is_none() && ou.emitted_cmds.is_empty(),
        "誤ソート無",
    )?;
    let dno = [mv(181, 14, N), mb(w0(), true, 181, 14, N), mv(230, 14, N)];
    ensure(step(&dno, 7_000)?.1.resized_column.is_none(), "非リサイズ")
}

fn v044_11_datagrid_header_sort_cycle_and_unsorted_option() -> TestResult {
    let cols = [
        DataGridColumn::new("S", 120),
        DataGridColumn::new("NoS", 120).sortable(false),
    ];
    let (st, mut mem) = (Signal::new(DataGridState::new()), UiMemory::new());
    let draw = |u: &mut Ui<GridCmd>, uns: bool| {
        DataGridView::new(&st, &cols, 4)
            .allow_unsorted_cycle(uns)
            .on_sort_change(GridCmd::Sort)
            .show(u, |_, _, w| w.set_text("v"))
    };
    let (asc, dsc) = (
        Some(DataGridSort::new(0, SortDirection::Ascending)),
        Some(DataGridSort::new(0, SortDirection::Descending)),
    );
    let _ = rf(&mut mem, 360, 180, &[], 500, |u| {
        let _ = draw(u, false);
    })?;
    let mut step =
        |x: i32, uns: bool, ts: u64| rfc(&mut mem, 360, 180, &clk(x, 14, N), ts, |u| draw(u, uns));
    for (exp, ts) in [(asc, 1_000), (dsc, 2_000), (asc, 3_000)] {
        let (o, r) = step(50, false, ts)?;
        ensure(
            r.sort_changed && st.get().sort() == exp && o.emitted_cmds == [GridCmd::Sort],
            "2状態",
        )?;
    }
    for (exp, ts) in [(dsc, 4_000), (None, 5_000), (asc, 6_000)] {
        let _ = step(50, true, ts)?;
        ensure_eq(st.get().sort(), exp, "3状態")?;
    }
    let (_, rns) = step(160, true, 7_000)?;
    ensure(
        !rns.sort_changed && st.get().sort() == asc,
        "sortable:false",
    )
}

fn v044_12_datagrid_row_selection_keyboard_and_sticky_header() -> TestResult {
    let cols = [DataGridColumn::new("Row", 140)];
    let mut init = DataGridState::new();
    init.set_scroll_px(0, 6_000);
    let (st, mut mem) = (Signal::new(init), UiMemory::new());
    let draw = |u: &mut Ui<GridCmd>| {
        DataGridView::new(&st, &cols, 1_000)
            .selection_mode(GridSelectionMode::MultiRow)
            .on_row_activate(GridCmd::Activate)
            .show(u, |ri, _, w| w.write_i64(ri as i64))
    };
    let mut step = |ev: &[PalEvent], ts: u64| rfc(&mut mem, 320, 200, ev, ts, draw);
    let _ = step(&[], 500)?;
    let _ = step(&clk(50, 14, N), 1_000)?;
    ensure_eq(
        st.get().sort(),
        Some(DataGridSort::new(0, SortDirection::Ascending)),
        "Sticky",
    )?;
    let _ = step(&clk(50, 40, N), 2_000)?;
    let _ = step(&clk(50, 88, KeyMod::CTRL), 3_000)?;
    ensure_eq(
        st.get().selected_rows(),
        [250usize, 252].as_slice(),
        "Ctrl複数",
    )?;
    let _ = step(&clk(50, 112, KeyMod::SHIFT), 4_000)?;
    ensure_eq(
        st.get().selected_rows(),
        [252usize, 253].as_slice(),
        "Shift範囲",
    )?;
    let _ = step(&kd(KeyCode::Down), 5_000)?;
    ensure_eq(st.get().selected_row(), Some(254), "Down")?;
    let _ = step(&kd(KeyCode::Up), 6_000)?;
    ensure_eq(st.get().selected_row(), Some(253), "Up")?;
    let _ = step(&kd(KeyCode::PageDown), 7_000)?;
    ensure(st.get().selected_row().ok_or("pgd")? > 253, "PageDown")?;
    let _ = step(&kd(KeyCode::PageUp), 8_000)?;
    ensure_eq(st.get().selected_row(), Some(253), "PageUp")?;
    let (oa, ra) = step(&kd(KeyCode::Enter), 9_000)?;
    ensure(
        ra.activated_row == Some(253) && oa.emitted_cmds == [GridCmd::Activate],
        "Enter",
    )
}

fn v044_13_v044_async_session_and_groupbox_cascade_disable() -> TestResult {
    let (ls, ts, gs) = (
        Signal::new(Some(0usize)),
        Signal::new(TreeState::<u32>::new()),
        Signal::new(DataGridState::new()),
    );
    let (mut gm, mut grs) = (UiMemory::new(), [RectPx::default(); 3]);
    let draw_gb = |u: &mut Ui<GridCmd>, out_r: &mut [RectPx; 3]| {
        let _ = GroupBox::new("G").enabled(false).show(u, |ui| {
            let sz = SizeSpec::fixed(100, 48);
            let lb = ListBox::new(&ls, &["A", "B"]).size(sz).show(ui);
            let tv = TreeView::new(&ts, &[TreeNode::leaf(1u32, "N1")])
                .size(sz)
                .show(ui);
            let col = [DataGridColumn::new("K", 80).sortable(true)];
            let dg = DataGridView::new(&gs, &col, 2)
                .size(SizeSpec::fixed(120, 64))
                .show(ui, |_, _, w| w.set_text("x"));
            *out_r = [lb.control.rect, tv.control.rect, dg.control.rect];
        });
    };
    let _ = rf(&mut gm, 320, 260, &[], 500, |u| draw_gb(u, &mut grs))?;
    for (r, dy) in grs.into_iter().zip([32i32, 12, 14]) {
        let ev = clk(r.x + 20, r.y + dy, N);
        let _ = rf(&mut gm, 320, 260, &ev, 1_000, |u| draw_gb(u, &mut grs))?;
    }
    ensure(
        ls.get() == Some(0) && ts.get().selected().is_none() && gs.get().sort().is_none(),
        "GroupBox遮断",
    )?;
    #[derive(Clone)]
    struct M {
        act: AsyncAction,
        gate: Trigger,
        lsel: Signal<Option<usize>>,
        tstate: Signal<TreeState<u32>>,
        gstate: Signal<DataGridState>,
        rects: Signal<[RectPx; 3]>,
    }
    let m = M {
        act: AsyncAction::new(),
        gate: Trigger::new(),
        lsel: Signal::new(Some(0)),
        tstate: Signal::new(TreeState::new()),
        gstate: Signal::new(DataGridState::new()),
        rects: Signal::new([RectPx::default(); 3]),
    };
    let mut s = App::<_, ()>::new("v044-dis", 360, 280, m)
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .bind_async(
            |st| &st.act,
            |st| async move {
                st.gate.wait_async().await;
                Ok(())
            },
        )
        .try_into_headless_session(|st, ui| {
            let lb = ListBox::new(&st.lsel, &["L0", "L1"])
                .size(SizeSpec::fixed(120, 56))
                .on_change(&st.act)
                .show(ui);
            let tv = TreeView::new(&st.tstate, &[TreeNode::leaf(1u32, "T0")])
                .size(SizeSpec::fixed(120, 36))
                .on_select(&st.act)
                .show(ui);
            let dg = DataGridView::new(
                &st.gstate,
                &[DataGridColumn::new("H", 100).sortable(true)],
                2,
            )
            .size(SizeSpec::fixed(140, 68))
            .on_sort_change(&st.act)
            .show(ui, |_, _, w| w.set_text("d"));
            st.rects
                .set_if_changed([lb.control.rect, tv.control.rect, dg.control.rect]);
        })
        .map_err(|_| "AppSession失敗")?;
    let w = s.main_window();
    let _ = (
        s.try_tick(1_000).map_err(|_| "t1")?,
        s.try_tick(1_500).map_err(|_| "t1s")?,
    );
    let rs = s.model().rects.get();
    let _ = s.model().act.trigger();
    let _ = s.try_tick(2_000).map_err(|_| "run")?;
    ensure(s.model().act.is_running(), "AsyncAction実行中")?;
    for (r, dy) in rs.iter().zip([32i32, 12, 14]) {
        inj_clk(&mut s, w, r.x + 24, r.y + dy);
    }
    let _ = s.try_tick(3_000).map_err(|_| "blk")?;
    ensure(
        s.model().lsel.get() == Some(0)
            && s.model().tstate.get().selected().is_none()
            && s.model().gstate.get().sort().is_none(),
        "非同期遮断",
    )?;
    s.model().gate.fire();
    let _ = (
        s.try_tick(4_000).map_err(|_| "done")?,
        s.try_tick(4_500).map_err(|_| "idle")?,
    );
    ensure(!s.model().act.is_running(), "非同期完了復帰")?;
    if let Some(dgr) = rs.get(2) {
        inj_clk(&mut s, w, dgr.x + 24, dgr.y + 14);
    }
    let _ = s.try_tick(5_000).map_err(|_| "after")?;
    ensure_eq(
        s.model().gstate.get().sort(),
        Some(DataGridSort::new(0, SortDirection::Ascending)),
        "完了後ソート",
    )
}

#[cfg(feature = "gpu")]
fn check_parity(
    dl: &dotrs_gui::DisplayList,
    exact: &[(u32, u32)],
    msg: &'static str,
) -> TestResult {
    let (res, mut cpu, mut gfb) = (ResourceStore::new(), CpuBackend::new(), Vec::new());
    let mut gpu = GpuBackend::try_create(GpuBackendConfig::new()).map_err(|_| "GPU初期化")?;
    cpu.try_render(dl, &res).map_err(|_| "CPU描画")?;
    gpu.try_render_offscreen_bgra8(512, 384, dl, &res, Theme::dark().window_bg, &mut gfb)
        .map_err(|_| "GPU描画")?;
    ensure(
        crate::max_buffer_diff(cpu.framebuffer_bgra8(), &gfb)? <= 2,
        msg,
    )?;
    for &(x, y) in exact {
        let cp = crate::read_pixel_bgra8(cpu.framebuffer_bgra8(), 512 * 4, x, y)?;
        let gp = crate::read_pixel_bgra8(&gfb, 512 * 4, x, y)?;
        ensure_eq(cp, gp, "不透明単色0LSB一致")?;
    }
    Ok(())
}

#[cfg(feature = "gpu")]
fn v044_14_cpu_gpu_pixel_parity_virtual_list_and_tree() -> TestResult {
    let (items, lsel) = (
        ["USDJPY", "EURUSD", "GBPUSD", "AUDUSD"],
        Signal::new(Some(1usize)),
    );
    let kids = [
        TreeNode::leaf(2u32, "Bid").badge("154"),
        TreeNode::leaf(3u32, "Ask").fg_color(ColorBgra8::from_rgb(220, 100, 100)),
    ];
    let (roots, tst, mut mem) = (
        [TreeNode::branch(1u32, "Market", &kids).badge("2")],
        Signal::new(TreeState::with_expanded(vec![1u32])),
        UiMemory::new(),
    );
    let out = rf(&mut mem, 512, 384, &[], 1_000, |u| {
        u.dock_left(240, |ui| {
            let _ = ListBox::new(&lsel, &items)
                .striped(true)
                .size(SizeSpec::FILL)
                .show(ui);
        });
        u.dock_fill(|ui| {
            let _ = TreeView::new(&tst, &roots)
                .show_guide_lines(true)
                .size(SizeSpec::FILL)
                .show(ui);
        });
    })?;
    check_parity(
        &out.display_list,
        &[(2, 30), (200, 200), (480, 300)],
        "List/Tree一致",
    )
}

#[cfg(feature = "gpu")]
fn v044_15_cpu_gpu_pixel_parity_data_grid_view() -> TestResult {
    let cols = [
        DataGridColumn::new("Pair", 140),
        DataGridColumn::new("Price", 140).align(GridTextAlign::Right),
        DataGridColumn::new("Delta", 140).align(GridTextAlign::Right),
        DataGridColumn::new("Extra", 160),
    ];
    let mut gs = DataGridState::new();
    gs.set_sort(Some(DataGridSort::new(1, SortDirection::Ascending)));
    let _ = gs.select_single_row(Some(2));
    let (gsig, mut mem) = (Signal::new(gs), UiMemory::new());
    let rgb = ColorBgra8::from_rgb;
    let out = rf(&mut mem, 512, 384, &[], 1_000, |u| {
        let _ = DataGridView::new(&gsig, &cols, 40).show(u, |ri, ci, w| match ci {
            0 => w.set_text(if ri % 2 == 0 { "USDJPY" } else { "EURUSD" }),
            1 => {
                w.write_fixed_point(154_320 + (ri as i64).saturating_mul(5), 3);
                w.set_fg(rgb(230, 236, 242));
            }
            2 => {
                let v = (ri as i64) - 2;
                w.write_fixed_point(v.saturating_mul(12), 2);
                let (fg, bg) = if v >= 0 {
                    (rgb(80, 210, 120), rgb(22, 48, 34))
                } else {
                    (rgb(230, 90, 90), rgb(56, 26, 28))
                };
                w.set_fg(fg);
                w.set_bg(bg);
            }
            _ => w.write_i64(ri as i64),
        });
    })?;
    check_parity(
        &out.display_list,
        &[(2, 80), (505, 378), (200, 10)],
        "DataGridView一致",
    )
}
