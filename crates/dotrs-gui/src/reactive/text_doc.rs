//! 大容量テキスト・Undo/Redo 履歴・多色スパン・選択状態を共有する `TextDoc` です。

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;
use core::sync::atomic::{AtomicU64, Ordering};

use dotrs::System::Threading::Mutex;

use crate::error::{GuiError, GuiErrorKind, GuiResult};
use crate::reactive::signal::{Signal, SignalId, notify_reactive_dirty};

/// Undo 履歴として保持する最大エントリ件数です。
const MAX_UNDO_ENTRIES: usize = 256;
/// Undo 履歴として保持する最大メモリ目安（4 MiB）です。
const MAX_UNDO_BYTES: usize = 4 * 1024 * 1024;

/// シンタックスハイライト等で使用する多色テキストスパンです。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextColorSpan {
    pub start_byte: u32,
    pub end_byte: u32,
    pub fg_bgra8: [u8; 4],
}

/// テキスト文書内の通常選択または矩形選択状態です。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextSelection {
    pub anchor_byte: usize,
    pub active_byte: usize,
    pub is_rectangular: bool,
}

impl TextSelection {
    /// 指定バイト位置のキャレット選択を構築します。
    pub const fn caret(byte_offset: usize) -> Self {
        Self {
            anchor_byte: byte_offset,
            active_byte: byte_offset,
            is_rectangular: false,
        }
    }

    /// `(開始, 終了)` の昇順バイト範囲を返します。
    pub fn ordered_range(self) -> (usize, usize) {
        if self.anchor_byte <= self.active_byte {
            (self.anchor_byte, self.active_byte)
        } else {
            (self.active_byte, self.anchor_byte)
        }
    }

    /// 選択範囲が空（キャレットのみ）の場合に `true` を返します。
    pub const fn is_empty(self) -> bool {
        self.anchor_byte == self.active_byte
    }
}

struct TextEditEntry {
    start_byte: usize,
    removed: String,
    inserted: String,
    prev_selection: TextSelection,
    next_selection: TextSelection,
}

impl TextEditEntry {
    fn approx_bytes(&self) -> usize {
        self.removed.len().saturating_add(self.inserted.len())
    }
}

struct TextDocInner {
    text: String,
    selection: TextSelection,
    color_spans: Vec<TextColorSpan>,
    undo_stack: VecDeque<TextEditEntry>,
    undo_total_bytes: usize,
    redo_stack: Vec<TextEditEntry>,
    redo_total_bytes: usize,
}

struct TextDocShared {
    id: SignalId,
    generation: AtomicU64,
    inner: Mutex<TextDocInner>,
}

/// 編集履歴・選択範囲・多色スパンを世代管理下でゼロコピー共有するテキスト文書です。
pub struct TextDoc {
    shared: Arc<TextDocShared>,
}

impl Clone for TextDoc {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl Default for TextDoc {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for TextDoc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = f.debug_struct("TextDoc");
        s.field("id", &self.shared.id);
        s.field("generation", &self.generation());
        match self.shared.inner.try_lock() {
            Some(guard) => {
                s.field("len_bytes", &guard.text.len());
                s.field("selection", &guard.selection);
                s.field("color_spans", &guard.color_spans.len());
                s.field("undo_depth", &guard.undo_stack.len());
                s.field("redo_depth", &guard.redo_stack.len());
            }
            None => {
                s.field("state", &format_args!("<locked>"));
            }
        }
        s.finish()
    }
}

fn clamp_byte_to_boundary(text: &str, offset: usize) -> usize {
    let mut pos = offset.min(text.len());
    while pos > 0 && !text.is_char_boundary(pos) {
        pos = pos.saturating_sub(1);
    }
    pos
}

fn clamp_selection(text: &str, selection: TextSelection) -> TextSelection {
    TextSelection {
        anchor_byte: clamp_byte_to_boundary(text, selection.anchor_byte),
        active_byte: clamp_byte_to_boundary(text, selection.active_byte),
        is_rectangular: selection.is_rectangular,
    }
}

