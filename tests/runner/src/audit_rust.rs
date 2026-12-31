use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use dotrs::System::Console;
use dotrs::System::IO::{Directory, File, PathBuf, WalkOptions};

use crate::audit_text::{contains_bytes, normalize_rel_path, should_skip_repo_rel};
use crate::proc_util::mask_sensitive_path;

const MAX_RS_LINES: usize = 800;
const PAL_DIR_PREFIX: &str = "crates/dotrs-gui-pal/";

// 自己検出防止のため、すべての検査対象トークンを 16 進バイト配列定数で保持する
const PAT_FORBID_ATTR: &[u8] = &[
    0x23, 0x21, 0x5b, 0x66, 0x6f, 0x72, 0x62, 0x69, 0x64, 0x28, 0x75, 0x6e, 0x73, 0x61, 0x66, 0x65,
    0x5f, 0x63, 0x6f, 0x64, 0x65, 0x29, 0x5d,
];
const PAT_UNSAFE_WORD: &[u8] = &[0x75, 0x6e, 0x73, 0x61, 0x66, 0x65];

const PAT_CFG_WIN: &[u8] = &[
    0x63, 0x66, 0x67, 0x28, 0x77, 0x69, 0x6e, 0x64, 0x6f, 0x77, 0x73,
];
const PAT_CFG_UNIX: &[u8] = &[0x63, 0x66, 0x67, 0x28, 0x75, 0x6e, 0x69, 0x78];
const PAT_CFG_TOS: &[u8] = &[
    0x63, 0x66, 0x67, 0x28, 0x74, 0x61, 0x72, 0x67, 0x65, 0x74, 0x5f, 0x6f, 0x73,
];
const PAT_CFG_TFAM: &[u8] = &[
    0x63, 0x66, 0x67, 0x28, 0x74, 0x61, 0x72, 0x67, 0x65, 0x74, 0x5f, 0x66, 0x61, 0x6d, 0x69, 0x6c,
    0x79,
];

const PAT_UNWRAP: &[u8] = &[0x75, 0x6e, 0x77, 0x72, 0x61, 0x70, 0x28];
const PAT_EXPECT: &[u8] = &[0x65, 0x78, 0x70, 0x65, 0x63, 0x74, 0x28];
const PAT_PANIC: &[u8] = &[0x70, 0x61, 0x6e, 0x69, 0x63, 0x21];
const PAT_TODO: &[u8] = &[0x74, 0x6f, 0x64, 0x6f, 0x21];
const PAT_UNIMPL: &[u8] = &[
    0x75, 0x6e, 0x69, 0x6d, 0x70, 0x6c, 0x65, 0x6d, 0x65, 0x6e, 0x74, 0x65, 0x64, 0x21,
];
const PAT_UNREACH: &[u8] = &[
    0x75, 0x6e, 0x72, 0x65, 0x61, 0x63, 0x68, 0x61, 0x62, 0x6c, 0x65, 0x21,
];
const PAT_ASSERT: &[u8] = &[0x61, 0x73, 0x73, 0x65, 0x72, 0x74, 0x21];
const PAT_ASSERT_EQ: &[u8] = &[0x61, 0x73, 0x73, 0x65, 0x72, 0x74, 0x5f, 0x65, 0x71, 0x21];
const PAT_ASSERT_NE: &[u8] = &[0x61, 0x73, 0x73, 0x65, 0x72, 0x74, 0x5f, 0x6e, 0x65, 0x21];
const PAT_DBG_ASSERT: &[u8] = &[
    0x64, 0x65, 0x62, 0x75, 0x67, 0x5f, 0x61, 0x73, 0x73, 0x65, 0x72, 0x74, 0x21,
];
const PAT_DBG_ASSERT_EQ: &[u8] = &[
    0x64, 0x65, 0x62, 0x75, 0x67, 0x5f, 0x61, 0x73, 0x73, 0x65, 0x72, 0x74, 0x5f, 0x65, 0x71, 0x21,
];
const PAT_DBG_ASSERT_NE: &[u8] = &[
    0x64, 0x65, 0x62, 0x75, 0x67, 0x5f, 0x61, 0x73, 0x73, 0x65, 0x72, 0x74, 0x5f, 0x6e, 0x65, 0x21,
];
const PAT_SPLIT_AT: &[u8] = &[0x73, 0x70, 0x6c, 0x69, 0x74, 0x5f, 0x61, 0x74];

