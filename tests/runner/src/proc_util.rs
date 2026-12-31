use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use dotrs::System::Diagnostics::{ProcessOutput, ProcessStartInfo, Stdio, Stopwatch};
use dotrs::System::Environment;
use dotrs::System::IO::{Directory, File, Path, PathBuf};

pub const DEBIAN_DISTRO: &str = "dotrs-debian";
pub const ALPINE_DISTRO: &str = "dotrs-alpine";
pub const DEBIAN_TARGET_DIR: &str = "/tmp/dotrs-gui-target-gnu";
pub const ALPINE_TARGET_DIR: &str = "/tmp/dotrs-gui-target-musl";

/// 整数ミリ秒を `S.mmm` 形式の文字列へ整形します。
pub fn format_ms(ms: i64) -> String {
    let safe = if ms < 0 { 0 } else { ms };
    format!("{}.{:03}", safe / 1000, safe % 1000)
}

/// 実行時環境変数 `USERPROFILE` / `HOME` の実値を出力パスからマスクします。
pub fn mask_sensitive_path(input: &str) -> String {
    let mut out = String::from(input);
    for (var, tag) in [("USERPROFILE", "%USERPROFILE%"), ("HOME", "$HOME")] {
        let Some(raw_val) = Environment::get_var(var) else {
            continue;
        };
        let trimmed = raw_val.trim_end_matches(['\\', '/']);
        if trimmed.len() < 4 {
            continue;
        }
        let alt = if trimmed.contains('\\') {
            trimmed.replace('\\', "/")
        } else {
            trimmed.replace('/', "\\")
        };
        out = replace_ascii_ci(&out, trimmed, tag);
        if alt != trimmed {
            out = replace_ascii_ci(&out, &alt, tag);
        }
    }
    out
}

fn replace_ascii_ci(haystack: &str, needle: &str, replacement: &str) -> String {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || n.len() > h.len() {
        return String::from(haystack);
    }
    let mut out = String::with_capacity(haystack.len());
    let mut i = 0usize;
    while i < h.len() {
        let end = i.saturating_add(n.len());
        if end <= h.len()
            && let Some(sub) = h.get(i..end)
            && sub.eq_ignore_ascii_case(n)
        {
            out.push_str(replacement);
            i = end;
            continue;
        }
        if let Some(ch) = haystack.get(i..).and_then(|s| s.chars().next()) {
            out.push(ch);
            i = i.saturating_add(ch.len_utf8());
        } else {
            break;
        }
    }
    out
}

/// ワークスペースルート（`[workspace]` を含む `Cargo.toml` があるディレクトリ）を特定します。
pub fn try_locate_workspace_root() -> Result<PathBuf, String> {
    if let Ok(cwd) = Environment::current_dir()
        && let Some(found) = search_workspace_upward(cwd.as_path())
    {
        return Ok(found);
    }
    if let Ok(exe) = Environment::current_exe()
        && let Some(found) = search_workspace_upward(exe.as_path())
    {
        return Ok(found);
    }
    Err(String::from(
        "dotrs-gui ワークスペースルートを特定できませんでした",
    ))
}

fn search_workspace_upward(start: Path<'_>) -> Option<PathBuf> {
    let mut cur: Option<Path<'_>> = Some(start);
    for _ in 0..8 {
        let p = cur?;
        let manifest = p.join("Cargo.toml");
        if File::exists(&manifest)
            && let Ok(bytes) = File::read_all_bytes(&manifest)
            && let Ok(text) = core::str::from_utf8(&bytes)
            && text.contains("[workspace]")
        {
            let has_gui = Directory::exists(&p.join("crates").join("dotrs-gui"));
            let has_pal = Directory::exists(&p.join("crates").join("dotrs-gui-pal"));
            if has_gui || has_pal {
                return Some(p.to_path_buf());
            }
        }
        cur = p.parent();
    }
    None
}

