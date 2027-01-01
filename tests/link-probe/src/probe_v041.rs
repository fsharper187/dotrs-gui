//! `v0.4.1` 全 5 コントロールおよび配置・遅延基盤の非リンク境界証明プローブです。

use alloc::string::String;
use alloc::vec;
use core::hint::black_box;

use dotrs_gui::{
    App, AsyncAction, AsyncExecutionPolicy, Button, ContextMenu, MAX_MENU_DEPTH, MenuBar,
    PopupCascadeState, PopupMenu, RectPx, ResourceStore, Sense, Signal, SizeSpec, StatusBar,
    StatusSegmentWidth, Theme, ToolBar, ToolBarOrientation, Tooltip, TooltipDelay, Trigger, Ui,
    UiMemory, clamp_popup_rect, flip_or_clamp_popup_rect, place_dropdown_rect, place_submenu_rect,
    place_tooltip_rect,
};
use dotrs_gui_pal::DPI_SCALE_100_Q8_8;

fn probe_placement_helpers(seed: u32) -> u64 {
    let vp = RectPx::new(0, 0, 320, 240);
    let anchor = ((seed % 320) as i32, ((seed.wrapping_mul(3)) % 240) as i32);
    let header = RectPx::new(anchor.0, 0, 64, 24);
    let parent_item = RectPx::new(220, 80, 96, 24);
    let target = RectPx::new(240, 210, 60, 24);

    let r0 = black_box(clamp_popup_rect(anchor, (140, 120), vp));
    let r1 = black_box(flip_or_clamp_popup_rect(anchor, (140, 120), vp));
    let r2 = black_box(place_dropdown_rect(header, (140, 100), vp));
    let r3 = black_box(place_submenu_rect(parent_item, (120, 96), vp));
    let r4 = black_box(place_tooltip_rect(
        target,
        Some((260, 220)),
        (120, 40),
        6,
        vp,
    ));
    let st = black_box(PopupCascadeState::new());
    let _ = black_box((MAX_MENU_DEPTH, st.open));

    (r0.width as u64)
        .wrapping_add(r1.width as u64)
        .wrapping_add(r2.height as u64)
        .wrapping_add(r3.x.unsigned_abs() as u64)
        .wrapping_add(r4.y.unsigned_abs() as u64)
}

