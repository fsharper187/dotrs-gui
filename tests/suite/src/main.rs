#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![windows_subsystem = "console"]

extern crate alloc;

mod test_cpu;
mod test_dl;
mod test_pal;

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

    Console::write_line(&format!("[SUITE] {passed}/{total} passed"));
    if passed == total && total >= 32 { 0 } else { 1 }
}

dotrs::entry!(suite_main);
