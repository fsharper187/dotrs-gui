//! カスケードメニューのキーボード操作・パネル描画・背面遮断ループ（内部モジュール）。

use alloc::vec::Vec;
use dotrs_gui_pal::{CursorIcon, KeyCode};

use crate::color::{PointPx, RectPx};
use crate::resources::FontSlotId;
use crate::ui::context::{ControlCtx, Ui};
use crate::ui::painter::Painter;
use crate::ui::popup_overlay::{MAX_MENU_DEPTH, PopupCascadeState, place_submenu_rect};
use crate::ui::theme::Theme;
use crate::ui::types::{ControlId, Sense, UiAction, UiCmd};
use crate::widgets::label::{
    LabelAlignH, fnv1a_64_extend, fnv1a_64_tagged, render_text_in_rect, scoped_hash_id,
};
use crate::widgets::menu_common::{
    MenuCascadeOutcome, MenuItem, MenuPanelMetrics, NavOutcome, first_selectable_index, is_sel,
    measure_menu_panel,
};

fn get_opt(a: &[Option<usize>; MAX_MENU_DEPTH], d: usize) -> Option<usize> {
    a.get(d).copied().flatten()
}

fn set_opt(a: &mut [Option<usize>; MAX_MENU_DEPTH], d: usize, v: Option<usize>) {
    if let Some(s) = a.get_mut(d) {
        *s = v;
    }
}

fn close_from(st: &mut PopupCascadeState, from: usize) {
    for d in from..MAX_MENU_DEPTH {
        set_opt(&mut st.open_sub_indices, d, None);
    }
    for d in from.saturating_add(1)..MAX_MENU_DEPTH {
        set_opt(&mut st.focused_item_indices, d, None);
    }
    st.depth = from.min(MAX_MENU_DEPTH.saturating_sub(1));
}

fn step_focus<C: UiCmd>(items: &[MenuItem<'_, C>], cur: Option<usize>, fwd: bool) -> Option<usize> {
    let len = items.len();
    if len == 0 {
        return None;
    }
    let start = match cur {
        Some(i) if i < len && fwd => i.saturating_add(1) % len,
        Some(i) if i < len => i.checked_sub(1).unwrap_or(len.saturating_sub(1)),
        _ if fwd => 0,
        _ => len.saturating_sub(1),
    };
    (0..len).find_map(|off| {
        let idx = if fwd {
            start.saturating_add(off) % len
        } else {
            start.saturating_add(len).saturating_sub(off) % len
        };
        items.get(idx).is_some_and(is_sel).then_some(idx)
    })
}

fn item_id(root: ControlId, d: usize, i: usize) -> ControlId {
    let h = fnv1a_64_extend(
        fnv1a_64_tagged(b"DG:MNUI", &root.0.to_le_bytes()),
        &(d as u64).to_le_bytes(),
    );
    scoped_hash_id(fnv1a_64_extend(h, &(i as u64).to_le_bytes()))
}

fn fire_action<'a, C: UiCmd>(ui: &mut Ui<C>, act: UiAction<'a, C>) -> bool {
    match act {
        UiAction::Cmd(c) => ui.trigger_action(c),
        UiAction::Trigger(t) => ui.trigger_action(t),
        UiAction::Async(a) => ui.trigger_action(a),
    }
}

fn slice_at<'a, 'b, C: UiCmd>(
    mut cur: &'b mut [MenuItem<'a, C>],
    subs: &[Option<usize>; MAX_MENU_DEPTH],
    depth: usize,
) -> Option<&'b mut [MenuItem<'a, C>]> {
    for d in 0..depth {
        cur = match cur.get_mut(get_opt(subs, d)?)? {
            MenuItem::Submenu {
                enabled: true,
                items,
                ..
            } => items.as_mut_slice(),
            _ => return None,
        };
    }
    Some(cur)
}

fn open_sub(st: &mut PopupCascadeState, d: usize, i: usize, focus: Option<usize>) {
    let nd = d.saturating_add(1);
    set_opt(&mut st.open_sub_indices, d, Some(i));
    set_opt(&mut st.focused_item_indices, nd, focus);
    st.depth = nd;
}

