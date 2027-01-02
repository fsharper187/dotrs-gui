use alloc::string::String;
use alloc::vec::Vec;

use dotrs_gui_pal::{KeyCode, KeyMod, MouseButton, PalEvent};

use crate::color::{PointPx, RectPx};
use crate::reactive::SignalId;
use crate::resources::StreamSlotId;
use crate::ui::ime_preedit_view::ImePreeditState;
use crate::ui::layout::wheel_q8_to_px;
use crate::ui::shared_dnd::WindowUiBridge;
use crate::ui::types::{
    ControlId, ControlResponse, HitRegion, HitTable, LayerId, Sense, rect_contains_point,
};
use crate::ui::widget_bridge::{DragPayload, WidgetBridgeMemory};

const DBL_CLICK_US: u64 = 500_000;
const DBL_CLICK_DIST: i64 = 4;

#[derive(Default)]
pub(crate) struct FrameInput {
    drag_delta: PointPx,
    drag_started: bool,
    drag_released: bool,
    pub(crate) left_released: bool,
    clicked_id: Option<ControlId>,
    dbl_clicked_id: Option<ControlId>,
    right_clicked_id: Option<ControlId>,
    pend_left: (Option<PointPx>, Option<PointPx>),
    pend_right: (Option<PointPx>, Option<PointPx>),
    scroll_delta: PointPx,
    scroll_target: Option<ControlId>,
    scroll_pos: Option<PointPx>,
    pub(crate) keys: Vec<(KeyCode, KeyMod, bool)>,
    pub(crate) text_inputs: Vec<char>,
    pub(crate) dropped_files: Vec<String>,
    pub(crate) dropped_pos_px: Option<PointPx>,
    pub(crate) tab_consumed_by_widget: bool,
    pending_tab_rev: Option<bool>,
}

/// 4 段 Z ヒット表・フォーカス・キャプチャ・DnD・スクロールをフレーム横断保持する状態コンテナ。
pub struct UiMemory {
    prev_hits: HitTable,
    pub(crate) curr_hits: HitTable,
    prev_focus_order: Vec<ControlId>,
    curr_focus_order: Vec<ControlId>,
    prev_tab_capturers: Vec<ControlId>,
    curr_tab_capturers: Vec<ControlId>,
    focused_id: Option<ControlId>,
    captured_id: Option<ControlId>,
    captured_down: bool,
    captured_rect_fb: Option<RectPx>,
    right_press_id: Option<ControlId>,
    pointer_pos: Option<PointPx>,
    last_click: Option<(ControlId, u64, PointPx)>,
    pub(crate) modifiers: KeyMod,
    pub(crate) window_focused: bool,
    pub(crate) tab_navigation_enabled: bool,
    pub(crate) ime_preedit: ImePreeditState,
    pub(crate) drag_payload: Option<DragPayload>,
    pub(crate) scroll_entries: Vec<(ControlId, PointPx, PointPx)>,
    pub(crate) stream_slots: Vec<(SignalId, StreamSlotId)>,
    pub(crate) next_stream_slot: u32,
    now_micros: u64,
    pub(crate) frame: FrameInput,
    pub(crate) bridge: WidgetBridgeMemory,
    pub(crate) win_bridge: WindowUiBridge,
}

impl Default for UiMemory {
    fn default() -> Self {
        Self {
            prev_hits: HitTable::default(),
            curr_hits: HitTable::default(),
            prev_focus_order: Vec::new(),
            curr_focus_order: Vec::new(),
            prev_tab_capturers: Vec::new(),
            curr_tab_capturers: Vec::new(),
            focused_id: None,
            captured_id: None,
            captured_down: false,
            captured_rect_fb: None,
            right_press_id: None,
            pointer_pos: None,
            last_click: None,
            modifiers: KeyMod::NONE,
            window_focused: true,
            tab_navigation_enabled: true,
            ime_preedit: ImePreeditState::default(),
            drag_payload: None,
            scroll_entries: Vec::new(),
            stream_slots: Vec::new(),
            next_stream_slot: 0,
            now_micros: 0,
            frame: FrameInput::default(),
            bridge: WidgetBridgeMemory::default(),
            win_bridge: WindowUiBridge::default(),
        }
    }
}