const PAT_FN_NEW: &[u8] = &[0x66, 0x6e, 0x20, 0x6e, 0x65, 0x77];
const PAT_RESULT_WORD: &[u8] = &[0x52, 0x65, 0x73, 0x75, 0x6c, 0x74];
const PAT_WHERE_WORD: &[u8] = &[0x77, 0x68, 0x65, 0x72, 0x65];

const FORBIDDEN_OS_CFG: &[(&str, &[u8])] = &[
    ("os-cfg-1", PAT_CFG_WIN),
    ("os-cfg-2", PAT_CFG_UNIX),
    ("os-cfg-3", PAT_CFG_TOS),
    ("os-cfg-4", PAT_CFG_TFAM),
];

const FORBIDDEN_PANIC_TOKS: &[(&str, &[u8])] = &[
    ("panic-01", PAT_UNWRAP),
    ("panic-02", PAT_EXPECT),
    ("panic-03", PAT_PANIC),
    ("panic-04", PAT_TODO),
    ("panic-05", PAT_UNIMPL),
    ("panic-06", PAT_UNREACH),
    ("panic-07", PAT_ASSERT),
    ("panic-08", PAT_ASSERT_EQ),
    ("panic-09", PAT_ASSERT_NE),
    ("panic-10", PAT_DBG_ASSERT),
    ("panic-11", PAT_DBG_ASSERT_EQ),
    ("panic-12", PAT_DBG_ASSERT_NE),
    ("panic-13", PAT_SPLIT_AT),
];

const REQUIRED_FORBID_ROOTS: [&str; 5] = [
    "crates/dotrs-gui/src/lib.rs",
    "tests/link-probe/src/lib.rs",
    "tests/none-link/src/main.rs",
    "tests/suite/src/main.rs",
    "tests/runner/src/main.rs",
];

const PUB_ORDER_ROOTS: [&str; 2] = [
    "crates/dotrs-gui-pal/src/lib.rs",
    "crates/dotrs-gui/src/lib.rs",
];

