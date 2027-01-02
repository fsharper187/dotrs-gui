use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use dotrs::System::Console;
use dotrs::System::Diagnostics::ProcessOutput;
use dotrs::System::IO::PathBuf;

use crate::imports::{
    verify_bare_metal_elf_and_simd, verify_linux_elf_imports_native, verify_linux_elf_imports_wsl,
    verify_uefi_pe_imports, verify_windows_pe_imports,
};
use crate::proc_util::{
    format_ms, resolve_target_dir, shell_quote, try_run_command, try_wsl_run_sh,
    windows_path_to_wsl,
};
use crate::setup;
use crate::uefi_qemu;

const WIN_LIB_LIMIT_MS: i64 = 6_500;
const WSL_LIB_LIMIT_MS: i64 = 12_500;
const WSL_MUSL_LIB_LIMIT_MS: i64 = 17_000;
const BM_LIB_LIMIT_MS: i64 = 5_000;
const MIN_PASS_LINES: usize = 32;

const TARGET_UEFI: &str = "x86_64-unknown-uefi";
const TARGET_NONE: &str = "x86_64-unknown-none";

pub struct HostPhaseMetrics {
    pub phase: String,
    pub label: String,
    pub lib_default_ms: i64,
    pub lib_min_ms: i64,
    pub lib_gpu_ms: Option<i64>,
    pub lib_limit_ms: i64,
    pub pass_default: usize,
    pub pass_min: usize,
    pub imported_libs_default: Vec<String>,
    pub imported_libs_min: Vec<String>,
}

pub struct PhaseDMetrics {
    pub lib_default_ms: i64,
    pub lib_min_ms: i64,
    pub efi_ms: i64,
    pub efi_import_count: usize,
    pub qemu_ms: i64,
}

pub struct PhaseEMetrics {
    pub lib_default_ms: i64,
    pub lib_min_ms: i64,
    pub elf_default_ms: i64,
    pub elf_min_ms: i64,
    pub insns_default: usize,
    pub insns_min: usize,
}

fn verify_suite_output(label: &str, out: &ProcessOutput) -> Result<usize, String> {
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    Console::write(&stdout);
    if !stdout.is_empty() && !stdout.ends_with('\n') {
        Console::write_line("");
    }
    if !out.success() {
        return Err(format!(
            "[{label}] テストスイートが異常終了しました (code={})\nstderr: {}",
            out.exit_code(),
            stderr.trim()
        ));
    }
    let fail_count = stdout.lines().filter(|l| l.starts_with("[FAIL] ")).count();
    if fail_count > 0 {
        return Err(format!(
            "[{label}] テスト出力に [FAIL] が {fail_count} 件含まれています"
        ));
    }
    let pass_count = stdout.lines().filter(|l| l.starts_with("[PASS] ")).count();
    if pass_count < MIN_PASS_LINES {
        return Err(format!(
            "[{label}] [PASS] 行数が不足しています: {pass_count} < {MIN_PASS_LINES}"
        ));
    }
    Console::write_line(&format!(
        "[{label}] [PASS] suite PASS={pass_count} / FAIL=0"
    ));
    Ok(pass_count)
}

fn cargo_host(workspace_root: &PathBuf, args: &[&str]) -> Result<(ProcessOutput, i64), String> {
    let res = try_run_command("cargo", args, Some(workspace_root), &[])?;
    Ok((res.output, res.elapsed_ms))
}

fn cargo_bm(
    workspace_root: &PathBuf,
    tgt_dir: &PathBuf,
    args: &[&str],
) -> Result<(ProcessOutput, i64), String> {
    let envs = [("CARGO_TARGET_DIR", tgt_dir.as_str())];
    let res = try_run_command("cargo", args, Some(workspace_root), &envs)?;
    Ok((res.output, res.elapsed_ms))
}

fn require_ok(label: &str, out: &ProcessOutput) -> Result<(), String> {
    if out.success() {
        return Ok(());
    }
    Err(format!(
        "[{label}] コマンド失敗 (code={}):\n{}",
        out.exit_code(),
        String::from_utf8_lossy(&out.stderr).trim()
    ))
}

