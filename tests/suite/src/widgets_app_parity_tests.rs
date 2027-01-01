//! `v0.4.0` 全 11 コントロール 3 スタイル非同期統合・テーマ切替・CPU⇄GPU パリティテスト群です。

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use dotrs::System::Threading::Mutex;
use dotrs_gui::{
    App, AsyncAction, AsyncExecutionPolicy, Button, CheckBox, ColorBgra8, FontSlotId,
    FrameCaptureInfo, FrameCaptureTap, Label, Panel, ProgressBar, RadioButton, ScrollBar, Signal,
    SizeSpec, Slider, StreamScaleMode, StreamSignal, StreamView, TextArea, TextBox, TextColorSpan,
    TextDoc, Theme, Trigger, Ui, UiCmd, yield_now_async,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, KeyCode, KeyMod, PalEvent, WindowVisibility};

#[cfg(feature = "gpu")]
use dotrs_gui_pal::MouseButton;

#[cfg(feature = "gpu")]
use dotrs_font::DfntFont;
#[cfg(feature = "gpu")]
use dotrs_fontc::{CompileOptions, MemorySourceResolver, compile_pack_from_toml};
#[cfg(feature = "gpu")]
use dotrs_gui::{
    CpuBackend, GpuBackend, GpuBackendConfig, ResourceStore, UiMemory, try_sync_stream_bindings,
};

use crate::{TestCase, TestResult, ensure, ensure_eq};

#[cfg(not(feature = "gpu"))]
pub const CASES: &[TestCase] = &[
    (
        "w04_app_three_style_async_all_11_widgets",
        w04_app_three_style_async_all_11_widgets,
    ),
    (
        "w04_all_11_widgets_theme_dark_light_switch",
        w04_all_11_widgets_theme_dark_light_switch,
    ),
];

