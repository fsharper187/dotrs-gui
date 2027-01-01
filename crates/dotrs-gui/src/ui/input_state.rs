use alloc::boxed::Box;
use alloc::vec::Vec;
use core::any::Any;

use dotrs_gui_pal::{KeyCode, KeyMod, MouseButton, PalEvent};

use crate::color::{PointPx, RectPx};
use crate::reactive::SignalId;
use crate::resources::StreamSlotId;
use crate::ui::layout::wheel_q8_to_px;
use crate::ui::types::{
    ControlId, ControlResponse, HitRegion, HitTable, LayerId, Sense, rect_contains_point,
};

const DBL_CLICK_US: u64 = 500_000;
const DBL_CLICK_DIST: i64 = 4;

struct DragPayload {
    source: ControlId,
    data: Box<dyn Any + Send + Sync>,
    dropped: bool,
}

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
    keys: Vec<(KeyCode, KeyMod, bool)>,
    pub(crate) text_inputs: Vec<char>,
}

/// 4 段 Z ヒット表・フォーカス・キャプチャ・DnD・スクロールをフレーム横断保持する状態コンテナ。
#[derive(Default)]
pub struct UiMemory {
    prev_hits: HitTable,
    curr_hits: HitTable,
    prev_focus_order: Vec<ControlId>,
    curr_focus_order: Vec<ControlId>,
    focused_id: Option<ControlId>,
    captured_id: Option<ControlId>,
    captured_down: bool,
    captured_rect_fb: Option<RectPx>,
    right_press_id: Option<ControlId>,
    pointer_pos: Option<PointPx>,
    last_click: Option<(ControlId, u64, PointPx)>,
    pub(crate) modifiers: KeyMod,
    drag_payload: Option<DragPayload>,
    scroll_entries: Vec<(ControlId, PointPx, PointPx)>,
    stream_slots: Vec<(SignalId, StreamSlotId)>,
    next_stream_slot: u32,
    now_micros: u64,
    pub(crate) frame: FrameInput,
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