fn splice_utf8(
    current: &str,
    start_byte: usize,
    end_byte: usize,
    insert: &str,
) -> GuiResult<(String, String)> {
    if start_byte > end_byte || end_byte > current.len() {
        return Err(GuiError::from_static(
            GuiErrorKind::PayloadOutOfBounds,
            "テキスト編集範囲が文字列長を超えているか逆転しています",
        ));
    }
    if !current.is_char_boundary(start_byte) || !current.is_char_boundary(end_byte) {
        return Err(GuiError::from_static(
            GuiErrorKind::PayloadOutOfBounds,
            "テキスト編集範囲が UTF-8 文字境界に一致しません",
        ));
    }
    let prefix = current.get(..start_byte).ok_or_else(|| {
        GuiError::from_static(
            GuiErrorKind::PayloadOutOfBounds,
            "テキスト前方範囲の取得に失敗しました",
        )
    })?;
    let middle = current.get(start_byte..end_byte).ok_or_else(|| {
        GuiError::from_static(
            GuiErrorKind::PayloadOutOfBounds,
            "テキスト置換対象範囲の取得に失敗しました",
        )
    })?;
    let suffix = current.get(end_byte..).ok_or_else(|| {
        GuiError::from_static(
            GuiErrorKind::PayloadOutOfBounds,
            "テキスト後方範囲の取得に失敗しました",
        )
    })?;
    let removed = String::from(middle);
    let capacity = prefix
        .len()
        .saturating_add(insert.len())
        .saturating_add(suffix.len());
    let mut next = String::with_capacity(capacity);
    next.push_str(prefix);
    next.push_str(insert);
    next.push_str(suffix);
    Ok((removed, next))
}

fn trim_undo_quota(inner: &mut TextDocInner) {
    while inner.undo_stack.len() > MAX_UNDO_ENTRIES || inner.undo_total_bytes > MAX_UNDO_BYTES {
        if let Some(evicted) = inner.undo_stack.pop_front() {
            inner.undo_total_bytes = inner
                .undo_total_bytes
                .saturating_sub(evicted.approx_bytes());
        } else {
            inner.undo_total_bytes = 0;
            break;
        }
    }
}

fn push_undo_entry(inner: &mut TextDocInner, entry: TextEditEntry) {
    inner.undo_total_bytes = inner.undo_total_bytes.saturating_add(entry.approx_bytes());
    inner.undo_stack.push_back(entry);
    trim_undo_quota(inner);
}

fn clear_redo_stack(inner: &mut TextDocInner) {
    inner.redo_stack.clear();
    inner.redo_total_bytes = 0;
}

impl TextDoc {
    /// 空のテキスト文書（初期世代 `1`）を生成します。
    pub fn new() -> Self {
        Self::from_text("")
    }

    /// 指定文字列で初期化されたテキスト文書（初期世代 `1`）を生成します。
    pub fn from_text(text: &str) -> Self {
        let initial = String::from(text);
        let caret = initial.len();
        Self {
            shared: Arc::new(TextDocShared {
                id: SignalId::allocate(),
                generation: AtomicU64::new(1),
                inner: Mutex::new(TextDocInner {
                    text: initial,
                    selection: TextSelection::caret(caret),
                    color_spans: Vec::new(),
                    undo_stack: VecDeque::new(),
                    undo_total_bytes: 0,
                    redo_stack: Vec::new(),
                    redo_total_bytes: 0,
                }),
            }),
        }
    }

    /// この `TextDoc` の固定識別子を返します。
    pub fn id(&self) -> SignalId {
        self.shared.id
    }

    /// 現在の世代番号を返します。
    pub fn generation(&self) -> u64 {
        self.shared.generation.load(Ordering::Acquire)
    }

    /// 現在のテキストバイト長を返します。
    pub fn len_bytes(&self) -> usize {
        let guard = self.shared.inner.lock();
        guard.text.len()
    }