impl UiMemory {
    pub fn new() -> Self {
        Self::default()
    }

    pub const fn focused_id(&self) -> Option<ControlId> {
        self.focused_id
    }

    pub fn request_focus(&mut self, id: ControlId) {
        self.focused_id = Some(id);
    }

    pub fn clear_focus(&mut self) {
        self.focused_id = None;
    }

    pub const fn captured_id(&self) -> Option<ControlId> {
        self.captured_id
    }

    pub const fn pointer_pos_px(&self) -> Option<PointPx> {
        self.pointer_pos
    }

    pub(crate) fn scroll_entry(&self, id: ControlId) -> (PointPx, PointPx) {
        self.scroll_entries
            .iter()
            .find(|(s, _, _)| *s == id)
            .map(|(_, o, m)| (*o, *m))
            .unwrap_or_default()
    }

    pub fn scroll_offset(&self, id: ControlId) -> PointPx {
        self.scroll_entry(id).0
    }

    pub fn set_scroll_offset(&mut self, id: ControlId, offset: PointPx) {
        self.upsert_scroll(id, offset, None);
    }

    pub(crate) fn upsert_scroll(&mut self, id: ControlId, off: PointPx, max_b: Option<PointPx>) {
        if let Some((_, o, m)) = self.scroll_entries.iter_mut().find(|(s, _, _)| *s == id) {
            *o = off;
            if let Some(mb) = max_b {
                *m = mb;
            }
        } else {
            self.scroll_entries
                .push((id, off, max_b.unwrap_or_default()));
        }
    }

    pub(crate) fn begin_frame(&mut self, events: &[PalEvent], now_micros: u64, dpi_q8_8: u16) {
        core::mem::swap(&mut self.prev_hits, &mut self.curr_hits);
        self.curr_hits.clear();
        core::mem::swap(&mut self.prev_focus_order, &mut self.curr_focus_order);
        self.curr_focus_order.clear();
        core::mem::swap(&mut self.prev_tab_capturers, &mut self.curr_tab_capturers);
        self.curr_tab_capturers.clear();
        if self.drag_payload.as_ref().is_some_and(|e| e.dropped) {
            self.drag_payload = None;
        }
        self.now_micros = now_micros;
        self.frame = FrameInput::default();
        self.bridge.begin_frame();
        self.bridge.popup.begin_frame(now_micros, events);
        for ev in events {
            self.process_event(ev, dpi_q8_8);
        }
    }

    pub(crate) fn end_frame(&mut self) {
        if let Some(rev) = self.frame.pending_tab_rev.take()
            && !self.frame.tab_consumed_by_widget
            && self.tab_navigation_enabled
            && !self.ime_preedit.is_composing()
        {
            self.advance_focus_in(&self.curr_focus_order.clone(), rev);
        }
        if !self.captured_down {
            self.captured_id = None;
            self.captured_rect_fb = None;
        }
        if self.drag_payload.as_ref().is_some_and(|e| e.dropped) {
            self.drag_payload = None;
        }
    }