/// Phase A: Windows MSVC (`x86_64-pc-windows-msvc`)
pub fn run_phase_a_windows(workspace_root: &PathBuf) -> Result<HostPhaseMetrics, String> {
    Console::write_line("\n=== [Phase A] Windows MSVC ビルド・PE 非リンク監査・テストスイート ===");
    let (warm_def, _) = cargo_host(
        workspace_root,
        &[
            "build",
            "--lib",
            "-p",
            "dotrs",
            "-p",
            "dotrs-font",
            "-p",
            "dotrs-gpu",
            "-p",
            "dotrs-gui-pal",
            "-p",
            "dotrs-gui",
        ],
    )?;
    require_ok("Phase A warmup既定", &warm_def)?;
    let (warm_min, _) = cargo_host(
        workspace_root,
        &["build", "--lib", "-p", "dotrs-gui", "--no-default-features"],
    )?;
    require_ok("Phase A warmup最小", &warm_min)?;

    let _ = cargo_host(
        workspace_root,
        &["clean", "-p", "dotrs-gui-pal", "-p", "dotrs-gui"],
    )?;
    let (p_def, lib_default_ms) =
        cargo_host(workspace_root, &["build", "--lib", "-p", "dotrs-gui"])?;
    require_ok("Phase A lib既定", &p_def)?;

    let _ = cargo_host(
        workspace_root,
        &["clean", "-p", "dotrs-gui-pal", "-p", "dotrs-gui"],
    )?;
    let (p_min, lib_min_ms) = cargo_host(
        workspace_root,
        &["build", "--lib", "-p", "dotrs-gui", "--no-default-features"],
    )?;
    require_ok("Phase A lib最小", &p_min)?;

    let _ = cargo_host(
        workspace_root,
        &["clean", "-p", "dotrs-gui-pal", "-p", "dotrs-gui"],
    )?;
    let (p_gpu, lib_gpu_ms) = cargo_host(
        workspace_root,
        &[
            "build",
            "--lib",
            "-p",
            "dotrs-gui",
            "--no-default-features",
            "--features",
            "gpu",
        ],
    )?;
    require_ok("Phase A lib gpu", &p_gpu)?;

    Console::write_line(&format!(
        "[Phase A] dotrs-gui ビルド: 既定 {}s / 最小 {}s / gpu {}s (上限 6.500s)",
        format_ms(lib_default_ms),
        format_ms(lib_min_ms),
        format_ms(lib_gpu_ms)
    ));
    if lib_default_ms > WIN_LIB_LIMIT_MS
        || lib_min_ms > WIN_LIB_LIMIT_MS
        || lib_gpu_ms > WIN_LIB_LIMIT_MS
    {
        return Err(String::from(
            "[Phase A] dotrs-gui ビルド時間上限超過 (> 6.500s)",
        ));
    }

    let target_base = resolve_target_dir(workspace_root);
    let dll_path = target_base.join("debug").join("dotrs_gui_link_probe.dll");

    let (lp_def, _) = cargo_host(
        workspace_root,
        &["build", "--lib", "-p", "dotrs-gui-link-probe"],
    )?;
    require_ok("Phase A link-probe既定", &lp_def)?;
    let imported_libs_default = verify_windows_pe_imports("Phase A default", &dll_path)?;

    let _ = cargo_host(workspace_root, &["clean", "-p", "dotrs-gui-link-probe"])?;
    let (lp_min, _) = cargo_host(
        workspace_root,
        &[
            "build",
            "--lib",
            "-p",
            "dotrs-gui-link-probe",
            "--no-default-features",
        ],
    )?;
    require_ok("Phase A link-probe最小", &lp_min)?;
    let imported_libs_min = verify_windows_pe_imports("Phase A minimal", &dll_path)?;

    let suite_exe = target_base.join("debug").join("dotrs-gui-test-suite.exe");
    let (sb_def, _) = cargo_host(
        workspace_root,
        &[
            "build",
            "--bin",
            "dotrs-gui-test-suite",
            "-p",
            "dotrs-gui-test-suite",
        ],
    )?;
    require_ok("Phase A suite既定ビルド", &sb_def)?;
    let sr_def = try_run_command(
        suite_exe.as_str(),
        &[],
        Some(workspace_root),
        &[("DISABLE_VK_LAYER_XSPLIT", "1")],
    )?;
    let pass_default = verify_suite_output("Phase A default", &sr_def.output)?;

    let (sb_min, _) = cargo_host(
        workspace_root,
        &[
            "build",
            "--bin",
            "dotrs-gui-test-suite",
            "-p",
            "dotrs-gui-test-suite",
            "--no-default-features",
        ],
    )?;
    require_ok("Phase A suite最小ビルド", &sb_min)?;
    let sr_min = try_run_command(
        suite_exe.as_str(),
        &[],
        Some(workspace_root),
        &[("DISABLE_VK_LAYER_XSPLIT", "1")],
    )?;
    let pass_min = verify_suite_output("Phase A minimal", &sr_min.output)?;

    Ok(HostPhaseMetrics {
        phase: String::from("Phase A"),
        label: String::from("Windows MSVC"),
        lib_default_ms,
        lib_min_ms,
        lib_gpu_ms: Some(lib_gpu_ms),
        lib_limit_ms: WIN_LIB_LIMIT_MS,
        pass_default,
        pass_min,
        imported_libs_default,
        imported_libs_min,
    })
}

