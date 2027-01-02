//! `TextArea` のポインタ・矩形ドラッグ・キーボード・テキスト入力処理ヘルパ。

use alloc::string::String;
use alloc::vec::Vec;

use dotrs_font::ClipRectPx;
use dotrs_gui_pal::{KeyCode, KeyMod};

use crate::color::RectPx;
use crate::ui::context::ControlCtx;
use crate::ui::types::UiCmd;
use crate::ui::widget_bridge::FontCellMetrics;
use crate::widgets::text_area::{TextArea, TextAreaState, relayout_ta};
use crate::widgets::text_area_ops::{
    TaKeyOutcome, TextAreaDoc, TextSelectionMode, dispatch_ta_key,
};
use crate::widgets::text_edit_core::{
    clamp_char_boundary_floor, sanitize_multiline_lf, word_boundaries_at,
};
use crate::widgets::text_rect_edit::{pixel_to_cell, update_ta_auto_scroll};

fn apply_ta_drag<D: TextAreaDoc>(
    doc: &D,
    state: &mut TextAreaState,
    inner: RectPx,
    pos_x: i32,
    pos_y: i32,
    half_w: i32,
    line_h: i32,
    total_rows: u32,
) {
    update_ta_auto_scroll(
        &mut state.scroll_x_px,
        &mut state.scroll_y_px,
        inner,
        pos_x,
        pos_y,
        half_w,
        line_h,
    );
    let lx = pos_x
        .saturating_sub(inner.x)
        .saturating_add(state.scroll_x_px);
    let ly = pos_y
        .saturating_sub(inner.y)
        .saturating_add(state.scroll_y_px);
    if state.drag_rect_mode
        && let TextSelectionMode::RectangularBlock {
            anchor_row,
            anchor_col,
            ..
        } = state.edit.selection_mode
    {
        let (r, c) = pixel_to_cell(lx, ly, half_w, line_h, total_rows);
        state.edit.selection_mode = TextSelectionMode::RectangularBlock {
            anchor_row,
            anchor_col,
            active_row: r,
            active_col: c,
        };
        state.edit.caret_byte = state.grid.hit_test_cell(r, c).caret_byte_offset as usize;
    } else {
        let raw = state.grid.hit_test_pixel(lx, ly).caret_byte_offset as usize;
        state.edit.caret_byte = doc.with_text(|t| clamp_char_boundary_floor(t, raw));
    }
}

pub(super) fn handle_ta_pointer<D: TextAreaDoc, C: UiCmd>(
    spec: &TextArea<'_, D>,
    state: &mut TextAreaState,
    ctx: &mut ControlCtx<'_, C>,
    inner: RectPx,
    half_w: i32,
    line_h: i32,
) -> bool {
    let total_rows = state.grid.summary().total_rows;
    let to_local = |px: i32, py: i32, sx: i32, sy: i32| {
        (
            px.saturating_sub(inner.x).saturating_add(sx),
            py.saturating_sub(inner.y).saturating_add(sy),
        )
    };
    if ctx.double_clicked()
        && let Some(pos) = ctx.pointer_pos_px()
    {
        let (lx, ly) = to_local(pos.x, pos.y, state.scroll_x_px, state.scroll_y_px);
        let raw = state.grid.hit_test_pixel(lx, ly).caret_byte_offset as usize;
        let (ws, we) = spec.doc.with_text(|t| word_boundaries_at(t, raw));
        state.edit.selection_mode = TextSelectionMode::Stream;
        state.drag_rect_mode = false;
        state.edit.anchor_byte = ws;
        state.edit.set_caret(we, true, false);
        ctx.request_repaint();
        return true;
    }
    if ctx.pointer_pressed()
        && let Some(pos) = ctx.pointer_press_pos_px()
    {
        let (lx, ly) = to_local(pos.x, pos.y, state.scroll_x_px, state.scroll_y_px);
        let mods = ctx.modifiers();
        if mods.contains(KeyMod::ALT) {
            let (r, c) = pixel_to_cell(lx, ly, half_w, line_h, total_rows);
            state.edit.selection_mode = TextSelectionMode::RectangularBlock {
                anchor_row: r,
                anchor_col: c,
                active_row: r,
                active_col: c,
            };
            state.drag_rect_mode = true;
            state.edit.set_caret(
                state.grid.hit_test_cell(r, c).caret_byte_offset as usize,
                false,
                false,
            );
        } else {
            let raw = state.grid.hit_test_pixel(lx, ly).caret_byte_offset as usize;
            let byte = spec.doc.with_text(|t| clamp_char_boundary_floor(t, raw));
            state.edit.selection_mode = TextSelectionMode::Stream;
            state.drag_rect_mode = false;
            state
                .edit
                .set_caret(byte, mods.contains(KeyMod::SHIFT), false);
        }
        if ctx.is_active()
            && ctx.dragged()
            && let Some(cur) = ctx.pointer_pos_px()
            && cur != pos
        {
            apply_ta_drag(
                &spec.doc, state, inner, cur.x, cur.y, half_w, line_h, total_rows,
            );
        }
        ctx.request_repaint();
        return true;
    }
    if ctx.is_active()
        && ctx.dragged()
        && let Some(pos) = ctx.pointer_pos_px()
    {
        apply_ta_drag(
            &spec.doc, state, inner, pos.x, pos.y, half_w, line_h, total_rows,
        );
        ctx.request_repaint();
        return true;
    }
    if !ctx.is_active() {
        state.drag_rect_mode = false;
    }
    false
}