pub struct RustAuditSummary {
    pub rs_files: Vec<(String, usize)>,
    pub max_rs_path: String,
    pub max_rs_lines: usize,
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn contains_word_bytes(haystack: &[u8], word: &[u8]) -> bool {
    if word.is_empty() || word.len() > haystack.len() {
        return false;
    }
    let limit = haystack.len().saturating_sub(word.len());
    let mut i = 0usize;
    while i <= limit {
        let end = i.saturating_add(word.len());
        if haystack.get(i..end) == Some(word) {
            let prev_ok = i == 0
                || haystack
                    .get(i.saturating_sub(1))
                    .map(|&b| !is_ident_byte(b))
                    .unwrap_or(true);
            let next_ok = haystack
                .get(end)
                .map(|&b| !is_ident_byte(b))
                .unwrap_or(true);
            if prev_ok && next_ok {
                return true;
            }
        }
        i = i.saturating_add(1);
    }
    false
}

fn contains_prefixed_token(haystack: &[u8], tok: &[u8]) -> bool {
    if tok.is_empty() || tok.len() > haystack.len() {
        return false;
    }
    let limit = haystack.len().saturating_sub(tok.len());
    let mut i = 0usize;
    while i <= limit {
        let end = i.saturating_add(tok.len());
        if haystack.get(i..end) == Some(tok) {
            let prev_ok = i == 0
                || haystack
                    .get(i.saturating_sub(1))
                    .map(|&b| !is_ident_byte(b))
                    .unwrap_or(true);
            if prev_ok {
                return true;
            }
        }
        i = i.saturating_add(1);
    }
    false
}

fn try_match_raw_str_hashes(bytes: &[u8], start: usize) -> Option<(usize, usize)> {
    // 返す値: (開始引用符の直後インデックス, '#' の個数)
    let first = *bytes.get(start)?;
    let r_pos = match first {
        b'r' => start,
        b'b' | b'c' if bytes.get(start.saturating_add(1)) == Some(&b'r') => start.saturating_add(1),
        _ => return None,
    };
    if start > 0
        && let Some(&prev) = bytes.get(start.saturating_sub(1))
        && is_ident_byte(prev)
    {
        return None;
    }
    let mut pos = r_pos.saturating_add(1);
    let mut hashes = 0usize;
    while bytes.get(pos) == Some(&b'#') {
        hashes = hashes.saturating_add(1);
        pos = pos.saturating_add(1);
    }
    if bytes.get(pos) == Some(&b'"') {
        Some((pos.saturating_add(1), hashes))
    } else {
        None
    }
}

fn matches_closing_hashes(bytes: &[u8], after_quote: usize, hashes: usize) -> bool {
    let end = after_quote.saturating_add(hashes);
    if end > bytes.len() {
        return false;
    }
    let mut k = 0usize;
    while k < hashes {
        if bytes.get(after_quote.saturating_add(k)) != Some(&b'#') {
            return false;
        }
        k = k.saturating_add(1);
    }
    true
}

fn try_skip_char_literal(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'\'') {
        return None;
    }
    let p1 = start.saturating_add(1);
    let b1 = *bytes.get(p1)?;
    if b1 == b'\\' {
        let b2 = *bytes.get(p1.saturating_add(1))?;
        if b2 == b'u' && bytes.get(p1.saturating_add(2)) == Some(&b'{') {
            let mut idx = p1.saturating_add(3);
            while let Some(&cur) = bytes.get(idx) {
                if cur == b'}' && bytes.get(idx.saturating_add(1)) == Some(&b'\'') {
                    return Some(idx.saturating_add(2));
                }
                if cur == b'\n' || idx.saturating_sub(start) > 16 {
                    return None;
                }
                idx = idx.saturating_add(1);
            }
            return None;
        }
        if b2 == b'x' && bytes.get(p1.saturating_add(4)) == Some(&b'\'') {
            return Some(p1.saturating_add(5));
        }
        if bytes.get(p1.saturating_add(2)) == Some(&b'\'') {
            return Some(p1.saturating_add(3));
        }
        return None;
    }
    // UTF-8 1 文字 + 閉じシングルクォート
    if b1.is_ascii() {
        if b1 != b'\n' && b1 != b'\'' && bytes.get(p1.saturating_add(1)) == Some(&b'\'') {
            return Some(p1.saturating_add(2));
        }
        return None;
    }
    let char_len = if (b1 & 0xE0) == 0xC0 {
        2usize
    } else if (b1 & 0xF0) == 0xE0 {
        3usize
    } else if (b1 & 0xF8) == 0xF0 {
        4usize
    } else {
        return None;
    };
    let close_pos = p1.saturating_add(char_len);
    if bytes.get(close_pos) == Some(&b'\'') {
        Some(close_pos.saturating_add(1))
    } else {
        None
    }
}

/// 行コメント・ネストブロックコメント・通常文字列・Raw 文字列・文字リテラルを空白化します（属性・改行は保持）。
fn strip_comments_and_literals(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    let mut block_depth = 0usize;
    while let Some(&b) = bytes.get(i) {
        if block_depth > 0 {
            if b == b'/' && bytes.get(i.saturating_add(1)) == Some(&b'*') {
                block_depth = block_depth.saturating_add(1);
                out.push(b' ');
                out.push(b' ');
                i = i.saturating_add(2);
            } else if b == b'*' && bytes.get(i.saturating_add(1)) == Some(&b'/') {
                block_depth = block_depth.saturating_sub(1);
                out.push(b' ');
                out.push(b' ');
                i = i.saturating_add(2);
            } else {
                out.push(if b == b'\n' { b'\n' } else { b' ' });
                i = i.saturating_add(1);
            }
            continue;
        }
        if b == b'/' && bytes.get(i.saturating_add(1)) == Some(&b'/') {
            while let Some(&cb) = bytes.get(i) {
                if cb == b'\n' {
                    break;
                }
                out.push(b' ');
                i = i.saturating_add(1);
            }
            continue;
        }
        if b == b'/' && bytes.get(i.saturating_add(1)) == Some(&b'*') {
            block_depth = 1;
            out.push(b' ');
            out.push(b' ');
            i = i.saturating_add(2);
            continue;
        }
        if let Some((body_start, hashes)) = try_match_raw_str_hashes(bytes, i) {
            for _ in i..body_start {
                out.push(b' ');
            }
            i = body_start;
            while let Some(&cb) = bytes.get(i) {
                if cb == b'"' && matches_closing_hashes(bytes, i.saturating_add(1), hashes) {
                    let close_end = i.saturating_add(1).saturating_add(hashes);
                    for _ in i..close_end {
                        out.push(b' ');
                    }
                    i = close_end;
                    break;
                }
                out.push(if cb == b'\n' { b'\n' } else { b' ' });
                i = i.saturating_add(1);
            }
            continue;
        }
        if b == b'"' {
            out.push(b' ');
            i = i.saturating_add(1);
            while let Some(&cb) = bytes.get(i) {
                if cb == b'\\' {
                    out.push(b' ');
                    i = i.saturating_add(1);
                    if let Some(&esc) = bytes.get(i) {
                        out.push(if esc == b'\n' { b'\n' } else { b' ' });
                        i = i.saturating_add(1);
                    }
                    continue;
                }
                if cb == b'"' {
                    out.push(b' ');
                    i = i.saturating_add(1);
                    break;
                }
                out.push(if cb == b'\n' { b'\n' } else { b' ' });
                i = i.saturating_add(1);
            }
            continue;
        }
        if let Some(end_pos) = try_skip_char_literal(bytes, i) {
            for _ in i..end_pos {
                out.push(b' ');
            }
            i = end_pos;
            continue;
        }
        out.push(b);
        i = i.saturating_add(1);
    }
    out
}

