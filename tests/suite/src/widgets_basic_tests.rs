//! `v0.4.0` 基本・数値・範囲・映像 9 標準コントロールの動作・境界安全性テスト群です。

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cell::Cell;
use core::sync::atomic::{AtomicBool, Ordering};

use dotrs_font::DfntFont;
use dotrs_fontc::{CompileOptions, MemorySourceResolver, compile_pack_from_toml};
use dotrs_gui::{
    App, AsyncAction, AsyncExecutionPolicy, Button, CheckBox, ColorBgra8, ControlId,
    DecodedCommand, FontSlotId, Label, LayerId, Panel, RadioButton, RectPx, ResourceStore, Sense,
    Signal, SizeSpec, Theme, Trigger, Ui, UiCmd, UiMemory, yield_now_async,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId};

use crate::{TestCase, TestResult, ensure, ensure_eq};

pub const CASES: &[TestCase] = &[
    (
        "w04_panel_bg_order_padding_and_occlusion",
        w04_panel_bg_order_padding_and_occlusion,
    ),
    (
        "w04_label_static_signal_dfnt_and_fallback",
        w04_label_static_signal_dfnt_and_fallback,
    ),
    (
        "w04_button_actions_and_async_double_press_guard",
        w04_button_actions_and_async_double_press_guard,
    ),
    (
        "w04_checkbox_toggle_disabled_and_keyboard",
        w04_checkbox_toggle_disabled_and_keyboard,
    ),
    (
        "w04_radio_button_shared_signal_no_id_collision",
        w04_radio_button_shared_signal_no_id_collision,
    ),
];

const WIN: PalWindowId = PalWindowId::from_parts(0, 1);

fn mv(w: PalWindowId, x: i32, y: i32) -> PalEvent {
    PalEvent::MouseMove {
        window: w,
        x_px: x,
        y_px: y,
        modifiers: KeyMod::NONE,
    }
}
fn md(w: PalWindowId, x: i32, y: i32) -> PalEvent {
    PalEvent::MouseDown {
        window: w,
        button: MouseButton::Left,
        x_px: x,
        y_px: y,
        modifiers: KeyMod::NONE,
    }
}
fn mu(w: PalWindowId, x: i32, y: i32) -> PalEvent {
    PalEvent::MouseUp {
        window: w,
        button: MouseButton::Left,
        x_px: x,
        y_px: y,
        modifiers: KeyMod::NONE,
    }
}
fn click_ev(x: i32, y: i32) -> [PalEvent; 3] {
    [mv(WIN, x, y), md(WIN, x, y), mu(WIN, x, y)]
}
fn key_ev(key: KeyCode) -> PalEvent {
    PalEvent::KeyDown {
        window: WIN,
        key,
        modifiers: KeyMod::NONE,
        repeat: false,
    }
}

fn inject_click(
    s: &mut dotrs_gui::AppSession<impl Clone + Send + Sync + 'static, impl UiCmd>,
    x: i32,
    y: i32,
) -> TestResult {
    let w = s.main_window();
    for ev in [mv(w, x, y), md(w, x, y), mu(w, x, y)] {
        s.try_inject_event(ev).map_err(|_| "クリック注入失敗")?;
    }
    Ok(())
}