#[allow(clippy::too_many_arguments)]
pub(super) fn handle_ta_keyboard<D: TextAreaDoc, C: UiCmd>(
    spec: &TextArea<'_, D>,
    metrics: FontCellMetrics,
    state: &mut TextAreaState,
    ctx: &mut ControlCtx<'_, C>,
    inner_h: i32,
    line_h: i32,
    max_cols: Option<u32>,
    cur_clip: ClipRectPx,
) -> (bool, bool) {
    if ctx.is_ime_composing() && !spec.read_only {
        return (false, false);
    }
    let mut keys = Vec::new();
    ctx.for_each_key_down(|k, m| keys.push((k, m)));
    let had_sc = ctx.has_shortcut_keydown_this_frame();
    let clip = ctx.clipboard_text();
    let page_rows = ((inner_h.max(1) as u32) / (line_h.max(1) as u32)).max(1);
    let (mut changed, mut moved, mut saw_enter) = (false, false, false);
    for (k, m) in keys {
        if k == KeyCode::Tab
            && spec.accepts_tab
            && !spec.read_only
            && !m.contains(KeyMod::CTRL)
            && !m.contains(KeyMod::ALT)
            && !m.contains(KeyMod::SHIFT)
        {
            let ec =
                state
                    .edit
                    .apply_edit(&spec.doc, &state.grid, Some(("\t", true)), false, false);
            changed |= ec;
            moved |= ec;
            ctx.mark_tab_consumed();
            if ec {
                relayout_ta(spec, metrics, state, ctx, max_cols, cur_clip);
            }
            continue;
        }
        saw_enter |= k == KeyCode::Enter;
        match dispatch_ta_key(
            &spec.doc,
            &mut state.edit,
            &state.grid,
            spec.read_only,
            k,
            m,
            page_rows,
            clip.as_deref(),
        ) {
            TaKeyOutcome::None => {}
            TaKeyOutcome::Moved => moved = true,
            TaKeyOutcome::Edited => {
                changed = true;
                moved = true;
                relayout_ta(spec, metrics, state, ctx, max_cols, cur_clip);
            }
            TaKeyOutcome::Copy(s) => ctx.set_clipboard_text(&s),
            TaKeyOutcome::Cut(copied, ec) => {
                if let Some(s) = copied {
                    ctx.set_clipboard_text(&s);
                }
                if ec {
                    changed = true;
                    moved = true;
                    relayout_ta(spec, metrics, state, ctx, max_cols, cur_clip);
                }
            }
        }
    }
    if !spec.read_only && !had_sc && !ctx.text_inputs().is_empty() {
        let raw: String = ctx
            .text_inputs()
            .iter()
            .copied()
            .filter(|&c| !(saw_enter && (c == '\r' || c == '\n')))
            .collect();
        let clean = sanitize_multiline_lf(&raw);
        if !clean.is_empty() {
            let ec =
                state
                    .edit
                    .apply_edit(&spec.doc, &state.grid, Some((&clean, true)), false, false);
            changed |= ec;
            moved |= ec;
        }
    }
    if moved {
        ctx.request_repaint();
    }
    (changed, moved)
}
