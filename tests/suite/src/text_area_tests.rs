//! `v0.4.0` `TextArea` 禁則折り返し・可視行カリング・矩形選択・多色スパン検証群です。

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::Cell;

use dotrs_font::WrapMode;
use dotrs_gui::{
    ColorBgra8, CpuBackend, DecodedCommand, ResourceStore, Signal, SizeSpec, TextArea,
    TextColorSpan, TextDoc, TextSelectionMode, Theme, Ui, UiMemory,
};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId};

use crate::{TestCase, TestResult, ensure, ensure_eq, read_pixel_bgra8};

pub const CASES: &[TestCase] = &[
    (
        "w04_textarea_doc_signal_idle_and_kinsoku_wrap",
        w04_textarea_doc_signal_idle_and_kinsoku_wrap,
    ),
    (
        "w04_textarea_400_lines_culling_and_hit_test",
        w04_textarea_400_lines_culling_and_hit_test,
    ),
    (
        "w04_textarea_rect_selection_drag_keys_edit_undo",
        w04_textarea_rect_selection_drag_keys_edit_undo,
    ),
    (
        "w04_textarea_color_spans_dl_and_cpu_pixels",
        w04_textarea_color_spans_dl_and_cpu_pixels,
    ),
];

const WIN: PalWindowId = PalWindowId::from_parts(0, 1);
const ALT_SHIFT: KeyMod = KeyMod(KeyMod::ALT.0 | KeyMod::SHIFT.0);

fn md(w: PalWindowId, x: i32, y: i32, mods: KeyMod) -> PalEvent {
    PalEvent::MouseDown {
        window: w,
        button: MouseButton::Left,
        x_px: x,
        y_px: y,
        modifiers: mods,
    }
}
fn mu(w: PalWindowId, x: i32, y: i32, mods: KeyMod) -> PalEvent {
    PalEvent::MouseUp {
        window: w,
        button: MouseButton::Left,
        x_px: x,
        y_px: y,
        modifiers: mods,
    }
}
fn mv(w: PalWindowId, x: i32, y: i32, mods: KeyMod) -> PalEvent {
    PalEvent::MouseMove {
        window: w,
        x_px: x,
        y_px: y,
        modifiers: mods,
    }
}
fn click_ev(x: i32, y: i32) -> [PalEvent; 3] {
    [
        mv(WIN, x, y, KeyMod::NONE),
        md(WIN, x, y, KeyMod::NONE),
        mu(WIN, x, y, KeyMod::NONE),
    ]
}
fn kd(key: KeyCode, modifiers: KeyMod) -> PalEvent {
    PalEvent::KeyDown {
        window: WIN,
        key,
        modifiers,
        repeat: false,
    }
}
fn type_str(text: &str) -> Vec<PalEvent> {
    text.chars()
        .map(|ch| PalEvent::TextInput { window: WIN, ch })
        .collect()
}

fn w04_textarea_doc_signal_idle_and_kinsoku_wrap() -> TestResult {
    let doc = TextDoc::from_text("123456789。a\n123456789、b\n123456789）c\n123456789」d");
    let sig_doc = Signal::new(TextDoc::from_text("hello"));
    let mut mem = UiMemory::new();
    let mut sig_mem = UiMemory::new();

    let run_doc = |m: &mut UiMemory| {
        Ui::<()>::try_run_frame(
            m,
            120,
            180,
            DPI_SCALE_100_Q8_8,
            Theme::dark(),
            &[],
            1_000,
            |ui| {
                TextArea::new(&doc)
                    .wrap_mode(WrapMode::CellWithKinsoku)
                    .size(SizeSpec::fixed(88, 160))
                    .show(ui);
            },
        )
        .map_err(|_| "TextArea doc 失敗")
    };
    let _ = run_doc(&mut mem)?;
    let rev_before = doc.generation();
    let _ = run_doc(&mut mem)?;
    ensure_eq(
        doc.generation(),
        rev_before,
        "未編集フレームで revision が変化",
    )?;

    let _ = Ui::<()>::try_run_frame(
        &mut sig_mem,
        120,
        60,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        1_000,
        |ui| {
            TextArea::new(&sig_doc)
                .size(SizeSpec::fixed(100, 48))
                .show(ui);
        },
    )
    .map_err(|_| "TextArea Signal<TextDoc> 失敗")?;
    let srev = sig_doc.generation();
    let _ = Ui::<()>::try_run_frame(
        &mut sig_mem,
        120,
        60,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        2_000,
        |ui| {
            TextArea::new(&sig_doc)
                .size(SizeSpec::fixed(100, 48))
                .show(ui);
        },
    )
    .map_err(|_| "TextArea Signal idle 失敗")?;
    ensure_eq(
        sig_doc.generation(),
        srev,
        "Signal<TextDoc> 未編集で revision 変化",
    )?;

    let out_wrap = run_doc(&mut mem)?;
    let cmd = out_wrap
        .display_list
        .commands()
        .iter()
        .find_map(|c| match c.try_decode().ok()? {
            DecodedCommand::DrawGlyphRun {
                payload_offset,
                glyph_count,
                ..
            } => out_wrap
                .display_list
                .try_glyph_run_slice(payload_offset, glyph_count)
                .ok(),
            _ => None,
        })
        .ok_or("DrawGlyphRun 欠落")?;
    let min_x = cmd.iter().map(|g| g.x_px).min().unwrap_or(0);
    let bad_kinsoku = cmd.iter().any(|g| {
        let ch = g.glyph_id;
        let is_k = ch == ('。' as u32)
            || ch == ('、' as u32)
            || ch == ('）' as u32)
            || ch == ('」' as u32);
        is_k && g.x_px == min_x
    });
    ensure(!bad_kinsoku, "行頭禁則文字が行頭に単独配置されました")
}

