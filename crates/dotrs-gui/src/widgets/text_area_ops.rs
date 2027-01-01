//! `TextArea` 向けゼロコピー文書抽象・通常/矩形選択モデル・一括編集ヘルパ。

use alloc::string::String;
use alloc::vec::Vec;

use dotrs_font::TextGridLayout;
use dotrs_gui_pal::{KeyCode, KeyMod};

use crate::error::GuiResult;
use crate::reactive::{Signal, TextColorSpan, TextDoc, TextSelection};
use crate::widgets::text_edit_core::{
    TextUndoStack, clamp_char_boundary_floor, move_word_left, move_word_right, next_char_boundary,
    ordered_pair, prev_char_boundary, replace_byte_range_safe, sanitize_multiline_lf,
};
use crate::widgets::text_rect_edit::{
    build_rect_delete_patch, build_rect_insert_patch, extend_rect_selection, extract_rect_text,
    rect_from_mode,
};

/// `TextArea` の選択モード（通常ストリーム選択／`Alt` 矩形ブロック選択）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextSelectionMode {
    #[default]
    Stream,
    RectangularBlock {
        anchor_row: u32,
        anchor_col: u32,
        active_row: u32,
        active_col: u32,
    },
}

/// `&TextDoc`・`&Signal<TextDoc>`・`&Signal<String>` を統一的に扱うゼロコピー文書境界。
pub trait TextAreaDoc {
    fn doc_key_id(&self) -> u64;
    fn revision(&self) -> u64;
    fn with_text<R, F: FnOnce(&str) -> R>(&self, f: F) -> R;
    fn with_text_and_spans<R, F: FnOnce(&str, &[TextColorSpan]) -> R>(&self, f: F) -> R;
    fn copy_color_spans(&self, out: &mut Vec<TextColorSpan>);
    fn try_replace_range(&self, start_byte: usize, end_byte: usize, insert: &str) -> GuiResult<()>;
    fn has_builtin_history(&self) -> bool {
        true
    }
    fn undo(&self) -> bool;
    fn redo(&self) -> bool;
    fn set_selection(&self, selection: TextSelection);
    fn set_plain_text(&self, text: String) {
        let len = self.with_text(|s| s.len());
        let _ = self.try_replace_range(0, len, &text);
    }
}

impl TextAreaDoc for &TextDoc {
    fn doc_key_id(&self) -> u64 {
        self.id().raw()
    }
    fn revision(&self) -> u64 {
        self.generation()
    }
    fn with_text<R, F: FnOnce(&str) -> R>(&self, f: F) -> R {
        TextDoc::with_text(self, f)
    }
    fn with_text_and_spans<R, F: FnOnce(&str, &[TextColorSpan]) -> R>(&self, f: F) -> R {
        let spans = self.with_color_spans(|s| s.to_vec());
        TextDoc::with_text(self, |t| f(t, &spans))
    }
    fn copy_color_spans(&self, out: &mut Vec<TextColorSpan>) {
        self.with_color_spans(|s| {
            out.clear();
            out.extend_from_slice(s);
        });
    }
    fn try_replace_range(&self, start: usize, end: usize, insert: &str) -> GuiResult<()> {
        TextDoc::try_replace_range(self, start, end, insert)
    }
    fn undo(&self) -> bool {
        TextDoc::undo(self)
    }
    fn redo(&self) -> bool {
        TextDoc::redo(self)
    }
    fn set_selection(&self, selection: TextSelection) {
        TextDoc::set_selection(self, selection);
    }
}

impl TextAreaDoc for &Signal<TextDoc> {
    fn doc_key_id(&self) -> u64 {
        self.id().raw()
    }
    fn revision(&self) -> u64 {
        let doc_gen = self.with(|d| d.generation());
        self.generation()
            .wrapping_mul(0x517C_C1B7_2722_0A95)
            .wrapping_add(doc_gen)
    }
    fn with_text<R, F: FnOnce(&str) -> R>(&self, f: F) -> R {
        self.with(Clone::clone).with_text(f)
    }
    fn with_text_and_spans<R, F: FnOnce(&str, &[TextColorSpan]) -> R>(&self, f: F) -> R {
        let doc = self.with(Clone::clone);
        let spans = doc.with_color_spans(|s| s.to_vec());
        doc.with_text(|t| f(t, &spans))
    }
    fn copy_color_spans(&self, out: &mut Vec<TextColorSpan>) {
        self.with(Clone::clone).with_color_spans(|s| {
            out.clear();
            out.extend_from_slice(s);
        });
    }
    fn try_replace_range(&self, start: usize, end: usize, insert: &str) -> GuiResult<()> {
        let doc = self.with(Clone::clone);
        let before = doc.generation();
        let res = doc.try_replace_range(start, end, insert);
        if doc.generation() != before {
            self.bump_generation();
        }
        res
    }
    fn undo(&self) -> bool {
        let ok = self.with(Clone::clone).undo();
        if ok {
            self.bump_generation();
        }
        ok
    }
    fn redo(&self) -> bool {
        let ok = self.with(Clone::clone).redo();
        if ok {
            self.bump_generation();
        }
        ok
    }
    fn set_selection(&self, selection: TextSelection) {
        let doc = self.with(Clone::clone);
        let before = doc.generation();
        doc.set_selection(selection);
        if doc.generation() != before {
            self.bump_generation();
        }
    }
}