/// 全 5 コントロールを実際にフレーム実行し、LTO での消去を抑止します。
pub fn probe_v041_controls(seed: u32) -> u64 {
    let mut acc = probe_placement_helpers(seed);

    let mut resources = ResourceStore::new();
    let img_px = vec![0xD0u8; 16 * 16 * 4];
    let img_id = match resources.try_register_image_bgra8(16, 16, img_px) {
        Ok(id) => id,
        Err(_) => return acc,
    };

    let wrap_sig = Signal::new(seed % 2 == 0);
    let grid_sig = Signal::new(true);
    let status_sig = Signal::new(String::from("Ready"));
    let trig = Trigger::new();
    let act = AsyncAction::new();

    let mut mem = UiMemory::new();
    if let Ok(out) = Ui::<()>::try_run_frame_with_resources(
        &mut mem,
        320,
        240,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        1_000,
        Some(&resources),
        |ui| {
            ui.open_popup_menu("probe-ctx", (312, 232));
            let _ = black_box(ui.is_popup_menu_open("probe-ctx"));

            ui.dock_top(24, |ui| {
                let mb = MenuBar::new("probe-mb").show(ui, |bar| {
                    bar.submenu("File", |m| {
                        m.item("Cmd", ());
                        m.item_shortcut("Trig", "Ctrl+T", &trig);
                        m.item_enabled("Act", Some("F5"), true, &act);
                        m.separator();
                        m.check_item("Wrap", Some("Alt+Z"), &wrap_sig);
                        m.item_checked("Checked", None, true, ());
                        m.submenu("Sub", |sub| {
                            sub.item("Nested", ());
                        });
                    });
                    bar.submenu("Edit", |m| {
                        m.item("Undo", ());
                    });
                });
                acc = acc.wrapping_add(mb.rect.width as u64);
            });

            ui.dock_top(28, |ui| {
                let tb = ToolBar::new("probe-tb-h")
                    .orientation(ToolBarOrientation::Horizontal)
                    .tooltip_delay(TooltipDelay::Immediate)
                    .show(ui, |bar| {
                        bar.button_with_tooltip("Save", "Save File", ());
                        bar.icon_button(img_id, Some("Icon"), &trig);
                        bar.icon_label_button(img_id, "Run", Some("Run Act"), &act);
                        bar.separator();
                        bar.toggle_with_tooltip("Grid", "Toggle Grid", &grid_sig);
                    });
                acc = acc.wrapping_add(tb.item_count as u64);
            });

            ui.dock_left(36, |ui| {
                let vtb = ToolBar::vertical("probe-tb-v").show(ui, |bar| {
                    bar.icon_toggle(img_id, Some("Pin"), &grid_sig);
                    bar.separator();
                    bar.button("V", ());
                });
                acc = acc.wrapping_add(vtb.rect.height as u64);
            });

            ui.dock_bottom(22, |ui| {
                let sb = StatusBar::new("probe-sb", &status_sig).show(ui, |bar| {
                    bar.segment("Ln 1, Col 1");
                    bar.segment_with_width(StatusSegmentWidth::AutoContent, "UTF-8");
                    bar.segment_fixed(56, "100%");
                });
                acc = acc.wrapping_add(sb.rect.width as u64);
            });

            ui.dock_fill(|ui| {
                let target = Button::new("Area", ())
                    .size(SizeSpec::fixed(120, 40))
                    .show(ui);
                let _ = black_box(ContextMenu::new(&target).show(ui, |m| {
                    m.item("CtxOpen", ());
                }));
                let _ = black_box(PopupMenu::new("probe-ctx").show(ui, |m| {
                    m.item_shortcut("Copy", "Ctrl+C", ());
                    m.separator();
                    m.submenu("More", |sub| {
                        sub.item("Leaf", ());
                    });
                }));
                let _ = black_box(
                    Tooltip::new("Line1\nLine2")
                        .delay(TooltipDelay::Immediate)
                        .show_if_hovered(ui, target.id, target.rect, true),
                );
                let _ = black_box(ui.tooltip_if_hovered(
                    "tip-f",
                    target.rect,
                    true,
                    TooltipDelay::Frames(2),
                    "Frames",
                ));
                let _ = black_box(ui.tooltip_if_hovered(
                    "tip-u",
                    target.rect,
                    true,
                    TooltipDelay::Micros(400_000),
                    "Micros",
                ));
                ui.control("pad", SizeSpec::fixed(1, 1), Sense::NONE, |_, _| {});
            });

            ui.close_popup_menu("probe-ctx");
        },
    ) {
        acc = acc.wrapping_add(out.display_list.commands().len() as u64);
    }

    black_box(acc)
}

/// `App` 経由の `v0.4.1` 統合経路を実体リンクするガード用プローブです。
pub fn probe_v041_app_link() -> u64 {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ProbeCmd {
        Save,
    }
    impl dotrs_gui::UiCmd for ProbeCmd {}

    #[derive(Clone)]
    struct ProbeModel {
        status: Signal<String>,
        grid: Signal<bool>,
        build: AsyncAction,
    }

    let model = ProbeModel {
        status: Signal::new(String::from("init")),
        grid: Signal::new(false),
        build: AsyncAction::new(),
    };
    let res = App::new("v041-probe", 240, 160, model)
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .on_cmd_async(|st, cmd: ProbeCmd| async move {
            match cmd {
                ProbeCmd::Save => st.status.set(String::from("saved")),
            }
            Ok(())
        })
        .try_into_headless_session(|st, ui| {
            ui.dock_top(24, |ui| {
                ui.menu_bar(|bar| {
                    bar.submenu("File", |m| {
                        m.item_shortcut("Save", "Ctrl+S", ProbeCmd::Save);
                        m.item("Build", &st.build);
                    });
                });
            });
            ui.dock_top(28, |ui| {
                ui.tool_bar("tb", |bar| {
                    bar.button("Save", ProbeCmd::Save);
                    bar.toggle("Grid", &st.grid);
                });
            });
            ui.dock_bottom(22, |ui| {
                ui.status_bar(&st.status, |bar| {
                    bar.segment("UTF-8");
                });
            });
            ui.dock_fill(|ui| {
                let area = Button::new("Canvas", ProbeCmd::Save).show(ui);
                let _ = ui.context_menu(&area, |m| {
                    m.item("Save", ProbeCmd::Save);
                });
            });
        });

    if let Ok(mut session) = res {
        let _ = black_box(session.try_tick(1_000));
        black_box(session.rendered_frame_count())
    } else {
        0
    }
}
