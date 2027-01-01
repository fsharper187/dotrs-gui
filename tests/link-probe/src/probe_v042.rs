//! `v0.4.2` 全 4 標準コントロールの非リンク境界証明プローブです。

use alloc::vec;
use core::hint::black_box;

use dotrs_gui::{
    App, AsyncAction, AsyncExecutionPolicy, ColorBgra8, ComboBox, ComboOption, GroupBox,
    NumericUpDown, Signal, SizeSpec, Theme, ToggleLabelPlacement, ToggleSwitch, Trigger, Ui,
    UiMemory,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProbeMode {
    Fast,
    Balanced,
    Quality,
    Ultra,
    Custom,
}

fn w0() -> PalWindowId {
    PalWindowId::from_parts(0, 1)
}

fn click_ev(x_px: i32, y_px: i32) -> [PalEvent; 3] {
    let modifiers = KeyMod::NONE;
    [
        PalEvent::MouseMove {
            window: w0(),
            x_px,
            y_px,
            modifiers,
        },
        PalEvent::MouseDown {
            window: w0(),
            button: MouseButton::Left,
            x_px,
            y_px,
            modifiers,
        },
        PalEvent::MouseUp {
            window: w0(),
            button: MouseButton::Left,
            x_px,
            y_px,
            modifiers,
        },
    ]
}

/// 全 4 コントロールと全コンストラクタ／ショートハンドを実体実行し LTO 消去を抑止します。
pub fn probe_v042_controls(seed: u32) -> u64 {
    let mut acc = seed as u64;
    let tf_sig = Signal::new(ProbeMode::Balanced);
    let pair_sig = Signal::new(ProbeMode::Fast);
    let pair_sh_sig = Signal::new(ProbeMode::Quality);
    let idx_sig = Signal::new(1usize);
    let idx_sh_sig = Signal::new(0usize);
    let num_sig = Signal::new(10i32);
    let num_sh_sig = Signal::new(20i32);
    let bool_sig = Signal::new(seed % 2 == 0);
    let bool_nolabel_sig = Signal::new(false);
    let bool_sh_sig = Signal::new(true);
    let trig = Trigger::new();

    let opts = [
        ComboOption::new(ProbeMode::Fast, "Fast"),
        ComboOption::new(ProbeMode::Balanced, "Balanced"),
        ComboOption::new(ProbeMode::Quality, "Quality").enabled(false),
        ComboOption::new(ProbeMode::Ultra, "Ultra"),
        ComboOption::new(ProbeMode::Custom, "Custom"),
    ];
    let pairs = [
        (ProbeMode::Fast, "Fast"),
        (ProbeMode::Balanced, "Balanced"),
        (ProbeMode::Quality, "Quality"),
    ];
    let items = ["One", "Two", "Three", "Four"];

    let mut mem = UiMemory::new();
    let mut combo_rect = None;
    let mut num_rect = None;

    let draw = |ui: &mut Ui<()>,
                cr: &mut Option<dotrs_gui::RectPx>,
                nr: &mut Option<dotrs_gui::RectPx>,
                a: &mut u64| {
        let grp = GroupBox::new("Settings")
            .size(SizeSpec::fill_width(240))
            .fill(ColorBgra8::from_rgb(28, 32, 40))
            .border(1, ColorBgra8::from_rgb(90, 96, 110))
            .padding_xy(8, 8)
            .show(ui, |ui| {
                let c1 = ComboBox::new(&tf_sig, &opts)
                    .placeholder("Select...")
                    .max_visible_items(4)
                    .on_change(&trig)
                    .show(ui);
                *cr = Some(c1.control.rect);
                let c2 = ComboBox::from_pairs(&pair_sig, &pairs).show(ui);
                let c3 = ui.combo_box(&pair_sh_sig, &pairs);
                let c4 = ComboBox::from_index(&idx_sig, &items).show(ui);
                let c5 = ui.combo_box_index(&idx_sh_sig, &items);

                let n1 = NumericUpDown::new(&num_sig, -100..=500)
                    .step(5)
                    .page_step(50)
                    .prefix("+")
                    .suffix(" px")
                    .on_change(&trig)
                    .show(ui);
                *nr = Some(n1.control.rect);
                let n2 = ui.numeric_up_down(&num_sh_sig, -100..=500);

                let t1 = ToggleSwitch::new("Hardware Accel", &bool_sig)
                    .label_placement(ToggleLabelPlacement::Left)
                    .on_change(&trig)
                    .show(ui);
                let t2 = ToggleSwitch::without_label(&bool_nolabel_sig).show(ui);
                let t3 = ui.toggle_switch("Quick", &bool_sh_sig);

                black_box(
                    (c1.is_open as u64)
                        .wrapping_add(c2.changed as u64)
                        .wrapping_add(c3.changed as u64)
                        .wrapping_add(c4.changed as u64)
                        .wrapping_add(c5.changed as u64)
                        .wrapping_add(n1.value.unsigned_abs() as u64)
                        .wrapping_add(n2.is_editing_text as u64)
                        .wrapping_add(t1.checked as u64)
                        .wrapping_add(t2.checked as u64)
                        .wrapping_add(t3.checked as u64),
                )
            });
        *a = a
            .wrapping_add(grp.inner)
            .wrapping_add(grp.inner_rect_px.width as u64);

        let _ = ui.group_box("Disabled Group", |ui| {
            let _ = GroupBox::new("Dis")
                .enabled(false)
                .no_fill()
                .show(ui, |ui| {
                    let _ = black_box(ui.toggle_switch("Off", &bool_nolabel_sig));
                });
        });
    };

    // 第 1 フレーム: 初期レイアウトと矩形取得
    if let Ok(out1) = Ui::<()>::try_run_frame(
        &mut mem,
        400,
        420,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        1_000,
        |ui| draw(ui, &mut combo_rect, &mut num_rect, &mut acc),
    ) {
        acc = acc.wrapping_add(out1.display_list.commands().len() as u64);
    }

    // 第 2 フレーム: ComboBox ヘッダクリックでドロップダウン展開経路を実行
    if let Some(r) = combo_rect {
        let evs = click_ev(r.x.saturating_add(16), r.y.saturating_add(8));
        if let Ok(out2) = Ui::<()>::try_run_frame(
            &mut mem,
            400,
            420,
            DPI_SCALE_100_Q8_8,
            Theme::dark(),
            &evs,
            2_000,
            |ui| draw(ui, &mut combo_rect, &mut num_rect, &mut acc),
        ) {
            acc = acc.wrapping_add(out2.display_list.commands().len() as u64);
        }
    }

    // 第 3 フレーム: NumericUpDown テキストクリック＋文字入力でインライン編集＆キャレット経路を実行
    if let Some(r) = num_rect {
        let mut evs = vec![];
        evs.extend_from_slice(&click_ev(r.x.saturating_add(16), r.y.saturating_add(8)));
        evs.push(PalEvent::TextInput {
            window: w0(),
            ch: '-',
        });
        evs.push(PalEvent::TextInput {
            window: w0(),
            ch: '4',
        });
        evs.push(PalEvent::TextInput {
            window: w0(),
            ch: '5',
        });
        evs.push(PalEvent::KeyDown {
            window: w0(),
            key: KeyCode::Left,
            modifiers: KeyMod::NONE,
            repeat: false,
        });
        if let Ok(out3) = Ui::<()>::try_run_frame(
            &mut mem,
            400,
            420,
            DPI_SCALE_100_Q8_8,
            Theme::dark(),
            &evs,
            3_000,
            |ui| draw(ui, &mut combo_rect, &mut num_rect, &mut acc),
        ) {
            acc = acc.wrapping_add(out3.display_list.commands().len() as u64);
        }
    }

    black_box(acc)
}

/// `App` 経由の `v0.4.2` 統合経路を実体リンクするガード用プローブです。
pub fn probe_v042_app_link() -> u64 {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ProbeCmd {
        Apply,
    }
    impl dotrs_gui::UiCmd for ProbeCmd {}

    #[derive(Clone)]
    struct ProbeModel {
        idx: Signal<usize>,
        num: Signal<i32>,
        on: Signal<bool>,
        act: AsyncAction,
    }

    let model = ProbeModel {
        idx: Signal::new(0),
        num: Signal::new(5),
        on: Signal::new(false),
        act: AsyncAction::new(),
    };
    let res = App::new("v042-probe", 280, 200, model)
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .on_cmd_async(|st, cmd: ProbeCmd| async move {
            match cmd {
                ProbeCmd::Apply => st.num.update(|v| *v = v.saturating_add(1)),
            }
            Ok(())
        })
        .try_into_headless_session(|st, ui| {
            let _ = ui.group_box("AppGroup", |ui| {
                let _ = ComboBox::from_index(&st.idx, &["A", "B"])
                    .on_change(&st.act)
                    .show(ui);
                let _ = NumericUpDown::new(&st.num, 0..=100)
                    .on_change(ProbeCmd::Apply)
                    .show(ui);
                let _ = ToggleSwitch::new("Auto", &st.on)
                    .on_change(&st.act)
                    .show(ui);
            });
        });

    if let Ok(mut session) = res {
        let _ = black_box(session.try_tick(1_000));
        black_box(session.rendered_frame_count())
    } else {
        0
    }
}
