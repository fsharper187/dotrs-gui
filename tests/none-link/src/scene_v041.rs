//! `v0.4.1` 全 5 標準コントロール複合シーン（Phase D UEFI GOP／Phase E Bare-Metal）。

use alloc::string::String;
use core::hint::black_box;

use dotrs_gui::{
    AsyncAction, Button, ContextMenu, GuiRenderer, ImageId, MAX_MENU_DEPTH, MenuBar,
    PopupCascadeState, PopupMenu, RectPx, ResourceStore, Signal, SizeSpec, StatusBar,
    StatusSegmentWidth, Theme, ToolBar, ToolBarOrientation, Tooltip, TooltipDelay, Ui, UiMemory,
    clamp_popup_rect, flip_or_clamp_popup_rect, place_dropdown_rect, place_submenu_rect,
    place_tooltip_rect,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, GuiPal, KeyMod, MouseButton, PalEvent, PalWindowId};

fn render_composite_ui(
    ui: &mut Ui<()>,
    img_id: ImageId,
    wrap_sig: &Signal<bool>,
    grid_sig: &Signal<bool>,
    status_sig: &Signal<String>,
    build_act: &AsyncAction,
    show_popup: bool,
) {
    if show_popup {
        ui.open_popup_menu("v041-pop", (ui.viewport_rect().width as i32 - 8, 120));
    }

    ui.dock_top(24, |ui| {
        let _ = MenuBar::new("v041-mb").show(ui, |bar| {
            bar.submenu("File", |m| {
                m.item_shortcut("Save", "Ctrl+S", ());
                m.separator();
                m.check_item("Wrap", Some("Alt+Z"), wrap_sig);
                m.item("Build", build_act);
                m.submenu("More", |sub| {
                    sub.item("Leaf", ());
                });
            });
            bar.submenu("Edit", |m| {
                m.item("Undo", ());
            });
        });
    });

    ui.dock_top(28, |ui| {
        let _ = ToolBar::new("v041-tb-h")
            .orientation(ToolBarOrientation::Horizontal)
            .tooltip_delay(TooltipDelay::Immediate)
            .show(ui, |bar| {
                bar.icon_label_button(img_id, "Run", Some("Run"), build_act);
                bar.separator();
                bar.toggle_with_tooltip("Grid", "Grid", grid_sig);
            });
    });

    ui.dock_bottom(22, |ui| {
        let _ = StatusBar::new("v041-sb", status_sig).show(ui, |bar| {
            bar.segment("Ln 1, Col 1");
            bar.segment_with_width(StatusSegmentWidth::AutoContent, "UTF-8");
            bar.segment_fixed(48, "100%");
        });
    });

    ui.dock_fill(|ui| {
        let target = Button::new("Work", ())
            .size(SizeSpec::fixed(96, 32))
            .show(ui);
        let _ = ContextMenu::new(&target).show(ui, |m| {
            m.item("Inspect", ());
        });
        let _ = PopupMenu::new("v041-pop").show(ui, |m| {
            m.item_shortcut("Copy", "Ctrl+C", ());
            m.separator();
            m.submenu("Sub", |sub| {
                sub.item("Item", ());
            });
        });
        let _ = Tooltip::new("DOTRS-GUI\nv0.4.1 Overlay")
            .delay(TooltipDelay::Immediate)
            .show_if_hovered(ui, target.id, target.rect, true);
    });
}

