//! `v0.4.3` の `ToolWindow`（Owned 子窓・透過フォールバック・吸着）および CPU⇄GPU 一致テスト。

use alloc::string::String;
#[cfg(feature = "gpu")]
use alloc::vec;
use dotrs_gui::{
    App, AsyncExecutionPolicy, Button, Label, Signal, SizeSpec, Theme, ToolWindow,
    ToolWindowHostMode, ToolWindowState, Ui, UiCmd, UiMemory,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, KeyMod, MouseButton, PalEvent, PalWindowId};

#[cfg(feature = "gpu")]
use dotrs_gui::{
    ColorBgra8, CpuBackend, DockNode, DockState, DockWorkspace, FloatingWindow,
    FloatingWindowState, GpuBackend, GpuBackendConfig, MdiState, MdiWindowEntry, MdiWorkspace,
    ResourceStore, SplitAxis, SplitContainer, TabControl, TabItem,
};

use crate::{TestCase, TestResult, ensure, ensure_eq};

macro_rules! tc {
    ($f:ident) => {
        (stringify!($f), $f)
    };
}

pub const CASES: &[TestCase] = &[
    tc!(w043_tool_window_owned_lifecycle_dirty_present_and_reopen),
    tc!(w043_tool_window_floating_fallback_blocks_and_snaps),
    #[cfg(feature = "gpu")]
    tc!(w043_workspace_cpu_vs_gpu_parity),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PaintCmd {
    SelectBrush,
    BaseClick,
}
impl UiCmd for PaintCmd {}

const N: KeyMod = KeyMod::NONE;

fn w0() -> PalWindowId {
    PalWindowId::from_parts(0, 1)
}
fn mv(window: PalWindowId, x_px: i32, y_px: i32) -> PalEvent {
    PalEvent::MouseMove {
        window,
        x_px,
        y_px,
        modifiers: N,
    }
}
fn md(window: PalWindowId, x_px: i32, y_px: i32) -> PalEvent {
    PalEvent::MouseDown {
        window,
        button: MouseButton::Left,
        x_px,
        y_px,
        modifiers: N,
    }
}
fn mu(window: PalWindowId, x_px: i32, y_px: i32) -> PalEvent {
    PalEvent::MouseUp {
        window,
        button: MouseButton::Left,
        x_px,
        y_px,
        modifiers: N,
    }
}
fn clk(w: PalWindowId, x: i32, y: i32) -> [PalEvent; 3] {
    [mv(w, x, y), md(w, x, y), mu(w, x, y)]
}

fn w043_tool_window_owned_lifecycle_dirty_present_and_reopen() -> TestResult {
    #[derive(Clone)]
    struct Model {
        tools_win: Signal<ToolWindowState>,
        layers_win: Signal<ToolWindowState>,
        main_cnt: Signal<u32>,
        layers_txt: Signal<String>,
        brush_hits: Signal<u32>,
        tools_wid: Signal<Option<PalWindowId>>,
        layers_wid: Signal<Option<PalWindowId>>,
        brush_rect: Signal<dotrs_gui::RectPx>,
    }
    let m = Model {
        tools_win: Signal::new(ToolWindowState::new(10, 10, 160, 110)),
        layers_win: Signal::new(ToolWindowState::new(200, 10, 160, 110)),
        main_cnt: Signal::new(0),
        layers_txt: Signal::new(String::from("L0")),
        brush_hits: Signal::new(0),
        tools_wid: Signal::new(None),
        layers_wid: Signal::new(None),
        brush_rect: Signal::new(dotrs_gui::RectPx::default()),
    };
    let mut s = App::new("v043-tw", 420, 300, m)
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .on_cmd_async(|st, cmd: PaintCmd| async move {
            if cmd == PaintCmd::SelectBrush {
                st.brush_hits.update(|v| *v = v.saturating_add(1));
            }
            Ok(())
        })
        .try_into_headless_session(|st, ui| {
            let _ = st.main_cnt.get();
            let _ = Button::new("Canvas", PaintCmd::BaseClick).show(ui);
            let tr = ui.tool_window("Tools", &st.tools_win, |ui| {
                let b = Button::new("Brush", PaintCmd::SelectBrush).show(ui);
                st.brush_rect.set_if_changed(b.rect);
            });
            st.tools_wid.set_if_changed(tr.pal_window_id);
            let lr = ui.tool_window("Layers", &st.layers_win, |ui| {
                Label::new(&st.layers_txt).show(ui);
            });
            st.layers_wid.set_if_changed(lr.pal_window_id);
        })
        .map_err(|_| "AppSession 失敗")?;

    let _ = s.try_tick(1_000).map_err(|_| "t1")?;
    let _ = s.try_tick(2_000).map_err(|_| "t2")?;
    let _ = s.try_tick(2_500).map_err(|_| "t2s")?;
    let ids = s.active_tool_window_ids();
    ensure(
        ids.len() == 2 && !s.is_tool_window_floating_fallback(),
        "Owned ToolWindow 2 枚生成",
    )?;
    let tools_id = s.model().tools_wid.get().ok_or("tools_id")?;
    let layers_id = s.model().layers_wid.get().ok_or("layers_id")?;
    let br = s.model().brush_rect.get();
    for ev in clk(tools_id, br.x + 12, br.y + 10) {
        let _ = s.try_inject_event(ev);
    }
    let _ = s.try_tick(3_000).map_err(|_| "t3")?;
    let _ = s.try_tick(4_000).map_err(|_| "t4")?;
    ensure_eq(s.model().brush_hits.get(), 1, "子窓Cmd非同期発火")?;

    // メイン窓のみ 5 フレーム連続更新 -> Layers 子窓の Present 回数が増えないこと
    let layers_before = s.tool_window_present_count(layers_id);
    for i in 0..5u64 {
        s.model().main_cnt.update(|v| *v = v.saturating_add(1));
        let _ = s.try_tick(5_000 + i * 1_000).map_err(|_| "main dirty")?;
    }
    ensure_eq(
        s.tool_window_present_count(layers_id),
        layers_before,
        "省電力 Dirty Present 非増加",
    )?;
    // Layers 自身の Signal 更新時のみ +1
    s.model().layers_txt.set(String::from("L1"));
    let _ = s.try_tick(12_000).map_err(|_| "layer dirty")?;
    ensure_eq(
        s.tool_window_present_count(layers_id),
        layers_before.saturating_add(1),
        "子窓更新で +1",
    )?;
    // 子窓 CloseRequested でメイン非終了 & open=false & 残1枚
    let _ = s.try_inject_event(PalEvent::CloseRequested { window: tools_id });
    let _ = s.try_tick(13_000).map_err(|_| "close tool")?;
    ensure(
        !s.should_close()
            && !s.model().tools_win.get().open
            && s.active_tool_window_ids().len() == 1,
        "子窓クローズでメイン非終了",
    )?;
    // open = true で再生成
    s.model().tools_win.update(|tw| tw.open = true);
    let _ = s.try_tick(14_000).map_err(|_| "reopen")?;
    ensure_eq(s.active_tool_window_ids().len(), 2, "子窓再生成")
}

fn w043_tool_window_floating_fallback_blocks_and_snaps() -> TestResult {
    let tw = Signal::new(ToolWindowState::new(20, 20, 140, 100).with_snap_distance(10));
    let (mut m, sz) = (UiMemory::new(), (360, 260));
    let draw = |u: &mut Ui<PaintCmd>, mode: ToolWindowHostMode| {
        let _ = Button::new("Base", PaintCmd::BaseClick)
            .size(SizeSpec::FILL)
            .show(u);
        ToolWindow::new("Pal", &tw)
            .host_mode(mode)
            .show(u, "tw-fb", |_| {})
    };
    let mut r_auto = None;
    let _ = Ui::try_run_frame(
        &mut m,
        sz.0,
        sz.1,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        1_000,
        |u| {
            r_auto = Some(draw(u, ToolWindowHostMode::Auto));
        },
    )
    .map_err(|_| "auto")?;
    let ra = r_auto.ok_or("ra")?;
    ensure(
        !ra.is_os_owned_window && ra.pal_window_id.is_none(),
        "単体 Ui 透過フォールバック",
    )?;
    let fb_out = Ui::try_run_frame(
        &mut m,
        sz.0,
        sz.1,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &clk(w0(), 80, 60),
        2_000,
        |u| {
            let _ = draw(u, ToolWindowHostMode::ForceFloatingFallback);
        },
    )
    .map_err(|_| "fb")?;
    ensure(fb_out.emitted_cmds.is_empty(), "背面Baseボタン遮断")?;
    // 左上端へ 10px 以内でドラッグ -> (0, 0) 吸着
    let tl1 = [mv(w0(), 80, 30), md(w0(), 80, 30)];
    let tl2 = [mv(w0(), 65, 15)];
    let tl3 = [mu(w0(), 65, 15)];
    for (evs, ts) in [
        (tl1.as_slice(), 3_000),
        (tl2.as_slice(), 3_200),
        (tl3.as_slice(), 3_400),
    ] {
        let _ = Ui::try_run_frame(
            &mut m,
            sz.0,
            sz.1,
            DPI_SCALE_100_Q8_8,
            Theme::dark(),
            evs,
            ts,
            |u| {
                let _ = draw(u, ToolWindowHostMode::ForceFloatingFallback);
            },
        )
        .map_err(|_| "snap tl")?;
    }
    let st_tl = tw.get();
    ensure(st_tl.x_logical == 0 && st_tl.y_logical == 0, "左上吸着")?;
    // 右下端へ 10px 以内でドラッグ -> (220, 160) 吸着
    let br1 = [mv(w0(), 60, 10), md(w0(), 60, 10)];
    let br2 = [mv(w0(), 274, 164)];
    let br3 = [mu(w0(), 274, 164)];
    for (evs, ts) in [
        (br1.as_slice(), 4_000),
        (br2.as_slice(), 4_200),
        (br3.as_slice(), 4_400),
    ] {
        let _ = Ui::try_run_frame(
            &mut m,
            sz.0,
            sz.1,
            DPI_SCALE_100_Q8_8,
            Theme::dark(),
            evs,
            ts,
            |u| {
                let _ = draw(u, ToolWindowHostMode::ForceFloatingFallback);
            },
        )
        .map_err(|_| "snap br")?;
    }
    let st_br = tw.get();
    ensure(st_br.x_logical == 220 && st_br.y_logical == 160, "右下吸着")
}

#[cfg(feature = "gpu")]
fn check_cpu_gpu_scene(
    dl: &dotrs_gui::DisplayList,
    exact_pts: &[(u32, u32)],
    label: &'static str,
) -> TestResult {
    let (res, mut cpu, mut gfb) = (
        ResourceStore::new(),
        CpuBackend::new(),
        alloc::vec::Vec::new(),
    );
    let mut gpu = GpuBackend::try_create(GpuBackendConfig::new()).map_err(|_| "GPU 初期化")?;
    cpu.try_render(dl, &res).map_err(|_| "CPU 描画")?;
    gpu.try_render_offscreen_bgra8(512, 384, dl, &res, Theme::dark().window_bg, &mut gfb)
        .map_err(|_| "GPU 描画")?;
    ensure(
        crate::max_buffer_diff(cpu.framebuffer_bgra8(), &gfb)? <= 2,
        label,
    )?;
    for &(x, y) in exact_pts {
        let cp = crate::read_pixel_bgra8(cpu.framebuffer_bgra8(), 512 * 4, x, y)?;
        let gp = crate::read_pixel_bgra8(&gfb, 512 * 4, x, y)?;
        ensure_eq(cp, gp, "不透明/Early-Z/1bpp 0 LSB 一致")?;
    }
    Ok(())
}

#[cfg(feature = "gpu")]
fn w043_workspace_cpu_vs_gpu_parity() -> TestResult {
    // Scene A: IDE ドッキング + Overlay 半透明プレビュー + TabControl ●+[×] + Split + FloatingWindow
    let tab_sig = Signal::new(0usize);
    let sp_sig = Signal::new(180i32);
    let mut dk = DockState::new(vec![0u32, 1u32]);
    if let Some(lid) = dk.first_leaf_id() {
        let _ = dk.split_leaf(lid, SplitAxis::Horizontal, 5_000, false, vec![2u32]);
    }
    let dk_sig = Signal::new(dk);
    let fw_sig = Signal::new(FloatingWindowState::new(300, 180, 170, 120));
    let tabs = [
        TabItem::new(1, "Doc").modified(true).closable(true),
        TabItem::new(2, "Cfg").closable(true),
    ];
    let mut ma = UiMemory::new();
    let draw_a = |u: &mut Ui<PaintCmd>| {
        let _ = TabControl::new(&tab_sig, &tabs).show(u, "pa-tabs", |_, ui| {
            let _ = SplitContainer::with_first_logical(SplitAxis::Horizontal, &sp_sig).show(
                ui,
                "pa-sp",
                |ui| {
                    let _ = Button::new("Nav", PaintCmd::BaseClick).show(ui);
                },
                |ui| {
                    let _ = DockWorkspace::new(&dk_sig).show(ui, "pa-dk", |_, _| {});
                },
            );
        });
        let _ = FloatingWindow::new("Prop", &fw_sig).show(u, "pa-fw", |ui| {
            let _ = Button::new("Ok", PaintCmd::BaseClick).show(ui);
        });
    };
    let _ = Ui::try_run_frame(
        &mut ma,
        512,
        384,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        1_000,
        draw_a,
    )
    .map_err(|_| "a0")?;
    // 右ペインのタブドラッグは不要、左リーフのタブ 1 を掴んで右ペイン上へホバー（Overlay 描画）
    let lx = match dk_sig.get().root() {
        Some(DockNode::Split { .. }) => 186 + 100,
        _ => 186,
    };
    let _ = Ui::try_run_frame(
        &mut ma,
        512,
        384,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[mv(w0(), lx, 41), md(w0(), lx, 41)],
        2_000,
        draw_a,
    )
    .map_err(|_| "a1")?;
    let out_a = Ui::try_run_frame(
        &mut ma,
        512,
        384,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[mv(w0(), 440, 120)],
        3_000,
        draw_a,
    )
    .map_err(|_| "a2")?;
    check_cpu_gpu_scene(
        &out_a.display_list,
        &[(320, 250), (40, 14)],
        "Scene A CPU⇄GPU 誤差 > 2",
    )?;

    // Scene B: MT5 型 3 枚重なり MDI (Early-Z 遮蔽) + 最小化タイル + 下部タブ + ToolWindow Floating
    let mut mdi = MdiState::new();
    mdi.open_window(MdiWindowEntry::new(1u32, "USDJPY", 10, 10, 220, 160));
    mdi.open_window(MdiWindowEntry::new(2u32, "EURUSD", 80, 50, 220, 160));
    mdi.open_window(MdiWindowEntry::new(3u32, "XAUUSD", 140, 90, 220, 160));
    mdi.open_window(MdiWindowEntry::new(4u32, "MINIM", 0, 0, 160, 100));
    let _ = mdi.minimize(&4u32);
    let mdi_sig = Signal::new(mdi);
    let tw_sig = Signal::new(ToolWindowState::new(340, 24, 156, 130));
    let mut mb = UiMemory::new();
    let out_b = Ui::<PaintCmd>::try_run_frame(
        &mut mb,
        512,
        384,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        1_000,
        |u| {
            let _ = MdiWorkspace::new(&mdi_sig).show(u, "pb-mdi", |_, ui| {
                let r = ui.avail_rect();
                ui.paint(|p| p.fill_rect(r, ColorBgra8::from_rgb(20, 36, 52)));
            });
            let _ = ToolWindow::new("Palette", &tw_sig)
                .host_mode(ToolWindowHostMode::ForceFloatingFallback)
                .show(u, "pb-tw", |_| {});
        },
    )
    .map_err(|_| "b0")?;
    check_cpu_gpu_scene(
        &out_b.display_list,
        &[(200, 160), (156, 102), (380, 36)],
        "Scene B CPU⇄GPU 誤差 > 2",
    )
}