fn w04_panel_bg_order_padding_and_occlusion() -> TestResult {
    let bg = ColorBgra8::from_rgb(30, 60, 120);
    let child_c = ColorBgra8::from_rgb(220, 80, 40);
    let mut mem = UiMemory::new();
    let inner = Cell::new(RectPx::default());
    let out = Ui::<()>::try_run_frame(
        &mut mem,
        160,
        120,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        1,
        |ui| {
            let pr = Panel::new()
                .size(SizeSpec::fixed(100, 80))
                .fill(bg)
                .no_border()
                .corner_radius(0)
                .padding(8)
                .show(ui, |ui| {
                    ui.control("c", SizeSpec::fixed(20, 20), Sense::NONE, |ctx, p| {
                        p.fill_rect(ctx.rect(), child_c)
                    });
                });
            inner.set(pr.inner_rect_px);
        },
    )
    .map_err(|_| "Panel フレーム失敗")?;
    ensure_eq(
        inner.get(),
        RectPx::new(8, 8, 84, 64),
        "Panel padding 不一致",
    )?;
    let cmds = out.display_list.commands();
    let c0 = cmds
        .first()
        .ok_or("c0 欠落")?
        .try_decode()
        .map_err(|_| "c0 decode")?;
    let c1 = cmds
        .get(1)
        .ok_or("c1 欠落")?
        .try_decode()
        .map_err(|_| "c1 decode")?;
    ensure(
        matches!(c0, DecodedCommand::FillRect { fill, .. } if fill == bg),
        "背景先描画違反",
    )?;
    ensure(
        matches!(c1, DecodedCommand::FillRect { fill, .. } if fill == child_c),
        "子描画順序違反",
    )?;

    let mut mem_occ = UiMemory::new();
    let out_occ = Ui::<()>::try_run_frame(
        &mut mem_occ,
        160,
        120,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        1,
        |ui| {
            ui.control("b", SizeSpec::fixed(40, 30), Sense::NONE, |ctx, p| {
                p.fill_rect(ctx.rect(), child_c)
            });
            ui.with_layer_rect(LayerId::Popup, RectPx::new(0, 0, 100, 80), true, |ui| {
                Panel::new()
                    .size(SizeSpec::fixed(100, 80))
                    .fill(bg)
                    .no_border()
                    .corner_radius(0)
                    .show(ui, |_| {});
            });
        },
    )
    .map_err(|_| "遮蔽 Panel 失敗")?;
    ensure_eq(
        out_occ.display_list.commands().len(),
        1,
        "遮蔽カリング未動作",
    )
}

fn build_jp_dfnt_bytes() -> Result<(Vec<u8>, u32), &'static str> {
    let dg = "DGLYPH 1\nUNITS_PER_EM 1024\nGLYPH U+3042\nWIDTH 2\nFIT stretch_full_cell\nBITMAP 8 8\n########\n..##....\n..####..\n.##..##.\n##..###.\n##.##.##\n.###..##\n........\nEND_BITMAP\nCONTOUR\nM 64 64\nL 960 64\nL 960 896\nL 64 896\nZ\nEND_CONTOUR\nEND_GLYPH\n";
    let toml = "[pack]\nname = \"JpDfnt\"\nversion = \"0.4.0\"\nlicense = \"public_domain\"\nwidth_profile = \"ms_gothic_strict\"\ncompress_zstd = false\n[metrics]\nunits_per_em = 1024\nhalf_advance_units = 512\nascender_units = 832\ndescender_units = -192\nline_gap_units = 0\n[[strikes]]\nppem_y = 16\nhalf_cell_w = 8\nline_height_px = 16\nascender_px = 13\ndescender_px = -3\npixel_format = \"alpha_8bpp\"\nrasterize_vectors = false\n[[layers]]\nkind = \"tier0_builtin\"\nonly_notdef = true\n[[layers]]\nkind = \"dglyph\"\npath = \"a.dglyph\"\n";
    let mut res = MemorySourceResolver::new();
    res.insert_text("a.dglyph", dg);
    let comp = compile_pack_from_toml(toml, &res, CompileOptions::default())
        .map_err(|_| "dfnt 合成失敗")?;
    let dfnt = DfntFont::try_load(&comp.dfnt_bytes).map_err(|_| "dfnt load 失敗")?;
    let lk = dfnt.lookup_char('あ');
    ensure(lk.is_present, "U+3042 欠落")?;
    Ok((comp.dfnt_bytes, lk.glyph_id.0))
}