/// Phase D（UEFI GOP 実機）で全 5 コントロール複合シーンを描画・提示します。
pub fn run_v041_uefi_gop_scene(
    pal: &mut GuiPal,
    win: PalWindowId,
    renderer: &mut GuiRenderer,
    resources: &ResourceStore,
    img_id: ImageId,
    width_px: u32,
    height_px: u32,
) -> Result<(), &'static str> {
    let wrap_sig = Signal::new(true);
    let grid_sig = Signal::new(true);
    let status_sig = Signal::new(String::from("UEFI v0.4.1 Ready"));
    let build_act = AsyncAction::new();
    let mut mem = UiMemory::new();

    // 第 1 フレームで MenuBar 先頭ヘッダ（File）をクリックしてドロップダウンを展開する。
    let open_events = [
        PalEvent::MouseMove {
            window: win,
            x_px: 20,
            y_px: 12,
            modifiers: KeyMod::NONE,
        },
        PalEvent::MouseDown {
            window: win,
            button: MouseButton::Left,
            x_px: 20,
            y_px: 12,
            modifiers: KeyMod::NONE,
        },
        PalEvent::MouseUp {
            window: win,
            button: MouseButton::Left,
            x_px: 20,
            y_px: 12,
            modifiers: KeyMod::NONE,
        },
    ];
    let _ = Ui::<()>::try_run_frame_with_resources(
        &mut mem,
        width_px,
        height_px,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &open_events,
        20_000,
        Some(resources),
        |ui| {
            render_composite_ui(
                ui,
                img_id,
                &wrap_sig,
                &grid_sig,
                &status_sig,
                &build_act,
                true,
            );
        },
    )
    .map_err(|_| "v041 uefi frame 1 failed")?;

    // 第 2 フレームで展開済みメニュー＋ポップアップ＋ツールバー＋ステータスバー＋オーバーレイを表示。
    let out2 = Ui::<()>::try_run_frame_with_resources(
        &mut mem,
        width_px,
        height_px,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        21_000,
        Some(resources),
        |ui| {
            render_composite_ui(
                ui,
                img_id,
                &wrap_sig,
                &grid_sig,
                &status_sig,
                &build_act,
                false,
            );
        },
    )
    .map_err(|_| "v041 uefi frame 2 failed")?;

    let clear = Theme::dark().window_bg;
    let _ = renderer
        .try_render_window(pal, win, &out2.display_list, resources, clear)
        .map_err(|_| "v041 uefi render failed")?;
    Ok(())
}

/// Phase E（Bare-Metal `+soft-float`）で全 5 コントロールおよび配置・遅延関数を実体リンクします。
pub fn run_v041_bare_metal_probe(img_id: ImageId) -> Result<u64, &'static str> {
    let vp = RectPx::new(0, 0, 256, 192);
    let r_clamp = black_box(clamp_popup_rect((250, 186), (120, 80), vp));
    let r_flip = black_box(flip_or_clamp_popup_rect((250, 186), (120, 80), vp));
    let r_drop = black_box(place_dropdown_rect(
        RectPx::new(0, 0, 48, 24),
        (120, 80),
        vp,
    ));
    let r_sub = black_box(place_submenu_rect(
        RectPx::new(180, 40, 72, 24),
        (96, 64),
        vp,
    ));
    let r_tip = black_box(place_tooltip_rect(
        RectPx::new(200, 170, 48, 20),
        Some((210, 180)),
        (100, 32),
        6,
        vp,
    ));
    let _ = black_box((PopupCascadeState::new(), MAX_MENU_DEPTH));

    let wrap_sig = Signal::new(false);
    let grid_sig = Signal::new(true);
    let status_sig = Signal::new(String::from("BM v0.4.1"));
    let build_act = AsyncAction::new();
    let mut mem = UiMemory::new();

    let out = Ui::<()>::try_run_frame(
        &mut mem,
        256,
        192,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        1_000,
        |ui| {
            render_composite_ui(
                ui,
                img_id,
                &wrap_sig,
                &grid_sig,
                &status_sig,
                &build_act,
                true,
            );
            ui.dock_left(32, |ui| {
                let _ = ToolBar::vertical("v041-tb-v").show(ui, |bar| {
                    bar.icon_button(img_id, Some("V"), ());
                    bar.separator();
                    bar.toggle("T", &grid_sig);
                });
            });
            let id = Button::new("H", ()).show(ui).id;
            let _ = black_box(ui.check_hover_delay(id, true, TooltipDelay::Immediate));
            let _ = black_box(ui.check_hover_delay(id, true, TooltipDelay::Frames(3)));
            let _ = black_box(ui.check_hover_delay(id, true, TooltipDelay::Micros(400_000)));
        },
    )
    .map_err(|_| "v041 bare-metal frame failed")?;

    let acc = (out.display_list.commands().len() as u64)
        .wrapping_add(r_clamp.width as u64)
        .wrapping_add(r_flip.height as u64)
        .wrapping_add(r_drop.y.unsigned_abs() as u64)
        .wrapping_add(r_sub.x.unsigned_abs() as u64)
        .wrapping_add(r_tip.y.unsigned_abs() as u64);
    Ok(black_box(acc))
}
