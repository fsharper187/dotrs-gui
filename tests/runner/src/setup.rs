use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use dotrs::System::Console;
use dotrs::System::Environment;
use dotrs::System::IO::PathBuf;

use crate::proc_util::{
    ALPINE_DISTRO, DEBIAN_DISTRO, find_ovmf_code, find_qemu_exe, mask_sensitive_path,
    try_resolve_llvm_tool, try_run_command, try_wsl_run_sh,
};

const HOST_REQUIRED_TARGETS: [&str; 3] = [
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-uefi",
    "x86_64-unknown-none",
];

const DEBIAN_TARGET_TRIPLE: &str = "x86_64-unknown-linux-gnu";
const ALPINE_TARGET_TRIPLE: &str = "x86_64-unknown-linux-musl";

fn has_component_prefix(installed: &str, name: &str) -> bool {
    let prefix = format!("{name}-");
    installed
        .lines()
        .map(|l| l.trim())
        .any(|line| line == name || line.starts_with(&prefix))
}

fn ensure_rust_component(
    installed: &str,
    name: &str,
    alt_name: Option<&str>,
) -> Result<(), String> {
    let already = has_component_prefix(installed, name)
        || alt_name
            .map(|alt| has_component_prefix(installed, alt))
            .unwrap_or(false);
    if already {
        Console::write_line(&format!("  [OK (already installed)] component {name}"));
        return Ok(());
    }
    Console::write_line(&format!("  [INSTALL] rustup component add {name}"));
    let res = try_run_command("rustup", &["component", "add", name], None, &[])?;
    if !res.output.success() {
        return Err(format!(
            "rustup component add {name} 失敗: {}",
            String::from_utf8_lossy(&res.output.stderr).trim()
        ));
    }
    Console::write_line(&format!("  [INSTALLED] component {name}"));
    Ok(())
}

fn ensure_rust_targets() -> Result<(), String> {
    let res = try_run_command("rustup", &["target", "list", "--installed"], None, &[])?;
    if !res.output.success() {
        return Err(String::from(
            "rustup target list --installed が失敗しました",
        ));
    }
    let installed = String::from_utf8_lossy(&res.output.stdout);
    for target in HOST_REQUIRED_TARGETS {
        if installed.lines().any(|l| l.trim() == target) {
            Console::write_line(&format!("  [OK (already installed)] target {target}"));
            continue;
        }
        Console::write_line(&format!("  [INSTALL] rustup target add {target}"));
        let add = try_run_command("rustup", &["target", "add", target], None, &[])?;
        if !add.output.success() {
            return Err(format!(
                "rustup target add {target} 失敗: {}",
                String::from_utf8_lossy(&add.output.stderr).trim()
            ));
        }
        Console::write_line(&format!("  [INSTALLED] target {target}"));
    }
    Ok(())
}

fn check_wsl_distro(distro: &str, expected_target: &str, missing: &mut Vec<String>) {
    let script = "export PATH=\"$HOME/.cargo/bin:/usr/local/bin:$PATH\" && command -v rustc && rustc --version && rustc -vV && command -v cargo && cargo --version";
    match try_wsl_run_sh(distro, script) {
        Ok(res) if res.output.success() => {
            let stdout = String::from_utf8_lossy(&res.output.stdout);
            let ver = stdout
                .lines()
                .find(|l| l.starts_with("rustc "))
                .unwrap_or("rustc ok");
            let host_ok = stdout
                .lines()
                .any(|l| l.trim() == format!("host: {expected_target}"));
            if host_ok {
                Console::write_line(&format!("  [OK] WSL2 {distro} ({expected_target}): {ver}"));
            } else {
                Console::write_line(&format!(
                    "  [MISSING] WSL2 {distro}: 期待ターゲット {expected_target} が host に一致しません ({ver})"
                ));
                missing.push(format!("WSL2 {distro} ({expected_target})"));
            }
        }
        Ok(res) => {
            Console::write_line(&format!(
                "  [MISSING] WSL2 {distro} ({expected_target}): 疎通失敗 (code={})",
                res.output.exit_code()
            ));
            missing.push(format!("WSL2 {distro} ({expected_target})"));
        }
        Err(e) => {
            Console::write_line(&format!(
                "  [MISSING] WSL2 {distro} ({expected_target}): {e}"
            ));
            missing.push(format!("WSL2 {distro} ({expected_target})"));
        }
    }
}