/// 属性（`#[...]` / `#![...]`、複数行およびネスト角括弧対応）を空白化します。
fn strip_attributes(code_with_attrs: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(code_with_attrs.len());
    let mut i = 0usize;
    while let Some(&b) = code_with_attrs.get(i) {
        if b == b'#' {
            let mut probe = i.saturating_add(1);
            if code_with_attrs.get(probe) == Some(&b'!') {
                probe = probe.saturating_add(1);
            }
            while let Some(&ws) = code_with_attrs.get(probe) {
                if ws.is_ascii_whitespace() {
                    probe = probe.saturating_add(1);
                } else {
                    break;
                }
            }
            if code_with_attrs.get(probe) == Some(&b'[') {
                let mut depth = 0usize;
                let mut j = probe;
                while let Some(&ab) = code_with_attrs.get(j) {
                    if ab == b'[' {
                        depth = depth.saturating_add(1);
                    } else if ab == b']' {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            j = j.saturating_add(1);
                            break;
                        }
                    }
                    j = j.saturating_add(1);
                }
                for k in i..j {
                    let orig = code_with_attrs.get(k).copied().unwrap_or(b' ');
                    out.push(if orig == b'\n' { b'\n' } else { b' ' });
                }
                i = j;
                continue;
            }
        }
        out.push(b);
        i = i.saturating_add(1);
    }
    out
}

fn compact_no_ascii_ws(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect()
}

fn has_direct_index_or_slice(code_only: &[u8]) -> bool {
    let mut i = 0usize;
    while let Some(&b) = code_only.get(i) {
        if b == b'['
            && i > 0
            && let Some(&prev) = code_only.get(i.saturating_sub(1))
            && (is_ident_byte(prev) || prev == b')')
        {
            return true;
        }
        i = i.saturating_add(1);
    }
    false
}

fn has_fn_returning_result(code_only: &[u8]) -> bool {
    let mut i = 0usize;
    while i < code_only.len() {
        let end = i.saturating_add(PAT_FN_NEW.len());
        if end <= code_only.len() && code_only.get(i..end) == Some(PAT_FN_NEW) {
            let prev_ok = i == 0
                || code_only
                    .get(i.saturating_sub(1))
                    .map(|&b| !is_ident_byte(b))
                    .unwrap_or(true);
            let next_ok = code_only
                .get(end)
                .map(|&b| b == b'(' || b == b'_' || b == b'<' || b.is_ascii_whitespace())
                .unwrap_or(false);
            if prev_ok && next_ok {
                let mut sig_end = i;
                while let Some(&sb) = code_only.get(sig_end) {
                    if sb == b'{' || sb == b';' {
                        break;
                    }
                    sig_end = sig_end.saturating_add(1);
                }
                if let Some(sig) = code_only.get(i..sig_end)
                    && sig_returns_result(sig)
                {
                    return true;
                }
            }
        }
        i = i.saturating_add(1);
    }
    false
}

