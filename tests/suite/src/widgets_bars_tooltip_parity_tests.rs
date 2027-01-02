//! `v0.4.1` の `ToolBar`・`StatusBar`・`Tooltip`・同一 `Cmd` 非同期統合・GPU パリティ検証。

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use dotrs_gui::{
    App, AppSession, AsyncAction, AsyncExecutionPolicy, Button, ColorBgra8, DecodedCommand,
    DisplayList, ImageId, RectPx, ResourceStore, Signal, SizeSpec, StatusBar, StatusSegmentWidth,
    Theme, ToolBar, ToolBarOrientation, Tooltip, TooltipDelay, Trigger, Ui, UiCmd, UiFrameOutput,
    UiMemory,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId};

#[cfg(feature = "gpu")]
use dotrs_gui::{CpuBackend, GpuBackend, GpuBackendConfig, MenuBar};

use crate::{TestCase, TestResult, ensure, ensure_eq};

macro_rules! tc {
    ($f:ident) => {
        (stringify!($f), $f)
    };
}

pub const CASES: &[TestCase] = &[
    tc!(w041_tool_bar_horizontal_and_vertical_layout_and_toggle),
    tc!(w041_tool_bar_async_action_auto_disable_keeps_tooltip),
    tc!(w041_status_bar_dock_bottom_segments_and_narrow_clip),
    tc!(w041_tooltip_delay_modes_and_reset),
    tc!(w041_tooltip_multiline_clamp_flip_and_sense_none),
    tc!(w041_app_shared_cmd_async_four_routes_and_shared_disable),
    #[cfg(feature = "gpu")]
    tc!(w041_four_layer_cpu_vs_gpu_parity),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditorCmd {
    Save,
    ToggleGrid,
    RunBuild,
}
impl UiCmd for EditorCmd {}

fn w0() -> PalWindowId {
    PalWindowId::from_parts(0, 1)
}
fn mv(w: PalWindowId, x: i32, y: i32) -> PalEvent {
    let m = KeyMod::NONE;
    PalEvent::MouseMove {
        window: w,
        x_px: x,
        y_px: y,
        modifiers: m,
    }
}
fn clk(w: PalWindowId, b: MouseButton, x: i32, y: i32) -> [PalEvent; 3] {
    let m = KeyMod::NONE;
    [
        PalEvent::MouseMove {
            window: w,
            x_px: x,
            y_px: y,
            modifiers: m,
        },
        PalEvent::MouseDown {
            window: w,
            button: b,
            x_px: x,
            y_px: y,
            modifiers: m,
        },
        PalEvent::MouseUp {
            window: w,
            button: b,
            x_px: x,
            y_px: y,
            modifiers: m,
        },
    ]
}
fn lclk(w: PalWindowId, x: i32, y: i32) -> [PalEvent; 3] {
    clk(w, MouseButton::Left, x, y)
}
fn rf(
    m: &mut UiMemory,
    w: u32,
    h: u32,
    ev: &[PalEvent],
    ts: u64,
    r: Option<&ResourceStore>,
    f: impl FnOnce(&mut Ui<EditorCmd>),
) -> Result<UiFrameOutput<EditorCmd>, &'static str> {
    Ui::try_run_frame_with_resources(m, w, h, DPI_SCALE_100_Q8_8, Theme::dark(), ev, ts, r, f)
        .map_err(|_| "UI 失敗")
}
fn pump<M: Clone + Send + Sync + 'static>(
    s: &mut AppSession<M, EditorCmd>,
    evs: &[PalEvent],
    t0: u64,
    n: u64,
) -> TestResult {
    evs.iter().for_each(|e| drop(s.try_inject_event(e.clone())));
    for i in 0..n {
        s.try_tick(t0 + i * 1_000).map_err(|_| "tick")?;
    }
    Ok(())
}

fn make_icon_res() -> Result<(ResourceStore, ImageId), &'static str> {
    let mut res = ResourceStore::new();
    let mut px = Vec::with_capacity(16 * 16 * 4);
    let c0 = ColorBgra8::from_rgb(40, 180, 250).to_bytes();
    let c1 = ColorBgra8::from_rgb(240, 160, 40).to_bytes();
    for y in 0..16u32 {
        for x in 0..16u32 {
            px.extend_from_slice(if (x / 4 + y / 4) % 2 == 0 { &c0 } else { &c1 });
        }
    }
    let img = res
        .try_register_image_bgra8(16, 16, px)
        .map_err(|_| "画像")?;
    Ok((res, img))
}

