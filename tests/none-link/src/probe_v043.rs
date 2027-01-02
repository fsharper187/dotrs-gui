//! `v0.4.3` 複合ワークスペースシーン（Phase D UEFI GOP／Phase E Bare-Metal）。

use alloc::string::String;
use alloc::vec;
use core::hint::black_box;

use dotrs_gui::{
    Button, CpuBackend, DisplayList, DockDropZone, DockState, DockWorkspace, FloatingWindow,
    FloatingWindowState, GuiRenderer, MdiState, MdiWindowEntry, MdiWorkspace, ResourceStore,
    Signal, SizeSpec, SplitAxis, SplitContainer, TabControl, TabItem, TabStripSide, Theme,
    ToolWindow, ToolWindowHostMode, ToolWindowState, Ui, UiMemory,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, DirtyRectPx, GuiPal, PalWindowId};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ScenePane {
    Explorer,
    Editor(u32),
    Terminal,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum SceneMdi {
    Chart(u32),
}

fn build_v043_mdi_state() -> MdiState<SceneMdi> {
    let mut mdi = MdiState::new();
    mdi.open_window(MdiWindowEntry::new(SceneMdi::Chart(1), "C1", 0, 0, 120, 80));
    mdi.open_window(MdiWindowEntry::new(
        SceneMdi::Chart(2),
        "C2",
        16,
        16,
        120,
        80,
    ));
    mdi.open_window(MdiWindowEntry::new(
        SceneMdi::Chart(3),
        "C3",
        32,
        32,
        120,
        80,
    ));
    mdi.arrange_cascade(220, 160);
    mdi.arrange_tile_horizontal(220, 160);
    mdi.arrange_tile_vertical(220, 160);
    mdi.arrange_cascade(220, 160);
    mdi
}

fn build_v043_dock_state() -> DockState<ScenePane> {
    let mut dock = DockState::new(vec![ScenePane::Explorer, ScenePane::Editor(1)]);
    dock.set_pane_title(ScenePane::Explorer, "Files");
    dock.set_pane_title(ScenePane::Editor(1), "Main");
    dock.set_pane_title(ScenePane::Terminal, "Term");
    if let Some(root) = dock.first_leaf_id() {
        if let Some(r_leaf) = dock.split_leaf(
            root,
            SplitAxis::Horizontal,
            5_000,
            false,
            vec![ScenePane::Terminal],
        ) {
            let _ = dock.dock_pane_to_zone(ScenePane::Editor(1), r_leaf, DockDropZone::Bottom);
            let _ = dock.dock_pane_to_zone(ScenePane::Editor(1), r_leaf, DockDropZone::Center);
            let _ = dock.dock_pane_to_zone(ScenePane::Editor(1), r_leaf, DockDropZone::Right);
            let _ = dock.close_pane(&ScenePane::Terminal);
            let _ = dock.dock_pane_to_zone(ScenePane::Editor(1), root, DockDropZone::Left);
            let _ = dock.dock_pane_to_zone(ScenePane::Editor(1), root, DockDropZone::Top);
            let _ = dock.dock_pane_to_zone(ScenePane::Editor(1), root, DockDropZone::Right);
        }
    }
    dock
}

/// 全 6 機能を含む複合ワークスペースの `DisplayList` を純整数生成して検証します。
pub fn verify_v043_workspaces_and_build_dl(
    width_px: u32,
    height_px: u32,
) -> Result<DisplayList, &'static str> {
    let tab_sig = Signal::new(0usize);
    let split_sig = Signal::new(width_px.min(120) as i32);
    let ratio_sig = Signal::new(5_000u16);
    let mdi_sig = Signal::new(build_v043_mdi_state());
    let dock_sig = Signal::new(build_v043_dock_state());
    let float_sig = Signal::new(FloatingWindowState::new(16, 16, 132, 80));
    let tool_sig = Signal::new(ToolWindowState::new(120, 48, 128, 76));
    let tabs = [
        TabItem::new(1, "Doc").closable(true).modified(true),
        TabItem::new(2, "Log").closable(true),
    ];

    let mut mem = UiMemory::new();
    let out = Ui::<()>::try_run_frame(
        &mut mem,
        width_px,
        height_px,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        40_000,
        |ui| {
            let _ = TabControl::new(&tab_sig, &tabs)
                .strip_side(TabStripSide::Top)
                .show(ui, "nl43-tabs", |_idx, ui| {
                    let _ = ui.split_horizontal(
                        &split_sig,
                        |ui| {
                            let _ = SplitContainer::with_ratio_bp(SplitAxis::Vertical, &ratio_sig)
                                .min_sizes_logical(24, 24)
                                .show(
                                    ui,
                                    "nl43-sv",
                                    |ui| {
                                        let _ = Button::new("Top", ()).show(ui);
                                    },
                                    |ui| {
                                        let _ = DockWorkspace::new(&dock_sig)
                                            .min_leaf_size_logical(24, 24)
                                            .title_fn(|p| match p {
                                                ScenePane::Explorer => String::from("Exp"),
                                                ScenePane::Editor(_) => String::from("Ed"),
                                                ScenePane::Terminal => String::from("Sh"),
                                            })
                                            .show(ui, "nl43-dock", |_p, ui| {
                                                let _ = Button::new("P", ()).show(ui);
                                            });
                                    },
                                );
                        },
                        |ui| {
                            let _ = MdiWorkspace::new(&mdi_sig)
                                .min_window_size_logical(48, 48)
                                .show(ui, "nl43-mdi", |_id, ui| {
                                    let _ =
                                        Button::new("M", ()).size(SizeSpec::fixed(32, 18)).show(ui);
                                });
                        },
                    );
                });
            let _ = FloatingWindow::new("F", &float_sig).show(ui, "nl43-fw", |ui| {
                let _ = Button::new("Ok", ()).show(ui);
            });
            let _ = ToolWindow::new("T", &tool_sig)
                .host_mode(ToolWindowHostMode::ForceFloatingFallback)
                .show(ui, "nl43-tw", |ui| {
                    let _ = Button::new("Tool", ()).show(ui);
                });
        },
    )
    .map_err(|_| "v043 composite frame failed")?;

    if out.display_list.commands().is_empty() || out.display_list.clips().is_empty() {
        return Err("v043 dl empty");
    }
    Ok(out.display_list)
}