    fn process_event(&mut self, ev: &PalEvent, dpi: u16) {
        match ev {
            PalEvent::MouseMove {
                x_px,
                y_px,
                modifiers,
                ..
            } => {
                self.modifiers = *modifiers;
                let np = PointPx::new(*x_px, *y_px);
                if let Some(p) = self.pointer_pos
                    && self.captured_id.is_some()
                {
                    self.frame.drag_delta.x = self
                        .frame
                        .drag_delta
                        .x
                        .saturating_add(np.x.saturating_sub(p.x));
                    self.frame.drag_delta.y = self
                        .frame
                        .drag_delta
                        .y
                        .saturating_add(np.y.saturating_sub(p.y));
                }
                self.pointer_pos = Some(np);
            }
            PalEvent::MouseDown {
                button,
                x_px,
                y_px,
                modifiers,
                ..
            } => {
                self.on_mouse_btn(*button, true, PointPx::new(*x_px, *y_px), *modifiers);
            }
            PalEvent::MouseUp {
                button,
                x_px,
                y_px,
                modifiers,
                ..
            } => {
                self.on_mouse_btn(*button, false, PointPx::new(*x_px, *y_px), *modifiers);
            }
            PalEvent::MouseWheel {
                delta_x_q8,
                delta_y_q8,
                modifiers,
                ..
            } => {
                self.modifiers = *modifiers;
                self.frame.scroll_delta.x = self
                    .frame
                    .scroll_delta
                    .x
                    .saturating_add(wheel_q8_to_px(*delta_x_q8, dpi));
                self.frame.scroll_delta.y = self
                    .frame
                    .scroll_delta
                    .y
                    .saturating_add(wheel_q8_to_px(*delta_y_q8, dpi).saturating_neg());
                if let Some(pos) = self.pointer_pos {
                    self.frame.scroll_pos = Some(pos);
                    if !self.prev_hits.is_empty() {
                        self.frame.scroll_target =
                            self.resolve_hit(pos, Sense::SCROLL).map(|h| h.0);
                    }
                }
            }
            PalEvent::KeyDown { key, modifiers, .. } => {
                self.modifiers = *modifiers;
                let is_tab = *key == KeyCode::Tab
                    && !modifiers.contains(KeyMod::CTRL)
                    && !modifiers.contains(KeyMod::ALT);
                let mut consumed = false;
                if is_tab && self.tab_navigation_enabled && !self.ime_preedit.is_composing() {
                    let focused_captures_tab = self
                        .focused_id
                        .is_some_and(|id| self.prev_tab_capturers.contains(&id));
                    if focused_captures_tab {
                        self.frame.pending_tab_rev = Some(modifiers.contains(KeyMod::SHIFT));
                    } else {
                        self.advance_focus(modifiers.contains(KeyMod::SHIFT));
                        consumed = true;
                    }
                }
                self.frame.keys.push((*key, *modifiers, consumed));
            }
            PalEvent::KeyUp { modifiers, .. } => self.modifiers = *modifiers,
            PalEvent::TextInput { ch, .. } => self.frame.text_inputs.push(*ch),
            PalEvent::Focused { focused, .. } => {
                self.window_focused = *focused;
                if !*focused {
                    self.modifiers = KeyMod::NONE;
                    self.captured_down = false;
                    self.captured_id = None;
                    self.captured_rect_fb = None;
                    self.right_press_id = None;
                    self.frame.keys.clear();
                    self.ime_preedit.clear();
                }
            }
            PalEvent::FilesDropped {
                paths, x_px, y_px, ..
            } => {
                self.frame.dropped_files.extend(paths.iter().cloned());
                self.frame.dropped_pos_px = Some(PointPx::new(*x_px, *y_px));
            }
            PalEvent::ImePreedit {
                text,
                target_byte_range,
                cursor_byte,
                ..
            } => {
                self.ime_preedit = ImePreeditState {
                    text: text.clone(),
                    target_byte_range: *target_byte_range,
                    cursor_byte: *cursor_byte,
                };
            }
            _ => {}
        }
    }