    /// 現在のテキストが空であれば `true` を返します。
    pub fn is_empty(&self) -> bool {
        let guard = self.shared.inner.lock();
        guard.text.is_empty()
    }

    /// 現在のテキスト全文を複製して返します。
    pub fn text(&self) -> String {
        let guard = self.shared.inner.lock();
        guard.text.clone()
    }

    /// ロック下で現在のテキスト文字列参照をクロージャへ渡します。
    pub fn with_text<R>(&self, f: impl FnOnce(&str) -> R) -> R {
        let guard = self.shared.inner.lock();
        f(guard.text.as_str())
    }

    /// 文書を空にします（Undo 履歴に全範囲削除を記録し、ロック解放後に通知します）。
    pub fn clear(&self) {
        let changed = {
            let mut inner = self.shared.inner.lock();
            if inner.text.is_empty() && inner.color_spans.is_empty() && inner.selection.is_empty() {
                false
            } else {
                if !inner.text.is_empty() {
                    let removed = core::mem::take(&mut inner.text);
                    let prev_selection = inner.selection;
                    let entry = TextEditEntry {
                        start_byte: 0,
                        removed,
                        inserted: String::new(),
                        prev_selection,
                        next_selection: TextSelection::caret(0),
                    };
                    push_undo_entry(&mut inner, entry);
                    clear_redo_stack(&mut inner);
                }
                inner.selection = TextSelection::caret(0);
                inner.color_spans.clear();
                self.shared.generation.fetch_add(1, Ordering::AcqRel);
                true
            }
        };
        if changed {
            notify_reactive_dirty();
        }
    }

    /// 文書全体を置換して Undo/Redo 履歴をリセットし、ロック解放後に通知します。
    pub fn set_text(&self, text: impl Into<String>) {
        let next = text.into();
        {
            let mut inner = self.shared.inner.lock();
            let end_byte = next.len();
            inner.text = next;
            inner.selection = TextSelection::caret(end_byte);
            inner.color_spans.clear();
            inner.undo_stack.clear();
            inner.undo_total_bytes = 0;
            clear_redo_stack(&mut inner);
            self.shared.generation.fetch_add(1, Ordering::AcqRel);
        }
        notify_reactive_dirty();
    }

    /// UTF-8 境界を検証した上でバイト範囲を置換し、Undo 履歴へ記録します。
    pub fn try_replace_range(
        &self,
        start_byte: usize,
        end_byte: usize,
        insert: &str,
    ) -> GuiResult<()> {
        {
            let mut inner = self.shared.inner.lock();
            let (removed, next_text) = splice_utf8(&inner.text, start_byte, end_byte, insert)?;
            let prev_selection = inner.selection;
            let next_selection = TextSelection::caret(start_byte.saturating_add(insert.len()));
            let entry = TextEditEntry {
                start_byte,
                removed,
                inserted: String::from(insert),
                prev_selection,
                next_selection,
            };
            inner.text = next_text;
            inner.selection = next_selection;
            push_undo_entry(&mut inner, entry);
            clear_redo_stack(&mut inner);
            self.shared.generation.fetch_add(1, Ordering::AcqRel);
        }
        notify_reactive_dirty();
        Ok(())
    }

    /// Undo 可能な履歴が存在すれば `true` を返します。
    pub fn can_undo(&self) -> bool {
        let inner = self.shared.inner.lock();
        !inner.undo_stack.is_empty()
    }

    /// Redo 可能な履歴が存在すれば `true` を返します。
    pub fn can_redo(&self) -> bool {
        let inner = self.shared.inner.lock();
        !inner.redo_stack.is_empty()
    }

