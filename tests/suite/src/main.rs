#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![windows_subsystem = "console"]

extern crate alloc;

mod fallback_pal_tests;
#[cfg(feature = "gpu")]
mod gpu_render_tests;
#[cfg(feature = "gpu")]
mod pixel_parity_tests;
mod test_cpu;
mod test_dl;
mod test_pal;
mod text_area_tests;
mod text_editor_ime_clip_tests;
mod v03_app_async;
mod v03_control_layer;
mod v03_layout_render;
mod v03_reactive;
mod v050_capture_record_tests;
mod v050_compositor_tests;
mod v050_record_tests;
mod v050_remote_compositor_tests;
mod v100_all_tests;
mod v100_flagship_workspace_stress_tests;
#[cfg(feature = "gpu")]
mod v100_gpu_gc_and_vram_audit_tests;
mod v100_lifecycle_and_resource_leak_tests;
mod v100_performance_benchmark_tests;
mod v100_pipeline_and_backend_parity_tests;
mod v110_capture_and_gpu_export_tests;
mod v110_insets_dock_and_ime_tests;
mod v110_multiwin_tab_dnd_tests;
mod v110_window_and_frame_tests;
mod widgets_app_parity_tests;
mod widgets_bars_tooltip_parity_tests;
mod widgets_basic_tests;
mod widgets_menu_popup_tests;
mod widgets_range_stream_tests;
mod widgets_v042_controls_tests;
mod widgets_v042_parity_tests;
mod widgets_v043_mdi_dock_tests;
mod widgets_v043_tab_split_float_tests;
mod widgets_v043_toolwin_parity_tests;
mod widgets_v044_grid_parity_tests;
mod widgets_v044_list_tree_tests;
mod widgets_v045_dialog_color_tests;
mod widgets_v045_prop_canvas_parity_tests;

use alloc::format;
use dotrs::System::Console;
use dotrs_gui::ColorBgra8;

pub type TestResult = Result<(), &'static str>;
pub type TestCase = (&'static str, fn() -> TestResult);

/// 条件が真であることを確認する Panic-Free 検査ヘルパーです。
pub fn ensure(cond: bool, msg: &'static str) -> TestResult {
    if cond { Ok(()) } else { Err(msg) }
}

/// 2 値が等しいことを確認する Panic-Free 検査ヘルパーです。
pub fn ensure_eq<T: PartialEq>(left: T, right: T, msg: &'static str) -> TestResult {
    if left == right { Ok(()) } else { Err(msg) }
}

/// BGRA8 フレームバッファから指定座標のピクセルを境界検査付きで読み取ります。
pub fn read_pixel_bgra8(
    fb: &[u8],
    stride_bytes: u32,
    x: u32,
    y: u32,
) -> Result<ColorBgra8, &'static str> {
    let row_off = (y as usize)
        .checked_mul(stride_bytes as usize)
        .ok_or("行オフセット計算が桁あふれしました")?;
    let x_off = (x as usize)
        .checked_mul(4)
        .ok_or("列オフセット計算が桁あふれしました")?;
    let start = row_off
        .checked_add(x_off)
        .ok_or("ピクセル開始位置が桁あふれしました")?;
    let end = start
        .checked_add(4)
        .ok_or("ピクセル終端位置が桁あふれしました")?;
    let slice = fb
        .get(start..end)
        .ok_or("ピクセル読み取り座標がフレームバッファ範囲外です")?;
    match slice {
        &[b, g, r, a] => Ok(ColorBgra8::from_premul(b, g, r, a)),
        _ => Err("ピクセルバイト長が 4 ではありません"),
    }
}

/// 2 ピクセル間の B, G, R, A 各チャネル絶対差の最大値を返します。
pub fn max_channel_diff(a: ColorBgra8, b: ColorBgra8) -> u8 {
    a.b.abs_diff(b.b)
        .max(a.g.abs_diff(b.g))
        .max(a.r.abs_diff(b.r))
        .max(a.a.abs_diff(b.a))
}