    fn on_mouse_btn(&mut self, btn: MouseButton, down: bool, pos: PointPx, mods: KeyMod) {
        self.modifiers = mods;
        self.pointer_pos = Some(pos);
        let fb = self.prev_hits.is_empty();
        match (btn, down) {
            (MouseButton::Left, true) if fb => {
                self.bridge.press_pos_px = Some(pos);
                self.frame.pend_left.0 = Some(pos);
            }
            (MouseButton::Left, true) => {
                self.bridge.press_pos_px = Some(pos);
                match self.resolve_hit(pos, Sense::CLICK | Sense::DRAG | Sense::KEY_FOCUS) {
                    Some((id, sense, eff)) => {
                        self.focused_id = sense.contains(Sense::KEY_FOCUS).then_some(id);
                        if sense.intersects(Sense::CLICK | Sense::DRAG) {
                            (self.captured_id, self.captured_down) = (Some(id), true);
                            self.captured_rect_fb = Some(eff);
                            self.frame.drag_started = true;
                        }
                    }
                    None => self.focused_id = None,
                }
            }
            (MouseButton::Left, false) => {
                self.frame.left_released = true;
                if let Some(e) = self.drag_payload.as_mut() {
                    e.dropped = true;
                }
                if fb && self.captured_id.is_none() {
                    self.frame.pend_left.1 = Some(pos);
                } else if let Some(cap) = self.captured_id {
                    self.frame.drag_released = true;
                    self.captured_down = false;
                    let eff = self.prev_hits.find_eff(cap).or(self.captured_rect_fb);
                    if eff.is_some_and(|r| rect_contains_point(r, pos)) {
                        self.record_click(cap, pos);
                    }
                }
            }
            (MouseButton::Right, true) => {
                if fb {
                    self.frame.pend_right.0 = Some(pos);
                } else {
                    self.right_press_id = self.resolve_hit(pos, Sense::CLICK).map(|h| h.0);
                }
            }
            (MouseButton::Right, false) => {
                if fb && self.right_press_id.is_none() {
                    self.frame.pend_right.1 = Some(pos);
                } else {
                    let hit = self.resolve_hit(pos, Sense::CLICK).map(|h| h.0);
                    if self.right_press_id.is_some() && hit == self.right_press_id {
                        self.frame.right_clicked_id = hit;
                    }
                    self.right_press_id = None;
                }
            }
            _ => {}
        }
    }

    fn record_click(&mut self, id: ControlId, pos: PointPx) {
        self.frame.clicked_id = Some(id);
        let dbl = self.last_click.is_some_and(|(lid, ts, lp)| {
            lid == id
                && self.now_micros.saturating_sub(ts) <= DBL_CLICK_US
                && (pos.x as i64 - lp.x as i64).abs() <= DBL_CLICK_DIST
                && (pos.y as i64 - lp.y as i64).abs() <= DBL_CLICK_DIST
        });
        if dbl {
            self.frame.dbl_clicked_id = Some(id);
            self.last_click = None;
        } else {
            self.last_click = Some((id, self.now_micros, pos));
        }
    }

    fn advance_focus(&mut self, rev: bool) {
        let len = self.prev_focus_order.len();
        if len == 0 {
            self.focused_id = None;
            return;
        }
        let pos = self
            .focused_id
            .and_then(|c| self.prev_focus_order.iter().position(|i| *i == c));
        let next = match pos {
            Some(i) if rev => i.checked_sub(1).unwrap_or(len.saturating_sub(1)),
            Some(i) => (i.saturating_add(1)) % len,
            None if rev => len.saturating_sub(1),
            None => 0,
        };
        self.focused_id = self.prev_focus_order.get(next).copied();
    }

    fn advance_focus_in(&mut self, order: &[ControlId], rev: bool) {
        let len = order.len();
        if len == 0 {
            self.focused_id = None;
            return;
        }
        let pos = self
            .focused_id
            .and_then(|c| order.iter().position(|i| *i == c));
        let next = match pos {
            Some(i) if rev => i.checked_sub(1).unwrap_or(len.saturating_sub(1)),
            Some(i) => (i.saturating_add(1)) % len,
            None if rev => len.saturating_sub(1),
            None => 0,
        };
        self.focused_id = order.get(next).copied();
    }