/// Phase B / C: WSL2 Debian (`glibc`) / Alpine (`musl`)
pub fn run_phase_wsl(
    phase: &str,
    distro: &str,
    label: &str,
    target_dir: &str,
    workspace_root: &PathBuf,
) -> Result<HostPhaseMetrics, String> {
    Console::write_line(&format!(
        "\n=== [{phase}] {label} ({distro}) ビルド・ELF 非リンク監査・テストスイート ==="
    ));
    let is_musl = phase == "Phase C";
    let ws = windows_path_to_wsl(workspace_root.as_str());
    let q_ws = shell_quote(&ws);
    let q_tgt = shell_quote(target_dir);
    let prefix = format!(
        "export PATH=\"$HOME/.cargo/bin:/usr/local/bin:$PATH\" && cd {q_ws} && CARGO_TARGET_DIR={q_tgt}"
    );

    let warm_def = try_wsl_run_sh(
        distro,
        &format!(
            "{prefix} cargo build --lib -p dotrs -p dotrs-font -p dotrs-gpu -p dotrs-gui-pal -p dotrs-gui"
        ),
    )?;
    require_ok(&format!("{phase} warmup既定"), &warm_def.output)?;
    let warm_min = try_wsl_run_sh(
        distro,
        &format!("{prefix} cargo build --lib -p dotrs-gui --no-default-features"),
    )?;
    require_ok(&format!("{phase} warmup最小"), &warm_min.output)?;

    let _ = try_wsl_run_sh(
        distro,
        &format!("{prefix} cargo clean -p dotrs-gui-pal -p dotrs-gui"),
    )?;
    let p_def = try_wsl_run_sh(distro, &format!("{prefix} cargo build --lib -p dotrs-gui"))?;
    let lib_default_ms = p_def.elapsed_ms;
    require_ok(&format!("{phase} lib既定"), &p_def.output)?;

    let _ = try_wsl_run_sh(
        distro,
        &format!("{prefix} cargo clean -p dotrs-gui-pal -p dotrs-gui"),
    )?;
    let p_min = try_wsl_run_sh(
        distro,
        &format!("{prefix} cargo build --lib -p dotrs-gui --no-default-features"),
    )?;
    let lib_min_ms = p_min.elapsed_ms;
    require_ok(&format!("{phase} lib最小"), &p_min.output)?;

    let phase_limit_ms = if is_musl {
        WSL_MUSL_LIB_LIMIT_MS
    } else {
        WSL_LIB_LIMIT_MS
    };
    Console::write_line(&format!(
        "[{phase}] dotrs-gui ビルド: 既定 {}s / 最小 {}s (上限 {}s)",
        format_ms(lib_default_ms),
        format_ms(lib_min_ms),
        format_ms(phase_limit_ms)
    ));
    if lib_default_ms > phase_limit_ms || lib_min_ms > phase_limit_ms {
        return Err(format!(
            "[{phase}] dotrs-gui ビルド時間上限超過 (> {}s)",
            format_ms(phase_limit_ms)
        ));
    }

    let so_path = format!(
        "{}/debug/libdotrs_gui_link_probe.so",
        target_dir.trim_end_matches('/')
    );
    let lp_def = try_wsl_run_sh(
        distro,
        &format!("{prefix} cargo build --lib -p dotrs-gui-link-probe"),
    )?;
    require_ok(&format!("{phase} link-probe既定"), &lp_def.output)?;
    let imported_libs_default =
        verify_linux_elf_imports_wsl(&format!("{phase} default"), distro, &so_path, is_musl)?;

    let _ = try_wsl_run_sh(
        distro,
        &format!("{prefix} cargo clean -p dotrs-gui-link-probe"),
    )?;
    let lp_min = try_wsl_run_sh(
        distro,
        &format!("{prefix} cargo build --lib -p dotrs-gui-link-probe --no-default-features"),
    )?;
    require_ok(&format!("{phase} link-probe最小"), &lp_min.output)?;
    let imported_libs_min =
        verify_linux_elf_imports_wsl(&format!("{phase} minimal"), distro, &so_path, is_musl)?;

    let suite_bin = format!(
        "{}/debug/dotrs-gui-test-suite",
        target_dir.trim_end_matches('/')
    );
    let icd_path = setup::find_wsl_lavapipe_icd(distro)?;
    let q_icd = shell_quote(&icd_path);
    let suite_run_cmd = format!(
        "DOTRS_GUI_PAL_BACKEND=headless VK_DRIVER_FILES={q_icd} VK_ICD_FILENAMES={q_icd} exec {}",
        shell_quote(&suite_bin)
    );
    let sb_def = try_wsl_run_sh(
        distro,
        &format!("{prefix} cargo build --bin dotrs-gui-test-suite -p dotrs-gui-test-suite"),
    )?;
    require_ok(&format!("{phase} suite既定ビルド"), &sb_def.output)?;
    let sr_def = try_wsl_run_sh(distro, &suite_run_cmd)?;
    let pass_default = verify_suite_output(&format!("{phase} default"), &sr_def.output)?;

    let sb_min = try_wsl_run_sh(
        distro,
        &format!(
            "{prefix} cargo build --bin dotrs-gui-test-suite -p dotrs-gui-test-suite --no-default-features"
        ),
    )?;
    require_ok(&format!("{phase} suite最小ビルド"), &sb_min.output)?;
    let sr_min = try_wsl_run_sh(distro, &suite_run_cmd)?;
    let pass_min = verify_suite_output(&format!("{phase} minimal"), &sr_min.output)?;

    Ok(HostPhaseMetrics {
        phase: String::from(phase),
        label: String::from(label),
        lib_default_ms,
        lib_min_ms,
        lib_gpu_ms: None,
        lib_limit_ms: phase_limit_ms,
        pass_default,
        pass_min,
        imported_libs_default,
        imported_libs_min,
    })
}