impl TextAreaDoc for &Signal<String> {
    fn doc_key_id(&self) -> u64 {
        self.id().raw()
    }
    fn revision(&self) -> u64 {
        self.generation()
    }
    fn with_text<R, F: FnOnce(&str) -> R>(&self, f: F) -> R {
        self.with(|s| f(s.as_str()))
    }
    fn with_text_and_spans<R, F: FnOnce(&str, &[TextColorSpan]) -> R>(&self, f: F) -> R {
        self.with(|s| f(s.as_str(), &[]))
    }
    fn copy_color_spans(&self, out: &mut Vec<TextColorSpan>) {
        out.clear();
    }
    fn try_replace_range(&self, start: usize, end: usize, insert: &str) -> GuiResult<()> {
        self.update(|s| *s = replace_byte_range_safe(s, start, end, insert).0);
        Ok(())
    }
    fn has_builtin_history(&self) -> bool {
        false
    }
    fn undo(&self) -> bool {
        false
    }
    fn redo(&self) -> bool {
        false
    }
    fn set_selection(&self, _selection: TextSelection) {}
    fn set_plain_text(&self, text: String) {
        self.set(text);
    }
}

pub(crate) struct TaEditState {
    pub(crate) caret_byte: usize,
    pub(crate) anchor_byte: usize,
    pub(crate) preferred_col: Option<u32>,
    pub(crate) selection_mode: TextSelectionMode,
    pub(crate) fallback_undo: TextUndoStack,
}

impl Default for TaEditState {
    fn default() -> Self {
        Self {
            caret_byte: 0,
            anchor_byte: 0,
            preferred_col: None,
            selection_mode: TextSelectionMode::Stream,
            fallback_undo: TextUndoStack::new(),
        }
    }
}

impl TaEditState {
    pub(crate) fn stream_sel(&self) -> (usize, usize) {
        ordered_pair(self.anchor_byte, self.caret_byte)
    }

    pub(crate) fn set_caret(&mut self, byte: usize, keep_anchor: bool, keep_pref_col: bool) {
        self.caret_byte = byte;
        if !keep_anchor {
            self.anchor_byte = byte;
        }
        if !keep_pref_col {
            self.preferred_col = None;
        }
    }

    pub(crate) fn apply_replace<D: TextAreaDoc>(
        &mut self,
        doc: &D,
        lo: usize,
        hi: usize,
        ins: &str,
    ) -> bool {
        let (l_raw, h_raw) = ordered_pair(lo, hi);
        if doc.has_builtin_history() {
            let (l, h) = doc.with_text(|t| {
                (
                    clamp_char_boundary_floor(t, l_raw),
                    clamp_char_boundary_floor(t, h_raw),
                )
            });
            if (l == h && ins.is_empty()) || doc.try_replace_range(l, h, ins).is_err() {
                return false;
            }
            self.set_caret(l.saturating_add(ins.len()), false, false);
            return true;
        }
        let cur = doc.with_text(|s| String::from(s));
        let l = clamp_char_boundary_floor(&cur, l_raw);
        let h = clamp_char_boundary_floor(&cur, h_raw);
        if l == h && ins.is_empty() {
            return false;
        }
        self.fallback_undo
            .push_undo(&cur, self.caret_byte, self.anchor_byte);
        let (next, next_caret) = replace_byte_range_safe(&cur, l, h, ins);
        doc.set_plain_text(next);
        self.set_caret(next_caret, false, false);
        true
    }