    /// 直前の編集操作を取り消します。成功時はロック解放後に通知して `true` を返します。
    pub fn undo(&self) -> bool {
        let applied = {
            let mut inner = self.shared.inner.lock();
            let Some(entry) = inner.undo_stack.pop_back() else {
                return false;
            };
            inner.undo_total_bytes = inner.undo_total_bytes.saturating_sub(entry.approx_bytes());
            let end_byte = entry.start_byte.saturating_add(entry.inserted.len());
            if let Ok((_, next_text)) =
                splice_utf8(&inner.text, entry.start_byte, end_byte, &entry.removed)
            {
                inner.text = next_text;
                inner.selection = clamp_selection(&inner.text, entry.prev_selection);
                inner.redo_total_bytes =
                    inner.redo_total_bytes.saturating_add(entry.approx_bytes());
                inner.redo_stack.push(entry);
                self.shared.generation.fetch_add(1, Ordering::AcqRel);
                true
            } else {
                false
            }
        };
        if applied {
            notify_reactive_dirty();
        }
        applied
    }

    /// 取り消した直前の編集操作をやり直します。成功時はロック解放後に通知して `true` を返します。
    pub fn redo(&self) -> bool {
        let applied = {
            let mut inner = self.shared.inner.lock();
            let Some(entry) = inner.redo_stack.pop() else {
                return false;
            };
            inner.redo_total_bytes = inner.redo_total_bytes.saturating_sub(entry.approx_bytes());
            let end_byte = entry.start_byte.saturating_add(entry.removed.len());
            if let Ok((_, next_text)) =
                splice_utf8(&inner.text, entry.start_byte, end_byte, &entry.inserted)
            {
                inner.text = next_text;
                inner.selection = clamp_selection(&inner.text, entry.next_selection);
                push_undo_entry(&mut inner, entry);
                self.shared.generation.fetch_add(1, Ordering::AcqRel);
                true
            } else {
                false
            }
        };
        if applied {
            notify_reactive_dirty();
        }
        applied
    }

    /// 現在の選択状態を返します。
    pub fn selection(&self) -> TextSelection {
        let inner = self.shared.inner.lock();
        inner.selection
    }

    /// 選択状態をテキスト長・UTF-8 文字境界へクランプして更新します。
    pub fn set_selection(&self, selection: TextSelection) {
        let changed = {
            let mut inner = self.shared.inner.lock();
            let clamped = clamp_selection(&inner.text, selection);
            if inner.selection == clamped {
                false
            } else {
                inner.selection = clamped;
                self.shared.generation.fetch_add(1, Ordering::AcqRel);
                true
            }
        };
        if changed {
            notify_reactive_dirty();
        }
    }

    /// 空でない多色スパンのみを開始バイト昇順にソートして格納し、ロック解放後に通知します。
    pub fn set_color_spans(&self, mut spans: Vec<TextColorSpan>) {
        spans.retain(|span| span.start_byte < span.end_byte);
        spans.sort_by_key(|span| span.start_byte);
        {
            let mut inner = self.shared.inner.lock();
            inner.color_spans = spans;
            self.shared.generation.fetch_add(1, Ordering::AcqRel);
        }
        notify_reactive_dirty();
    }

    /// ロック下で現在の多色スパン配列参照をクロージャへ渡します。
    pub fn with_color_spans<R>(&self, f: impl FnOnce(&[TextColorSpan]) -> R) -> R {
        let inner = self.shared.inner.lock();
        f(inner.color_spans.as_slice())
    }
}

impl Signal<TextDoc> {
    /// 内部の `TextDoc::clear` へ委譲し、変更があった場合のみ自身の世代番号も進めます。
    pub fn clear(&self) {
        let doc = self.with(Clone::clone);
        let before = doc.generation();
        doc.clear();
        if doc.generation() != before {
            self.bump_generation();
        }
    }

    /// 内部の `TextDoc::set_text` へ委譲し、自身の世代番号も進めます。
    pub fn set_text(&self, text: impl Into<String>) {
        let doc = self.with(Clone::clone);
        doc.set_text(text);
        self.bump_generation();
    }

    /// 内部の `TextDoc::text` へ委譲して全文を複製して返します。
    pub fn text(&self) -> String {
        let doc = self.with(Clone::clone);
        doc.text()
    }
}
