//! `v0.4.2` 全 4 標準コントロール複合シーン（Phase D UEFI GOP／Phase E Bare-Metal）。

use alloc::vec;
use core::hint::black_box;

use dotrs_gui::{
    ColorBgra8, ComboBox, ComboOption, GroupBox, GuiRenderer, NumericUpDown, RectPx, ResourceStore,
    Signal, SizeSpec, Theme, ToggleLabelPlacement, ToggleSwitch, Ui, UiMemory,
};
use dotrs_gui_pal::{
    DPI_SCALE_100_Q8_8, GuiPal, KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SceneMode {
    Alpha,
    Beta,
    Gamma,
    Delta,
    Epsilon,
    Zeta,
    Eta,
}

fn click_ev(win: PalWindowId, x_px: i32, y_px: i32) -> [PalEvent; 3] {
    let modifiers = KeyMod::NONE;
    [
        PalEvent::MouseMove {
            window: win,
            x_px,
            y_px,
            modifiers,
        },
        PalEvent::MouseDown {
            window: win,
            button: MouseButton::Left,
            x_px,
            y_px,
            modifiers,
        },
        PalEvent::MouseUp {
            window: win,
            button: MouseButton::Left,
            x_px,
            y_px,
            modifiers,
        },
    ]
}

const SCENE_OPTS: [ComboOption<'static, SceneMode>; 7] = [
    ComboOption::new(SceneMode::Alpha, "Alpha"),
    ComboOption::new(SceneMode::Beta, "Beta"),
    ComboOption::new(SceneMode::Gamma, "Gamma").enabled(false),
    ComboOption::new(SceneMode::Delta, "Delta"),
    ComboOption::new(SceneMode::Epsilon, "Epsilon"),
    ComboOption::new(SceneMode::Zeta, "Zeta"),
    ComboOption::new(SceneMode::Eta, "Eta"),
];

fn render_v042_ui(
    ui: &mut Ui<()>,
    mode_sig: &Signal<SceneMode>,
    num_sig: &Signal<i32>,
    tog_sig: &Signal<bool>,
    combo_rect: &mut Option<RectPx>,
    num_rect: &mut Option<RectPx>,
    tog_rect: &mut Option<RectPx>,
) {
    let _ = GroupBox::new("v0.4.2 Controls")
        .size(SizeSpec::FILL)
        .fill(ColorBgra8::from_rgb(26, 30, 38))
        .border(1, ColorBgra8::from_rgb(90, 98, 112))
        .padding_xy(8, 8)
        .show(ui, |ui| {
            let c = ComboBox::new(mode_sig, &SCENE_OPTS)
                .placeholder("Mode...")
                .max_visible_items(4)
                .show(ui);
            *combo_rect = Some(c.control.rect);

            let n = NumericUpDown::new(num_sig, -100..=500)
                .step(5)
                .page_step(25)
                .prefix("+")
                .suffix(" px")
                .show(ui);
            *num_rect = Some(n.control.rect);

            let t = ToggleSwitch::new("Accel", tog_sig)
                .label_placement(ToggleLabelPlacement::Left)
                .show(ui);
            *tog_rect = Some(t.control.rect);
        });
}

/// Phase D（UEFI GOP 実機）で全 4 コントロール複合シーンを描画・提示します。
pub fn run_v042_uefi_gop_scene(
    pal: &mut GuiPal,
    win: PalWindowId,
    renderer: &mut GuiRenderer,
    resources: &ResourceStore,
    width_px: u32,
    height_px: u32,
) -> Result<(), &'static str> {
    let mode_sig = Signal::new(SceneMode::Alpha);
    let num_sig = Signal::new(20i32);
    let tog_sig = Signal::new(false);
    let mut mem = UiMemory::new();
    let (mut cr, mut nr, mut tr) = (None, None, None);

    // 第 1 フレーム: レイアウト矩形取得
    let _ = Ui::<()>::try_run_frame_with_resources(
        &mut mem,
        width_px,
        height_px,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        30_000,
        Some(resources),
        |ui| render_v042_ui(ui, &mode_sig, &num_sig, &tog_sig, &mut cr, &mut nr, &mut tr),
    )
    .map_err(|_| "v042 uefi frame 1 failed")?;

    // 第 2 フレーム: NumericUpDown スピンクリックで値増減
    let spin_evs = match nr {
        Some(r) => click_ev(
            win,
            r.x.saturating_add(r.width.saturating_sub(8) as i32),
            r.y.saturating_add((r.height / 4) as i32),
        ),
        None => click_ev(win, 0, 0),
    };
    let _ = Ui::<()>::try_run_frame_with_resources(
        &mut mem,
        width_px,
        height_px,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &spin_evs,
        31_000,
        Some(resources),
        |ui| render_v042_ui(ui, &mode_sig, &num_sig, &tog_sig, &mut cr, &mut nr, &mut tr),
    )
    .map_err(|_| "v042 uefi frame 2 failed")?;

    // 第 3 フレーム: ToggleSwitch クリックで反転
    let tog_evs = match tr {
        Some(r) => click_ev(
            win,
            r.x.saturating_add(r.width.saturating_sub(12) as i32),
            r.y.saturating_add((r.height / 2) as i32),
        ),
        None => click_ev(win, 0, 0),
    };
    let _ = Ui::<()>::try_run_frame_with_resources(
        &mut mem,
        width_px,
        height_px,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &tog_evs,
        32_000,
        Some(resources),
        |ui| render_v042_ui(ui, &mode_sig, &num_sig, &tog_sig, &mut cr, &mut nr, &mut tr),
    )
    .map_err(|_| "v042 uefi frame 3 failed")?;

    // 第 4 フレーム: ComboBox ヘッダクリックで LayerId::Popup＋スクロールバー展開描画
    let combo_evs = match cr {
        Some(r) => click_ev(
            win,
            r.x.saturating_add(20),
            r.y.saturating_add((r.height / 2) as i32),
        ),
        None => click_ev(win, 0, 0),
    };
    let out4 = Ui::<()>::try_run_frame_with_resources(
        &mut mem,
        width_px,
        height_px,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &combo_evs,
        33_000,
        Some(resources),
        |ui| render_v042_ui(ui, &mode_sig, &num_sig, &tog_sig, &mut cr, &mut nr, &mut tr),
    )
    .map_err(|_| "v042 uefi frame 4 failed")?;

    let clear = Theme::dark().window_bg;
    let _ = renderer
        .try_render_window(pal, win, &out4.display_list, resources, clear)
        .map_err(|_| "v042 uefi render failed")?;
    Ok(())
}