    pub(crate) fn apply_history<D: TextAreaDoc>(&mut self, doc: &D, is_redo: bool) -> bool {
        let ok = if doc.has_builtin_history() {
            let r = if is_redo { doc.redo() } else { doc.undo() };
            if r {
                doc.with_text(|t| {
                    self.caret_byte = clamp_char_boundary_floor(t, self.caret_byte);
                    self.anchor_byte = clamp_char_boundary_floor(t, self.anchor_byte);
                });
            }
            r
        } else {
            let cur = doc.with_text(|s| String::from(s));
            let res = if is_redo {
                self.fallback_undo
                    .redo(&cur, self.caret_byte, self.anchor_byte)
            } else {
                self.fallback_undo
                    .undo(&cur, self.caret_byte, self.anchor_byte)
            };
            if let Some((next, c, a)) = res {
                self.caret_byte = clamp_char_boundary_floor(&next, c);
                self.anchor_byte = clamp_char_boundary_floor(&next, a);
                doc.set_plain_text(next);
                true
            } else {
                false
            }
        };
        if ok {
            self.selection_mode = TextSelectionMode::Stream;
            self.preferred_col = None;
        }
        ok
    }

    pub(crate) fn apply_edit<D: TextAreaDoc>(
        &mut self,
        doc: &D,
        grid: &TextGridLayout,
        insert: Option<(&str, bool)>,
        is_bs: bool,
        single_if_empty: bool,
    ) -> bool {
        if let Some(norm) = rect_from_mode(self.selection_mode) {
            let patch = doc.with_text(|t| match insert {
                Some((s, adv)) => build_rect_insert_patch(t, grid, norm, s, adv),
                None => build_rect_delete_patch(t, grid, norm, is_bs, single_if_empty),
            });
            if let Some(p) = patch
                && self.apply_replace(doc, p.start_byte, p.end_byte, &p.replacement)
            {
                let (anchor_row, anchor_col, active_row, active_col) = p.next_rect;
                self.selection_mode = TextSelectionMode::RectangularBlock {
                    anchor_row,
                    anchor_col,
                    active_row,
                    active_col,
                };
                self.set_caret(p.next_caret_byte_hint, false, false);
                return true;
            }
            return false;
        }
        let (lo, hi) = self.stream_sel();
        if let Some((s, _)) = insert {
            return self.apply_replace(doc, lo, hi, s);
        }
        if lo < hi {
            return self.apply_replace(doc, lo, hi, "");
        }
        if !single_if_empty {
            return false;
        }
        let (dl, dh) = doc.with_text(|t| {
            if is_bs {
                (prev_char_boundary(t, self.caret_byte), self.caret_byte)
            } else {
                (self.caret_byte, next_char_boundary(t, self.caret_byte))
            }
        });
        dl < dh && self.apply_replace(doc, dl, dh, "")
    }

    pub(crate) fn copy_selection<D: TextAreaDoc>(
        &self,
        doc: &D,
        grid: &TextGridLayout,
    ) -> Option<String> {
        if let Some(norm) = rect_from_mode(self.selection_mode) {
            let joined = doc.with_text(|t| extract_rect_text(t, grid, norm));
            (!joined.is_empty()).then_some(joined)
        } else {
            let (lo, hi) = self.stream_sel();
            (lo < hi)
                .then(|| doc.with_text(|t| t.get(lo..hi).map(String::from)))
                .flatten()
        }
    }
}

pub(crate) enum TaKeyOutcome {
    None,
    Moved,
    Edited,
    Copy(String),
    Cut(Option<String>, bool),
}