fn w04_textarea_400_lines_culling_and_hit_test() -> TestResult {
    let mut big = String::new();
    for i in 0..420u32 {
        if i > 0 {
            big.push('\n');
        }
        big.push_str("line-content");
    }
    let big_doc = TextDoc::from_text(&big);
    let mut mem = UiMemory::new();
    let stats = Cell::new((0u32, 0usize));
    let _ = Ui::<()>::try_run_frame(
        &mut mem,
        260,
        150,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        1_000,
        |ui| {
            let r = TextArea::new(&big_doc)
                .size(SizeSpec::fixed(240, 136))
                .show(ui);
            stats.set((r.total_rows, r.emitted_glyph_count));
        },
    )
    .map_err(|_| "400 行 TextArea 失敗")?;
    let (total_rows, emitted) = stats.get();
    ensure(total_rows >= 400, "400 行以上の総行数期待")?;
    ensure(
        emitted > 0 && emitted < 200,
        "可視行カリングが効いていません",
    )?;

    let mix = TextDoc::from_text("あいう\nabcde");
    let mut mm = UiMemory::new();
    let hit = |m: &mut UiMemory, ev: &[PalEvent], t: u64| {
        let c = Cell::new(0usize);
        let _ =
            Ui::<()>::try_run_frame(m, 200, 80, DPI_SCALE_100_Q8_8, Theme::dark(), ev, t, |ui| {
                let r = TextArea::new(&mix).size(SizeSpec::fixed(160, 64)).show(ui);
                c.set(r.caret_byte);
            })
            .map_err(|_| "hit TextArea 失敗")?;
        Ok::<_, &'static str>(c.get())
    };
    let _ = hit(&mut mm, &[], 1_000)?;
    ensure_eq(
        hit(&mut mm, &click_ev(6, 8), 2_000)?,
        0,
        "全角左半分は文字先頭期待",
    )?;
    ensure_eq(
        hit(&mut mm, &click_ev(18, 8), 3_000)?,
        "あ".len(),
        "全角右半分は文字直後期待",
    )?;
    let after_down = hit(&mut mm, &[kd(KeyCode::Down, KeyMod::NONE)], 4_000)?;
    ensure(
        mix.text().is_char_boundary(after_down) && after_down > "あいう\n".len(),
        "Down ヒット境界不正",
    )
}