fn sig_returns_result(sig: &[u8]) -> bool {
    let mut arrow_pos: Option<usize> = None;
    let mut i = 0usize;
    while let Some(&b) = sig.get(i) {
        if b == b'-' && sig.get(i.saturating_add(1)) == Some(&b'>') {
            arrow_pos = Some(i.saturating_add(2));
            break;
        }
        i = i.saturating_add(1);
    }
    let Some(ret_start) = arrow_pos else {
        return false;
    };
    let tail = sig.get(ret_start..).unwrap_or(&[]);
    let mut ret_end = tail.len();
    let mut j = 0usize;
    while j < tail.len() {
        let w_end = j.saturating_add(PAT_WHERE_WORD.len());
        if w_end <= tail.len() && tail.get(j..w_end) == Some(PAT_WHERE_WORD) {
            let p_ok = j == 0
                || tail
                    .get(j.saturating_sub(1))
                    .map(|&b| !is_ident_byte(b))
                    .unwrap_or(true);
            let n_ok = tail.get(w_end).map(|&b| !is_ident_byte(b)).unwrap_or(true);
            if p_ok && n_ok {
                ret_end = j;
                break;
            }
        }
        j = j.saturating_add(1);
    }
    let ret_ty = tail.get(..ret_end).unwrap_or(&[]);
    contains_bytes(ret_ty, PAT_RESULT_WORD)
}

fn check_crate_root_pub_order(rel: &str, code_only: &[u8], violations: &mut Vec<String>) {
    let Ok(text) = core::str::from_utf8(code_only) else {
        return;
    };
    let mut depth = 0usize;
    let mut in_use_tree = false;
    let mut stmt = String::new();
    let mut seen_mod = false;
    let mut last_use: Option<String> = None;
    let mut last_mod: Option<String> = None;

    for ch in text.chars() {
        if ch == '{' {
            if depth == 0 {
                let norm = normalize_ws(stmt.trim());
                if norm.starts_with("pub use ") || norm.starts_with("use ") {
                    in_use_tree = true;
                    stmt.push(ch);
                    depth = depth.saturating_add(1);
                    continue;
                }
                check_pub_decl_stmt(
                    rel,
                    stmt.trim(),
                    &mut seen_mod,
                    &mut last_use,
                    &mut last_mod,
                    violations,
                );
                stmt.clear();
            } else if in_use_tree {
                stmt.push(ch);
            }
            depth = depth.saturating_add(1);
            continue;
        }
        if ch == '}' {
            depth = depth.saturating_sub(1);
            if in_use_tree {
                stmt.push(ch);
                if depth == 0 {
                    in_use_tree = false;
                }
            } else if depth == 0 {
                stmt.clear();
            }
            continue;
        }
        if depth > 0 {
            if in_use_tree {
                stmt.push(ch);
            }
            continue;
        }
        if ch == ';' {
            check_pub_decl_stmt(
                rel,
                stmt.trim(),
                &mut seen_mod,
                &mut last_use,
                &mut last_mod,
                violations,
            );
            stmt.clear();
        } else {
            stmt.push(ch);
        }
    }
}

fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<&str>>().join(" ")
}

fn check_pub_decl_stmt(
    rel: &str,
    stmt: &str,
    seen_mod: &mut bool,
    last_use: &mut Option<String>,
    last_mod: &mut Option<String>,
    violations: &mut Vec<String>,
) {
    let compact = normalize_ws(stmt);
    if let Some(rest) = compact.strip_prefix("pub use ") {
        if *seen_mod {
            violations.push(format!(
                "{rel}: 公開宣言順序違反 (pub mod の後に pub use '{rest}')"
            ));
        }
        let key = String::from(rest.trim());
        if let Some(prev) = last_use
            && key < *prev
        {
            violations.push(format!(
                "{rel}: pub use ASCII 昇順違反 ('{prev}' -> '{key}')"
            ));
        }
        *last_use = Some(key);
    } else if let Some(rest) = compact.strip_prefix("pub mod ") {
        *seen_mod = true;
        let mod_name = rest
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches(';');
        if mod_name.is_empty() {
            return;
        }
        let key = String::from(mod_name);
        if let Some(prev) = last_mod
            && key < *prev
        {
            violations.push(format!(
                "{rel}: pub mod ASCII 昇順違反 ('{prev}' -> '{key}')"
            ));
        }
        *last_mod = Some(key);
    }
}