fn handle_kb<'a, C: UiCmd>(
    ui: &mut Ui<C>,
    root: &mut [MenuItem<'a, C>],
    st: &mut PopupCascadeState,
    top_nav: bool,
) -> (Option<MenuCascadeOutcome>, bool) {
    let mk = |t, c, n| MenuCascadeOutcome {
        triggered: t,
        closed: c,
        nav: n,
    };
    if ui.consume_key_press(KeyCode::Escape) {
        return (Some(mk(false, true, NavOutcome::None)), true);
    }
    let mut ad = 0usize;
    while ad.saturating_add(1) < MAX_MENU_DEPTH && get_opt(&st.open_sub_indices, ad).is_some() {
        let nd = ad.saturating_add(1);
        if slice_at(root, &st.open_sub_indices, nd).is_some() {
            ad = nd;
        } else {
            close_from(st, ad);
            break;
        }
    }
    st.depth = ad;
    let down = ui.consume_key_press(KeyCode::Down);
    let up = if !down {
        ui.consume_key_press(KeyCode::Up)
    } else {
        false
    };
    if down || up {
        let ch = slice_at(root, &st.open_sub_indices, ad)
            .and_then(|it| step_focus(it, get_opt(&st.focused_item_indices, ad), down))
            .is_some_and(|n| {
                set_opt(&mut st.focused_item_indices, ad, Some(n));
                true
            });
        return (None, ch);
    }
    if ui.consume_key_press(KeyCode::Right) {
        let sub = slice_at(root, &st.open_sub_indices, ad).and_then(|it| {
            let i = get_opt(&st.focused_item_indices, ad)?;
            match it.get(i) {
                Some(MenuItem::Submenu {
                    enabled: true,
                    items,
                    ..
                }) if !items.is_empty() && ad.saturating_add(1) < MAX_MENU_DEPTH => {
                    Some((i, first_selectable_index(items)))
                }
                _ => None,
            }
        });
        if let Some((i, cf)) = sub {
            open_sub(st, ad, i, cf);
            return (None, true);
        }
        let out = top_nav.then_some(mk(false, false, NavOutcome::NextTopMenu));
        return (out, out.is_some());
    }
    if ui.consume_key_press(KeyCode::Left) {
        if ad > 0 {
            close_from(st, ad.saturating_sub(1));
            return (None, true);
        }
        let out = top_nav.then_some(mk(false, false, NavOutcome::PrevTopMenu));
        return (out, out.is_some());
    }
    if ui.consume_key_press(KeyCode::Enter) || ui.consume_key_press(KeyCode::Space) {
        if let (Some(i), Some(it)) = (
            get_opt(&st.focused_item_indices, ad),
            slice_at(root, &st.open_sub_indices, ad),
        ) {
            match it.get_mut(i) {
                Some(MenuItem::Action {
                    enabled: true,
                    action,
                    ..
                }) => {
                    let t = action.take().is_some_and(|a| fire_action(ui, a));
                    return (Some(mk(t, true, NavOutcome::None)), true);
                }
                Some(MenuItem::CheckSignal { checked, .. }) => {
                    checked.set(!checked.get());
                    ui.request_repaint();
                    return (Some(mk(true, true, NavOutcome::None)), true);
                }
                Some(MenuItem::Submenu {
                    enabled: true,
                    items: s,
                    ..
                }) if !s.is_empty() && ad.saturating_add(1) < MAX_MENU_DEPTH => {
                    open_sub(st, ad, i, first_selectable_index(s));
                    return (None, true);
                }
                _ => {}
            }
        }
    }
    (None, false)
}