/// Linux ネイティブ実行フォールバック。
pub fn run_phase_linux_native(workspace_root: &PathBuf) -> Result<HostPhaseMetrics, String> {
    let (p_def, lib_default_ms) =
        cargo_host(workspace_root, &["build", "--lib", "-p", "dotrs-gui"])?;
    require_ok("Linux lib既定", &p_def)?;
    let (p_min, lib_min_ms) = cargo_host(
        workspace_root,
        &["build", "--lib", "-p", "dotrs-gui", "--no-default-features"],
    )?;
    require_ok("Linux lib最小", &p_min)?;

    let target_base = resolve_target_dir(workspace_root);
    let so_path = target_base.join("debug").join("libdotrs_gui_link_probe.so");
    let (lp_def, _) = cargo_host(
        workspace_root,
        &["build", "--lib", "-p", "dotrs-gui-link-probe"],
    )?;
    require_ok("Linux link-probe既定", &lp_def)?;
    let imported_libs_default = verify_linux_elf_imports_native("Linux default", &so_path, false)?;
    let (lp_min, _) = cargo_host(
        workspace_root,
        &[
            "build",
            "--lib",
            "-p",
            "dotrs-gui-link-probe",
            "--no-default-features",
        ],
    )?;
    require_ok("Linux link-probe最小", &lp_min)?;
    let imported_libs_min = verify_linux_elf_imports_native("Linux minimal", &so_path, false)?;

    let suite_bin = target_base.join("debug").join("dotrs-gui-test-suite");
    let (sb_def, _) = cargo_host(
        workspace_root,
        &[
            "build",
            "--bin",
            "dotrs-gui-test-suite",
            "-p",
            "dotrs-gui-test-suite",
        ],
    )?;
    require_ok("Linux suite既定ビルド", &sb_def)?;
    let sr_def = try_run_command(suite_bin.as_str(), &[], Some(workspace_root), &[])?;
    let pass_default = verify_suite_output("Linux default", &sr_def.output)?;

    let (sb_min, _) = cargo_host(
        workspace_root,
        &[
            "build",
            "--bin",
            "dotrs-gui-test-suite",
            "-p",
            "dotrs-gui-test-suite",
            "--no-default-features",
        ],
    )?;
    require_ok("Linux suite最小ビルド", &sb_min)?;
    let sr_min = try_run_command(suite_bin.as_str(), &[], Some(workspace_root), &[])?;
    let pass_min = verify_suite_output("Linux minimal", &sr_min.output)?;

    Ok(HostPhaseMetrics {
        phase: String::from("Linux"),
        label: String::from("Native"),
        lib_default_ms,
        lib_min_ms,
        lib_gpu_ms: None,
        lib_limit_ms: WSL_LIB_LIMIT_MS,
        pass_default,
        pass_min,
        imported_libs_default,
        imported_libs_min,
    })
}

