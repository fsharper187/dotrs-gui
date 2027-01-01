//! テキスト編集共通の UTF-8 境界安全プリミティブ・Undo/Redo 履歴・多色スパン解決。

use alloc::collections::VecDeque;
use alloc::string::String;

use crate::color::ColorBgra8;
use crate::reactive::TextColorSpan;
use crate::ui::types::IntoControlKey;

/// Undo 履歴に保持する最大エントリ件数。
pub const MAX_UNDO_ENTRIES: usize = 128;
/// Undo 履歴に保持する総バイト数の上限（4 MiB）。
pub const MAX_UNDO_TOTAL_BYTES: usize = 4 * 1024 * 1024;

pub(crate) struct RawControlKey(pub(crate) u64, pub(crate) bool);

impl IntoControlKey for RawControlKey {
    fn into_control_key(self) -> (u64, bool) {
        (self.0, self.1)
    }
}

pub(crate) const fn ordered_pair(a: usize, b: usize) -> (usize, usize) {
    if a <= b { (a, b) } else { (b, a) }
}

pub(crate) fn follow_scroll_axis(scroll: i32, pos: i32, span: i32, view: i32) -> i32 {
    if pos < scroll {
        pos
    } else if pos.saturating_add(span) > scroll.saturating_add(view) {
        pos.saturating_add(span).saturating_sub(view)
    } else {
        scroll
    }
}

impl TextColorSpan {
    /// 開始バイト・終了バイト・色から多色テキストスパンを構築します。
    pub const fn new(start_byte: u32, end_byte: u32, color: ColorBgra8) -> Self {
        Self {
            start_byte,
            end_byte,
            fg_bgra8: color.to_bytes(),
        }
    }

    /// このスパンの前景色を `ColorBgra8` として返します。
    pub const fn color(self) -> ColorBgra8 {
        ColorBgra8::from_bytes(self.fg_bgra8)
    }
}

/// 指定バイト位置以下で最大の有効な UTF-8 文字境界へ丸めます。
pub fn clamp_char_boundary_floor(text: &str, byte_idx: usize) -> usize {
    let mut pos = byte_idx.min(text.len());
    let mut steps = 0u8;
    while pos > 0 && steps < 4 && !text.is_char_boundary(pos) {
        pos = pos.saturating_sub(1);
        steps = steps.saturating_add(1);
    }
    if text.is_char_boundary(pos) { pos } else { 0 }
}

/// 直前の UTF-8 文字開始境界を返します（先頭時は `0`）。
pub fn prev_char_boundary(text: &str, byte_idx: usize) -> usize {
    let c = clamp_char_boundary_floor(text, byte_idx);
    text.get(..c)
        .and_then(|p| p.char_indices().next_back().map(|(i, _)| i))
        .unwrap_or(0)
}

/// 直後の UTF-8 文字終了境界を返します（末尾時は `text.len()`）。
pub fn next_char_boundary(text: &str, byte_idx: usize) -> usize {
    let c = clamp_char_boundary_floor(text, byte_idx);
    text.get(c..)
        .and_then(|s| s.chars().next().map(|ch| c.saturating_add(ch.len_utf8())))
        .unwrap_or(text.len())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Whitespace,
    AsciiWord,
    Hiragana,
    Katakana,
    Kanji,
    Symbol,
}

const fn classify_word_char(ch: char) -> CharClass {
    if ch.is_whitespace() {
        CharClass::Whitespace
    } else if ch.is_ascii_alphanumeric() || ch == '_' {
        CharClass::AsciiWord
    } else if matches!(ch, '\u{3040}'..='\u{309F}') {
        CharClass::Hiragana
    } else if matches!(ch, '\u{30A0}'..='\u{30FF}' | '\u{FF66}'..='\u{FF9F}') {
        CharClass::Katakana
    } else if matches!(ch, '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}') {
        CharClass::Kanji
    } else {
        CharClass::Symbol
    }
}

/// ダブルクリック選択や単語単位移動に用いる連続文字種クラス範囲 `(start, end)` を返します。
pub fn word_boundaries_at(text: &str, byte_idx: usize) -> (usize, usize) {
    let c = clamp_char_boundary_floor(text, byte_idx);
    let Some(ch) = text
        .get(c..)
        .and_then(|s| s.chars().next())
        .or_else(|| text.get(..c).and_then(|s| s.chars().next_back()))
    else {
        return (0, 0);
    };
    let cls = classify_word_char(ch);
    let mut start = c;
    if let Some(prefix) = text.get(..c) {
        for (idx, sc) in prefix.char_indices().rev() {
            if classify_word_char(sc) != cls {
                break;
            }
            start = idx;
        }
    }
    let mut end = c;
    if let Some(suffix) = text.get(c..) {
        for (rel, sc) in suffix.char_indices() {
            if classify_word_char(sc) != cls {
                break;
            }
            end = c.saturating_add(rel).saturating_add(sc.len_utf8());
        }
    }
    (start, end)
}

