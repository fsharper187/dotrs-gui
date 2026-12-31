use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use dotrs::System::Console;
use dotrs::System::IO::PathBuf;

use crate::audit_text::contains_ascii_ci;
use crate::proc_util::{shell_quote, try_resolve_llvm_tool, try_run_command, try_wsl_run_sh};

/// 禁止 25 ライブラリ（基盤・通信・暗号・GPU・ウィンドウ・GUI/フォント拡張系）。
const FORBIDDEN_LIBS: [&str; 25] = [
    // 基盤・通信・暗号・GPU・基本ウィンドウ系（14 種）
    "ws2_32",
    "secur32",
    "crypt32",
    "ncrypt",
    "libssl",
    "libcrypto",
    "vulkan-1",
    "libvulkan",
    "bcrypt",
    "user32",
    "gdi32",
    "libx11",
    "libxcb",
    "libwayland",
    // GUI・フォント・描画フレームワーク拡張系（11 種）
    "dwrite",
    "d2d1",
    "dwmapi",
    "imm32",
    "uxtheme",
    "msimg32",
    "freetype",
    "fontconfig",
    "harfbuzz",
    "cairo",
    "pango",
];

fn check_forbidden_libs(label: &str, libs: &[String]) -> Result<(), String> {
    for lib in libs {
        for banned in FORBIDDEN_LIBS {
            if contains_ascii_ci(lib.as_bytes(), banned.as_bytes()) {
                return Err(format!(
                    "[{label}] 禁止ライブラリリンク検出: {lib} (match={banned})"
                ));
            }
        }
    }
    Ok(())
}

/// `llvm-readobj --coff-imports` 出力からインポート DLL 名一覧を抽出します。
pub fn parse_coff_imports(output: &str) -> Vec<String> {
    let mut libs = Vec::new();
    let mut in_block = false;
    for raw in output.lines() {
        let line = raw.trim();
        if line == "Import {" || line == "DelayImport {" {
            in_block = true;
            continue;
        }
        if in_block && line == "}" {
            in_block = false;
            continue;
        }
        if in_block && let Some(rest) = line.strip_prefix("Name:") {
            let name = rest.trim();
            if !name.is_empty() && !libs.iter().any(|x| x == name) {
                libs.push(String::from(name));
            }
        }
    }
    libs
}

/// `readelf -d` 出力から `(NEEDED)` ライブラリ一覧を抽出します。
pub fn parse_readelf_needed(output: &str) -> Vec<String> {
    let mut libs = Vec::new();
    for raw in output.lines() {
        if !raw.contains("(NEEDED)") {
            continue;
        }
        let (Some(open), Some(close)) = (raw.rfind('['), raw.rfind(']')) else {
            continue;
        };
        let start = open.saturating_add(1);
        if start < close
            && let Some(name) = raw.get(start..close)
        {
            let trimmed = name.trim();
            if !trimmed.is_empty() && !libs.iter().any(|x| x == trimmed) {
                libs.push(String::from(trimmed));
            }
        }
    }
    libs
}

/// Phase A: Windows PE (`dotrs_gui_link_probe.dll`) が `KERNEL32.dll` 1 件のみであることを検証します。
pub fn verify_windows_pe_imports(label: &str, dll_path: &PathBuf) -> Result<Vec<String>, String> {
    let readobj = try_resolve_llvm_tool("llvm-readobj")?;
    let res = try_run_command(
        readobj.as_str(),
        &["--coff-imports", dll_path.as_str()],
        None,
        &[],
    )?;
    if !res.output.success() {
        return Err(format!(
            "[{label}] llvm-readobj エラー: {}",
            String::from_utf8_lossy(&res.output.stderr).trim()
        ));
    }
    let libs = parse_coff_imports(&String::from_utf8_lossy(&res.output.stdout));
    Console::write_line(&format!(
        "[{label}] PE import ({} 件): {}",
        libs.len(),
        libs.join(", ")
    ));
    check_forbidden_libs(label, &libs)?;
    if libs.len() != 1 {
        return Err(format!(
            "[{label}] Windows DLL import 件数違反: {} 件 (KERNEL32.dll の 1 件のみ許容): {}",
            libs.len(),
            libs.join(", ")
        ));
    }
    let only = libs
        .first()
        .ok_or_else(|| format!("[{label}] import リストが空です"))?;
    if !only.eq_ignore_ascii_case("kernel32.dll") {
        return Err(format!(
            "[{label}] 許可外 Windows DLL インポート検出: {only} (KERNEL32.dll のみ許容)"
        ));
    }
    Console::write_line(&format!(
        "[{label}] [PASS] PE 非リンク監査 (KERNEL32.dll のみ・禁止 25 種 0 件)"
    ));
    Ok(libs)
}