#[cfg(feature = "gpu")]
pub const CASES: &[TestCase] = &[
    (
        "w04_app_three_style_async_all_11_widgets",
        w04_app_three_style_async_all_11_widgets,
    ),
    (
        "w04_all_11_widgets_theme_dark_light_switch",
        w04_all_11_widgets_theme_dark_light_switch,
    ),
    (
        "w04_all_11_widgets_cpu_vs_gpu_parity",
        w04_all_11_widgets_cpu_vs_gpu_parity,
    ),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppCmd {
    TogglePreset,
}
impl UiCmd for AppCmd {}

#[derive(Clone)]
struct AppModel {
    job: AsyncAction,
    feed_trig: Trigger,
    progress: Signal<i32>,
    checked: Signal<bool>,
    radio: Signal<u32>,
    slider: Signal<i32>,
    scroll_v: Signal<i32>,
    scroll_h: Signal<i32>,
    input: Signal<String>,
    doc: TextDoc,
    stream: StreamSignal,
    label: Signal<String>,
}

impl AppModel {
    fn create() -> Self {
        let doc = TextDoc::from_text("row1\nrow2\nrow3");
        doc.set_color_spans(vec![
            TextColorSpan::new(0, 4, ColorBgra8::from_rgb(80, 180, 255)),
            TextColorSpan::new(5, 9, ColorBgra8::from_rgb(80, 220, 120)),
            TextColorSpan::new(10, 14, ColorBgra8::from_rgb(255, 110, 90)),
        ]);
        Self {
            job: AsyncAction::new(),
            feed_trig: Trigger::new(),
            progress: Signal::new(0),
            checked: Signal::new(false),
            radio: Signal::new(1),
            slider: Signal::new(20),
            scroll_v: Signal::new(0),
            scroll_h: Signal::new(0),
            input: Signal::new(String::from("hello")),
            doc,
            stream: StreamSignal::new(),
            label: Signal::new(String::from("ready")),
        }
    }
}

struct PtsRecorder {
    pts: Arc<Mutex<Vec<u64>>>,
}

impl FrameCaptureTap for PtsRecorder {
    fn on_frame_presented(&mut self, info: &FrameCaptureInfo, _px: Option<&[u8]>) {
        self.pts.lock().push(info.pts_micros);
    }
}

fn draw_all_11_controls(m: &AppModel, font_slot: FontSlotId, ui: &mut Ui<AppCmd>) {
    Panel::new().padding(8).size(SizeSpec::FILL).show(ui, |ui| {
        Label::new("DOTRS-GUI v0.4.0").show(ui);
        Label::new(&m.label).font(font_slot).ppem(16).show(ui);
        ui.dock_top(28, |ui| {
            ui.row(6, |ui| {
                Button::new("RunJob", &m.job)
                    .size(SizeSpec::fixed(88, 26))
                    .show(ui);
                Button::new("Preset", AppCmd::TogglePreset)
                    .size(SizeSpec::fixed(88, 26))
                    .show(ui);
                Button::new("Feed", &m.feed_trig)
                    .size(SizeSpec::fixed(72, 26))
                    .show(ui);
            });
        });
        ui.dock_top(24, |ui| {
            ui.row(8, |ui| {
                CheckBox::new("Enable", &m.checked).show(ui);
                RadioButton::new("A", &m.radio, 1).show(ui);
                RadioButton::new("B", &m.radio, 2).show(ui);
            });
        });
        Slider::new(&m.slider, 0..=100)
            .step(5)
            .show_value(true)
            .size(SizeSpec::fixed(240, 24))
            .show(ui);
        ProgressBar::new(&m.progress, 0..=100)
            .show_percentage(true)
            .size(SizeSpec::fixed(240, 20))
            .show(ui);
        ui.dock_top(96, |ui| {
            ui.row(6, |ui| {
                ScrollBar::vertical(&m.scroll_v, 300, 100)
                    .size(SizeSpec::fixed(14, 80))
                    .show(ui);
                StreamView::new(&m.stream)
                    .scale_mode(StreamScaleMode::IntegerScale)
                    .size(SizeSpec::fixed(128, 96))
                    .show(ui);
            });
        });
        ScrollBar::horizontal(&m.scroll_h, 300, 100)
            .size(SizeSpec::fixed(200, 14))
            .show(ui);
        TextBox::new(&m.input)
            .size(SizeSpec::fixed(220, 28))
            .show(ui);
        TextArea::new(&m.doc)
            .size(SizeSpec::fixed(240, 88))
            .show(ui);
    });
}

fn build_checker_32() -> Vec<u8> {
    let c0 = ColorBgra8::from_rgb(20, 80, 220).to_bytes();
    let c1 = ColorBgra8::from_rgb(230, 190, 40).to_bytes();
    let mut out = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32u32 {
        for x in 0..32u32 {
            let px = if ((x / 4) + (y / 4)) % 2 == 0 { c0 } else { c1 };
            out.extend_from_slice(&px);
        }
    }
    out
}

fn w04_app_three_style_async_all_11_widgets() -> TestResult {
    let model = AppModel::create();
    let pts_log = Arc::new(Mutex::new(Vec::new()));
    let tap = PtsRecorder {
        pts: Arc::clone(&pts_log),
    };
    let mut session = App::new("v04-all", 400, 420, model)
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .with_capture_tap(Box::new(tap))
        .bind_async(
            |m| &m.job,
            |m| async move {
                m.progress.set(50);
                yield_now_async().await;
                m.progress.set(100);
                m.doc.set_text("job-done");
                m.label.set(String::from("done"));
                Ok(())
            },
        )
        .on_cmd_async(|m, cmd| async move {
            match cmd {
                AppCmd::TogglePreset => {
                    m.checked.set(true);
                    m.radio.set(2);
                    m.slider.set(75);
                }
            }
            Ok(())
        })
        .spawn_async(|m| async move {
            m.feed_trig.wait_async().await;
            let _ = m.stream.submit_bgra8(32, 32, &build_checker_32());
            Ok(())
        })
        .try_into_headless_session(|m, ui| {
            ui.shortcut(KeyMod::CTRL, KeyCode::P, AppCmd::TogglePreset);
            draw_all_11_controls(m, FontSlotId::TIER0, ui);
        })
        .map_err(|_| "AppSession 作成失敗")?;

    ensure(
        session.try_tick(1_000).map_err(|_| "tick1")?,
        "初回描画期待",
    )?;
    ensure(
        !session.try_tick(2_000).map_err(|_| "idle")?,
        "アイドル時は Ok(false) 期待",
    )?;

    // スタイル 1: bind_async (AsyncAction)
    let _ = session.model().job.trigger();
    ensure(
        session.try_tick(3_000).map_err(|_| "job tick1")?,
        "job 起床描画期待",
    )?;
    let _ = session.try_tick(4_000).map_err(|_| "job tick2")?;
    ensure_eq(
        session.model().progress.get(),
        100,
        "bind_async 完了 progress 100 期待",
    )?;
    ensure_eq(
        session.model().doc.text().as_str(),
        "job-done",
        "bind_async TextDoc 更新不一致",
    )?;

    // スタイル 2: on_cmd_async (ショートカット Ctrl+P)
    let win = session.main_window();
    let _ = session.try_inject_event(PalEvent::KeyDown {
        window: win,
        key: KeyCode::P,
        modifiers: KeyMod::CTRL,
        repeat: false,
    });
    let _ = session.try_tick(5_000).map_err(|_| "cmd tick1")?;
    let _ = session.try_tick(6_000).map_err(|_| "cmd tick2")?;
    ensure(
        session.model().checked.get(),
        "on_cmd_async CheckBox 更新不一致",
    )?;
    ensure_eq(
        session.model().radio.get(),
        2,
        "on_cmd_async RadioButton 更新不一致",
    )?;
    ensure_eq(
        session.model().slider.get(),
        75,
        "on_cmd_async Slider 更新不一致",
    )?;

    // スタイル 3: spawn_async (Trigger 起床で StreamSignal 供給)
    session.model().feed_trig.fire();
    let _ = session.try_tick(7_000).map_err(|_| "spawn tick1")?;
    let _ = session.try_tick(8_000).map_err(|_| "spawn tick2")?;
    ensure_eq(
        session.model().stream.dimensions_px(),
        (32, 32),
        "spawn_async Stream 供給不一致",
    )?;

    // 再びアイドル時は Ok(false)
    ensure(
        !session.try_tick(20_000).map_err(|_| "re-idle")?,
        "再アイドル時は Ok(false) 期待",
    )?;

    let pts = pts_log.lock();
    ensure(pts.len() >= 3, "FrameCaptureTap 記録不足")?;
    for pair in pts.windows(2) {
        if let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) {
            ensure(
                a < b,
                "FrameCaptureTap pts_micros が厳密単調増加ではありません",
            )?;
        }
    }
    Ok(())
}

