//! `v0.4.4` 大規模データコントロール複合シーン（Phase D UEFI GOP／Phase E Bare-Metal）。

use alloc::vec;
use core::hint::black_box;

use dotrs_gui::{
    ColorBgra8, CpuBackend, DataGridCellWriter, DataGridColumn, DataGridSort, DataGridState,
    DataGridView, DisplayList, FlatTreeNode, GridSelectionMode, GridTextAlign, GuiRenderer,
    ListBox, ListOption, ListSelectionMode, ResourceStore, Signal, SizeSpec, SortDirection, Theme,
    TreeNode, TreeState, TreeView, Ui, UiMemory, VirtualList, VirtualRowCtx,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, DirtyRectPx, GuiPal, PalWindowId};

/// 全 21 公開シンボルと 5 ショートハンドを含む `v0.4.4` 複合 `DisplayList` を構築・検証します。
pub fn verify_v044_controls_and_build_dl(
    width_px: u32,
    height_px: u32,
) -> Result<DisplayList, &'static str> {
    let _mode_tag = black_box(ListSelectionMode::Multiple as u8);
    let vscroll = Signal::new(0i32);
    let vsel = Signal::new(Some(0usize));
    let vmulti = Signal::new(vec![0usize]);
    let lsel = Signal::new(Some(0usize));
    let lmulti = Signal::new(vec![0usize]);
    let opt_sel = Signal::new(1u32);
    let pair_sel = Signal::new(10u32);

    let items = ["USDJPY", "EURUSD", "XAUUSD"];
    let opts = [
        ListOption::new(1u32, "Live").enabled(true),
        ListOption::new(2u32, "Lock").enabled(false),
    ];
    let pairs = [(10u32, "M1"), (20u32, "H1")];

    let children = [
        TreeNode::leaf(2u32, "Tick").badge("2"),
        TreeNode::leaf(3u32, "Log").fg_color(ColorBgra8::from_rgb(120, 220, 140)),
    ];
    let roots = [TreeNode::branch(1u32, "Feed", &children).badge("2")];
    let flat = [
        FlatTreeNode::new(10u32, 0, "Grp").has_children(true),
        FlatTreeNode::new(11u32, 1, "Itm")
            .parent(10u32)
            .has_children(false),
    ];
    let mut ts = TreeState::with_expanded(vec![1u32, 10u32]);
    let _ = ts.toggle_expanded(1u32);
    let _ = ts.toggle_expanded(1u32);
    let _ = ts.select(Some(2u32));
    let tree_sig = Signal::new(ts);

    let cols = [
        DataGridColumn::new("Pair", 76)
            .min_width(40)
            .max_width(160)
            .align(GridTextAlign::Left)
            .resizable(true)
            .sortable(true),
        DataGridColumn::new("Bid", 84)
            .min_width(48)
            .max_width(180)
            .align(GridTextAlign::Right)
            .resizable(true)
            .sortable(true),
    ];
    let dir = SortDirection::Descending.toggled();
    let mut gs = DataGridState::new();
    gs.set_column_width(0, 76);
    gs.set_sort(Some(DataGridSort::new(1, dir)));
    let _ = gs.select_single_row(Some(0));
    let grid_sig = Signal::new(gs);

    let mut mem = UiMemory::new();
    let out = Ui::<()>::try_run_frame(
        &mut mem,
        width_px,
        height_px,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        44_000,
        |ui| {
            let half_w = (width_px / 2).max(96) as i32;
            let top_h = (height_px / 2).max(72) as i32;
            ui.dock_top(top_h, |ui| {
                ui.dock_left(half_w, |ui| {
                    let _ = ui.list_box(&lsel, &items);
                    let _ = ui.list_box_multi(&lmulti, &items);
                    let _ = ListBox::from_options(&opt_sel, &opts)
                        .size(SizeSpec::fixed(80, 24))
                        .show(ui);
                    let _ = ListBox::from_pairs(&pair_sel, &pairs)
                        .size(SizeSpec::fixed(80, 24))
                        .show(ui);
                });
                ui.dock_fill(|ui| {
                    let _ = ui.tree_view(&tree_sig, &roots);
                    let _ = TreeView::from_flat(&tree_sig, &flat)
                        .show_guide_lines(true)
                        .size(SizeSpec::fixed(80, 24))
                        .show(ui);
                });
            });
            ui.dock_fill(|ui| {
                let dg = ui.data_grid_view(
                    &grid_sig,
                    &cols,
                    4,
                    |ri, ci, w: &mut DataGridCellWriter<'_>| {
                        w.clear();
                        if ci == 0 {
                            w.set_text(if ri % 2 == 0 { "USDJPY" } else { "EURUSD" });
                            w.set_fg(ColorBgra8::from_rgb(230, 234, 240));
                        } else {
                            w.write_fixed_point(154_325 + (ri as i64).saturating_mul(5), 3);
                            w.set_bg(ColorBgra8::from_rgb(24, 52, 40));
                            w.set_align(GridTextAlign::Right);
                        }
                    },
                );
                let _ = black_box(dg.evaluated_cell_count);
                let vl1 = ui.virtual_list(4, &vscroll, |row: &VirtualRowCtx, p| {
                    row.paint_background(p);
                    row.paint_text(p, "V");
                });
                let vl2 = VirtualList::with_selected(2, &vsel)
                    .size(SizeSpec::fixed(40, 16))
                    .show(ui, |row, p| {
                        row.paint_background(p);
                        row.paint_text_colored(p, "S", ColorBgra8::WHITE);
                    });
                let vl3 = VirtualList::with_multi_selected(2, &vmulti)
                    .size(SizeSpec::fixed(40, 16))
                    .show(ui, |row, p| row.paint_text(p, "M"));
                let dg2 = DataGridView::new(&grid_sig, &cols, 2)
                    .selection_mode(GridSelectionMode::MultiRow)
                    .size(SizeSpec::fixed(40, 16))
                    .show(ui, |ri, _, w| w.write_i64(ri as i64));
                let _ = black_box(vl1.visible_rendered_count);
                let _ = black_box(vl2.total_items);
                let _ = black_box(vl3.first_visible_index);
                let _ = black_box(dg2.visible_row_count);
            });
        },
    )
    .map_err(|_| "v044 composite frame failed")?;

    if out.display_list.commands().is_empty() || out.display_list.clips().is_empty() {
        return Err("v044 dl empty");
    }
    Ok(out.display_list)
}