/// 監査項目 3〜7 および `.rs` 最大行数集計を実行します。
pub fn run_rust_audit(workspace_root: &PathBuf) -> Result<RustAuditSummary, String> {
    Console::write_line("=== [静的品質監査] 項目 3-7: Rust ソース品質・隔離・公開順序 ===");
    let entries = Directory::walk_dir_with_options(workspace_root, WalkOptions::default())
        .map_err(|e| format!("Rust ソース走査失敗: {e}"))?;

    let mut violations: Vec<String> = Vec::new();
    let mut rs_files: Vec<(String, usize)> = Vec::new();
    let mut max_rs_path = String::new();
    let mut max_rs_lines = 0usize;
    let mut seen_forbid: Vec<String> = Vec::new();
    let mut seen_pub_order: Vec<String> = Vec::new();

    for item in entries {
        if item.entry.is_dir() {
            continue;
        }
        let rel = normalize_rel_path(workspace_root.as_path(), item.entry.path());
        if should_skip_repo_rel(&rel) || !rel.ends_with(".rs") {
            continue;
        }
        let raw = match File::read_all_bytes(item.entry.path()) {
            Ok(b) => b,
            Err(e) => {
                violations.push(format!("{rel}: 読み取り失敗 ({e})"));
                continue;
            }
        };
        let Ok(text) = core::str::from_utf8(&raw) else {
            violations.push(format!("{rel}: 不正な UTF-8"));
            continue;
        };
        let line_count = text.lines().count();
        if line_count > MAX_RS_LINES {
            violations.push(format!(
                "{rel}: 行数上限超過 ({line_count} 行 > {MAX_RS_LINES} 行)"
            ));
        }
        if line_count > max_rs_lines {
            max_rs_lines = line_count;
            max_rs_path = rel.clone();
        }
        rs_files.push((rel.clone(), line_count));

        let code_with_attrs = strip_comments_and_literals(text);
        let code_only = strip_attributes(&code_with_attrs);

        if REQUIRED_FORBID_ROOTS.iter().any(|&r| r == rel.as_str()) {
            if contains_bytes(&code_with_attrs, PAT_FORBID_ATTR) {
                seen_forbid.push(rel.clone());
            } else {
                violations.push(format!("{rel}: 必須 forbid 属性が欠落しています"));
            }
        }

        if !rel.starts_with(PAL_DIR_PREFIX) {
            if contains_word_bytes(&code_with_attrs, PAT_UNSAFE_WORD) {
                violations.push(format!("{rel}: PAL 外で禁止キーワード検出"));
            }
            let no_ws = compact_no_ascii_ws(&code_with_attrs);
            for &(lbl, pat) in FORBIDDEN_OS_CFG {
                if contains_bytes(&no_ws, pat) {
                    violations.push(format!("{rel}: PAL 外で OS 条件分岐検出 ({lbl})"));
                }
            }
        }

        for &(lbl, pat) in FORBIDDEN_PANIC_TOKS {
            if contains_prefixed_token(&code_only, pat) {
                violations.push(format!("{rel}: パニック系禁止トークン検出 ({lbl})"));
            }
        }
        if has_direct_index_or_slice(&code_only) {
            violations.push(format!("{rel}: 直接添字または範囲スライス検出"));
        }
        if has_fn_returning_result(&code_only) {
            violations.push(format!("{rel}: Result を返す fn new* 検出"));
        }
        if PUB_ORDER_ROOTS.iter().any(|&r| r == rel.as_str()) {
            seen_pub_order.push(rel.clone());
            check_crate_root_pub_order(&rel, &code_only, &mut violations);
        }
    }

    for &req in &REQUIRED_FORBID_ROOTS {
        if !seen_forbid.iter().any(|s| s.as_str() == req) {
            violations.push(format!("{req}: ファイル未検出または必須属性欠落"));
        }
    }
    for &req in &PUB_ORDER_ROOTS {
        if !seen_pub_order.iter().any(|s| s.as_str() == req) {
            violations.push(format!("{req}: 公開順序監査対象ファイルが未検出です"));
        }
    }

    if !violations.is_empty() {
        return Err(format!(
            "Rust ソース静的品質監査で {} 件の違反が検出されました:\n  - {}",
            violations.len(),
            mask_sensitive_path(&violations.join("\n  - "))
        ));
    }

    rs_files.sort_by(|a, b| a.0.cmp(&b.0));
    Console::write_line(&format!(
        "[PASS] 監査 3-7/7: .rs {} ファイル / 最大 {max_rs_lines} 行 ({})",
        rs_files.len(),
        mask_sensitive_path(&max_rs_path)
    ));
    Ok(RustAuditSummary {
        rs_files,
        max_rs_path,
        max_rs_lines,
    })
}