    pub(crate) fn register_tab_capturer(&mut self, id: ControlId) {
        if !self.curr_tab_capturers.contains(&id) {
            self.curr_tab_capturers.push(id);
        }
    }

    pub(crate) fn is_pos_over_unoccluded(
        &self,
        id: ControlId,
        layer: LayerId,
        eff: RectPx,
        pos: PointPx,
    ) -> bool {
        if !rect_contains_point(eff, pos) {
            return false;
        }
        for top in LayerId::ALL_DESC {
            for r in self.prev_hits.get(top).iter().rev() {
                if top == layer && r.id == Some(id) {
                    return true;
                }
                if r.blocks
                    && r.rect
                        .intersect(&r.clip)
                        .is_some_and(|rr| rect_contains_point(rr, pos))
                {
                    return false;
                }
            }
            if top == layer {
                return true;
            }
        }
        true
    }

    pub(crate) fn block_pointer_rect(&mut self, l: LayerId, rect: RectPx, clip: RectPx) {
        self.push_hit(l, None, rect, clip, Sense::NONE);
    }

    pub(crate) fn register_hit(
        &mut self,
        l: LayerId,
        id: ControlId,
        r: RectPx,
        c: RectPx,
        s: Sense,
        en: bool,
    ) {
        if s == Sense::NONE {
            return;
        }
        if en && s.contains(Sense::KEY_FOCUS) {
            self.curr_focus_order.push(id);
        }
        self.push_hit(l, Some(id), r, c, if en { s } else { Sense::NONE });
    }

    fn push_hit(
        &mut self,
        l: LayerId,
        id: Option<ControlId>,
        rect: RectPx,
        clip: RectPx,
        sense: Sense,
    ) {
        if !rect.is_empty() && !clip.is_empty() {
            self.curr_hits.get_mut(l).push(HitRegion {
                id,
                rect,
                clip,
                sense,
                blocks: true,
            });
        }
    }

    fn resolve_hit(&self, pos: PointPx, req: Sense) -> Option<(ControlId, Sense, RectPx)> {
        for l in LayerId::ALL_DESC {
            for r in self.prev_hits.get(l).iter().rev() {
                let Some(eff) = r.rect.intersect(&r.clip) else {
                    continue;
                };
                if !rect_contains_point(eff, pos) {
                    continue;
                }
                if let Some(id) = r.id
                    && r.sense.intersects(req)
                {
                    return Some((id, r.sense, eff));
                }
                if r.blocks {
                    return None;
                }
            }
        }
        None
    }

    pub(crate) fn curr_hits(&self) -> &HitTable {
        &self.curr_hits
    }

    pub(crate) fn is_pointer_over_unoccluded(
        &self,
        id: ControlId,
        layer: LayerId,
        eff: RectPx,
    ) -> bool {
        let Some(pos) = self.pointer_pos else {
            return false;
        };
        if !rect_contains_point(eff, pos) {
            return false;
        }
        for top in LayerId::ALL_DESC {
            for r in self.prev_hits.get(top).iter().rev() {
                if top == layer && r.id == Some(id) {
                    return true;
                }
                if r.blocks
                    && r.rect
                        .intersect(&r.clip)
                        .is_some_and(|rr| rect_contains_point(rr, pos))
                {
                    return false;
                }
            }
            if top == layer {
                return true;
            }
        }
        true
    }