/// Phase B/C 共通: WSL2 上の `.so` の `NEEDED` を検査します。
pub fn verify_linux_elf_imports_wsl(
    label: &str,
    distro: &str,
    so_path: &str,
    is_musl: bool,
) -> Result<Vec<String>, String> {
    let script = format!("LC_ALL=C readelf -d {}", shell_quote(so_path));
    let res = try_wsl_run_sh(distro, &script)?;
    if !res.output.success() {
        return Err(format!(
            "[{label}] readelf 失敗: {}",
            String::from_utf8_lossy(&res.output.stderr).trim()
        ));
    }
    let libs = parse_readelf_needed(&String::from_utf8_lossy(&res.output.stdout));
    verify_linux_needed_list(label, &libs, is_musl)?;
    Ok(libs)
}

/// Linux ネイティブ環境向け `.so` `NEEDED` 検査。
pub fn verify_linux_elf_imports_native(
    label: &str,
    so_path: &PathBuf,
    is_musl: bool,
) -> Result<Vec<String>, String> {
    let res = try_run_command(
        "readelf",
        &["-d", so_path.as_str()],
        None,
        &[("LC_ALL", "C")],
    )?;
    if !res.output.success() {
        return Err(format!(
            "[{label}] readelf 失敗: {}",
            String::from_utf8_lossy(&res.output.stderr).trim()
        ));
    }
    let libs = parse_readelf_needed(&String::from_utf8_lossy(&res.output.stdout));
    verify_linux_needed_list(label, &libs, is_musl)?;
    Ok(libs)
}

fn verify_linux_needed_list(label: &str, libs: &[String], is_musl: bool) -> Result<(), String> {
    Console::write_line(&format!(
        "[{label}] ELF NEEDED ({} 件): {}",
        libs.len(),
        libs.join(", ")
    ));
    check_forbidden_libs(label, libs)?;
    for lib in libs {
        let allowed = if is_musl {
            lib.starts_with("libc.musl-") || lib.starts_with("ld-musl-")
        } else {
            lib == "libc.so.6" || lib.starts_with("ld-linux")
        };
        if !allowed {
            return Err(format!("[{label}] 許可外 Linux NEEDED 検出: {lib}"));
        }
    }
    Console::write_line(&format!(
        "[{label}] [PASS] ELF 非リンク監査 (禁止 25 種 0 件)"
    ));
    Ok(())
}

/// Phase D: UEFI PE32+ (`.efi`) の外部 DLL import が完全 0 件であることを検証します。
pub fn verify_uefi_pe_imports(label: &str, efi_path: &PathBuf) -> Result<usize, String> {
    let readobj = try_resolve_llvm_tool("llvm-readobj")?;
    let res = try_run_command(
        readobj.as_str(),
        &["--coff-imports", efi_path.as_str()],
        None,
        &[],
    )?;
    if !res.output.success() {
        return Err(format!(
            "[{label}] llvm-readobj エラー: {}",
            String::from_utf8_lossy(&res.output.stderr).trim()
        ));
    }
    let libs = parse_coff_imports(&String::from_utf8_lossy(&res.output.stdout));
    check_forbidden_libs(label, &libs)?;
    if !libs.is_empty() {
        return Err(format!(
            "[{label}] UEFI .efi に外部 DLL import が存在します: {}",
            libs.join(", ")
        ));
    }
    Console::write_line(&format!("[{label}] [PASS] PE32+ (.efi) DLL import: 0 件"));
    Ok(0)
}

fn token_is_simd_reg(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("xmm")
        .or_else(|| lower.strip_prefix("ymm"))
        .or_else(|| lower.strip_prefix("zmm"));
    let Some(digits) = rest else {
        return false;
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    matches!(digits.parse::<u32>(), Ok(n) if n <= 31)
}

fn line_has_simd(operands: &str) -> bool {
    let mut cur = String::new();
    for ch in operands.chars() {
        if ch.is_ascii_alphanumeric() {
            cur.push(ch);
        } else {
            if token_is_simd_reg(&cur) {
                return true;
            }
            cur.clear();
        }
    }
    !cur.is_empty() && token_is_simd_reg(&cur)
}

fn is_disasm_insn_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    if let Some((addr_part, _)) = trimmed.split_once(':') {
        let addr = addr_part.trim();
        !addr.is_empty() && addr.bytes().all(|b| b.is_ascii_hexdigit())
    } else {
        false
    }
}