fn build_and_time_bm_gui(
    phase: &str,
    workspace_root: &PathBuf,
    tgt_dir: &PathBuf,
    target: &str,
) -> Result<(i64, i64), String> {
    let (warm_def, _) = cargo_bm(
        workspace_root,
        tgt_dir,
        &["build", "--lib", "-p", "dotrs-gui", "--target", target],
    )?;
    require_ok(&format!("{phase} warmup既定"), &warm_def)?;
    let (warm_min, _) = cargo_bm(
        workspace_root,
        tgt_dir,
        &[
            "build",
            "--lib",
            "-p",
            "dotrs-gui",
            "--no-default-features",
            "--target",
            target,
        ],
    )?;
    require_ok(&format!("{phase} warmup最小"), &warm_min)?;

    let _ = cargo_bm(
        workspace_root,
        tgt_dir,
        &["clean", "-p", "dotrs-gui-pal", "-p", "dotrs-gui"],
    )?;
    let (p_def, lib_default_ms) = cargo_bm(
        workspace_root,
        tgt_dir,
        &["build", "--lib", "-p", "dotrs-gui", "--target", target],
    )?;
    require_ok(&format!("{phase} lib既定"), &p_def)?;

    let _ = cargo_bm(
        workspace_root,
        tgt_dir,
        &["clean", "-p", "dotrs-gui-pal", "-p", "dotrs-gui"],
    )?;
    let (p_min, lib_min_ms) = cargo_bm(
        workspace_root,
        tgt_dir,
        &[
            "build",
            "--lib",
            "-p",
            "dotrs-gui",
            "--no-default-features",
            "--target",
            target,
        ],
    )?;
    require_ok(&format!("{phase} lib最小"), &p_min)?;

    Console::write_line(&format!(
        "[{phase}] dotrs-gui ビルド: 既定 {}s / 最小 {}s (上限 5.000s)",
        format_ms(lib_default_ms),
        format_ms(lib_min_ms)
    ));
    if lib_default_ms > BM_LIB_LIMIT_MS || lib_min_ms > BM_LIB_LIMIT_MS {
        return Err(format!("[{phase}] dotrs-gui ビルド時間上限超過 (> 5.000s)"));
    }
    Ok((lib_default_ms, lib_min_ms))
}