fn w04_all_11_widgets_theme_dark_light_switch() -> TestResult {
    let model = AppModel::create();
    let _ = model.stream.submit_bgra8(32, 32, &build_checker_32());
    let mut session = App::new("v04-theme", 320, 420, model)
        .with_theme(Theme::dark())
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .with_frame_readback(true)
        .try_into_session_with_pal(
            dotrs_gui_pal::GuiPal::create_headless(DPI_SCALE_100_Q8_8),
            WindowVisibility::Hidden,
            |m, ui| draw_all_11_controls(m, FontSlotId::TIER0, ui),
        )
        .map_err(|_| "theme session 失敗")?;

    let _ = session.try_tick(1_000).map_err(|_| "dark tick")?;
    let dark_px = session
        .try_read_headless_pixels()
        .map_err(|_| "dark read")?
        .to_vec();
    session.set_theme(Theme::light());
    ensure(
        session.try_tick(2_000).map_err(|_| "light tick")?,
        "テーマ切替で再描画期待",
    )?;
    let light_px = session
        .try_read_headless_pixels()
        .map_err(|_| "light read")?;
    ensure(
        crate::max_buffer_diff(&dark_px, light_px)? > 0,
        "Dark/Light 切替で画素差がありません",
    )
}

#[cfg(feature = "gpu")]
fn build_parity_dfnt() -> Result<Vec<u8>, &'static str> {
    let mini_dglyph = concat!(
        "DGLYPH 1\n",
        "UNITS_PER_EM 1024\n",
        "GLYPH U+0041\n",
        "WIDTH 2\n",
        "FIT stretch_full_cell\n",
        "BITMAP 8 8\n",
        "..####..\n",
        ".##..##.\n",
        "##....##\n",
        "########\n",
        "##....##\n",
        "##....##\n",
        "##....##\n",
        "........\n",
        "END_BITMAP\n",
        "CONTOUR\n",
        "M 128 64\n",
        "L 896 64\n",
        "L 896 768\n",
        "L 128 768\n",
        "Z\n",
        "END_CONTOUR\n",
        "END_GLYPH\n",
    );
    let mini_toml = concat!(
        "[pack]\n",
        "name = \"V04ParityDfnt\"\n",
        "version = \"0.4.0\"\n",
        "license = \"public_domain\"\n",
        "width_profile = \"ms_gothic_strict\"\n",
        "compress_zstd = false\n",
        "[metrics]\n",
        "units_per_em = 1024\n",
        "half_advance_units = 512\n",
        "ascender_units = 832\n",
        "descender_units = -192\n",
        "line_gap_units = 0\n",
        "[[strikes]]\n",
        "ppem_y = 16\n",
        "half_cell_w = 8\n",
        "line_height_px = 16\n",
        "ascender_px = 13\n",
        "descender_px = -3\n",
        "pixel_format = \"alpha_8bpp\"\n",
        "rasterize_vectors = false\n",
        "[[layers]]\n",
        "kind = \"tier0_builtin\"\n",
        "only_notdef = true\n",
        "[[layers]]\n",
        "kind = \"dglyph\"\n",
        "path = \"a.dglyph\"\n",
    );
    let mut resolver = MemorySourceResolver::new();
    resolver.insert_text("a.dglyph", mini_dglyph);
    let compiled = compile_pack_from_toml(mini_toml, &resolver, CompileOptions::default())
        .map_err(|_| "parity dfnt 合成失敗")?;
    let _ = DfntFont::try_load(&compiled.dfnt_bytes).map_err(|_| "parity dfnt 検証失敗")?;
    Ok(compiled.dfnt_bytes)
}

