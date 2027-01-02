//! `v0.4.3` 全 6 機能・全 25 公開型の非リンク境界証明プローブです。

use alloc::string::String;
use alloc::vec;
use core::hint::black_box;

use dotrs_gui::{
    App, AsyncExecutionPolicy, Button, DockDropZone, DockLeafId, DockNode, DockState,
    DockWorkspace, DockWorkspaceResponse, FloatingWindow, FloatingWindowResponse,
    FloatingWindowState, MdiState, MdiWindowEntry, MdiWindowMode, MdiWorkspace,
    MdiWorkspaceResponse, Signal, SizeSpec, SplitAxis, SplitContainer, SplitContainerResponse,
    TabControl, TabControlResponse, TabItem, TabStripSide, Theme, ToolWindow, ToolWindowHostMode,
    ToolWindowResponse, ToolWindowState, Ui, UiCmd, UiMemory,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, GuiPal, WindowDescriptor, WindowVisibility};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProbeCmd {
    Ping,
}
impl UiCmd for ProbeCmd {}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ProbePane {
    Left,
    Right,
    Bottom,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ProbeMdi {
    Chart(u32),
}

fn check_dock_node(node: Option<&DockNode<ProbePane>>) -> u64 {
    match node {
        Some(DockNode::Leaf { id, tabs, .. }) => id.0.wrapping_add(tabs.len() as u64),
        Some(DockNode::Split {
            id, first, second, ..
        }) => id
            .wrapping_add(check_dock_node(Some(first)))
            .wrapping_add(check_dock_node(Some(second))),
        None => 0,
    }
}

/// 全 25 公開型と全 6 コントロール／ワークスペースを実行し LTO 消去を抑止します。
pub fn run_v043_link_probe(seed: u32) -> u64 {
    let mut acc = seed as u64;
    let tab_sig = Signal::new(0usize);
    let split_px = Signal::new(120i32);
    let split_bp = Signal::new(5_000u16);
    let float_sig = Signal::new(
        FloatingWindowState::new(12, 12, 140, 96)
            .with_open(true)
            .with_collapsed(false)
            .with_min_size(120, 64),
    );
    let tool_sig = Signal::new(
        ToolWindowState::new(20, 20, 140, 90)
            .with_open(true)
            .with_min_size(120, 72)
            .with_resizable(true)
            .with_closable(true)
            .with_snap_distance(10),
    );

    let mut mdi = MdiState::new();
    mdi.open_window(
        MdiWindowEntry::new(ProbeMdi::Chart(1), "C1", 0, 0, 180, 120)
            .with_mode(MdiWindowMode::Normal)
            .with_closable(true)
            .with_resizable(true),
    );
    mdi.open_window(MdiWindowEntry::new(
        ProbeMdi::Chart(2),
        "C2",
        24,
        24,
        180,
        120,
    ));
    mdi.arrange_cascade(320, 220);
    mdi.arrange_tile_horizontal(320, 220);
    mdi.arrange_tile_vertical(320, 220);
    let _ = black_box(mdi.minimize(&ProbeMdi::Chart(1)));
    let _ = black_box(mdi.maximize(&ProbeMdi::Chart(2)));
    let _ = black_box(mdi.restore(&ProbeMdi::Chart(2)));
    let _ = black_box(mdi.restore(&ProbeMdi::Chart(1)));
    let mdi_sig = Signal::new(mdi);

    let mut dock = DockState::new(vec![ProbePane::Left, ProbePane::Right]);
    let root_leaf: Option<DockLeafId> = dock.first_leaf_id();
    if let Some(lid) = root_leaf {
        let right = dock.split_leaf(
            lid,
            SplitAxis::Horizontal,
            5_000,
            false,
            vec![ProbePane::Bottom],
        );
        if let Some(rid) = right {
            let _ = black_box(dock.dock_pane_to_zone(ProbePane::Right, rid, DockDropZone::Center));
            let _ = black_box(dock.dock_pane_to_zone(ProbePane::Left, rid, DockDropZone::Bottom));
            let _ = black_box(dock.close_pane(&ProbePane::Bottom));
        }
    }
    acc = acc.wrapping_add(black_box(check_dock_node(dock.root())));
    let dock_sig = Signal::new(dock);

    let tabs = [
        TabItem::new(1, "A").closable(true).modified(true),
        TabItem::new(2, "B").enabled(true),
    ];

    let mut mem = UiMemory::new();
    let frame_res = Ui::<ProbeCmd>::try_run_frame(
        &mut mem,
        480,
        360,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        1_000,
        |ui| {
            let bar: TabControlResponse = TabControl::new(&tab_sig, &tabs)
                .strip_side(TabStripSide::Bottom)
                .show_bar(ui, "p43-bar");
            acc = acc.wrapping_add(bar.active_index as u64);

            let tab_resp: TabControlResponse = TabControl::new(&tab_sig, &tabs)
                .strip_side(TabStripSide::Top)
                .show(ui, "p43-tabs", |_idx, ui| {
                    let s1: SplitContainerResponse = ui.split_horizontal(
                        &split_px,
                        |ui| {
                            let s2: SplitContainerResponse = ui.split_vertical(
                                &split_px,
                                |ui| {
                                    let sb: SplitContainerResponse = SplitContainer::with_ratio_bp(
                                        SplitAxis::Horizontal,
                                        &split_bp,
                                    )
                                    .show(
                                        ui,
                                        "p43-ratio",
                                        |ui| {
                                            let _ = Button::new("L", ProbeCmd::Ping).show(ui);
                                        },
                                        |ui| {
                                            let _ = Button::new("R", ProbeCmd::Ping).show(ui);
                                        },
                                    );
                                    let _ = black_box(sb.first_rect.width);
                                },
                                |ui| {
                                    let mr: MdiWorkspaceResponse<ProbeMdi> = MdiWorkspace::new(
                                        &mdi_sig,
                                    )
                                    .show(ui, "p43-mdi", |_id, ui| {
                                        let _ = Button::new("M", ProbeCmd::Ping).show(ui);
                                    });
                                    let _ = black_box(mr.rendered_count);
                                },
                            );
                            let _ = black_box(s2.second_rect.height);
                        },
                        |ui| {
                            let dr: DockWorkspaceResponse<ProbePane> =
                                DockWorkspace::new(&dock_sig)
                                    .title_fn(|_| String::from("P"))
                                    .show(ui, "p43-dock", |_p, ui| {
                                        let _ = Button::new("D", ProbeCmd::Ping).show(ui);
                                    });
                            let _ = black_box(dr.active_pane.is_some());
                        },
                    );
                    let _ = black_box(s1.splitter_rect.width);
                });
            acc = acc.wrapping_add(tab_resp.body_rect.width as u64);

            let fw: FloatingWindowResponse = FloatingWindow::new("Float", &float_sig)
                .snap_distance_logical(8)
                .show(ui, "p43-fw", |ui| {
                    let _ = Button::new("F", ProbeCmd::Ping)
                        .size(SizeSpec::fixed(40, 20))
                        .show(ui);
                });
            acc = acc.wrapping_add(fw.outer_rect.width as u64);

            let tw: ToolWindowResponse = ToolWindow::new("Tool", &tool_sig)
                .host_mode(ToolWindowHostMode::ForceFloatingFallback)
                .show(ui, "p43-tw", |ui| {
                    let _ = Button::new("T", ProbeCmd::Ping).show(ui);
                });
            acc = acc.wrapping_add(tw.rect_px.height as u64);
        },
    );

    if let Ok(out) = frame_res {
        let dl = &out.display_list;
        acc = acc
            .wrapping_add(dl.commands().len() as u64)
            .wrapping_add(dl.clips().len() as u64)
            .wrapping_add(dl.payload().len() as u64);
        let mut pal = GuiPal::create_headless(DPI_SCALE_100_Q8_8);
        let desc =
            WindowDescriptor::new("p43-cpu", 480, 360).with_visibility(WindowVisibility::Hidden);
        if let Ok(win) = pal.try_create_window(&desc) {
            let mut cpu = dotrs_gui::CpuBackend::new();
            let res = dotrs_gui::ResourceStore::new();
            if let Ok(st) = cpu.try_present_to_pal(&mut pal, win, dl, &res) {
                acc = acc.wrapping_add(st.dirty_tiles as u64);
            }
        }
    }

    black_box(acc)
}

/// `AppSession` の Owned `ToolWindow` 診断メソッド 3 種を実体リンクするガードプローブです。
pub fn probe_v043_app_link() -> u64 {
    let tool_sig = Signal::new(ToolWindowState::new(10, 10, 140, 100));
    let res = App::new("v043-probe", 280, 220, tool_sig)
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .on_cmd_async(|_st, _cmd: ProbeCmd| async move { Ok(()) })
        .try_into_headless_session(|st, ui| {
            let _ = ui.tool_window("Tools", st, |ui| {
                let _ = Button::new("Ok", ProbeCmd::Ping).show(ui);
            });
        });

    if let Ok(mut session) = res {
        let _ = black_box(session.try_tick(1_000));
        let ids = black_box(session.active_tool_window_ids());
        let cnt = ids
            .first()
            .map_or(0, |&id| black_box(session.tool_window_present_count(id)));
        let fb = black_box(session.is_tool_window_floating_fallback()) as u64;
        black_box((ids.len() as u64).wrapping_add(cnt).wrapping_add(fb))
    } else {
        0
    }
}