pub(crate) fn dispatch_ta_key<D: TextAreaDoc>(
    doc: &D,
    edit: &mut TaEditState,
    grid: &TextGridLayout,
    read_only: bool,
    key: KeyCode,
    mods: KeyMod,
    page_rows: u32,
    clipboard: Option<&str>,
) -> TaKeyOutcome {
    let ctrl = mods.contains(KeyMod::CTRL);
    let shift = mods.contains(KeyMod::SHIFT);
    let alt = mods.contains(KeyMod::ALT);
    let total_rows = grid.summary().total_rows.max(1);
    let cur = grid.caret_rect_for_byte_offset(edit.caret_byte);

    if alt && shift {
        let dir = match key {
            KeyCode::Up => Some((-1, 0)),
            KeyCode::Down => Some((1, 0)),
            KeyCode::Left => Some((0, -1)),
            KeyCode::Right => Some((0, 1)),
            _ => None,
        };
        if let Some((dr, dc)) = dir {
            let (mode, nr, nc) =
                extend_rect_selection(edit.selection_mode, cur.row, cur.col, dr, dc, total_rows);
            edit.selection_mode = mode;
            edit.caret_byte = grid.hit_test_cell(nr, nc).caret_byte_offset as usize;
            edit.preferred_col = None;
            return TaKeyOutcome::Moved;
        }
    }

    match key {
        KeyCode::Left | KeyCode::Right if !alt => {
            if !shift {
                edit.selection_mode = TextSelectionMode::Stream;
            }
            let is_left = key == KeyCode::Left;
            if !shift && edit.anchor_byte != edit.caret_byte {
                let (lo, hi) = edit.stream_sel();
                edit.set_caret(if is_left { lo } else { hi }, false, false);
            } else {
                let next = doc.with_text(|t| match (is_left, ctrl) {
                    (true, true) => move_word_left(t, edit.caret_byte),
                    (true, false) => prev_char_boundary(t, edit.caret_byte),
                    (false, true) => move_word_right(t, edit.caret_byte),
                    (false, false) => next_char_boundary(t, edit.caret_byte),
                });
                edit.set_caret(next, shift, false);
            }
            TaKeyOutcome::Moved
        }
        KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown if !alt => {
            edit.selection_mode = TextSelectionMode::Stream;
            let col = edit.preferred_col.unwrap_or(cur.col);
            edit.preferred_col = Some(col);
            let max_r = total_rows.saturating_sub(1);
            let tr = match key {
                KeyCode::Up => cur.row.saturating_sub(1),
                KeyCode::Down => cur.row.saturating_add(1).min(max_r),
                KeyCode::PageUp => cur.row.saturating_sub(page_rows),
                _ => cur.row.saturating_add(page_rows).min(max_r),
            };
            let byte = grid.hit_test_cell(tr, col).caret_byte_offset as usize;
            edit.set_caret(byte, shift, true);
            TaKeyOutcome::Moved
        }
        KeyCode::Home | KeyCode::End if !alt => {
            edit.selection_mode = TextSelectionMode::Stream;
            let next = match (key == KeyCode::Home, ctrl) {
                (true, true) => 0,
                (false, true) => doc.with_text(|t| t.len()),
                (true, false) => grid
                    .lines()
                    .get(cur.row as usize)
                    .map(|l| l.start_byte as usize)
                    .unwrap_or(0),
                (false, false) => grid
                    .lines()
                    .get(cur.row as usize)
                    .map(|l| l.content_end_byte as usize)
                    .unwrap_or_else(|| doc.with_text(|t| t.len())),
            };
            edit.set_caret(next, shift, false);
            TaKeyOutcome::Moved
        }
        KeyCode::A if ctrl && !alt => {
            edit.selection_mode = TextSelectionMode::Stream;
            edit.anchor_byte = 0;
            edit.caret_byte = doc.with_text(|t| t.len());
            edit.preferred_col = None;
            TaKeyOutcome::None
        }
        KeyCode::C if ctrl && !alt => match edit.copy_selection(doc, grid) {
            Some(s) => TaKeyOutcome::Copy(s),
            None => TaKeyOutcome::None,
        },
        KeyCode::X if ctrl && !alt && !read_only => {
            let copied = edit.copy_selection(doc, grid);
            let ec = edit.apply_edit(doc, grid, None, false, false);
            TaKeyOutcome::Cut(copied, ec)
        }
        KeyCode::V if ctrl && !alt && !read_only => match clipboard {
            Some(clip) => {
                let clean = sanitize_multiline_lf(clip);
                if edit.apply_edit(doc, grid, Some((&clean, true)), false, false) {
                    TaKeyOutcome::Edited
                } else {
                    TaKeyOutcome::None
                }
            }
            None => TaKeyOutcome::None,
        },
        KeyCode::Z if ctrl && !alt && !read_only => {
            if edit.apply_history(doc, shift) {
                TaKeyOutcome::Edited
            } else {
                TaKeyOutcome::None
            }
        }
        KeyCode::Y if ctrl && !alt && !read_only => {
            if edit.apply_history(doc, true) {
                TaKeyOutcome::Edited
            } else {
                TaKeyOutcome::None
            }
        }
        KeyCode::Backspace | KeyCode::Delete if !read_only => {
            if edit.apply_edit(doc, grid, None, key == KeyCode::Backspace, true) {
                TaKeyOutcome::Edited
            } else {
                TaKeyOutcome::None
            }
        }
        KeyCode::Enter if !ctrl && !alt && !read_only => {
            edit.selection_mode = TextSelectionMode::Stream;
            if edit.apply_edit(doc, grid, Some(("\n", false)), false, false) {
                TaKeyOutcome::Edited
            } else {
                TaKeyOutcome::None
            }
        }
        _ => TaKeyOutcome::None,
    }
}
