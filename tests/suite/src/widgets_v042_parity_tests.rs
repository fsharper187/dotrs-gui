//! `v0.4.2` の `GroupBox` 幾何・カスケード無効化・`AppSession` 非同期統合・GPU パリティ検証。

use alloc::vec::Vec;
use dotrs_gui::{
    App, AppSession, AsyncAction, AsyncExecutionPolicy, Button, ColorBgra8, ComboBox,
    DecodedCommand, FontSlotId, GroupBox, NumericUpDown, RectPx, Signal, SizeSpec, Theme,
    ToggleSwitch, Trigger, Ui, UiCmd, UiFrameOutput, UiMemory,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, KeyMod, MouseButton, PalEvent, PalWindowId};

#[cfg(feature = "gpu")]
use dotrs_gui::{
    ComboOption, CpuBackend, GpuBackend, GpuBackendConfig, ResourceStore, ToggleLabelPlacement,
};

use crate::{TestCase, TestResult, ensure, ensure_eq};

macro_rules! tc {
    ($f:ident) => {
        (stringify!($f), $f)
    };
}

pub const CASES: &[TestCase] = &[
    tc!(w042_group_box_cutout_geometry_and_opaque_occluder),
    tc!(w042_group_box_cascade_disable),
    tc!(w042_app_session_async_integration_and_shared_disable),
    #[cfg(feature = "gpu")]
    tc!(w042_four_controls_cpu_vs_gpu_parity),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppCmd {
    Preset,
    Qty,
    Auto,
    Btn,
}
impl UiCmd for AppCmd {}

const NONE: KeyMod = KeyMod::NONE;
fn w0() -> PalWindowId {
    PalWindowId::from_parts(0, 1)
}
fn clk(w: PalWindowId, x: i32, y: i32) -> [PalEvent; 3] {
    [
        PalEvent::MouseMove {
            window: w,
            x_px: x,
            y_px: y,
            modifiers: NONE,
        },
        PalEvent::MouseDown {
            window: w,
            button: MouseButton::Left,
            x_px: x,
            y_px: y,
            modifiers: NONE,
        },
        PalEvent::MouseUp {
            window: w,
            button: MouseButton::Left,
            x_px: x,
            y_px: y,
            modifiers: NONE,
        },
    ]
}
fn ctr(r: RectPx) -> (i32, i32) {
    (
        r.x.saturating_add((r.width / 2) as i32),
        r.y.saturating_add((r.height / 2) as i32),
    )
}
fn spin_up(r: RectPx) -> (i32, i32) {
    (
        (r.right() as i32) - 8,
        r.y.saturating_add((r.height / 4) as i32),
    )
}
fn rf(
    m: &mut UiMemory,
    sz: (u32, u32),
    ev: &[PalEvent],
    ts: u64,
    f: impl FnOnce(&mut Ui<AppCmd>),
) -> Result<UiFrameOutput<AppCmd>, &'static str> {
    Ui::try_run_frame(m, sz.0, sz.1, DPI_SCALE_100_Q8_8, Theme::dark(), ev, ts, f)
        .map_err(|_| "UI 失敗")
}
fn pump<M: Clone + Send + Sync + 'static>(
    s: &mut AppSession<M, AppCmd>,
    evs: &[PalEvent],
    t0: u64,
    n: u64,
) -> TestResult {
    for e in evs {
        let _ = s.try_inject_event(e.clone());
    }
    for i in 0..n {
        s.try_tick(t0.saturating_add(i.saturating_mul(1_000)))
            .map_err(|_| "tick")?;
    }
    Ok(())
}