fn w04_textarea_rect_selection_drag_keys_edit_undo() -> TestResult {
    let initial = "abcd\nef\nあいう\n1234";
    let doc = TextDoc::from_text(initial);
    let mut mem = UiMemory::new();
    let step = |m: &mut UiMemory, ev: &[PalEvent], t: u64| {
        let mode = Cell::new(TextSelectionMode::Stream);
        let _ = Ui::<()>::try_run_frame(
            m,
            200,
            120,
            DPI_SCALE_100_Q8_8,
            Theme::dark(),
            ev,
            t,
            |ui| {
                let r = TextArea::new(&doc).size(SizeSpec::fixed(160, 96)).show(ui);
                mode.set(r.selection_mode);
            },
        )
        .map_err(|_| "rect TextArea 失敗")?;
        Ok::<_, &'static str>(mode.get())
    };
    let _ = step(&mut mem, &[], 1_000)?;
    let _ = step(&mut mem, &[md(WIN, 12, 8, KeyMod::ALT)], 2_000)?;
    let drag_mode = step(&mut mem, &[mv(WIN, 28, 56, KeyMod::ALT)], 3_000)?;
    ensure(
        matches!(drag_mode, TextSelectionMode::RectangularBlock { .. }),
        "Alt ドラッグ矩形モード不一致",
    )?;
    let _ = step(&mut mem, &[mu(WIN, 28, 56, KeyMod::ALT)], 4_000)?;

    let _ = step(&mut mem, &[kd(KeyCode::C, KeyMod::CTRL)], 5_000)?;
    let copied = mem.clipboard_text().ok_or("矩形 Ctrl+C クリップボード空")?;
    ensure(
        copied.contains('\n'),
        "矩形コピー結果に改行区切りがありません",
    )?;

    let _ = step(&mut mem, &type_str("Z"), 6_000)?;
    let after_ins = doc.text();
    ensure(
        after_ins.contains('Z') && after_ins != initial,
        "矩形一括挿入未反映",
    )?;
    let _ = step(&mut mem, &[kd(KeyCode::Z, KeyMod::CTRL)], 7_000)?;
    ensure_eq(
        doc.text().as_str(),
        initial,
        "矩形挿入の 1 ステップ Undo 復元不一致",
    )?;
    let _ = step(&mut mem, &[kd(KeyCode::Y, KeyMod::CTRL)], 8_000)?;
    ensure_eq(
        doc.text().as_str(),
        after_ins.as_str(),
        "矩形挿入の 1 ステップ Redo 不一致",
    )?;

    doc.set_text(initial);
    let _ = step(&mut mem, &click_ev(12, 8), 9_000)?;
    let km = step(
        &mut mem,
        &[kd(KeyCode::Down, ALT_SHIFT), kd(KeyCode::Right, ALT_SHIFT)],
        10_000,
    )?;
    ensure(
        matches!(km, TextSelectionMode::RectangularBlock { .. }),
        "Alt+Shift+矢印矩形モード不一致",
    )?;
    let _ = step(&mut mem, &[kd(KeyCode::Delete, KeyMod::NONE)], 11_000)?;
    ensure(doc.text() != initial, "矩形削除で文書が変化していません")?;
    let _ = step(&mut mem, &[kd(KeyCode::Z, KeyMod::CTRL)], 12_000)?;
    ensure_eq(
        doc.text().as_str(),
        initial,
        "矩形削除の 1 ステップ Undo 復元不一致",
    )
}

fn w04_textarea_color_spans_dl_and_cpu_pixels() -> TestResult {
    let c_blue = ColorBgra8::from_rgb(0, 120, 255);
    let c_green = ColorBgra8::from_rgb(40, 220, 80);
    let c_red = ColorBgra8::from_rgb(255, 60, 60);
    let spans = vec![
        TextColorSpan::new(0, 2, c_blue),
        TextColorSpan::new(3, 7, c_green),
        TextColorSpan::new(8, 10, c_red),
    ];
    let doc = TextDoc::from_text("fn \"ok\" 42");
    doc.set_color_spans(spans);

    let mut mem = UiMemory::new();
    let out = Ui::<()>::try_run_frame(
        &mut mem,
        160,
        48,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        1_000,
        |ui| {
            TextArea::new(&doc).size(SizeSpec::fixed(140, 32)).show(ui);
        },
    )
    .map_err(|_| "color spans TextArea 失敗")?;

    let glyphs = out
        .display_list
        .commands()
        .iter()
        .find_map(|c| match c.try_decode().ok()? {
            DecodedCommand::DrawGlyphRun {
                payload_offset,
                glyph_count,
                ..
            } => out
                .display_list
                .try_glyph_run_slice(payload_offset, glyph_count)
                .ok(),
            _ => None,
        })
        .ok_or("color spans DrawGlyphRun 欠落")?;
    ensure(
        glyphs.iter().any(|g| g.fg_bgra8 == c_blue.to_bytes()),
        "青スパン未反映",
    )?;
    ensure(
        glyphs.iter().any(|g| g.fg_bgra8 == c_green.to_bytes()),
        "緑スパン未反映",
    )?;
    ensure(
        glyphs.iter().any(|g| g.fg_bgra8 == c_red.to_bytes()),
        "赤スパン未反映",
    )?;

    let mut cpu = CpuBackend::new();
    let _ = cpu
        .try_render(&out.display_list, &ResourceStore::new())
        .map_err(|_| "CPU 描画失敗")?;
    let fb = cpu.framebuffer_bgra8();
    let (mut found_b, mut found_g, mut found_r) = (false, false, false);
    for y in 0..48u32 {
        for x in 0..160u32 {
            let p = read_pixel_bgra8(fb, 160 * 4, x, y)?;
            found_b |= p == c_blue;
            found_g |= p == c_green;
            found_r |= p == c_red;
        }
    }
    ensure(
        found_b && found_g && found_r,
        "CpuBackend 出力に 3 色スパン画素が欠落",
    )
}
