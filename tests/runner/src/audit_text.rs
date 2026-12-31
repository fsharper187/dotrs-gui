use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use dotrs::System::Console;
use dotrs::System::Environment;
use dotrs::System::IO::{Directory, File, Path, PathBuf, WalkOptions};

use crate::proc_util::{mask_sensitive_path, try_run_command};

// 自己検出回避のため、禁止語・個人ローカルパス検査パターンを 16 進バイト配列定数で保持する
const BANNED_WORD_ASCII: &[u8] = &[0x6f, 0x72, 0x61, 0x63, 0x6c, 0x65];
const BANNED_WORD_KATA: &[u8] = &[
    0xe3, 0x82, 0xaa, 0xe3, 0x83, 0xa9, 0xe3, 0x82, 0xaf, 0xe3, 0x83, 0xab,
];

const PAT_WIN_USERS_BS: &[u8] = &[0x3a, 0x5c, 0x75, 0x73, 0x65, 0x72, 0x73, 0x5c];
const PAT_WIN_USERS_FS: &[u8] = &[0x3a, 0x2f, 0x75, 0x73, 0x65, 0x72, 0x73, 0x2f];
const PAT_WSL_USERS: &[u8] = &[
    0x2f, 0x6d, 0x6e, 0x74, 0x2f, 0x63, 0x2f, 0x75, 0x73, 0x65, 0x72, 0x73, 0x2f,
];
const PAT_UNIX_HOME: &[u8] = &[0x2f, 0x68, 0x6f, 0x6d, 0x65, 0x2f];

const BINARY_EXTS: [&str; 24] = [
    ".png", ".jpg", ".jpeg", ".gif", ".ico", ".bmp", ".webp", ".efi", ".dll", ".so", ".dylib",
    ".rlib", ".exe", ".fd", ".img", ".dfnt", ".ttf", ".otf", ".woff", ".woff2", ".bin", ".obj",
    ".lib", ".pdb",
];

pub struct TextAuditSummary {
    pub total_text_files: usize,
    pub spec_text_files: usize,
}

pub(crate) fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    if needle.len() > haystack.len() {
        return false;
    }
    let limit = haystack.len().saturating_sub(needle.len());
    let mut i = 0usize;
    while i <= limit {
        if haystack.get(i..i.saturating_add(needle.len())) == Some(needle) {
            return true;
        }
        i = i.saturating_add(1);
    }
    false
}

pub(crate) fn contains_ascii_ci(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    if needle.len() > haystack.len() {
        return false;
    }
    let limit = haystack.len().saturating_sub(needle.len());
    let mut i = 0usize;
    while i <= limit {
        if let Some(sub) = haystack.get(i..i.saturating_add(needle.len()))
            && sub.eq_ignore_ascii_case(needle)
        {
            return true;
        }
        i = i.saturating_add(1);
    }
    false
}

pub(crate) fn normalize_rel_path(base_root: Path<'_>, full_path: Path<'_>) -> String {
    let root_norm = base_root.as_str().replace('\\', "/");
    let full_norm = full_path.as_str().replace('\\', "/");
    let trimmed = root_norm.trim_end_matches('/');
    if let Some(rest) = full_norm.strip_prefix(trimmed) {
        return String::from(rest.trim_start_matches('/'));
    }
    full_norm
}

pub(crate) fn should_skip_repo_rel(rel: &str) -> bool {
    if rel == "third_party/fonts" || rel.starts_with("third_party/fonts/") {
        return true;
    }
    for seg in rel.split('/') {
        if seg == ".git" || seg == "target" || seg == "dist" {
            return true;
        }
    }
    false
}

fn should_skip_spec_rel(rel: &str) -> bool {
    for seg in rel.split('/') {
        if seg == ".git" {
            return true;
        }
    }
    false
}

fn is_binary_ext(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    BINARY_EXTS.iter().any(|&ext| lower.ends_with(ext))
}

fn is_script_crlf_allowed(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    lower.ends_with(".bat") || lower.ends_with(".cmd") || lower.ends_with(".ps1")
}

fn is_banned_word_exempt(rel: &str) -> bool {
    let file_name = rel.rsplit('/').next().unwrap_or(rel);
    file_name == "LICENSE" || file_name == "LICENSE-MITNC"
}

fn contains_env_path_leak(raw: &[u8], val: &str) -> bool {
    let trimmed = val.trim_end_matches(['\\', '/']);
    if trimmed.len() < 4 {
        return false;
    }
    if contains_ascii_ci(raw, trimmed.as_bytes()) {
        return true;
    }
    let alt = if trimmed.contains('\\') {
        trimmed.replace('\\', "/")
    } else {
        trimmed.replace('/', "\\")
    };
    alt != trimmed && contains_ascii_ci(raw, alt.as_bytes())
}