fn w042_group_box_cutout_geometry_and_opaque_occluder() -> TestResult {
    let (bc, fc, sz) = (
        ColorBgra8::from_rgb(120, 140, 170),
        ColorBgra8::from_rgb(30, 36, 48),
        (360, 260),
    );
    let (mut mem, mut lh) = (UiMemory::new(), 0i32);
    let (mut ot, mut ft, mut it, mut oe, mut fe) = (
        RectPx::default(),
        RectPx::default(),
        RectPx::default(),
        RectPx::default(),
        RectPx::default(),
    );
    let o_t = rf(&mut mem, sz, &[], 1_000, |ui| {
        lh = ui.font_cell_metrics(FontSlotId::TIER0, 0).line_height_px as i32;
        let g = GroupBox::new("Order Parameters")
            .size(SizeSpec::fixed(240, 110))
            .no_fill()
            .border(1, bc)
            .padding_xy(8, 8)
            .show(ui, |ui| {
                let _ = Button::new("Child", AppCmd::Btn).show(ui);
            });
        (ot, ft, it) = (g.outer_rect_px, g.frame_rect_px, g.inner_rect_px);
    })?;
    ensure(
        ft.y > ot.y && it.y >= ot.y + lh && it.right() <= ft.right() && it.bottom() <= ft.bottom(),
        "見出し付き幾何包含＆非重複",
    )?;
    let (mut segs, mut tbg, mut glyph) = (0usize, 0usize, false);
    for cmd in o_t.display_list.commands() {
        match cmd.try_decode() {
            Ok(DecodedCommand::FillRect { rect, fill, .. })
                if fill == bc && (rect.width == 1 || rect.height == 1) =>
            {
                segs += 1
            }
            Ok(DecodedCommand::FillRect { rect, .. })
                if rect.y < ft.y + 4 && rect.height >= (lh / 2) as u32 && rect.width >= 20 =>
            {
                tbg += 1
            }
            Ok(DecodedCommand::DrawGlyphRun { .. }) => glyph = true,
            _ => {}
        }
    }
    ensure_eq(segs, 5, "切り欠き枠線 5 セグメント")?;
    ensure(tbg == 0 && glyph, "透過見出し裏塗りなし＆DrawGlyphRun あり")?;
    rf(&mut mem, sz, &[], 2_000, |ui| {
        let g = GroupBox::new("")
            .size(SizeSpec::fixed(180, 60))
            .no_fill()
            .show(ui, |_| {});
        (oe, fe) = (g.outer_rect_px, g.frame_rect_px);
    })?;
    ensure_eq(fe, oe, "空見出しは frame == outer")?;
    let o_f = rf(&mut mem, sz, &[], 3_000, |ui| {
        let _ = GroupBox::new("Filled")
            .size(SizeSpec::fixed(240, 100))
            .fill(fc)
            .border(1, bc)
            .show(ui, |ui| {
                let _ = Button::new("InnerBtn", AppCmd::Btn).show(ui);
            });
    })?;
    let (mut bg_i, mut cg_i) = (None, None);
    for (i, cmd) in o_f.display_list.commands().iter().enumerate() {
        match cmd.try_decode() {
            Ok(DecodedCommand::FillRect { fill, rect, .. })
                if bg_i.is_none() && fill == fc && rect.width >= 200 =>
            {
                bg_i = Some(i)
            }
            Ok(DecodedCommand::DrawGlyphRun { .. }) if bg_i.is_some() && cg_i.is_none() => {
                cg_i = Some(i)
            }
            _ => {}
        }
    }
    match (bg_i, cg_i) {
        (Some(bi), Some(ci)) => ensure(bi < ci, "不透明背景が子描画より先行"),
        _ => Err("不透明 GroupBox 背景または子描画未検出"),
    }
}