    pub(crate) fn eval_control(
        &mut self,
        id: ControlId,
        layer: LayerId,
        rect: RectPx,
        clip: RectPx,
        sense: Sense,
        en: bool,
    ) -> ControlResponse {
        let mut resp = ControlResponse::empty(id, layer, rect, !en);
        if en && let Some(eff) = rect.intersect(&clip) {
            let fb = self.prev_hits.is_empty();
            if fb {
                if let Some(dp) = self.frame.pend_left.0
                    && rect_contains_point(eff, dp)
                    && !self.is_blocked_by_curr_higher_layer(layer, dp)
                {
                    if sense.contains(Sense::KEY_FOCUS) {
                        self.focused_id = Some(id);
                    }
                    if sense.intersects(Sense::CLICK | Sense::DRAG) {
                        (self.captured_id, self.captured_down) = (Some(id), true);
                        self.captured_rect_fb = Some(eff);
                        resp.drag_started = true;
                    }
                }
                if let Some(up) = self.frame.pend_left.1
                    && self.captured_id == Some(id)
                    && rect_contains_point(eff, up)
                    && !self.is_blocked_by_curr_higher_layer(layer, up)
                {
                    self.captured_down = false;
                    resp.drag_released = true;
                    self.record_click(id, up);
                }
                if let (Some(rd), Some(ru)) = self.frame.pend_right
                    && sense.contains(Sense::CLICK)
                    && !self.is_blocked_by_curr_higher_layer(layer, rd)
                    && !self.is_blocked_by_curr_higher_layer(layer, ru)
                {
                    resp.secondary_clicked =
                        rect_contains_point(eff, rd) && rect_contains_point(eff, ru);
                }
            }
            resp.hovered = self.captured_id.is_none()
                && self.pointer_pos.is_some_and(|p| {
                    !self.is_blocked_by_curr_higher_layer(layer, p)
                        && if fb {
                            rect_contains_point(eff, p)
                        } else {
                            self.resolve_hit(p, sense).map(|h| h.0) == Some(id)
                        }
                });
            let wheel_hit = if fb {
                sense.contains(Sense::SCROLL)
                    && self
                        .frame
                        .scroll_pos
                        .is_some_and(|p| rect_contains_point(eff, p))
            } else {
                self.frame.scroll_target == Some(id)
            };
            if wheel_hit {
                resp.scroll_delta_px = self.frame.scroll_delta;
            }
            if self.captured_id == Some(id) {
                (resp.active, resp.hovered) = (true, true);
                resp.drag_started |= self.frame.drag_started;
                resp.drag_released |= self.frame.drag_released;
                resp.drag_delta_px = self.frame.drag_delta;
                resp.dragged = self.captured_down && sense.contains(Sense::DRAG);
            }
            resp.clicked = self.frame.clicked_id == Some(id);
            resp.double_clicked = self.frame.dbl_clicked_id == Some(id);
            resp.secondary_clicked |= self.frame.right_clicked_id == Some(id);
            resp.has_focus = self.focused_id == Some(id);
        }
        self.register_hit(layer, id, rect, clip, sense, en);
        resp
    }

    pub(crate) fn scroll_delta_for_area(&self, id: ControlId, vp: RectPx, clip: RectPx) -> PointPx {
        if self.frame.scroll_delta == PointPx::default() {
            return PointPx::default();
        }
        let hit = if self.prev_hits.is_empty() {
            vp.intersect(&clip).is_some_and(|e| {
                self.frame
                    .scroll_pos
                    .is_some_and(|p| rect_contains_point(e, p))
            })
        } else {
            self.frame.scroll_target == Some(id)
        };
        if hit {
            self.frame.scroll_delta
        } else {
            PointPx::default()
        }
    }

    pub(crate) fn key_pressed(&self, key: KeyCode, mods: Option<KeyMod>) -> bool {
        self.frame
            .keys
            .iter()
            .any(|(k, m, c)| !*c && *k == key && mods.is_none_or(|em| *m == em))
    }

    pub(crate) fn consume_shortcut(&mut self, mods: KeyMod, key: KeyCode) -> bool {
        if let Some((_, _, c)) = self
            .frame
            .keys
            .iter_mut()
            .find(|(k, m, c)| !*c && *k == key && *m == mods)
        {
            *c = true;
            true
        } else {
            false
        }
    }
}