fn check_wsl_environments(missing: &mut Vec<String>) {
    if !Environment::is_windows() {
        Console::write_line("  [SKIP] 非 Windows 環境のため WSL2 診断をスキップ");
        return;
    }
    match try_run_command("wsl.exe", &["-l", "-q"], None, &[("WSL_UTF8", "1")]) {
        Ok(res) if res.output.success() => {
            let raw = String::from_utf8_lossy(&res.output.stdout);
            let names: Vec<String> = raw
                .lines()
                .map(|l| l.replace('\0', ""))
                .map(|l| String::from(l.trim()))
                .filter(|l| !l.is_empty())
                .collect();
            Console::write_line(&format!("  [INFO] WSL2 登録一覧: {}", names.join(", ")));
        }
        _ => {
            Console::write_line("  [WARN] wsl.exe -l -q による一覧取得に失敗しました");
        }
    }
    check_wsl_distro(DEBIAN_DISTRO, DEBIAN_TARGET_TRIPLE, missing);
    check_wsl_distro(ALPINE_DISTRO, ALPINE_TARGET_TRIPLE, missing);
}

/// `cargo setup-gui`: 全 5 ターゲット・Rust コンポーネント・WSL2・QEMU/OVMF を冪等診断します。
pub fn run_setup_gui(workspace_root: &PathBuf) -> Result<(), String> {
    Console::write_line("=== [setup-gui] dotrs-gui 全 5 ターゲット環境診断・構築 ===");
    Console::write_line(&format!(
        "  [INFO] ワークスペース: {}",
        mask_sensitive_path(workspace_root.as_str())
    ));

    let mut missing: Vec<String> = Vec::new();

    // 1. Rust コンポーネント（rustfmt / llvm-tools）
    let comp_res = try_run_command("rustup", &["component", "list", "--installed"], None, &[])?;
    if !comp_res.output.success() {
        return Err(String::from(
            "rustup component list --installed が失敗しました",
        ));
    }
    let installed_comps = String::from_utf8_lossy(&comp_res.output.stdout);
    if let Err(e) = ensure_rust_component(&installed_comps, "rustfmt", None) {
        Console::write_line(&format!("  [MISSING] rustfmt: {e}"));
        missing.push(String::from("rustfmt"));
    }
    if let Err(e) =
        ensure_rust_component(&installed_comps, "llvm-tools", Some("llvm-tools-preview"))
    {
        Console::write_line(&format!("  [MISSING] llvm-tools: {e}"));
        missing.push(String::from("llvm-tools"));
    }

    // 2. ホスト側 3 ターゲット確認・不足分追加（Linux 2 ターゲットは WSL2 診断で確認）
    if let Err(e) = ensure_rust_targets() {
        Console::write_line(&format!("  [MISSING] targets: {e}"));
        missing.push(e);
    }

    // 3. LLVM ツール解決確認
    for tool in ["llvm-readobj", "llvm-objdump"] {
        match try_resolve_llvm_tool(tool) {
            Ok(path) => Console::write_line(&format!(
                "  [OK] {tool}: {}",
                mask_sensitive_path(path.as_str())
            )),
            Err(e) => {
                Console::write_line(&format!("  [MISSING] {tool}: {e}"));
                missing.push(String::from(tool));
            }
        }
    }

    // 4. WSL2 Debian / Alpine 疎通確認
    check_wsl_environments(&mut missing);

    // 5. QEMU + OVMF 確認
    let qemu_opt = match find_qemu_exe() {
        Ok(q) => {
            Console::write_line(&format!(
                "  [OK] qemu-system-x86_64: {}",
                mask_sensitive_path(q.as_str())
            ));
            Some(q)
        }
        Err(e) => {
            Console::write_line(&format!("  [MISSING] {e}"));
            missing.push(String::from("qemu-system-x86_64"));
            None
        }
    };
    match find_ovmf_code(qemu_opt.as_ref()) {
        Ok(ovmf) => Console::write_line(&format!(
            "  [OK] OVMF: {}",
            mask_sensitive_path(ovmf.as_str())
        )),
        Err(e) => {
            Console::write_line(&format!("  [MISSING] {e}"));
            missing.push(String::from("OVMF (edk2-x86_64-code.fd)"));
        }
    }

    if !missing.is_empty() {
        return Err(format!(
            "不足項目が {} 件あります: {}",
            missing.len(),
            missing.join(", ")
        ));
    }
    Console::write_line("=== [setup-gui] 全環境準備完了 ===");
    Ok(())
}
