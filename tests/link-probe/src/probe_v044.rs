//! `v0.4.4` 全 21 公開シンボルと 5 ショートハンドの非リンク境界証明プローブです。

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt::Write as _;
use core::hint::black_box;

use dotrs_gui::{
    ColorBgra8, CpuBackend, DataGridCellWriter, DataGridColumn, DataGridSort, DataGridState,
    DataGridView, DataGridViewResponse, FlatTreeNode, GridSelectionMode, GridTextAlign, ListBox,
    ListBoxResponse, ListOption, ListSelectionMode, ResourceStore, Signal, SizeSpec, SortDirection,
    Theme, TreeNode, TreeState, TreeView, TreeViewResponse, Ui, UiCmd, UiMemory, VirtualList,
    VirtualListResponse, VirtualRowCtx,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, GuiPal, WindowDescriptor, WindowVisibility};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProbeCmd {
    Select,
    Activate,
    Sort,
}

impl UiCmd for ProbeCmd {}

/// 全 21 公開シンボル・主要メソッド・全 5 ショートハンドを実行し LTO 消去を抑止します。
pub fn run_v044_link_probe(seed: u32) -> u64 {
    let mut acc = seed as u64;
    let mode = match seed % 3 {
        0 => ListSelectionMode::None,
        1 => ListSelectionMode::Single,
        _ => ListSelectionMode::Multiple,
    };
    acc = acc.wrapping_add(black_box(mode as u64));

    let vscroll = Signal::new(0i32);
    let vsel = Signal::new(Some(0usize));
    let vmulti = Signal::new(vec![0usize]);
    let lsel = Signal::new(Some(0usize));
    let lmulti = Signal::new(vec![0usize]);
    let opt_sel = Signal::new(1u32);
    let pair_sel = Signal::new(10u32);

    let items = ["Row0", "Row1", "Row2", "Row3"];
    let opts = [
        ListOption::new(1u32, "Opt1").enabled(true),
        ListOption::new(2u32, "Opt2").enabled(false),
    ];
    let pairs = [(10u32, "PairA"), (20u32, "PairB")];

    let leaf_a = [TreeNode::leaf(2u32, "LeafA")
        .badge("1")
        .fg_color(ColorBgra8::from_rgb(120, 220, 140))];
    let roots = [TreeNode::branch(1u32, "Root", &leaf_a).badge("br")];
    let flat_nodes = [
        FlatTreeNode::new(10u32, 0, "FRoot").has_children(true),
        FlatTreeNode::new(11u32, 1, "FChild")
            .parent(10u32)
            .has_children(false),
    ];

    let mut tinit = TreeState::with_expanded(vec![1u32, 10u32]);
    let _ = black_box(tinit.toggle_expanded(1u32));
    let _ = black_box(tinit.toggle_expanded(1u32));
    let _ = black_box(tinit.select(Some(1u32)));
    let tree_sig = Signal::new(tinit);

    let cols = [
        DataGridColumn::new("Symbol", 80)
            .min_width(40)
            .max_width(180)
            .align(GridTextAlign::Left)
            .resizable(true)
            .sortable(true),
        DataGridColumn::new("Price", 90)
            .min_width(50)
            .max_width(200)
            .align(GridTextAlign::Right)
            .resizable(true)
            .sortable(true),
    ];
    let dir = SortDirection::Ascending.toggled();
    let mut gstate = DataGridState::new();
    gstate.set_column_width(0, 84);
    gstate.set_sort(Some(DataGridSort::new(1, dir)));
    let _ = gstate.select_single_row(Some(0));
    let grid_sig = Signal::new(gstate);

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
            let vr1: VirtualListResponse =
                ui.virtual_list(16, &vscroll, |row: &VirtualRowCtx, p| {
                    row.paint_background(p);
                    row.paint_text(p, "V");
                });
            let vr2: VirtualListResponse = VirtualList::with_selected(8, &vsel)
                .size(SizeSpec::fixed(120, 48))
                .on_select(ProbeCmd::Select)
                .on_activate(ProbeCmd::Activate)
                .show(ui, |row, p| {
                    row.paint_background(p);
                    row.paint_text_colored(p, "S", ColorBgra8::from_rgb(220, 200, 120));
                });
            let vr3: VirtualListResponse = VirtualList::with_multi_selected(8, &vmulti)
                .size(SizeSpec::fixed(120, 48))
                .show(ui, |row, p| {
                    row.paint_background(p);
                    row.paint_text(p, "M");
                });
            acc = acc
                .wrapping_add(black_box(vr1.visible_rendered_count as u64))
                .wrapping_add(black_box(vr2.total_items as u64))
                .wrapping_add(black_box(vr3.first_visible_index as u64));

            let lb1: ListBoxResponse = ui.list_box(&lsel, &items);
            let lb2: ListBoxResponse = ui.list_box_multi(&lmulti, &items);
            let lb3: ListBoxResponse = ListBox::from_options(&opt_sel, &opts)
                .size(SizeSpec::fixed(120, 48))
                .show(ui);
            let lb4: ListBoxResponse = ListBox::from_pairs(&pair_sel, &pairs)
                .size(SizeSpec::fixed(120, 48))
                .show(ui);
            acc = acc
                .wrapping_add(black_box(lb1.visible_rendered_count as u64))
                .wrapping_add(black_box(lb2.scroll_offset_px as u64))
                .wrapping_add(black_box(match lb3.selected_index {
                    Some(i) => i as u64,
                    None => 0,
                }))
                .wrapping_add(black_box(lb4.changed as u64));

            let tv1: TreeViewResponse<u32> = ui.tree_view(&tree_sig, &roots);
            let tv2: TreeViewResponse<u32> = TreeView::from_flat(&tree_sig, &flat_nodes)
                .show_guide_lines(true)
                .size(SizeSpec::fixed(160, 64))
                .show(ui);
            acc = acc
                .wrapping_add(black_box(tv1.total_visible_nodes as u64))
                .wrapping_add(black_box(tv2.visible_rendered_count as u64));

            let dg1: DataGridViewResponse = ui.data_grid_view(
                &grid_sig,
                &cols,
                4,
                |ri, ci, w: &mut DataGridCellWriter<'_>| {
                    w.clear();
                    if ci == 0 {
                        w.set_text("SYM");
                        let _ = write!(w, "-{ri}");
                        w.set_fg(ColorBgra8::from_rgb(230, 230, 240));
                    } else {
                        w.write_fixed_point(154_325, 3);
                        w.set_bg(ColorBgra8::from_rgb(28, 52, 42));
                        w.set_align(GridTextAlign::Right);
                    }
                },
            );
            let dg2: DataGridViewResponse = DataGridView::new(&grid_sig, &cols, 2)
                .selection_mode(GridSelectionMode::MultiRow)
                .allow_unsorted_cycle(true)
                .on_sort_change(ProbeCmd::Sort)
                .size(SizeSpec::fixed(200, 64))
                .show(ui, |ri, _ci, w| {
                    w.write_i64(ri as i64);
                });
            acc = acc
                .wrapping_add(black_box(dg1.evaluated_cell_count as u64))
                .wrapping_add(black_box(dg2.visible_row_count as u64));
        },
    );

    if let Ok(out) = frame_res {
        let dl = &out.display_list;
        acc = acc
            .wrapping_add(black_box(dl.commands().len() as u64))
            .wrapping_add(black_box(dl.payload().len() as u64));
        let mut pal = GuiPal::create_headless(DPI_SCALE_100_Q8_8);
        let desc =
            WindowDescriptor::new("p44-cpu", 480, 360).with_visibility(WindowVisibility::Hidden);
        if let Ok(win) = pal.try_create_window(&desc) {
            let mut cpu = CpuBackend::new();
            let res = ResourceStore::new();
            if let Ok(st) = cpu.try_present_to_pal(&mut pal, win, dl, &res) {
                acc = acc.wrapping_add(black_box(st.dirty_tiles as u64));
            }
        }
    }
    black_box(acc)
}

/// `v0.4.4` ガード分岐用の追加リンク確認プローブです。
pub fn probe_v044_app_link() -> u64 {
    let items: Vec<&'static str> = vec!["A", "B"];
    let lsel = Signal::new(Some(0usize));
    let tstate = Signal::new(TreeState::<u32>::new());
    let gstate = Signal::new(DataGridState::new());
    let cols = [DataGridColumn::new("K", 64)];
    let mut mem = UiMemory::new();
    let res = Ui::<ProbeCmd>::try_run_frame(
        &mut mem,
        240,
        180,
        DPI_SCALE_100_Q8_8,
        Theme::light(),
        &[],
        2_000,
        |ui| {
            let _ = ListBox::new(&lsel, &items).show(ui);
            let _ = TreeView::new(&tstate, &[TreeNode::leaf(1u32, "N")]).show(ui);
            let _ = DataGridView::new(&gstate, &cols, 1).show(ui, |_, _, w| {
                w.set_text(String::from("1").as_str());
            });
        },
    );
    match res {
        Ok(out) => black_box(out.display_list.commands().len() as u64),
        Err(_) => 0,
    }
}