/// 同一長の 2 BGRA8 バッファ間で全チャネル絶対差の最大値を計算します。
pub fn max_buffer_diff(a: &[u8], b: &[u8]) -> Result<u8, &'static str> {
    if a.len() != b.len() {
        return Err("比較バッファ長が一致しません");
    }
    let mut max_diff = 0u8;
    for (&xa, &xb) in a.iter().zip(b.iter()) {
        let d = xa.abs_diff(xb);
        if d > max_diff {
            max_diff = d;
        }
    }
    Ok(max_diff)
}

fn run_group(cases: &[TestCase], passed: &mut usize, total: &mut usize) {
    for &(name, func) in cases {
        *total = total.saturating_add(1);
        match func() {
            Ok(()) => {
                *passed = passed.saturating_add(1);
                Console::write_line(&format!("[PASS] {name}"));
            }
            Err(reason) => {
                Console::write_line(&format!("[FAIL] {name}: {reason}"));
            }
        }
    }
}

fn suite_main() -> i32 {
    let mut passed = 0usize;
    let mut total = 0usize;

    run_group(test_dl::CASES, &mut passed, &mut total);
    run_group(test_cpu::CASES, &mut passed, &mut total);
    run_group(test_pal::CASES, &mut passed, &mut total);
    #[cfg(feature = "gpu")]
    {
        run_group(gpu_render_tests::CASES, &mut passed, &mut total);
        run_group(pixel_parity_tests::CASES, &mut passed, &mut total);
    }
    run_group(fallback_pal_tests::CASES, &mut passed, &mut total);
    run_group(v03_reactive::CASES, &mut passed, &mut total);
    run_group(v03_app_async::CASES, &mut passed, &mut total);
    run_group(v03_control_layer::CASES, &mut passed, &mut total);
    run_group(v03_layout_render::CASES, &mut passed, &mut total);
    run_group(widgets_basic_tests::CASES, &mut passed, &mut total);
    run_group(widgets_range_stream_tests::CASES, &mut passed, &mut total);
    run_group(text_editor_ime_clip_tests::CASES, &mut passed, &mut total);
    run_group(text_area_tests::CASES, &mut passed, &mut total);
    run_group(widgets_app_parity_tests::CASES, &mut passed, &mut total);
    run_group(widgets_menu_popup_tests::CASES, &mut passed, &mut total);
    run_group(
        widgets_bars_tooltip_parity_tests::CASES,
        &mut passed,
        &mut total,
    );
    run_group(widgets_v042_controls_tests::CASES, &mut passed, &mut total);
    run_group(widgets_v042_parity_tests::CASES, &mut passed, &mut total);
    run_group(
        widgets_v043_tab_split_float_tests::CASES,
        &mut passed,
        &mut total,
    );
    run_group(widgets_v043_mdi_dock_tests::CASES, &mut passed, &mut total);
    run_group(
        widgets_v043_toolwin_parity_tests::CASES,
        &mut passed,
        &mut total,
    );
    run_group(widgets_v044_list_tree_tests::CASES, &mut passed, &mut total);
    run_group(
        widgets_v044_grid_parity_tests::CASES,
        &mut passed,
        &mut total,
    );
    run_group(
        widgets_v045_dialog_color_tests::CASES,
        &mut passed,
        &mut total,
    );
    run_group(
        widgets_v045_prop_canvas_parity_tests::CASES,
        &mut passed,
        &mut total,
    );
    run_group(v050_capture_record_tests::CASES, &mut passed, &mut total);
    run_group(v050_record_tests::CASES, &mut passed, &mut total);
    run_group(v050_remote_compositor_tests::CASES, &mut passed, &mut total);
    run_group(v050_compositor_tests::CASES, &mut passed, &mut total);
    run_group(v100_all_tests::CASES, &mut passed, &mut total);
    run_group(v110_window_and_frame_tests::CASES, &mut passed, &mut total);
    run_group(v110_multiwin_tab_dnd_tests::CASES, &mut passed, &mut total);
    run_group(
        v110_insets_dock_and_ime_tests::CASES,
        &mut passed,
        &mut total,
    );
    run_group(
        v110_capture_and_gpu_export_tests::CASES,
        &mut passed,
        &mut total,
    );

    Console::write_line(&format!("[SUITE] {passed}/{total} passed"));
    if passed == total && total >= 32 { 0 } else { 1 }
}

dotrs::entry!(suite_main);