/// Phase D: UEFI (`x86_64-unknown-uefi`) ビルド・PE32+ import 0 件監査・QEMU/OVMF GOP E2E
pub fn run_phase_d_uefi(workspace_root: &PathBuf) -> Result<PhaseDMetrics, String> {
    Console::write_line(
        "\n=== [Phase D] UEFI (x86_64-unknown-uefi) ビルド・DLL 監査・QEMU GOP E2E ===",
    );
    let tgt_dir = workspace_root.join("target").join("uefi-gui");
    let (lib_default_ms, lib_min_ms) =
        build_and_time_bm_gui("Phase D", workspace_root, &tgt_dir, TARGET_UEFI)?;

    let (p_efi, efi_ms) = cargo_bm(
        workspace_root,
        &tgt_dir,
        &[
            "build",
            "--release",
            "--bin",
            "dotrs-gui-none-link",
            "-p",
            "dotrs-gui-none-link",
            "--target",
            TARGET_UEFI,
        ],
    )?;
    require_ok("Phase D none-link efi", &p_efi)?;
    Console::write_line(&format!(
        "[Phase D] dotrs-gui-none-link.efi ビルド: {}s",
        format_ms(efi_ms)
    ));

    let efi_path = tgt_dir
        .join(TARGET_UEFI)
        .join("release")
        .join("dotrs-gui-none-link.efi");
    let efi_import_count = verify_uefi_pe_imports("Phase D", &efi_path)?;
    let qemu_ms = uefi_qemu::run_uefi_gop_e2e(workspace_root, &efi_path)?;

    Ok(PhaseDMetrics {
        lib_default_ms,
        lib_min_ms,
        efi_ms,
        efi_import_count,
        qemu_ms,
    })
}

/// Phase E: Bare-Metal (`x86_64-unknown-none`) 既定 & 最小の静的 ELF・全命令 SIMD 0 件監査
pub fn run_phase_e_none(workspace_root: &PathBuf) -> Result<PhaseEMetrics, String> {
    Console::write_line(
        "\n=== [Phase E] Bare-Metal (x86_64-unknown-none) 静的 ELF・全命令 SIMD 監査 ===",
    );
    let tgt_dir = workspace_root.join("target").join("none-gui");
    let (lib_default_ms, lib_min_ms) =
        build_and_time_bm_gui("Phase E", workspace_root, &tgt_dir, TARGET_NONE)?;

    let elf_path = tgt_dir
        .join(TARGET_NONE)
        .join("release")
        .join("dotrs-gui-none-link");

    let (p_def, elf_default_ms) = cargo_bm(
        workspace_root,
        &tgt_dir,
        &[
            "build",
            "--release",
            "--bin",
            "dotrs-gui-none-link",
            "-p",
            "dotrs-gui-none-link",
            "--target",
            TARGET_NONE,
        ],
    )?;
    require_ok("Phase E none-link既定", &p_def)?;
    let insns_default = verify_bare_metal_elf_and_simd("Phase E default", &elf_path)?;

    let (p_min, elf_min_ms) = cargo_bm(
        workspace_root,
        &tgt_dir,
        &[
            "build",
            "--release",
            "--bin",
            "dotrs-gui-none-link",
            "-p",
            "dotrs-gui-none-link",
            "--no-default-features",
            "--target",
            TARGET_NONE,
        ],
    )?;
    require_ok("Phase E none-link最小", &p_min)?;
    let insns_min = verify_bare_metal_elf_and_simd("Phase E minimal", &elf_path)?;

    Console::write_line(&format!(
        "[Phase E] none-link ビルド: 既定 {}s / 最小 {}s",
        format_ms(elf_default_ms),
        format_ms(elf_min_ms)
    ));
    Ok(PhaseEMetrics {
        lib_default_ms,
        lib_min_ms,
        elf_default_ms,
        elf_min_ms,
        insns_default,
        insns_min,
    })
}