fn has_text(dl: &DisplayList, needle: &str) -> Result<bool, &'static str> {
    let want: Vec<u32> = needle
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c as u32)
        .collect();
    for cmd in dl.commands() {
        let Ok(DecodedCommand::DrawGlyphRun {
            payload_offset: o,
            glyph_count: n,
            ..
        }) = cmd.try_decode()
        else {
            continue;
        };
        let gs = dl.try_glyph_run_slice(o, n).map_err(|_| "グリフ")?;
        if gs.len() >= want.len()
            && gs
                .windows(want.len())
                .any(|w| w.iter().zip(&want).all(|(g, c)| g.glyph_id == *c))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn w041_tool_bar_horizontal_and_vertical_layout_and_toggle() -> TestResult {
    let (res, img) = make_icon_res()?;
    let (grid, mut mem) = (Signal::new(false), UiMemory::new());
    let (mut hr, mut vr) = (vec![RectPx::default(); 4], vec![RectPx::default(); 2]);
    let out = rf(&mut mem, 400, 240, &[], 1_000, Some(&res), |ui| {
        ui.dock_top(28, |ui| {
            ToolBar::new("tb-h")
                .orientation(ToolBarOrientation::Horizontal)
                .show(ui, |b| {
                    let r0 = b.button("Save", EditorCmd::Save).rect;
                    let r1 = b.icon_button(img, Some("Img"), EditorCmd::Save).rect;
                    let r2 = b
                        .icon_label_button(img, "Run", Some("Run"), EditorCmd::RunBuild)
                        .rect;
                    b.separator();
                    hr = vec![r0, r1, r2, b.toggle("Grid", &grid).rect];
                });
        });
        ui.dock_left(40, |ui| {
            ToolBar::vertical("tb-v").show(ui, |b| {
                let r0 = b.icon_button(img, None, EditorCmd::Save).rect;
                b.separator();
                vr = vec![r0, b.button("V", EditorCmd::ToggleGrid).rect];
            });
        });
    })?;
    let mut blits = 0usize;
    for c in out.display_list.commands() {
        if let Ok(DecodedCommand::BlitImage { image_id, .. }) = c.try_decode()
            && image_id == img.0
        {
            blits = blits.saturating_add(1);
        }
    }
    ensure(blits >= 3, "ImageId BlitImage 不足")?;
    for pair in hr.windows(2) {
        if let (Some(a), Some(b)) = (pair.first(), pair.get(1)) {
            ensure(b.x >= a.right() as i32, "水平 ToolBar 重なり")?;
        }
    }
    if let (Some(a), Some(b)) = (vr.first(), vr.get(1)) {
        ensure(b.y >= a.bottom() as i32, "垂直 ToolBar 重なり")?;
    }
    let t = hr.get(3).copied().ok_or("トグル矩形")?;
    let (cx, cy) = (t.x + (t.width / 2) as i32, t.y + (t.height / 2) as i32);
    for ex in [true, false] {
        rf(
            &mut mem,
            400,
            240,
            &lclk(w0(), cx, cy),
            2_000,
            Some(&res),
            |ui| {
                ui.dock_top(28, |ui| {
                    ToolBar::new("tb-h").show(ui, |b| {
                        b.button("Save", EditorCmd::Save);
                        b.icon_button(img, Some("Img"), EditorCmd::Save);
                        b.icon_label_button(img, "Run", Some("Run"), EditorCmd::RunBuild);
                        b.separator();
                        b.toggle("Grid", &grid);
                    });
                });
            },
        )?;
        ensure_eq(grid.get(), ex, "トグル反転不一致")?;
    }
    Ok(())
}

fn w041_tool_bar_async_action_auto_disable_keeps_tooltip() -> TestResult {
    let act = AsyncAction::new();
    let _ = act.trigger();
    let guard = act.try_begin_execution().ok_or("開始失敗")?;
    let (mut mem, mut dis, mut br) = (UiMemory::new(), false, RectPx::default());
    let draw = |ui: &mut Ui<EditorCmd>, d: &mut bool, r: &mut RectPx| {
        ui.dock_top(28, |ui| {
            ToolBar::new("tb-a")
                .tooltip_delay(TooltipDelay::Immediate)
                .show(ui, |b| {
                    let resp = b.button_with_tooltip("Build", "Building...", &act);
                    *d = resp.disabled;
                    *r = resp.rect;
                });
        });
    };
    let o = rf(&mut mem, 320, 160, &[mv(w0(), 20, 14)], 1_000, None, |u| {
        draw(u, &mut dis, &mut br)
    })?;
    ensure(
        dis && has_text(&o.display_list, "Building...")?,
        "無効時も Tooltip",
    )?;
    let (cx, cy) = (br.x + (br.width / 2) as i32, br.y + (br.height / 2) as i32);
    rf(&mut mem, 320, 160, &lclk(w0(), cx, cy), 2_000, None, |u| {
        draw(u, &mut dis, &mut br)
    })?;
    ensure(!act.has_pending(), "二重発火なし")?;
    drop(guard);
    Ok(())
}

fn w041_status_bar_dock_bottom_segments_and_narrow_clip() -> TestResult {
    let (main_sig, mut mem) = (Signal::new(String::from("Ready")), UiMemory::new());
    let draw = |ui: &mut Ui<EditorCmd>| {
        ui.dock_bottom(22, |ui| {
            StatusBar::new("sb", &main_sig).show(ui, |b| {
                b.segment("Ln 12, Col 4");
                b.segment_with_width(StatusSegmentWidth::AutoContent, "UTF-8");
                b.segment_fixed(56, "100%");
            });
        });
    };
    let o1 = rf(&mut mem, 400, 120, &[], 1_000, None, draw)?;
    ensure(has_text(&o1.display_list, "Ready")?, "主パネル")?;
    ensure(has_text(&o1.display_list, "Ln 12, Col 4")?, "右セグメント")?;
    let mut divs = 0usize;
    for c in o1.display_list.commands() {
        if let Ok(DecodedCommand::FillRect { rect, .. }) = c.try_decode()
            && rect.width == 1
            && rect.y >= 98
        {
            divs = divs.saturating_add(1);
        }
    }
    ensure(divs >= 3, "境界罫線 3 本以上")?;
    main_sig.set(String::from("Saved!"));
    let o2 = rf(&mut mem, 400, 120, &[], 2_000, None, draw)?;
    ensure(has_text(&o2.display_list, "Saved!")?, "Signal 更新")?;
    let narrow = rf(&mut mem, 120, 80, &[], 3_000, None, draw)?;
    for c in narrow.display_list.clips() {
        ensure(
            c.x >= 0 && (c.x as i64) + (c.width as i64) <= 120,
            "狭小幅クリップ",
        )?;
    }
    Ok(())
}

fn w041_tooltip_delay_modes_and_reset() -> TestResult {
    let (target, mut mem) = (RectPx::new(20, 20, 80, 24), UiMemory::new());
    for d in [
        TooltipDelay::Immediate,
        TooltipDelay::Frames(0),
        TooltipDelay::Micros(0),
    ] {
        let mut s = None;
        rf(&mut mem, 320, 240, &[], 1_000, None, |ui| {
            s = ui.tooltip_if_hovered("ti", target, true, d, "Now");
        })?;
        ensure(s.is_some(), "遅延 0 即表示")?;
    }
    let mut mf = UiMemory::new();
    for f in 0..4u32 {
        let mut s = None;
        rf(
            &mut mf,
            320,
            240,
            &[],
            1_000 + f as u64 * 16_000,
            None,
            |ui| {
                s = ui.tooltip_if_hovered("tf", target, true, TooltipDelay::Frames(3), "F");
            },
        )?;
        ensure_eq(s.is_some(), f >= 3, "Frames(3)")?;
    }
    let mut off = None;
    rf(&mut mf, 320, 240, &[], 90_000, None, |ui| {
        off = ui.tooltip_if_hovered("tf", target, false, TooltipDelay::Frames(3), "F");
    })?;
    ensure(off.is_none(), "非ホバーリセット")?;
    let mut mu = UiMemory::new();
    for (ts, ex) in [(0u64, false), (250_000, false), (400_000, true)] {
        let mut s = None;
        rf(&mut mu, 320, 240, &[], ts, None, |ui| {
            ui.set_elapsed_micros(ts);
            s = ui.tooltip_if_hovered("tu", target, true, TooltipDelay::Micros(400_000), "U");
        })?;
        ensure_eq(s.is_some(), ex, "Micros(400_000)")?;
    }
    Ok(())
}

fn w041_tooltip_multiline_clamp_flip_and_sense_none() -> TestResult {
    let (mut mem, target, mut r1, mut r2) =
        (UiMemory::new(), RectPx::new(250, 210, 60, 24), None, None);
    rf(&mut mem, 320, 240, &[], 1_000, None, |ui| {
        r1 = ui.tooltip_if_hovered("t1", target, true, TooltipDelay::Immediate, "Save File");
        r2 = ui.tooltip_if_hovered("t2", target, true, TooltipDelay::Immediate, "Save\nCtrl+S");
    })?;
    let (rs, rm) = (r1.ok_or("単一行")?, r2.ok_or("複数行")?);
    ensure(rm.height > rs.height, "複数行高さ拡張")?;
    ensure(
        rm.bottom() <= target.y as i64 && rm.right() <= 320 && rm.x >= 0,
        "折り返しクランプ",
    )?;
    let mut m2 = UiMemory::new();
    let out = rf(&mut m2, 320, 240, &lclk(w0(), 40, 48), 2_000, None, |ui| {
        let b = Button::new("Under", EditorCmd::Save)
            .size(SizeSpec::fixed(160, 80))
            .show(ui);
        let _ = Tooltip::new("Tip\nPass").immediate().show_if_hovered(
            ui,
            b.id,
            RectPx::new(0, 0, 120, 20),
            true,
        );
    })?;
    ensure_eq(
        out.emitted_cmds.as_slice(),
        &[EditorCmd::Save],
        "Sense::NONE 透過",
    )
}

fn w041_app_shared_cmd_async_four_routes_and_shared_disable() -> TestResult {
    #[derive(Clone)]
    struct EdModel {
        saves: Signal<u32>,
        grid: Signal<bool>,
        builds: Signal<u32>,
        status: Signal<String>,
        build_act: AsyncAction,
        build_gate: Trigger,
    }
    let m = EdModel {
        saves: Signal::new(0),
        grid: Signal::new(false),
        builds: Signal::new(0),
        status: Signal::new(String::from("idle")),
        build_act: AsyncAction::new(),
        build_gate: Trigger::new(),
    };
    let mut s = App::new("v041-editor", 400, 300, m)
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .bind_async(
            |m| &m.build_act,
            |m| async move {
                m.status.set(String::from("building"));
                m.build_gate.wait_async().await;
                m.builds.update(|v| *v = v.saturating_add(1));
                m.status.set(String::from("built"));
                Ok(())
            },
        )
        .on_cmd_async(|m, cmd: EditorCmd| async move {
            match cmd {
                EditorCmd::Save => {
                    m.saves.update(|v| *v = v.saturating_add(1));
                    m.status.set(String::from("saved"));
                }
                EditorCmd::ToggleGrid => m.grid.update(|g| *g = !*g),
                EditorCmd::RunBuild => drop(m.build_act.trigger()),
            }
            Ok(())
        })
        .try_into_headless_session(|m, ui| {
            ui.shortcut(KeyMod::CTRL, KeyCode::S, EditorCmd::Save);
            ui.dock_top(24, |ui| {
                let _ = ui.menu_bar(|b| {
                    b.submenu("File", |menu| {
                        menu.item_shortcut("Save", "Ctrl+S", EditorCmd::Save);
                        menu.item("Build", &m.build_act);
                    });
                });
            });
            ui.dock_top(28, |ui| {
                let _ = ui.tool_bar("tb", |b| {
                    b.button("Save", EditorCmd::Save);
                    b.button("Build", &m.build_act);
                    b.toggle("Grid", &m.grid);
                });
            });
            ui.dock_bottom(22, |ui| {
                let _ = ui.status_bar(&m.status, |b| b.segment("UTF-8"));
            });
            ui.dock_fill(|ui| {
                let area = Button::new("Canvas", EditorCmd::ToggleGrid)
                    .size(SizeSpec::FILL)
                    .show(ui);
                let _ = ui.context_menu(&area, |menu| menu.item("Save", EditorCmd::Save));
            });
        })
        .map_err(|_| "AppSession 構築失敗")?;
    let w = s.main_window();
    ensure(s.try_tick(1_000).map_err(|_| "t1")?, "初回描画")?;
    ensure(
        !s.try_tick(2_000).map_err(|_| "idle")?,
        "無入力時は Ok(false)",
    )?;
    pump(&mut s, &lclk(w, 20, 12), 3_000, 1)?;
    pump(&mut s, &lclk(w, 30, 40), 4_000, 2)?;
    ensure_eq(s.model().saves.get(), 1, "経路 1 MenuBar")?;
    pump(&mut s, &lclk(w, 20, 38), 6_000, 2)?;
    ensure_eq(s.model().saves.get(), 2, "経路 2 ToolBar")?;
    pump(&mut s, &clk(w, MouseButton::Right, 100, 120), 8_000, 1)?;
    pump(&mut s, &lclk(w, 130, 136), 9_000, 2)?;
    ensure_eq(s.model().saves.get(), 3, "経路 3 ContextMenu")?;
    let sc = PalEvent::KeyDown {
        window: w,
        key: KeyCode::S,
        modifiers: KeyMod::CTRL,
        repeat: false,
    };
    pump(&mut s, &[sc], 11_000, 2)?;
    ensure_eq(s.model().saves.get(), 4, "経路 4 Shortcut")?;
    ensure_eq(s.model().status.get().as_str(), "saved", "StatusBar")?;
    let _ = s.model().build_act.trigger();
    pump(&mut s, &[], 13_000, 1)?;
    ensure(s.model().build_act.is_running(), "build 実行中")?;
    pump(&mut s, &lclk(w, 70, 38), 14_000, 1)?;
    pump(&mut s, &lclk(w, 20, 12), 15_000, 1)?;
    pump(&mut s, &lclk(w, 30, 64), 16_000, 1)?;
    ensure(s.model().build_act.is_running(), "実行中継続")?;
    s.model().build_gate.fire();
    pump(&mut s, &[], 17_000, 2)?;
    ensure_eq(s.model().builds.get(), 1, "二重発火抑止")?;
    ensure(
        !s.model().build_act.is_running() && s.model().status.get() == "built",
        "完了復帰",
    )?;
    ensure(!s.try_tick(30_000).map_err(|_| "idle2")?, "完了後アイドル")
}

#[cfg(feature = "gpu")]
fn w041_four_layer_cpu_vs_gpu_parity() -> TestResult {
    let (res, img) = make_icon_res()?;
    let (wrap, grid) = (Signal::new(true), Signal::new(true));
    let (status, mut mem) = (Signal::new(String::from("Parity v0.4.1")), UiMemory::new());
    let draw = |ui: &mut Ui<EditorCmd>| {
        ui.dock_top(24, |ui| {
            let _ = MenuBar::new("p-mb").show(ui, |bar| {
                bar.submenu("File", |m| {
                    m.item_shortcut("Save", "Ctrl+S", EditorCmd::Save);
                    m.separator();
                    m.check_item("Wrap", Some("Alt+Z"), &wrap);
                    m.submenu("Export", |s| s.item("PNG", EditorCmd::Save));
                });
                bar.submenu("Edit", |m| m.item("Undo", EditorCmd::ToggleGrid));
            });
        });
        ui.dock_top(28, |ui| {
            let _ = ToolBar::new("p-tb")
                .tooltip_delay(TooltipDelay::Immediate)
                .show(ui, |b| {
                    b.icon_button(img, Some("Icon"), EditorCmd::Save);
                    b.separator();
                    b.toggle("Grid", &grid);
                });
        });
        ui.dock_bottom(22, |ui| {
            let _ = StatusBar::new("p-sb", &status).show(ui, |b| {
                b.segment("Ln 1, Col 1");
                b.segment("UTF-8");
                b.segment_fixed(56, "100%");
            });
        });
        ui.dock_fill(|ui| {
            let b = Button::new("Behind", EditorCmd::Save)
                .size(SizeSpec::fixed(240, 180))
                .show(ui);
            let _ = Tooltip::new("Overlay 1\nOverlay 2")
                .immediate()
                .show_if_hovered(ui, b.id, RectPx::new(220, 320, 80, 24), true);
        });
    };
    rf(
        &mut mem,
        512,
        512,
        &lclk(w0(), 20, 12),
        1_000,
        Some(&res),
        draw,
    )?;
    let out = rf(
        &mut mem,
        512,
        512,
        &lclk(w0(), 40, 96),
        2_000,
        Some(&res),
        draw,
    )?;
    let (mut cpu, mut gpu_fb) = (CpuBackend::new(), Vec::new());
    cpu.try_render(&out.display_list, &res)
        .map_err(|_| "CPU 描画")?;
    let mut gpu = GpuBackend::try_create(GpuBackendConfig::new()).map_err(|_| "GPU 初期化")?;
    gpu.try_render_offscreen_bgra8(
        512,
        512,
        &out.display_list,
        &res,
        Theme::dark().window_bg,
        &mut gpu_fb,
    )
    .map_err(|_| "GPU 描画")?;
    ensure(
        crate::max_buffer_diff(cpu.framebuffer_bgra8(), &gpu_fb)? <= 2,
        "CPU⇄GPU 誤差超過",
    )
}