fn extract_mnemonic_and_operands(line: &str) -> &str {
    // 形式: `<addr>:\t<hex bytes>\t<mnemonic>[\t<operands>]`
    let mut parts = line.splitn(3, '\t');
    let _ = parts.next();
    let _ = parts.next();
    parts.next().unwrap_or("")
}

/// Phase E: 静的 ELF 監査（`NeededLibraries` 0 件・`PT_DYNAMIC` 不在）と
/// `llvm-objdump -d -C` 全逆アセンブル命令の `xmm/ymm/zmm` 0 件監査を実行します。
pub fn verify_bare_metal_elf_and_simd(label: &str, elf_path: &PathBuf) -> Result<usize, String> {
    let readobj = try_resolve_llvm_tool("llvm-readobj")?;
    let ro_res = try_run_command(
        readobj.as_str(),
        &[
            "--needed-libs",
            "--program-headers",
            "--dynamic-table",
            elf_path.as_str(),
        ],
        None,
        &[],
    )?;
    if !ro_res.output.success() {
        return Err(format!(
            "[{label}] llvm-readobj エラー: {}",
            String::from_utf8_lossy(&ro_res.output.stderr).trim()
        ));
    }
    let ro_text = String::from_utf8_lossy(&ro_res.output.stdout);
    let mut in_needed = false;
    let mut needed: Vec<String> = Vec::new();
    let mut has_pt_dynamic = false;
    for raw in ro_text.lines() {
        let line = raw.trim();
        if line == "NeededLibraries [" {
            in_needed = true;
            continue;
        }
        if in_needed {
            if line == "]" {
                in_needed = false;
            } else if !line.is_empty() {
                needed.push(String::from(line));
            }
            continue;
        }
        if line.contains("(NEEDED)") {
            needed.push(String::from(line));
        }
        if line.contains("PT_DYNAMIC") {
            has_pt_dynamic = true;
        }
    }
    if !needed.is_empty() {
        return Err(format!(
            "[{label}] ELF に NeededLibraries が存在します: {}",
            needed.join(", ")
        ));
    }
    if has_pt_dynamic {
        return Err(format!("[{label}] ELF に PT_DYNAMIC が存在します"));
    }
    Console::write_line(&format!(
        "[{label}] [PASS] 静的 ELF 監査 (NEEDED 0 件 / PT_DYNAMIC 不在)"
    ));

    let objdump = try_resolve_llvm_tool("llvm-objdump")?;
    let od_res = try_run_command(
        objdump.as_str(),
        &["-d", "-C", elf_path.as_str()],
        None,
        &[],
    )?;
    if !od_res.output.success() {
        return Err(format!(
            "[{label}] llvm-objdump エラー: {}",
            String::from_utf8_lossy(&od_res.output.stderr).trim()
        ));
    }
    let od_text = String::from_utf8_lossy(&od_res.output.stdout);
    let mut total_insns = 0usize;
    let mut simd_hits = 0usize;
    let mut samples: Vec<String> = Vec::new();
    let mut cur_fn = String::from("<unknown>");

    for raw in od_text.lines() {
        let line = raw.trim();
        if line.ends_with(">:") {
            cur_fn = String::from(line);
            continue;
        }
        if !is_disasm_insn_line(line) {
            continue;
        }
        total_insns = total_insns.saturating_add(1);
        let ops = extract_mnemonic_and_operands(line);
        if !ops.is_empty() && line_has_simd(ops) {
            simd_hits = simd_hits.saturating_add(1);
            if samples.len() < 10 {
                samples.push(format!("{cur_fn} => {line}"));
            }
        }
    }
    if total_insns == 0 {
        return Err(format!("[{label}] 逆アセンブル命令数が 0 件でした"));
    }
    if simd_hits > 0 {
        return Err(format!(
            "[{label}] +soft-float 違反: xmm/ymm/zmm 命令が {simd_hits} 件検出されました:\n{}",
            samples.join("\n")
        ));
    }
    Console::write_line(&format!(
        "[{label}] [PASS] 全命令 SIMD 監査: {total_insns} 命令走査 / xmm・ymm・zmm 0 件"
    ));
    Ok(total_insns)
}