/// `CARGO_TARGET_DIR` または `<workspace>/target` のベースディレクトリを返します。
pub fn resolve_target_dir(workspace_root: &PathBuf) -> PathBuf {
    match Environment::get_var("CARGO_TARGET_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => workspace_root.join("target"),
    }
}

/// 子プロセス実行結果（経過時間ミリ秒付き）。
pub struct CommandResult {
    pub output: ProcessOutput,
    pub elapsed_ms: i64,
}

/// 共通子プロセス実行ヘルパー。
pub fn try_run_command(
    program: &str,
    args: &[&str],
    work_dir: Option<&PathBuf>,
    envs: &[(&str, &str)],
) -> Result<CommandResult, String> {
    let mut psi = ProcessStartInfo::new(program);
    for &arg in args {
        psi = psi.arg(arg);
    }
    for &(key, val) in envs {
        psi = psi.env(key, val);
    }
    if let Some(dir) = work_dir {
        psi = psi.working_dir(dir);
    }
    let sw = Stopwatch::start_new();
    let output = psi
        .stdin(Stdio::Null)
        .stdout(Stdio::Piped)
        .stderr(Stdio::Piped)
        .create_no_window(true)
        .output()
        .map_err(|e| {
            format!(
                "プロセス起動失敗 ({program} {}): {}",
                args.join(" "),
                mask_sensitive_path(&format!("{e}"))
            )
        })?;
    let elapsed_ms = sw.elapsed_millis();
    Ok(CommandResult { output, elapsed_ms })
}

/// Windows パスを WSL マウントパス（`/mnt/<drive>/...`）へ変換します。
pub fn windows_path_to_wsl(win_path: &str) -> String {
    let clean = win_path.strip_prefix("\\\\?\\").unwrap_or(win_path);
    let mut chars = clean.chars();
    if let (Some(drive), Some(':')) = (chars.next(), chars.next())
        && drive.is_ascii_alphabetic()
    {
        let rest = chars
            .as_str()
            .trim_start_matches(['\\', '/'])
            .replace('\\', "/");
        let lower = drive.to_ascii_lowercase();
        if rest.is_empty() {
            return format!("/mnt/{lower}");
        }
        return format!("/mnt/{lower}/{rest}");
    }
    clean.replace('\\', "/")
}

/// POSIX シェル向けに文字列をシングルクォートで安全にエスケープします。
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

/// WSL ディストリビューション上で `sh -lc <script>` を実行します。
pub fn try_wsl_run_sh(distro: &str, script: &str) -> Result<CommandResult, String> {
    try_run_command(
        "wsl.exe",
        &["-d", distro, "--exec", "sh", "-lc", script],
        None,
        &[("WSL_UTF8", "1")],
    )
}

/// `PATH` 環境変数から指定実行ファイルを探索します。
pub fn find_exe_in_path(exe_name: &str) -> Option<PathBuf> {
    let path_var = Environment::get_var("PATH")?;
    let sep = if Environment::is_windows() { ';' } else { ':' };
    for dir in path_var.split(sep) {
        let trimmed = dir.trim();
        if trimmed.is_empty() {
            continue;
        }
        let candidate = PathBuf::from(trimmed).join(exe_name);
        if File::exists(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn query_rustc_host_triple() -> Option<String> {
    let res = try_run_command("rustc", &["-vV"], None, &[]).ok()?;
    if !res.output.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&res.output.stdout);
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("host:") {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                return Some(String::from(trimmed));
            }
        }
    }
    None
}