fn w042_group_box_cascade_disable() -> TestResult {
    let (cs, ns, ts) = (Signal::new(0usize), Signal::new(10i32), Signal::new(false));
    let (items, mut mem, sz) = (["Alpha", "Beta", "Gamma"], UiMemory::new(), (360, 260));
    let (mut cr, mut nr, mut tr, mut br, mut cop) = (
        RectPx::default(),
        RectPx::default(),
        RectPx::default(),
        RectPx::default(),
        false,
    );
    let draw = |u: &mut Ui<AppCmd>, en: bool, r: &mut [RectPx; 4], op: &mut bool| {
        let _ = GroupBox::new("Connection")
            .size(SizeSpec::fixed(260, 180))
            .enabled(en)
            .show(u, |ui| {
                let c = ComboBox::from_index(&cs, &items)
                    .on_change(AppCmd::Preset)
                    .show(ui);
                let n = NumericUpDown::new(&ns, 0..=100)
                    .step(5)
                    .on_change(AppCmd::Qty)
                    .show(ui);
                let t = ToggleSwitch::new("TLS", &ts)
                    .on_change(AppCmd::Auto)
                    .show(ui);
                let b = Button::new("Connect", AppCmd::Btn).show(ui);
                *r = [c.control.rect, n.control.rect, t.control.rect, b.rect];
                *op = c.is_open;
            });
    };
    let mut rs = [cr, nr, tr, br];
    rf(&mut mem, sz, &[], 1_000, |u| {
        draw(u, false, &mut rs, &mut cop)
    })?;
    [cr, nr, tr, br] = rs;
    let (cx, cy) = ctr(cr);
    let (nx, ny) = spin_up(nr);
    let (tx, ty) = ctr(tr);
    let (bx, by) = ctr(br);
    let o1 = rf(&mut mem, sz, &clk(w0(), cx, cy), 2_000, |u| {
        draw(u, false, &mut rs, &mut cop)
    })?;
    ensure(!cop && o1.emitted_cmds.is_empty(), "無効 ComboBox 遮断")?;
    let mut nev = Vec::from(clk(w0(), nx, ny));
    nev.push(PalEvent::TextInput {
        window: w0(),
        ch: '9',
    });
    let o2 = rf(&mut mem, sz, &nev, 3_000, |u| {
        draw(u, false, &mut rs, &mut cop)
    })?;
    ensure(
        ns.get() == 10 && o2.emitted_cmds.is_empty(),
        "無効 NumericUpDown 遮断",
    )?;
    let o3 = rf(&mut mem, sz, &clk(w0(), tx, ty), 4_000, |u| {
        draw(u, false, &mut rs, &mut cop)
    })?;
    ensure(
        !ts.get() && o3.emitted_cmds.is_empty(),
        "無効 ToggleSwitch 遮断",
    )?;
    let o4 = rf(&mut mem, sz, &clk(w0(), bx, by), 5_000, |u| {
        draw(u, false, &mut rs, &mut cop)
    })?;
    ensure(o4.emitted_cmds.is_empty(), "無効 Button 遮断")?;

    // 復帰フレームで有効なヒット領域を再登録してから各操作を検証
    rf(&mut mem, sz, &[], 5_500, |u| {
        draw(u, true, &mut rs, &mut cop)
    })?;
    let ob = rf(&mut mem, sz, &clk(w0(), bx, by), 6_000, |u| {
        draw(u, true, &mut rs, &mut cop)
    })?;
    ensure(ob.emitted_cmds.contains(&AppCmd::Btn), "復帰後 Button 発火")?;
    rf(&mut mem, sz, &clk(w0(), tx, ty), 7_000, |u| {
        draw(u, true, &mut rs, &mut cop)
    })?;
    ensure(ts.get(), "復帰後 ToggleSwitch 操作可能")?;
    rf(&mut mem, sz, &clk(w0(), nx, ny), 8_000, |u| {
        draw(u, true, &mut rs, &mut cop)
    })?;
    ensure_eq(ns.get(), 15, "復帰後 NumericUpDown 操作可能")?;
    rf(&mut mem, sz, &clk(w0(), cx, cy), 9_000, |u| {
        draw(u, true, &mut rs, &mut cop)
    })?;
    ensure(cop, "復帰後 ComboBox 展開可能")
}