#[allow(clippy::too_many_arguments)]
fn paint_row<C: UiCmd>(
    ctx: &mut ControlCtx<'_, C>,
    p: &mut Painter<'_>,
    theme: Theme,
    prect: RectPx,
    row: RectPx,
    m: MenuPanelMetrics,
    font: FontSlotId,
    ppem: u16,
    lbl: &str,
    sc: Option<&str>,
    chk: Option<bool>,
    en: bool,
    hl: bool,
    is_sub: bool,
) {
    if hl {
        p.fill_rect(row, theme.accent);
    }
    if en && ctx.is_hovered() {
        ctx.set_cursor(CursorIcon::Hand);
    }
    let fg = if !en {
        theme.fg_disabled
    } else if hl {
        theme.fg_on_accent
    } else {
        theme.fg
    };
    let sc_fg = if !en {
        theme.fg_disabled
    } else if hl {
        theme.fg_on_accent
    } else {
        theme.fg_muted
    };
    let cx0 = row.x.saturating_add(m.pad_x as i32);
    let my = row.y.saturating_add((row.height / 2) as i32);
    if chk == Some(true) {
        let gx = cx0.saturating_add((m.gutter_w / 2) as i32);
        let sz = (m.row_h.min(m.gutter_w) / 3).max(3) as i32;
        let st = ctx.scale_px(2).max(1) as u32;
        let (p0, p1) = (
            PointPx::new(gx.saturating_sub(sz), my),
            PointPx::new(gx.saturating_sub(sz / 4), my.saturating_add(sz / 2)),
        );
        let p2 = PointPx::new(gx.saturating_add(sz), my.saturating_sub(sz / 2));
        p.line(p0, p1, st, fg);
        p.line(p1, p2, st, fg);
    }
    let tx = cx0.saturating_add(m.gutter_w as i32);
    let tr = prect.right().saturating_sub(i64::from(m.pad_x)) as i32;
    let trect = RectPx::new(tx, row.y, tr.saturating_sub(tx).max(0) as u32, row.height);
    render_text_in_rect(ctx, p, trect, font, ppem, lbl, fg, LabelAlignH::Left, false);
    if let Some(s) = sc {
        render_text_in_rect(
            ctx,
            p,
            trect,
            font,
            ppem,
            s,
            sc_fg,
            LabelAlignH::Right,
            false,
        );
    } else if is_sub {
        let (aw, tip) = (ctx.scale_px(4).max(3), tr.saturating_sub(2));
        p.fill_triangle(
            PointPx::new(tip.saturating_sub(aw), my.saturating_sub(aw)),
            PointPx::new(tip, my),
            PointPx::new(tip.saturating_sub(aw), my.saturating_add(aw)),
            sc_fg,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_panel<'a, C: UiCmd>(
    ui: &mut Ui<C>,
    root_id: ControlId,
    d: usize,
    prect: RectPx,
    m: MenuPanelMetrics,
    items: &mut [MenuItem<'a, C>],
    font: FontSlotId,
    ppem: u16,
    st: &mut PopupCascadeState,
) -> (bool, bool, Option<RectPx>, bool) {
    let (mut dc, mut trig, mut ch, mut next_p) = (false, false, false, None);
    let (open_s, foc, theme) = (
        get_opt(&st.open_sub_indices, d),
        get_opt(&st.focused_item_indices, d),
        *ui.theme(),
    );
    ui.with_popup_rect(prect, |ui| {
        ui.paint(|p| {
            p.fill_rect(prect, theme.popup_bg);
            p.border_rect(prect, 1, theme.border_strong);
        });
        let mut cy = prect.y.saturating_add(m.pad_y as i32);
        let (rx, rw) = (
            prect.x.saturating_add(m.inset_x as i32),
            prect.width.saturating_sub(m.inset_x.saturating_mul(2)),
        );
        for (idx, item) in items.iter_mut().enumerate() {
            if matches!(item, MenuItem::Separator) {
                let (ly, lx0) = (
                    cy.saturating_add((m.sep_h / 2) as i32),
                    prect.x.saturating_add(m.pad_x as i32),
                );
                let lx1 = prect.right().saturating_sub(i64::from(m.pad_x)) as i32;
                if lx1 > lx0 {
                    ui.paint(|p| {
                        p.line(
                            PointPx::new(lx0, ly),
                            PointPx::new(lx1, ly),
                            1,
                            theme.border,
                        )
                    });
                }
                cy = cy.saturating_add(m.sep_h as i32);
                continue;
            }
            let row = RectPx::new(rx, cy, rw, m.row_h);
            cy = cy.saturating_add(m.row_h as i32);
            let (lbl, sc, chk, en, sub) = match item {
                MenuItem::Action {
                    label,
                    shortcut,
                    checked,
                    enabled,
                    ..
                } => (
                    label.as_str(),
                    shortcut.as_deref(),
                    *checked,
                    *enabled,
                    false,
                ),
                MenuItem::CheckSignal {
                    label,
                    shortcut,
                    checked,
                } => (
                    label.as_str(),
                    shortcut.as_deref(),
                    Some(checked.get()),
                    true,
                    false,
                ),
                MenuItem::Submenu { label, enabled, .. } => {
                    (label.as_str(), None, None, *enabled, true)
                }
                MenuItem::Separator => continue,
            };
            let hl = en && (foc == Some(idx) || (sub && open_s == Some(idx)));
            let resp = ui.control_at_rect(
                item_id(root_id, d, idx),
                row,
                Sense::HOVER | Sense::CLICK,
                en,
                |c, p| {
                    paint_row(
                        c, p, theme, prect, row, m, font, ppem, lbl, sc, chk, en, hl, sub,
                    );
                },
            );
            if sub && open_s == Some(idx) {
                next_p = Some(row);
            }
            if !en {
                continue;
            }
            if resp.hovered
                && (ui.pointer_moved() || get_opt(&st.focused_item_indices, d).is_none())
            {
                if get_opt(&st.focused_item_indices, d) != Some(idx) {
                    set_opt(&mut st.focused_item_indices, d, Some(idx));
                    ch = true;
                }
                if sub
                    && get_opt(&st.open_sub_indices, d) != Some(idx)
                    && d.saturating_add(1) < MAX_MENU_DEPTH
                {
                    close_from(st, d);
                    set_opt(&mut st.open_sub_indices, d, Some(idx));
                    (ch, next_p) = (true, Some(row));
                } else if !sub && get_opt(&st.open_sub_indices, d).is_some() {
                    close_from(st, d);
                    ch = true;
                }
            }
            if resp.clicked && sub && d.saturating_add(1) < MAX_MENU_DEPTH {
                set_opt(&mut st.open_sub_indices, d, Some(idx));
                set_opt(&mut st.focused_item_indices, d, Some(idx));
                (ch, next_p) = (true, Some(row));
            } else if resp.clicked && !sub {
                match item {
                    MenuItem::Action { action, .. } => {
                        trig = action.take().is_some_and(|a| fire_action(ui, a));
                        dc = true;
                    }
                    MenuItem::CheckSignal { checked, .. } => {
                        checked.set(!checked.get());
                        ui.request_repaint();
                        (trig, dc) = (true, true);
                    }
                    _ => {}
                }
            }
        }
    });
    (dc, trig, next_p, ch)
}

/// ルート段から最大 `MAX_MENU_DEPTH` 段まで `LayerId::Popup` カスケードメニューを実行する。
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_menu_cascade<'a, C: UiCmd>(
    ui: &mut Ui<C>,
    root_id: ControlId,
    root_rect: RectPx,
    root_m: MenuPanelMetrics,
    root_items: &mut [MenuItem<'a, C>],
    font: FontSlotId,
    ppem: u16,
    mut st: PopupCascadeState,
    extra_rects: &[RectPx],
    top_nav: bool,
) -> MenuCascadeOutcome {
    let hit_mark = ui.popup_hit_mark();
    let (kb_done, mut changed) = handle_kb(ui, root_items, &mut st, top_nav);
    if let Some(out) = kb_done {
        if out.closed {
            ui.close_popup_state(root_id);
            ui.rollback_popup_hits(hit_mark);
        } else if changed {
            ui.set_popup_state(root_id, st);
        }
        return out;
    }
    let vp = ui.viewport_rect();
    let mut rects = Vec::with_capacity(MAX_MENU_DEPTH + extra_rects.len());
    rects.extend_from_slice(extra_rects);
    let (mut depth, mut closed, mut triggered) = (0usize, false, false);
    let (mut cur_r, mut cur_m) = (root_rect, root_m);
    while depth < MAX_MENU_DEPTH {
        let Some(slice) = slice_at(root_items, &st.open_sub_indices, depth) else {
            break;
        };
        rects.push(cur_r);
        let (dc, dt, prow, ch) =
            draw_panel(ui, root_id, depth, cur_r, cur_m, slice, font, ppem, &mut st);
        changed |= ch;
        if dc {
            (closed, triggered) = (true, dt);
            break;
        }
        let nd = depth.saturating_add(1);
        let (Some(si), Some(pr)) = (get_opt(&st.open_sub_indices, depth), prow) else {
            break;
        };
        if nd >= MAX_MENU_DEPTH {
            break;
        }
        let Some(MenuItem::Submenu {
            enabled: true,
            items: s,
            ..
        }) = slice.get(si)
        else {
            break;
        };
        cur_m = measure_menu_panel(ui, s.as_slice(), font, ppem);
        cur_r = place_submenu_rect(pr, (cur_m.panel_w, cur_m.panel_h), vp);
        depth = nd;
    }
    if !closed && ui.frame_index() > st.opened_frame && ui.was_pointer_pressed_outside(&rects) {
        closed = true;
    }
    if closed {
        ui.close_popup_state(root_id);
        ui.rollback_popup_hits(hit_mark);
    } else if changed {
        ui.set_popup_state(root_id, st);
    }
    MenuCascadeOutcome {
        triggered,
        closed,
        nav: NavOutcome::None,
    }
}