/// Phase E（Bare-Metal `+soft-float`）で全 4 コントロールの全整数演算経路を実体リンクします。
pub fn run_v042_bare_metal_probe() -> Result<u64, &'static str> {
    let win = PalWindowId::from_parts(0, 1);
    let mode_sig = Signal::new(SceneMode::Beta);
    let num_sig = Signal::new(15i32);
    let tog_sig = Signal::new(false);
    let mut mem = UiMemory::new();
    let (mut cr, mut nr, mut tr) = (None, None, None);

    let out1 = Ui::<()>::try_run_frame(
        &mut mem,
        256,
        192,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        1_000,
        |ui| {
            render_v042_ui(ui, &mode_sig, &num_sig, &tog_sig, &mut cr, &mut nr, &mut tr);
            let _ = GroupBox::new("Dis")
                .enabled(false)
                .no_fill()
                .show(ui, |ui| {
                    let _ = ToggleSwitch::without_label(&tog_sig).show(ui);
                });
        },
    )
    .map_err(|_| "v042 bm frame 1 failed")?;

    let mut acc = out1.display_list.commands().len() as u64;

    if let Some(r) = cr {
        let evs = click_ev(
            win,
            r.x.saturating_add(16),
            r.y.saturating_add((r.height / 2) as i32),
        );
        if let Ok(o) = Ui::<()>::try_run_frame(
            &mut mem,
            256,
            192,
            DPI_SCALE_100_Q8_8,
            Theme::dark(),
            &evs,
            2_000,
            |ui| render_v042_ui(ui, &mode_sig, &num_sig, &tog_sig, &mut cr, &mut nr, &mut tr),
        ) {
            acc = acc.wrapping_add(o.display_list.commands().len() as u64);
        }
    }

    if let Some(r) = nr {
        let mut evs = vec![];
        evs.extend_from_slice(&click_ev(
            win,
            r.x.saturating_add(12),
            r.y.saturating_add((r.height / 2) as i32),
        ));
        evs.push(PalEvent::TextInput {
            window: win,
            ch: '-',
        });
        evs.push(PalEvent::TextInput {
            window: win,
            ch: '9',
        });
        evs.push(PalEvent::KeyDown {
            window: win,
            key: KeyCode::Enter,
            modifiers: KeyMod::NONE,
            repeat: false,
        });
        if let Ok(o) = Ui::<()>::try_run_frame(
            &mut mem,
            256,
            192,
            DPI_SCALE_100_Q8_8,
            Theme::dark(),
            &evs,
            3_000,
            |ui| render_v042_ui(ui, &mode_sig, &num_sig, &tog_sig, &mut cr, &mut nr, &mut tr),
        ) {
            acc = acc
                .wrapping_add(o.display_list.commands().len() as u64)
                .wrapping_add(num_sig.get().unsigned_abs() as u64);
        }
    }

    if let Some(r) = tr {
        let modifiers = KeyMod::NONE;
        let x0 = r.x.saturating_add(r.width.saturating_sub(32) as i32);
        let x1 = r.x.saturating_add(r.width.saturating_sub(4) as i32);
        let y = r.y.saturating_add((r.height / 2) as i32);
        let evs = [
            PalEvent::MouseMove {
                window: win,
                x_px: x0,
                y_px: y,
                modifiers,
            },
            PalEvent::MouseDown {
                window: win,
                button: MouseButton::Left,
                x_px: x0,
                y_px: y,
                modifiers,
            },
            PalEvent::MouseMove {
                window: win,
                x_px: x1,
                y_px: y,
                modifiers,
            },
            PalEvent::MouseUp {
                window: win,
                button: MouseButton::Left,
                x_px: x1,
                y_px: y,
                modifiers,
            },
        ];
        if let Ok(o) = Ui::<()>::try_run_frame(
            &mut mem,
            256,
            192,
            DPI_SCALE_100_Q8_8,
            Theme::dark(),
            &evs,
            4_000,
            |ui| render_v042_ui(ui, &mode_sig, &num_sig, &tog_sig, &mut cr, &mut nr, &mut tr),
        ) {
            acc = acc
                .wrapping_add(o.display_list.commands().len() as u64)
                .wrapping_add(tog_sig.get() as u64);
        }
    }

    Ok(black_box(acc))
}