fn w042_app_session_async_integration_and_shared_disable() -> TestResult {
    #[derive(Clone)]
    struct AppModel {
        preset: Signal<usize>,
        qty: Signal<i32>,
        auto_on: Signal<bool>,
        hits: Signal<(u32, u32, u32)>,
        act: AsyncAction,
        gate: Trigger,
        runs: Signal<u32>,
        rects: Signal<[RectPx; 5]>,
    }
    let m = AppModel {
        preset: Signal::new(0),
        qty: Signal::new(10),
        auto_on: Signal::new(false),
        hits: Signal::new((0, 0, 0)),
        act: AsyncAction::new(),
        gate: Trigger::new(),
        runs: Signal::new(0),
        rects: Signal::new([RectPx::default(); 5]),
    };
    let mut s = App::new("v042-app", 400, 320, m)
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .bind_async(
            |st| &st.act,
            |st| async move {
                st.gate.wait_async().await;
                st.runs.update(|v| *v = v.saturating_add(1));
                Ok(())
            },
        )
        .on_cmd_async(|st, cmd: AppCmd| async move {
            st.hits.update(|h| match cmd {
                AppCmd::Preset => h.0 = h.0.saturating_add(1),
                AppCmd::Qty => h.1 = h.1.saturating_add(1),
                AppCmd::Auto => h.2 = h.2.saturating_add(1),
                AppCmd::Btn => drop(st.act.trigger()),
            });
            Ok(())
        })
        .try_into_headless_session(|st, ui| {
            let mut rs = [RectPx::default(); 5];
            let _ = GroupBox::new("Cmd")
                .size(SizeSpec::fill_width(120))
                .show(ui, |ui| {
                    let _ = ComboBox::from_index(&st.preset, &["P0", "P1"])
                        .on_change(AppCmd::Preset)
                        .show(ui);
                    let n = NumericUpDown::new(&st.qty, 0..=50)
                        .step(5)
                        .on_change(AppCmd::Qty)
                        .show(ui);
                    let t = ToggleSwitch::new("Auto", &st.auto_on)
                        .on_change(AppCmd::Auto)
                        .show(ui);
                    if let Some(slot) = rs.get_mut(0) {
                        *slot = n.control.rect;
                    }
                    if let Some(slot) = rs.get_mut(1) {
                        *slot = t.control.rect;
                    }
                });
            let _ = GroupBox::new("Guard")
                .size(SizeSpec::fill_width(120))
                .show(ui, |ui| {
                    let c = ComboBox::from_index(&st.preset, &["P0", "P1"])
                        .key("g-cb")
                        .on_change(&st.act)
                        .show(ui);
                    let n = NumericUpDown::new(&st.qty, 0..=50)
                        .key("g-n")
                        .step(5)
                        .on_change(&st.act)
                        .show(ui);
                    let t = ToggleSwitch::new("G", &st.auto_on)
                        .key("g-t")
                        .on_change(&st.act)
                        .show(ui);
                    if let Some(slot) = rs.get_mut(2) {
                        *slot = c.control.rect;
                    }
                    if let Some(slot) = rs.get_mut(3) {
                        *slot = n.control.rect;
                    }
                    if let Some(slot) = rs.get_mut(4) {
                        *slot = t.control.rect;
                    }
                });
            st.rects.set_if_changed(rs);
        })
        .map_err(|_| "AppSession 失敗")?;

    let w = s.main_window();
    ensure(s.try_tick(1_000).map_err(|_| "t1")?, "初回描画")?;
    // 初回レイアウトでの矩形 Signal 記録が収束した後にアイドル確認
    let _ = s.try_tick(1_500).map_err(|_| "settle")?;
    ensure(!s.try_tick(2_000).map_err(|_| "idle")?, "無入力 Ok(false)")?;
    let rs = s.model().rects.get();
    let (nr, tr) = (
        rs.first().copied().ok_or("r0")?,
        rs.get(1).copied().ok_or("r1")?,
    );
    let (nx, ny) = spin_up(nr);
    let (tx, ty) = ctr(tr);
    pump(&mut s, &clk(w, nx, ny), 3_000, 2)?;
    pump(&mut s, &clk(w, tx, ty), 5_000, 2)?;
    let (_, qh, ah) = s.model().hits.get();
    ensure(qh >= 1 && ah >= 1, "on_cmd_async モデル更新")?;
    let _ = s.model().act.trigger();
    pump(&mut s, &[], 7_000, 1)?;
    ensure(s.model().act.is_running(), "AsyncAction 実行中")?;
    let (qb, ab) = (s.model().qty.get(), s.model().auto_on.get());
    let (gc, gn, gt) = (
        rs.get(2).copied().ok_or("r2")?,
        rs.get(3).copied().ok_or("r3")?,
        rs.get(4).copied().ok_or("r4")?,
    );
    let (gcx, gcy) = ctr(gc);
    let (gnx, gny) = spin_up(gn);
    let (gtx, gty) = ctr(gt);
    pump(&mut s, &clk(w, gcx, gcy), 8_000, 1)?;
    pump(&mut s, &clk(w, gnx, gny), 9_000, 1)?;
    pump(&mut s, &clk(w, gtx, gty), 10_000, 1)?;
    ensure(
        s.model().qty.get() == qb && s.model().auto_on.get() == ab,
        "実行中は二重操作遮断",
    )?;
    s.model().gate.fire();
    pump(&mut s, &[], 11_000, 2)?;
    ensure(
        !s.model().act.is_running() && s.model().runs.get() == 1,
        "完了復帰＆1回実行",
    )?;
    ensure(!s.try_tick(30_000).map_err(|_| "idle2")?, "完了後アイドル")
}