fn w04_label_static_signal_dfnt_and_fallback() -> TestResult {
    let (dfnt_bytes, jp_gid) = build_jp_dfnt_bytes()?;
    let mut store = ResourceStore::new();
    store
        .try_register_dfnt(FontSlotId(1), dfnt_bytes)
        .map_err(|_| "dfnt 登録失敗")?;
    let sig = Signal::new(String::from("A"));
    let mut mem = UiMemory::new();
    let run = |m: &mut UiMemory, slot: FontSlotId, ts: &Signal<String>| {
        Ui::<()>::try_run_frame_with_resources(
            m,
            160,
            80,
            DPI_SCALE_100_Q8_8,
            Theme::dark(),
            &[],
            1,
            Some(&store),
            |ui| {
                Label::new("OK").show(ui);
                Label::new(ts).font(slot).ppem(16).show(ui);
            },
        )
        .map_err(|_| "Label 失敗")
    };
    let o1 = run(&mut mem, FontSlotId::TIER0, &sig)?;
    let d1 = o1
        .display_list
        .commands()
        .get(1)
        .ok_or("d1")?
        .try_decode()
        .map_err(|_| "d1 dec")?;
    let g1 = match d1 {
        DecodedCommand::DrawGlyphRun {
            payload_offset,
            glyph_count,
            ..
        } => o1
            .display_list
            .try_glyph_run_slice(payload_offset, glyph_count)
            .map_err(|_| "g1")?,
        _ => return Err("DrawGlyphRun 期待"),
    };
    ensure_eq(
        g1.first().map(|g| g.glyph_id),
        Some(b'A' as u32),
        "初期 'A' 不一致",
    )?;

    sig.set(String::from("あ"));
    let o2 = run(&mut mem, FontSlotId(1), &sig)?;
    let d2 = o2
        .display_list
        .commands()
        .get(1)
        .ok_or("d2")?
        .try_decode()
        .map_err(|_| "d2 dec")?;
    let (slot2, g2) = match d2 {
        DecodedCommand::DrawGlyphRun {
            font_slot,
            payload_offset,
            glyph_count,
            ..
        } => (
            font_slot,
            o2.display_list
                .try_glyph_run_slice(payload_offset, glyph_count)
                .map_err(|_| "g2")?,
        ),
        _ => return Err("dfnt DrawGlyphRun 期待"),
    };
    ensure_eq(slot2, 1, "dfnt スロット 1 期待")?;
    ensure_eq(
        g2.first().map(|g| g.glyph_id),
        Some(jp_gid),
        "dfnt GlyphId 不一致",
    )?;

    sig.set(String::from("Z"));
    let o3 = run(&mut mem, FontSlotId(99), &sig)?;
    let d3 = o3
        .display_list
        .commands()
        .get(1)
        .ok_or("d3")?
        .try_decode()
        .map_err(|_| "d3 dec")?;
    ensure(
        matches!(d3, DecodedCommand::DrawGlyphRun { font_slot: 0, .. }),
        "TIER0 フォールバック期待",
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BtnCmd {
    Fire,
}
impl UiCmd for BtnCmd {}

#[derive(Clone)]
struct BtnModel {
    act: AsyncAction,
    hits: Signal<u32>,
    saw_disabled: Arc<AtomicBool>,
}

fn w04_button_actions_and_async_double_press_guard() -> TestResult {
    let trig = Trigger::new();
    let mut mem = UiMemory::new();
    let step = |m: &mut UiMemory, ev: &[PalEvent], t: u64| {
        Ui::<BtnCmd>::try_run_frame(
            m,
            200,
            120,
            DPI_SCALE_100_Q8_8,
            Theme::dark(),
            ev,
            t,
            |ui| {
                Button::new("C", BtnCmd::Fire)
                    .size(SizeSpec::fixed(80, 28))
                    .show(ui);
                Button::new("T", &trig)
                    .size(SizeSpec::fixed(80, 28))
                    .show(ui);
            },
        )
        .map_err(|_| "Button 失敗")
    };
    let _ = step(&mut mem, &[], 1)?;
    ensure_eq(
        step(&mut mem, &click_ev(20, 12), 2)?.emitted_cmds.len(),
        1,
        "Cmd クリック",
    )?;
    ensure_eq(
        step(&mut mem, &[key_ev(KeyCode::Space)], 3)?
            .emitted_cmds
            .len(),
        1,
        "Cmd Space",
    )?;
    ensure_eq(
        step(&mut mem, &[key_ev(KeyCode::Enter)], 4)?
            .emitted_cmds
            .len(),
        1,
        "Cmd Enter",
    )?;
    let _ = step(&mut mem, &click_ev(20, 40), 5)?;
    let before = trig.fire_count();
    let _ = step(&mut mem, &[key_ev(KeyCode::Space)], 6)?;
    ensure_eq(trig.fire_count(), before.saturating_add(1), "Trigger Space")?;

    let model = BtnModel {
        act: AsyncAction::new(),
        hits: Signal::new(0),
        saw_disabled: Arc::new(AtomicBool::new(false)),
    };
    let mut s = App::<_, ()>::new("btn", 160, 80, model)
        .with_execution_policy(AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .bind_async(
            |m| &m.act,
            |m| async move {
                m.hits.update(|v| *v = v.saturating_add(1));
                yield_now_async().await;
                Ok(())
            },
        )
        .try_into_headless_session(|m, ui| {
            if Button::new("Run", &m.act)
                .size(SizeSpec::fixed(100, 30))
                .show(ui)
                .disabled
            {
                m.saw_disabled.store(true, Ordering::Release);
            }
        })
        .map_err(|_| "Button Async セッション失敗")?;
    let _ = s.try_tick(1_000).map_err(|_| "t1")?;
    inject_click(&mut s, 20, 15)?;
    let _ = s.try_tick(2_000).map_err(|_| "t2")?;
    ensure_eq(s.model().hits.get(), 1, "初回 1 回期待")?;
    ensure(s.model().act.is_running(), "is_running=true 期待")?;

    inject_click(&mut s, 20, 15)?;
    inject_click(&mut s, 20, 15)?;
    let win = s.main_window();
    for k in [KeyCode::Space, KeyCode::Enter] {
        let _ = s.try_inject_event(PalEvent::KeyDown {
            window: win,
            key: k,
            modifiers: KeyMod::NONE,
            repeat: false,
        });
    }
    let _ = s.try_tick(3_000).map_err(|_| "t3")?;
    ensure(
        s.model().saw_disabled.load(Ordering::Acquire),
        "実行中 disable 期待",
    )?;
    ensure_eq(s.model().hits.get(), 1, "二重発火検出")?;
    let _ = s.try_tick(4_000).map_err(|_| "t4")?;
    ensure(!s.model().act.is_running(), "完了後 is_running=false 期待")?;
    inject_click(&mut s, 20, 15)?;
    let _ = s.try_tick(5_000).map_err(|_| "t5")?;
    ensure_eq(s.model().hits.get(), 2, "再有効化後クリック失敗")
}

fn w04_checkbox_toggle_disabled_and_keyboard() -> TestResult {
    let checked = Signal::new(false);
    let mut mem = UiMemory::new();
    let step = |m: &mut UiMemory, en: bool, ev: &[PalEvent], t: u64| {
        Ui::<()>::try_run_frame(m, 160, 80, DPI_SCALE_100_Q8_8, Theme::dark(), ev, t, |ui| {
            CheckBox::new("Opt", &checked)
                .enabled(en)
                .size(SizeSpec::fixed(100, 24))
                .show(ui);
        })
        .map_err(|_| "CheckBox 失敗")
    };
    let _ = step(&mut mem, true, &[], 1)?;
    let _ = step(&mut mem, true, &click_ev(10, 10), 2)?;
    ensure(checked.get(), "クリック true 期待")?;
    let _ = step(&mut mem, true, &[key_ev(KeyCode::Space)], 3)?;
    ensure(!checked.get(), "Space false 期待")?;
    let _ = step(&mut mem, false, &click_ev(10, 10), 4)?;
    let _ = step(&mut mem, false, &[key_ev(KeyCode::Space)], 5)?;
    ensure(!checked.get(), "disabled 中は不変期待")
}

fn w04_radio_button_shared_signal_no_id_collision() -> TestResult {
    let choice = Signal::new(1u32);
    let mut mem = UiMemory::new();
    let step = |m: &mut UiMemory, ev: &[PalEvent], t: u64| {
        let ids = Cell::new([ControlId(0); 3]);
        let _ = Ui::<()>::try_run_frame(
            m,
            160,
            120,
            DPI_SCALE_100_Q8_8,
            Theme::dark(),
            ev,
            t,
            |ui| {
                let r1 = RadioButton::new("One", &choice, 1)
                    .size(SizeSpec::fixed(100, 24))
                    .show(ui);
                let r2 = RadioButton::new("Two", &choice, 2)
                    .size(SizeSpec::fixed(100, 24))
                    .show(ui);
                let r3 = RadioButton::new("Three", &choice, 3)
                    .size(SizeSpec::fixed(100, 24))
                    .show(ui);
                ids.set([r1.id, r2.id, r3.id]);
            },
        )
        .map_err(|_| "RadioButton 失敗")?;
        Ok::<_, &'static str>(ids.get())
    };
    let [id1, id2, id3] = step(&mut mem, &[], 1)?;
    ensure(
        id1 != id2 && id2 != id3 && id1 != id3,
        "RadioButton ID 衝突",
    )?;
    let _ = step(&mut mem, &click_ev(10, 36), 2)?;
    ensure_eq(choice.get(), 2, "2 番目不一致")?;
    let _ = step(&mut mem, &click_ev(10, 60), 3)?;
    ensure_eq(choice.get(), 3, "3 番目不一致")?;
    let _ = step(&mut mem, &click_ev(10, 12), 4)?;
    ensure_eq(choice.get(), 1, "1 番目不一致")
}