#[cfg(feature = "gpu")]
fn w04_all_11_widgets_cpu_vs_gpu_parity() -> TestResult {
    let model = AppModel::create();
    model.checked.set(true);
    model.radio.set(1);
    model.progress.set(60);
    model.slider.set(60);
    model.label.set(String::from("A"));
    model
        .stream
        .submit_bgra8(32, 32, &build_checker_32())
        .map_err(|_| "stream submit")?;

    let mut resources = ResourceStore::new();
    resources
        .try_register_dfnt(FontSlotId(1), build_parity_dfnt()?)
        .map_err(|_| "dfnt 登録失敗")?;

    let mut mem = UiMemory::new();
    let events = [
        PalEvent::MouseDown {
            window: dotrs_gui_pal::PalWindowId::from_parts(0, 1),
            button: MouseButton::Left,
            x_px: 20,
            y_px: 286,
            modifiers: KeyMod::ALT,
        },
        PalEvent::MouseMove {
            window: dotrs_gui_pal::PalWindowId::from_parts(0, 1),
            x_px: 44,
            y_px: 318,
            modifiers: KeyMod::ALT,
        },
        PalEvent::MouseUp {
            window: dotrs_gui_pal::PalWindowId::from_parts(0, 1),
            button: MouseButton::Left,
            x_px: 44,
            y_px: 318,
            modifiers: KeyMod::ALT,
        },
    ];
    let _ = Ui::<AppCmd>::try_run_frame_with_resources(
        &mut mem,
        512,
        512,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        1_000,
        Some(&resources),
        |ui| draw_all_11_controls(&model, FontSlotId(1), ui),
    )
    .map_err(|_| "parity warmup 失敗")?;

    let output = Ui::<AppCmd>::try_run_frame_with_resources(
        &mut mem,
        512,
        512,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &events,
        2_000,
        Some(&resources),
        |ui| draw_all_11_controls(&model, FontSlotId(1), ui),
    )
    .map_err(|_| "parity 512x512 失敗")?;
    try_sync_stream_bindings(&output.stream_bindings, &mut resources).map_err(|_| "sync 失敗")?;

    let mut cpu = CpuBackend::new();
    let _ = cpu
        .try_render(&output.display_list, &resources)
        .map_err(|_| "CPU 描画失敗")?;
    let mut gpu = GpuBackend::try_create(GpuBackendConfig::new()).map_err(|_| "GPU 初期化失敗")?;
    let mut gpu_fb = Vec::new();
    let _ = gpu
        .try_render_offscreen_bgra8(
            512,
            512,
            &output.display_list,
            &resources,
            Theme::dark().window_bg,
            &mut gpu_fb,
        )
        .map_err(|_| "GPU オフスクリーン描画失敗")?;

    let full_diff = crate::max_buffer_diff(cpu.framebuffer_bgra8(), &gpu_fb)?;
    ensure(
        full_diff <= 2,
        "全 11 コントロール 512x512 CPU⇄GPU 誤差が 2 LSB を超過",
    )?;
    // 画面右下余白（不透明 Panel 領域）は完全一致 0 LSB
    for y in 440..480u32 {
        for x in 400..460u32 {
            let p_cpu = crate::read_pixel_bgra8(cpu.framebuffer_bgra8(), 512 * 4, x, y)?;
            let p_gpu = crate::read_pixel_bgra8(&gpu_fb, 512 * 4, x, y)?;
            ensure_eq(p_cpu, p_gpu, "不透明 Panel 背景領域が完全一致しません")?;
        }
    }
    Ok(())
}