/// 単語単位で左へ移動した先の UTF-8 バイト位置を返します。
pub fn move_word_left(text: &str, byte_idx: usize) -> usize {
    let mut pos = clamp_char_boundary_floor(text, byte_idx);
    while pos > 0 {
        let prev = prev_char_boundary(text, pos);
        let ws = text
            .get(prev..pos)
            .and_then(|s| s.chars().next())
            .is_some_and(char::is_whitespace);
        if !ws {
            break;
        }
        pos = prev;
    }
    if pos == 0 {
        0
    } else {
        word_boundaries_at(text, prev_char_boundary(text, pos)).0
    }
}

/// 単語単位で右へ移動した先の UTF-8 バイト位置を返します。
pub fn move_word_right(text: &str, byte_idx: usize) -> usize {
    let mut pos = clamp_char_boundary_floor(text, byte_idx);
    while pos < text.len() {
        let next = next_char_boundary(text, pos);
        let ws = text
            .get(pos..next)
            .and_then(|s| s.chars().next())
            .is_some_and(char::is_whitespace);
        if !ws {
            break;
        }
        pos = next;
    }
    if pos >= text.len() {
        text.len()
    } else {
        word_boundaries_at(text, pos).1
    }
}

/// UTF-8 境界を安全に検証し、範囲置換した新文字列と挿入後キャレット位置を返します。
pub fn replace_byte_range_safe(
    text: &str,
    range_start: usize,
    range_end: usize,
    insert: &str,
) -> (String, usize) {
    let (lo_raw, hi_raw) = ordered_pair(range_start, range_end);
    let lo = clamp_char_boundary_floor(text, lo_raw);
    let hi = clamp_char_boundary_floor(text, hi_raw);
    let prefix = text.get(..lo).unwrap_or("");
    let suffix = text.get(hi..).unwrap_or("");
    let mut out = String::with_capacity(
        prefix
            .len()
            .saturating_add(insert.len())
            .saturating_add(suffix.len()),
    );
    out.push_str(prefix);
    out.push_str(insert);
    out.push_str(suffix);
    (out, lo.saturating_add(insert.len()))
}

/// 1 行入力用に改行と制御文字を除去（`\t` は半角空白へ置換）します。
pub fn sanitize_single_line(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\r' | '\n' | '\x7F' => {}
            '\t' => out.push(' '),
            c if c < ' ' => {}
            c => out.push(c),
        }
    }
    out
}

/// 複数行入力用に改行コードを LF (`\n`) へ正規化し、不要な制御文字を除去します。
pub fn sanitize_multiline_lf(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                out.push('\n');
            }
            '\n' | '\t' => out.push(ch),
            '\x7F' => {}
            c if c < ' ' => {}
            c => out.push(c),
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct UndoSnapshot {
    text: String,
    caret_byte: usize,
    anchor_byte: usize,
}

impl UndoSnapshot {
    fn approx_bytes(&self) -> usize {
        self.text.len().saturating_add(16)
    }
}

fn trim_quota(entries: &mut VecDeque<UndoSnapshot>, total_bytes: &mut usize) {
    while entries.len() > MAX_UNDO_ENTRIES || *total_bytes > MAX_UNDO_TOTAL_BYTES {
        let Some(evicted) = entries.pop_front() else {
            *total_bytes = 0;
            break;
        };
        *total_bytes = total_bytes.saturating_sub(evicted.approx_bytes());
    }
}

/// 件数・総バイト数のクォータ付き Undo / Redo スタックです。
#[derive(Clone, Debug, Default)]
pub struct TextUndoStack {
    undo_entries: VecDeque<UndoSnapshot>,
    undo_bytes: usize,
    redo_entries: VecDeque<UndoSnapshot>,
    redo_bytes: usize,
}

impl TextUndoStack {
    /// 空の履歴スタックを生成します。
    pub const fn new() -> Self {
        Self {
            undo_entries: VecDeque::new(),
            undo_bytes: 0,
            redo_entries: VecDeque::new(),
            redo_bytes: 0,
        }
    }