/// Phase D（UEFI GOP 実機）で `v0.4.3` 複合ワークスペースを描画・Dirty 提示します。
pub fn run_v043_uefi_gop_scene(
    pal: &mut GuiPal,
    win: PalWindowId,
    renderer: &mut GuiRenderer,
    resources: &ResourceStore,
    width_px: u32,
    height_px: u32,
) -> Result<(), &'static str> {
    let dl = verify_v043_workspaces_and_build_dl(width_px, height_px)?;
    let clear = Theme::dark().window_bg;
    let _ = renderer
        .try_render_window(pal, win, &dl, resources, clear)
        .map_err(|_| "v043 uefi render failed")?;
    let mut cpu = CpuBackend::new();
    cpu.try_render(&dl, resources)
        .map_err(|_| "v043 uefi cpu render failed")?;
    let dirty = [DirtyRectPx::new(0, 0, width_px, height_px)];
    let stride = width_px.saturating_mul(4);
    let _ = pal
        .try_present_dirty_rects(
            win,
            cpu.framebuffer_bgra8(),
            width_px,
            height_px,
            stride,
            &dirty,
        )
        .map_err(|_| "v043 uefi dirty present failed")?;
    Ok(())
}

/// Phase E（Bare-Metal `+soft-float`）で全 `v0.4.3` 経路を実体リンクします。
pub fn run_v043_bare_metal_probe() -> Result<u64, &'static str> {
    let dl = verify_v043_workspaces_and_build_dl(256, 192)?;
    let mut cpu = CpuBackend::new();
    let res = ResourceStore::new();
    cpu.try_render(&dl, &res)
        .map_err(|_| "v043 bm cpu render failed")?;
    let px_sample = cpu.framebuffer_bgra8().first().copied().unwrap_or(0) as u64;
    Ok(black_box(
        (dl.commands().len() as u64).wrapping_add(px_sample),
    ))
}