    pub fn set_drag_payload<T: Send + Sync + 'static>(&mut self, source_id: ControlId, payload: T) {
        self.drag_payload = Some(DragPayload {
            source: source_id,
            data: Box::new(payload),
            dropped: false,
        });
    }

    pub fn drag_payload<T: 'static>(&self) -> Option<&T> {
        self.drag_payload.as_ref()?.data.downcast_ref::<T>()
    }

    pub fn drag_payload_source(&self) -> Option<ControlId> {
        self.drag_payload.as_ref().map(|e| e.source)
    }

    pub fn has_drag_payload(&self) -> bool {
        self.drag_payload.is_some()
    }

    pub fn take_dropped_payload<T: 'static>(&mut self) -> Option<T> {
        let e = self.drag_payload.as_ref()?;
        if !e.dropped || !e.data.is::<T>() {
            return None;
        }
        self.drag_payload
            .take()?
            .data
            .downcast::<T>()
            .ok()
            .map(|b| *b)
    }

    fn scroll_entry(&self, id: ControlId) -> (PointPx, PointPx) {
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

    fn upsert_scroll(&mut self, id: ControlId, off: PointPx, max_b: Option<PointPx>) {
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

    pub(crate) fn prepare_scroll(
        &self,
        id: ControlId,
        init: PointPx,
        vp: RectPx,
        clip: RectPx,
    ) -> PointPx {
        let d = self.scroll_delta_for_area(id, vp, clip);
        let pm = self.scroll_entry(id).1;
        let (rx, ry) = (init.x.saturating_add(d.x), init.y.saturating_add(d.y));
        PointPx::new(
            if pm.x > 0 {
                rx.clamp(0, pm.x)
            } else {
                rx.max(0)
            },
            if pm.y > 0 {
                ry.clamp(0, pm.y)
            } else {
                ry.max(0)
            },
        )
    }

    pub(crate) fn finish_scroll(
        &mut self,
        id: ControlId,
        cur: PointPx,
        vp: RectPx,
        cnt: (u32, u32),
    ) -> PointPx {
        let mb = PointPx::new(
            cnt.0.saturating_sub(vp.width).min(i32::MAX as u32) as i32,
            cnt.1.saturating_sub(vp.height).min(i32::MAX as u32) as i32,
        );
        let c = PointPx::new(cur.x.clamp(0, mb.x), cur.y.clamp(0, mb.y));
        self.upsert_scroll(id, c, Some(mb));
        c
    }

    pub(crate) fn take_stream_slot_table(&mut self) -> (Vec<(SignalId, StreamSlotId)>, u32) {
        (
            core::mem::take(&mut self.stream_slots),
            self.next_stream_slot.max(1),
        )
    }

    pub(crate) fn restore_stream_slot_table(
        &mut self,
        slots: Vec<(SignalId, StreamSlotId)>,
        next: u32,
    ) {
        self.stream_slots = slots;
        self.next_stream_slot = next.max(1);
    }

    pub(crate) fn begin_frame(&mut self, events: &[PalEvent], now_micros: u64, dpi_q8_8: u16) {
        core::mem::swap(&mut self.prev_hits, &mut self.curr_hits);
        self.curr_hits.clear();
        core::mem::swap(&mut self.prev_focus_order, &mut self.curr_focus_order);
        self.curr_focus_order.clear();
        if self.drag_payload.as_ref().is_some_and(|e| e.dropped) {
            self.drag_payload = None;
        }
        self.now_micros = now_micros;
        self.frame = FrameInput::default();
        for ev in events {
            self.process_event(*ev, dpi_q8_8);
        }
    }

    pub(crate) fn end_frame(&mut self) {
        if !self.captured_down {
            self.captured_id = None;
            self.captured_rect_fb = None;
        }
        if self.drag_payload.as_ref().is_some_and(|e| e.dropped) {
            self.drag_payload = None;
        }
    }

    fn process_event(&mut self, ev: PalEvent, dpi: u16) {
        match ev {
            PalEvent::MouseMove {
                x_px,
                y_px,
                modifiers,
                ..
            } => {
                self.modifiers = modifiers;
                let np = PointPx::new(x_px, y_px);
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
                self.on_mouse_btn(button, true, PointPx::new(x_px, y_px), modifiers);
            }
            PalEvent::MouseUp {
                button,
                x_px,
                y_px,
                modifiers,
                ..
            } => {
                self.on_mouse_btn(button, false, PointPx::new(x_px, y_px), modifiers);
            }
            PalEvent::MouseWheel {
                delta_x_q8,
                delta_y_q8,
                modifiers,
                ..
            } => {
                self.modifiers = modifiers;
                self.frame.scroll_delta.x = self
                    .frame
                    .scroll_delta
                    .x
                    .saturating_add(wheel_q8_to_px(delta_x_q8, dpi));
                self.frame.scroll_delta.y = self
                    .frame
                    .scroll_delta
                    .y
                    .saturating_add(wheel_q8_to_px(delta_y_q8, dpi).saturating_neg());
                if let Some(pos) = self.pointer_pos {
                    self.frame.scroll_pos = Some(pos);
                    if !self.prev_hits.is_empty() {
                        self.frame.scroll_target =
                            self.resolve_hit(pos, Sense::SCROLL).map(|h| h.0);
                    }
                }
            }
            PalEvent::KeyDown { key, modifiers, .. } => {
                self.modifiers = modifiers;
                let tab = key == KeyCode::Tab
                    && !modifiers.contains(KeyMod::CTRL)
                    && !modifiers.contains(KeyMod::ALT);
                if tab {
                    self.advance_focus(modifiers.contains(KeyMod::SHIFT));
                }
                self.frame.keys.push((key, modifiers, tab));
            }
            PalEvent::KeyUp { modifiers, .. } => self.modifiers = modifiers,
            PalEvent::TextInput { ch, .. } => self.frame.text_inputs.push(ch),
            PalEvent::Focused { focused: false, .. } => self.modifiers = KeyMod::NONE,
            _ => {}
        }
    }

    fn on_mouse_btn(&mut self, btn: MouseButton, down: bool, pos: PointPx, mods: KeyMod) {
        self.modifiers = mods;
        self.pointer_pos = Some(pos);
        let fb = self.prev_hits.is_empty();
        match (btn, down) {
            (MouseButton::Left, true) if fb => self.frame.pend_left.0 = Some(pos),
            (MouseButton::Left, true) => {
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
                {
                    self.captured_down = false;
                    resp.drag_released = true;
                    self.record_click(id, up);
                }
                if let (Some(rd), Some(ru)) = self.frame.pend_right
                    && sense.contains(Sense::CLICK)
                {
                    resp.secondary_clicked =
                        rect_contains_point(eff, rd) && rect_contains_point(eff, ru);
                }
            }
            resp.hovered = self.captured_id.is_none()
                && self.pointer_pos.is_some_and(|p| {
                    if fb {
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

    fn scroll_delta_for_area(&self, id: ControlId, vp: RectPx, clip: RectPx) -> PointPx {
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