    pub fn clear(&mut self) {
        self.undo_entries.clear();
        self.undo_bytes = 0;
        self.redo_entries.clear();
        self.redo_bytes = 0;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_entries.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_entries.is_empty()
    }

    pub fn undo_len(&self) -> usize {
        self.undo_entries.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo_entries.len()
    }

    /// 編集直前のスナップショットを Undo スタックへ積み、Redo スタックを消去します。
    pub fn push_undo(&mut self, text: &str, caret_byte: usize, anchor_byte: usize) {
        let snap = UndoSnapshot {
            text: String::from(text),
            caret_byte,
            anchor_byte,
        };
        self.undo_bytes = self.undo_bytes.saturating_add(snap.approx_bytes());
        self.undo_entries.push_back(snap);
        self.redo_entries.clear();
        self.redo_bytes = 0;
        trim_quota(&mut self.undo_entries, &mut self.undo_bytes);
    }

    /// Undo を 1 ステップ実行します。
    pub fn undo(
        &mut self,
        current_text: &str,
        current_caret: usize,
        current_anchor: usize,
    ) -> Option<(String, usize, usize)> {
        self.step(false, current_text, current_caret, current_anchor)
    }

    /// Redo を 1 ステップ実行します。
    pub fn redo(
        &mut self,
        current_text: &str,
        current_caret: usize,
        current_anchor: usize,
    ) -> Option<(String, usize, usize)> {
        self.step(true, current_text, current_caret, current_anchor)
    }

    fn step(
        &mut self,
        is_redo: bool,
        cur_text: &str,
        cur_caret: usize,
        cur_anchor: usize,
    ) -> Option<(String, usize, usize)> {
        let (src, src_b, dst, dst_b) = if is_redo {
            (
                &mut self.redo_entries,
                &mut self.redo_bytes,
                &mut self.undo_entries,
                &mut self.undo_bytes,
            )
        } else {
            (
                &mut self.undo_entries,
                &mut self.undo_bytes,
                &mut self.redo_entries,
                &mut self.redo_bytes,
            )
        };
        let target = src.pop_back()?;
        *src_b = src_b.saturating_sub(target.approx_bytes());
        let saved = UndoSnapshot {
            text: String::from(cur_text),
            caret_byte: cur_caret,
            anchor_byte: cur_anchor,
        };
        *dst_b = dst_b.saturating_add(saved.approx_bytes());
        dst.push_back(saved);
        trim_quota(dst, dst_b);
        Some((target.text, target.caret_byte, target.anchor_byte))
    }
}

/// カラースパン配列が `start_byte` 昇順かつ非重複かを判定します。
pub fn is_color_spans_sorted_disjoint(spans: &[TextColorSpan]) -> bool {
    let mut prev_end = 0u32;
    for (idx, span) in spans.iter().enumerate() {
        if idx > 0 && span.start_byte < prev_end {
            return false;
        }
        prev_end = span.end_byte.max(span.start_byte);
    }
    true
}

/// 事前判定済みフラグを用いて文字単位の前景色を解決します（昇順非重複時は O(log M)）。
pub fn resolve_span_color_prechecked(
    byte_offset: u32,
    spans: &[TextColorSpan],
    sorted_disjoint: bool,
    default_color: ColorBgra8,
) -> ColorBgra8 {
    if spans.is_empty() {
        return default_color;
    }
    let idx = spans.partition_point(|s| s.start_byte <= byte_offset);
    if let Some(prev) = idx.checked_sub(1).and_then(|i| spans.get(i))
        && prev.start_byte <= byte_offset
        && byte_offset < prev.end_byte
    {
        return prev.color();
    }
    if sorted_disjoint {
        return default_color;
    }
    spans
        .iter()
        .rev()
        .find(|s| s.start_byte <= byte_offset && byte_offset < s.end_byte)
        .map(|s| s.color())
        .unwrap_or(default_color)
}

/// 指定バイト位置の多色スパン前景色を解決します（昇順時は二分探索、未ソート時は線形フォールバック）。
pub fn resolve_span_color(
    byte_offset: u32,
    spans: &[TextColorSpan],
    default_color: ColorBgra8,
) -> ColorBgra8 {
    resolve_span_color_prechecked(
        byte_offset,
        spans,
        is_color_spans_sorted_disjoint(spans),
        default_color,
    )
}