/// Phase D（UEFI GOP 実機）で `v0.4.4` 複合コントロールシーンを描画・Dirty 提示します。
pub fn run_v044_uefi_gop_scene(
    pal: &mut GuiPal,
    win: PalWindowId,
    renderer: &mut GuiRenderer,
    resources: &ResourceStore,
    width_px: u32,
    height_px: u32,
) -> Result<(), &'static str> {
    let dl = verify_v044_controls_and_build_dl(width_px, height_px)?;
    let clear = Theme::dark().window_bg;
    let _ = renderer
        .try_render_window(pal, win, &dl, resources, clear)
        .map_err(|_| "v044 uefi render failed")?;
    let mut cpu = CpuBackend::new();
    cpu.try_render(&dl, resources)
        .map_err(|_| "v044 uefi cpu render failed")?;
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
        .map_err(|_| "v044 uefi dirty present failed")?;
    Ok(())
}

/// Phase E（Bare-Metal `+soft-float`）で全 `v0.4.4` 経路を実体リンクします。
pub fn run_v044_bare_metal_probe() -> Result<u64, &'static str> {
    let dl = verify_v044_controls_and_build_dl(320, 240)?;
    let mut cpu = CpuBackend::new();
    let res = ResourceStore::new();
    cpu.try_render(&dl, &res)
        .map_err(|_| "v044 bm cpu render failed")?;
    let px_sample = cpu.framebuffer_bgra8().first().copied().unwrap_or(0) as u64;
    Ok(black_box(
        (dl.commands().len() as u64).wrapping_add(px_sample),
    ))
}