#[cfg(feature = "gpu")]
fn w042_four_controls_cpu_vs_gpu_parity() -> TestResult {
    let opts = [
        ComboOption::new(0usize, "Fast"),
        ComboOption::new(1usize, "Balanced"),
        ComboOption::new(2usize, "Quality").enabled(false),
        ComboOption::new(3usize, "Ultra"),
        ComboOption::new(4usize, "Custom"),
        ComboOption::new(5usize, "Extreme"),
    ];
    let (sel, na, nb) = (Signal::new(1usize), Signal::new(42i32), Signal::new(128i32));
    let (ton, toff, tdis) = (Signal::new(true), Signal::new(false), Signal::new(true));
    let (mut mem, mut cr, mut nr) = (UiMemory::new(), RectPx::default(), RectPx::default());
    let draw = |ui: &mut Ui<AppCmd>, c_r: &mut RectPx, n_r: &mut RectPx| {
        ui.dock_top(210, |ui| {
            let _ = GroupBox::new("Display & Timing")
                .size(SizeSpec::fill_width(200))
                .fill(ColorBgra8::from_rgb(30, 34, 44))
                .border(1, ColorBgra8::from_rgb(96, 108, 128))
                .padding_xy(10, 8)
                .show(ui, |ui| {
                    *c_r = ComboBox::new(&sel, &opts)
                        .max_visible_items(4)
                        .show(ui)
                        .control
                        .rect;
                    let _ = NumericUpDown::new(&na, -100..=500)
                        .prefix("+")
                        .suffix(" ms")
                        .show(ui);
                    *n_r = NumericUpDown::new(&nb, 0..=999)
                        .key("num-edit")
                        .show(ui)
                        .control
                        .rect;
                    let _ = ToggleSwitch::new("VSync", &ton)
                        .label_placement(ToggleLabelPlacement::Right)
                        .show(ui);
                    let _ = ToggleSwitch::new("HDR", &toff)
                        .label_placement(ToggleLabelPlacement::Left)
                        .show(ui);
                });
        });
        ui.dock_top(110, |ui| {
            let _ = GroupBox::new("Disabled Section")
                .size(SizeSpec::fill_width(100))
                .no_fill()
                .enabled(false)
                .show(ui, |ui| {
                    let _ = ToggleSwitch::new("Locked", &tdis).show(ui);
                    let _ = Button::new("Blocked Action", AppCmd::Btn).show(ui);
                });
        });
    };
    rf(&mut mem, (512, 512), &[], 1_000, |u| {
        draw(u, &mut cr, &mut nr)
    })?;
    let oe = rf(
        &mut mem,
        (512, 512),
        &clk(w0(), nr.x + 12, nr.y + 10),
        2_000,
        |u| draw(u, &mut cr, &mut nr),
    )?;
    let op = rf(
        &mut mem,
        (512, 512),
        &clk(w0(), cr.x + 20, cr.y + 10),
        3_000,
        |u| draw(u, &mut cr, &mut nr),
    )?;
    let (res, mut cpu, mut gfb) = (ResourceStore::new(), CpuBackend::new(), Vec::new());
    let mut gpu = GpuBackend::try_create(GpuBackendConfig::new()).map_err(|_| "GPU 初期化")?;
    for dl in [&oe.display_list, &op.display_list] {
        cpu.try_render(dl, &res).map_err(|_| "CPU 描画")?;
        gpu.try_render_offscreen_bgra8(512, 512, dl, &res, Theme::dark().window_bg, &mut gfb)
            .map_err(|_| "GPU 描画")?;
        ensure(
            crate::max_buffer_diff(cpu.framebuffer_bgra8(), &gfb)? <= 2,
            "v0.4.2 CPU⇄GPU 誤差 > 2",
        )?;
    }
    Ok(())
}