fn check_text_bytes(
    label: &str,
    rel: &str,
    raw: &[u8],
    user_profile: Option<&str>,
    home_dir: Option<&str>,
    violations: &mut Vec<String>,
) {
    if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        violations.push(format!("{label}: UTF-8 BOM が検出されました"));
    }
    if !is_script_crlf_allowed(rel) && raw.contains(&0x0D) {
        violations.push(format!("{label}: CR/CRLF 改行が検出されました"));
    }
    if core::str::from_utf8(raw).is_err() {
        violations.push(format!("{label}: 不正な UTF-8 バイト列が検出されました"));
        return;
    }
    if !is_banned_word_exempt(rel)
        && (contains_ascii_ci(raw, BANNED_WORD_ASCII) || contains_bytes(raw, BANNED_WORD_KATA))
    {
        violations.push(format!("{label}: 禁止語が検出されました"));
    }
    if contains_ascii_ci(raw, PAT_WIN_USERS_BS)
        || contains_ascii_ci(raw, PAT_WIN_USERS_FS)
        || contains_ascii_ci(raw, PAT_WSL_USERS)
        || contains_ascii_ci(raw, PAT_UNIX_HOME)
    {
        violations.push(format!("{label}: 個人ローカルパス接頭辞が検出されました"));
    }
    if let Some(prof) = user_profile
        && contains_env_path_leak(raw, prof)
    {
        violations.push(format!("{label}: USERPROFILE 実値の混入が検出されました"));
    }
    if let Some(home) = home_dir
        && contains_env_path_leak(raw, home)
    {
        violations.push(format!("{label}: HOME 実値の混入が検出されました"));
    }
}

fn scan_directory(
    dir_root: &PathBuf,
    display_prefix: &str,
    is_spec: bool,
    user_profile: Option<&str>,
    home_dir: Option<&str>,
    violations: &mut Vec<String>,
) -> Result<usize, String> {
    let entries = Directory::walk_dir_with_options(dir_root, WalkOptions::default())
        .map_err(|e| format!("ディレクトリ走査失敗 ({display_prefix}): {e}"))?;
    let mut count = 0usize;
    for item in entries {
        if item.entry.is_dir() {
            continue;
        }
        let rel = normalize_rel_path(dir_root.as_path(), item.entry.path());
        let skip = if is_spec {
            should_skip_spec_rel(&rel)
        } else {
            should_skip_repo_rel(&rel)
        };
        if skip || is_binary_ext(&rel) {
            continue;
        }
        let raw = match File::read_all_bytes(item.entry.path()) {
            Ok(b) => b,
            Err(e) => {
                violations.push(format!("{display_prefix}{rel}: 読み取り失敗 ({e})"));
                continue;
            }
        };
        count = count.saturating_add(1);
        let label = format!("{display_prefix}{rel}");
        check_text_bytes(&label, &rel, &raw, user_profile, home_dir, violations);
    }
    Ok(count)
}

fn run_fmt_check(workspace_root: &PathBuf) -> Result<(), String> {
    let res = try_run_command(
        "cargo",
        &["fmt", "--all", "--", "--check"],
        Some(workspace_root),
        &[],
    )?;
    if !res.output.success() {
        return Err(format!(
            "cargo fmt --all -- --check が失敗しました:\n{}",
            mask_sensitive_path(&String::from_utf8_lossy(&res.output.stdout))
        ));
    }
    Console::write_line("[PASS] 監査 1/7 cargo fmt --all -- --check: 差分ゼロ");
    Ok(())
}

/// 監査項目 1（`cargo fmt`）および項目 2（全テキスト走査、`../dotrs-spec/dotrs-gui/` 必須包含）を実行します。
pub fn run_text_audit(workspace_root: &PathBuf) -> Result<TextAuditSummary, String> {
    Console::write_line("\n=== [静的品質監査] 項目 1-2: 書式・テキスト健全性 ===");
    run_fmt_check(workspace_root)?;

    let spec_root = workspace_root
        .as_path()
        .parent()
        .map(|p| p.join("dotrs-spec").join("dotrs-gui"))
        .ok_or_else(|| String::from("../dotrs-spec/dotrs-gui/ パスの解決に失敗しました"))?;
    if !Directory::exists(&spec_root) {
        return Err(format!(
            "必須監査対象ディレクトリが存在しません: {}",
            mask_sensitive_path(spec_root.as_str())
        ));
    }

    let user_profile = Environment::get_var("USERPROFILE");
    let home_dir = Environment::get_var("HOME");
    let mut violations: Vec<String> = Vec::new();

    let repo_count = scan_directory(
        workspace_root,
        "",
        false,
        user_profile.as_deref(),
        home_dir.as_deref(),
        &mut violations,
    )?;
    let spec_count = scan_directory(
        &spec_root,
        "../dotrs-spec/dotrs-gui/",
        true,
        user_profile.as_deref(),
        home_dir.as_deref(),
        &mut violations,
    )?;

    if !violations.is_empty() {
        return Err(format!(
            "静的テキスト監査で {} 件の違反が検出されました:\n  - {}",
            violations.len(),
            mask_sensitive_path(&violations.join("\n  - "))
        ));
    }

    let total = repo_count.saturating_add(spec_count);
    Console::write_line(&format!(
        "[PASS] 監査 2/7 全テキスト検査: repo {repo_count} 件 + spec {spec_count} 件 = {total} 件"
    ));
    Ok(TextAuditSummary {
        total_text_files: total,
        spec_text_files: spec_count,
    })
}