/// `rustc --print sysroot` と `rustc -vV`（`host:` 行）から LLVM ツールの実パスを解決します。
pub fn try_resolve_llvm_tool(tool_name: &str) -> Result<PathBuf, String> {
    let actual_name = if Environment::is_windows() && !tool_name.ends_with(".exe") {
        format!("{tool_name}.exe")
    } else {
        String::from(tool_name)
    };
    let sysroot_res = try_run_command("rustc", &["--print", "sysroot"], None, &[])?;
    if !sysroot_res.output.success() {
        return Err(String::from("rustc --print sysroot が失敗しました"));
    }
    let sysroot = String::from_utf8_lossy(&sysroot_res.output.stdout)
        .trim()
        .to_string();
    let sysroot_buf = PathBuf::from(sysroot);

    let host_triple = query_rustc_host_triple().unwrap_or_else(|| {
        if Environment::is_windows() {
            String::from("x86_64-pc-windows-msvc")
        } else {
            String::from("x86_64-unknown-linux-gnu")
        }
    });
    let primary = sysroot_buf
        .join("lib")
        .join("rustlib")
        .join(&host_triple)
        .join("bin")
        .join(&actual_name);
    if File::exists(&primary) {
        return Ok(primary);
    }

    let rustlib = sysroot_buf.join("lib").join("rustlib");
    if let Ok(entries) = Directory::read_dir(&rustlib) {
        for entry in entries {
            let c = entry.path().join("bin").join(&actual_name);
            if File::exists(&c) {
                return Ok(c);
            }
        }
    }

    if let Some(found) = find_exe_in_path(&actual_name) {
        return Ok(found);
    }
    Err(format!(
        "{actual_name} が見つかりませんでした: {}",
        mask_sensitive_path(primary.as_str())
    ))
}

/// QEMU (`qemu-system-x86_64`) 実行ファイルパスを検出します。
pub fn find_qemu_exe() -> Result<PathBuf, String> {
    if Environment::is_windows() {
        let fixed = [
            "C:\\Program Files\\qemu\\qemu-system-x86_64.exe",
            "C:\\Program Files (x86)\\qemu\\qemu-system-x86_64.exe",
        ];
        for raw in fixed {
            let p = PathBuf::from(raw);
            if File::exists(&p) {
                return Ok(p);
            }
        }
        if let Some(local) = Environment::get_var("LOCALAPPDATA")
            && !local.is_empty()
        {
            let p = PathBuf::from(local)
                .join("Programs")
                .join("qemu")
                .join("qemu-system-x86_64.exe");
            if File::exists(&p) {
                return Ok(p);
            }
        }
        if let Some(found) = find_exe_in_path("qemu-system-x86_64.exe") {
            return Ok(found);
        }
    } else if let Some(found) = find_exe_in_path("qemu-system-x86_64") {
        return Ok(found);
    }
    Err(String::from("qemu-system-x86_64 が見つかりません"))
}

/// OVMF コードファームウェア（`edk2-x86_64-code.fd` 等）のパスを検出します。
pub fn find_ovmf_code(qemu_exe: Option<&PathBuf>) -> Result<PathBuf, String> {
    if let Some(explicit) = Environment::get_var("DOTRS_OVMF_CODE")
        && !explicit.is_empty()
    {
        let p = PathBuf::from(explicit);
        if File::exists(&p) {
            return Ok(p);
        }
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(q) = qemu_exe
        && let Some(parent) = q.as_path().parent()
    {
        dirs.push(parent.join("share"));
        dirs.push(parent.to_path_buf());
    }
    if Environment::is_windows() {
        dirs.push(PathBuf::from("C:\\Program Files\\qemu\\share"));
        dirs.push(PathBuf::from("C:\\Program Files (x86)\\qemu\\share"));
        if let Some(local) = Environment::get_var("LOCALAPPDATA")
            && !local.is_empty()
        {
            dirs.push(
                PathBuf::from(local)
                    .join("Programs")
                    .join("qemu")
                    .join("share"),
            );
        }
    } else {
        dirs.push(PathBuf::from("/usr/share/OVMF"));
        dirs.push(PathBuf::from("/usr/share/qemu"));
    }
    let file_names = [
        "edk2-x86_64-code.fd",
        "OVMF_CODE.fd",
        "OVMF_CODE_4M.fd",
        "OVMF.fd",
    ];
    for dir in &dirs {
        for name in file_names {
            let p = dir.join(name);
            if File::exists(&p) {
                return Ok(p);
            }
        }
    }
    Err(String::from(
        "OVMF ファームウェア (edk2-x86_64-code.fd 等) が見つかりません",
    ))
}
