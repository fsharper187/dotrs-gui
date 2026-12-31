#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![windows_subsystem = "console"]

extern crate alloc;

mod audit_rust;
mod audit_text;
mod imports;
mod phases;
mod proc_util;
mod setup;
mod uefi_qemu;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use dotrs::System::Console;
use dotrs::System::Environment;
use dotrs::System::IO::PathBuf;

use crate::proc_util::{format_ms, mask_sensitive_path, try_locate_workspace_root};

fn run_static_audits(workspace_root: &PathBuf) -> Result<audit_rust::RustAuditSummary, String> {
    let text_sum = audit_text::run_text_audit(workspace_root)?;
    let rust_sum = audit_rust::run_rust_audit(workspace_root)?;
    Console::write_line(&format!(
        "[PASS] 静的品質監査 7 項目完了: テキスト {} 件（うち仕様書 {} 件） / .rs {} 件 / 最大 {} 行 ({})",
        text_sum.total_text_files,
        text_sum.spec_text_files,
        rust_sum.rs_files.len(),
        rust_sum.max_rs_lines,
        mask_sensitive_path(&rust_sum.max_rs_path)
    ));
    Ok(rust_sum)
}

fn print_rs_lines(rust_sum: &audit_rust::RustAuditSummary) {
    Console::write_line("\n=== .rs ファイル行数一覧 ===");
    for (path, lines) in &rust_sum.rs_files {
        Console::write_line(&format!("  {lines:>4} 行 : {}", mask_sensitive_path(path)));
    }
}

fn run_all(workspace_root: &PathBuf) -> Result<(), String> {
    let rust_sum = run_static_audits(workspace_root)?;

    let mut host_results: Vec<phases::HostPhaseMetrics> = Vec::new();
    let mut phase_d: Option<phases::PhaseDMetrics> = None;
    let mut phase_e: Option<phases::PhaseEMetrics> = None;

    if Environment::is_windows() {
        host_results.push(phases::run_phase_a_windows(workspace_root)?);
        host_results.push(phases::run_phase_wsl(
            "Phase B",
            proc_util::DEBIAN_DISTRO,
            "WSL2 Debian glibc",
            proc_util::DEBIAN_TARGET_DIR,
            workspace_root,
        )?);
        host_results.push(phases::run_phase_wsl(
            "Phase C",
            proc_util::ALPINE_DISTRO,
            "WSL2 Alpine musl",
            proc_util::ALPINE_TARGET_DIR,
            workspace_root,
        )?);
        phase_d = Some(phases::run_phase_d_uefi(workspace_root)?);
        phase_e = Some(phases::run_phase_e_none(workspace_root)?);
    } else {
        host_results.push(phases::run_phase_linux_native(workspace_root)?);
    }

    Console::write_line("\n=== 全 5 フェーズ統合検証・静的品質監査サマリ ===");
    Console::write_line(&format!(
        "  [PASS] 静的品質監査 7 項目 | .rs {} 件 | 最大 {} 行 ({})",
        rust_sum.rs_files.len(),
        rust_sum.max_rs_lines,
        mask_sensitive_path(&rust_sum.max_rs_path)
    ));
    for r in &host_results {
        let gpu_col = match r.lib_gpu_ms {
            Some(ms) => format!(" / gpu {}s", format_ms(ms)),
            None => String::new(),
        };
        Console::write_line(&format!(
            "  [PASS] {} {} | lib既定 {}s / 最小 {}s{} (上限 {}s) | PASS={}/{} | libs(def/min)={}/{}",
            r.phase,
            r.label,
            format_ms(r.lib_default_ms),
            format_ms(r.lib_min_ms),
            gpu_col,
            format_ms(r.lib_limit_ms),
            r.pass_default,
            r.pass_min,
            r.imported_libs_default.len(),
            r.imported_libs_min.len()
        ));
    }
    if let Some(d) = &phase_d {
        Console::write_line(&format!(
            "  [PASS] Phase D UEFI (x86_64-unknown-uefi) | lib既定 {}s / 最小 {}s (上限 5.000s) | efi {}s | import {} 件 | GOP E2E PASS ({}s)",
            format_ms(d.lib_default_ms),
            format_ms(d.lib_min_ms),
            format_ms(d.efi_ms),
            d.efi_import_count,
            format_ms(d.qemu_ms)
        ));
    }
    if let Some(e) = &phase_e {
        Console::write_line(&format!(
            "  [PASS] Phase E Bare-Metal (x86_64-unknown-none) | lib既定 {}s / 最小 {}s (上限 5.000s) | elf(def/min) {}s/{}s | NEEDED 0 / PT_DYNAMIC 不在 | 命令走査 def={} min={} / SIMD 0 件",
            format_ms(e.lib_default_ms),
            format_ms(e.lib_min_ms),
            format_ms(e.elf_default_ms),
            format_ms(e.elf_min_ms),
            e.insns_default,
            e.insns_min
        ));
    }
    print_rs_lines(&rust_sum);
    Ok(())
}

fn run_uefi_only(workspace_root: &PathBuf) -> Result<(), String> {
    let rust_sum = run_static_audits(workspace_root)?;
    let d = phases::run_phase_d_uefi(workspace_root)?;
    Console::write_line(&format!(
        "\n[PASS] Phase D UEFI | lib既定 {}s / 最小 {}s | efi {}s | import {} 件 | GOP E2E PASS ({}s)",
        format_ms(d.lib_default_ms),
        format_ms(d.lib_min_ms),
        format_ms(d.efi_ms),
        d.efi_import_count,
        format_ms(d.qemu_ms)
    ));
    print_rs_lines(&rust_sum);
    Ok(())
}

fn run_none_only(workspace_root: &PathBuf) -> Result<(), String> {
    let rust_sum = run_static_audits(workspace_root)?;
    let e = phases::run_phase_e_none(workspace_root)?;
    Console::write_line(&format!(
        "\n[PASS] Phase E Bare-Metal | lib既定 {}s / 最小 {}s | 命令走査 def={} min={} / SIMD 0 件",
        format_ms(e.lib_default_ms),
        format_ms(e.lib_min_ms),
        e.insns_default,
        e.insns_min
    ));
    print_rs_lines(&rust_sum);
    Ok(())
}

fn run_audit_only(workspace_root: &PathBuf) -> Result<(), String> {
    let rust_sum = run_static_audits(workspace_root)?;
    print_rs_lines(&rust_sum);
    Ok(())
}

fn runner_main() -> i32 {
    let workspace_root = match try_locate_workspace_root() {
        Ok(p) => p,
        Err(e) => {
            Console::write_error_line(&format!("FAIL: {}", mask_sensitive_path(&e)));
            return 1;
        }
    };
    let args = Environment::args();
    let mode = args.get(1).map(|s| s.as_str()).unwrap_or("");
    let res = match mode {
        "" | "test-all" => run_all(&workspace_root),
        "setup-gui" => setup::run_setup_gui(&workspace_root),
        "test-uefi" => run_uefi_only(&workspace_root),
        "test-none" => run_none_only(&workspace_root),
        "audit" => run_audit_only(&workspace_root),
        other => Err(format!(
            "未知の引数です: {other} (利用可能: 引数なし / test-all / setup-gui / test-uefi / test-none / audit)"
        )),
    };
    match res {
        Ok(()) => 0,
        Err(msg) => {
            Console::write_error_line(&format!("FAIL: {}", mask_sensitive_path(&msg)));
            1
        }
    }
}

dotrs::entry!(runner_main);
