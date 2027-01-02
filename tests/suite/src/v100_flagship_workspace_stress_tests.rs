//! `v1.0.0` 5 大想定アプリ横断総合ストレステスト群（前半 2 テスト＋共通ハーネス）。

pub use self::part2::{
    test_v100_extreme_inputs_and_cascade_conflict_stress,
    test_v100_paintnet_palettes_and_modal_shield_stress,
    test_v100_unified_flagship_async_theme_resize_stress,
};

use alloc::{string::String, vec, vec::Vec};
use dotrs::System::IO::Hashing::XxHash64;
use dotrs_font::WrapMode;
use dotrs_gui as g;
use dotrs_gui::{ColorBgra8 as Col, RectPx, Signal, SizeSpec, Theme, Ui, UiCmd, UiMemory};
use dotrs_gui_pal::{
    DPI_SCALE_100_Q8_8 as D100, KeyCode, KeyMod, MouseButton as MB, PalEvent as Ev, PalWindowId,
};

use crate::{TestResult, ensure, ensure_eq};

mod part2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum C {
    A,
    P((i32, i32)),
    R(g::Rgba8Straight),
}
impl UiCmd for C {}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum VP {
    E0,
    E1,
    E2,
    E3,
    E4,
}

macro_rules! ok {
    ($e:expr) => {
        $e.map_err(|_| "stress")?
    };
}
macro_rules! pclk {
    ($v:expr, $w:expr, $r:expr, $x:expr, $y:expr) => {
        let (d, u) = if $r { (3, 4) } else { (1, 2) };
        $v.extend_from_slice(&[pe($w, 0, $x, $y), pe($w, d, $x, $y), pe($w, u, $x, $y)]);
    };
}
macro_rules! ptxt {
    ($v:expr, $w:expr, $s:expr) => {
        $v.extend($s.chars().map(|ch| Ev::TextInput { window: $w, ch }));
    };
}

pub(super) const fn rgb(r: u8, g: u8, b: u8) -> Col {
    Col::from_rgb(r, g, b)
}
pub(super) const fn rc(x: i32, y: i32, w: u32, h: u32) -> RectPx {
    RectPx::new(x, y, w, h)
}
pub(super) const fn fx(w: i32, h: i32) -> SizeSpec {
    SizeSpec::fixed(w, h)
}
pub(super) fn w0() -> PalWindowId {
    PalWindowId::from_parts(0, 1)
}
pub(super) fn pe(window: PalWindowId, k: u8, x_px: i32, y_px: i32) -> Ev {
    let (modifiers, bs) = (KeyMod::NONE, [MB::Left, MB::Right, MB::Middle]);
    let button = bs
        .get(((k.saturating_sub(1)) as usize / 2) % 3)
        .copied()
        .unwrap_or(MB::Left);
    match k {
        0 => Ev::MouseMove {
            window,
            x_px,
            y_px,
            modifiers,
        },
        1 | 3 | 5 => Ev::MouseDown {
            window,
            button,
            x_px,
            y_px,
            modifiers,
        },
        2 | 4 | 6 => Ev::MouseUp {
            window,
            button,
            x_px,
            y_px,
            modifiers,
        },
        _ => {
            let delta_y_q8 = if k == 7 { 256 } else { -256 };
            Ev::MouseWheel {
                window,
                delta_x_q8: 0,
                delta_y_q8,
                modifiers,
            }
        }
    }
}
pub(super) fn kd(key: KeyCode, modifiers: KeyMod) -> Ev {
    Ev::KeyDown {
        window: w0(),
        key,
        modifiers,
        repeat: false,
    }
}
fn put_r(sl: &mut [RectPx], i: usize, v: RectPx) {
    if let Some(s) = sl.get_mut(i) {
        *s = v;
    }
}
fn pclk_call(v: &mut Vec<Ev>, w: PalWindowId, r: bool, x: i32, y: i32) {
    pclk!(v, w, r, x, y);
}
pub(super) fn rat(sl: &[RectPx], i: usize) -> Result<RectPx, &'static str> {
    sl.get(i).copied().ok_or("rc")
}

fn audit(dl: &g::DisplayList) -> TestResult {
    let mut body = Vec::new();
    for c in dl.clips() {
        body.extend_from_slice(&c.to_le_bytes());
    }
    for c in dl.commands() {
        body.extend_from_slice(&c.to_le_bytes());
    }
    body.extend_from_slice(dl.payload());
    let mut h = *dl.header();
    h.flags &= !g::DL_FLAG_BODY_ZSTD;
    h.stored_body_byte_len = ok!(u32::try_from(body.len()));
    h.body_xxhash64 = XxHash64::hash_to_u64(&body);
    let mut raw = Vec::with_capacity(g::DISPLAY_LIST_HEADER_SIZE + body.len());
    raw.extend_from_slice(&h.to_le_bytes());
    raw.extend_from_slice(&body);
    let dec = ok!(g::DisplayList::try_decode(
        &raw,
        &g::DisplayListQuota::new()
    ));
    ensure_eq(dec.commands().len(), dl.commands().len(), "len")?;
    let (mut cu, cl) = (g::OcclusionCuller::new(), dl.clips());
    for cm in dl.commands().iter().rev() {
        let cr0 = cl.get(cm.clip_index() as usize).ok_or("c")?.to_rect_px();
        if let Ok(g::DecodedCommand::FillRect { fill, rect, .. }) = cm.try_decode()
            && fill.is_opaque()
            && let Some(cr) = rect.intersect(&cr0)
            && !cu.is_occluded(cr)
        {
            cu.register_opaque_rect(cr);
        }
    }
    ensure(cu.occluder_count() <= g::MAX_OCCLUDERS, "occ")
}

pub(super) struct H {
    pub(super) m: UiMemory,
    pub(super) c: g::CpuBackend,
    pub(super) r: g::ResourceStore,
}
impl H {
    pub(super) fn mk() -> Self {
        Self {
            m: UiMemory::new(),
            c: g::CpuBackend::new(),
            r: g::ResourceStore::new(),
        }
    }
    pub(super) fn st<K: UiCmd>(
        &mut self,
        sz: (u32, u32),
        d: u16,
        t: Theme,
        e: &[Ev],
        f: usize,
        fn_: impl FnOnce(&mut Ui<K>),
    ) -> Result<g::UiFrameOutput<K>, &'static str> {
        let ts = (f as u64 + 1) * 20_000;
        let o = ok!(Ui::try_run_frame_with_resources(
            &mut self.m,
            sz.0,
            sz.1,
            d,
            t,
            e,
            ts,
            Some(&self.r),
            fn_,
        ));
        ok!(g::try_sync_stream_bindings(&o.stream_bindings, &mut self.r));
        audit(&o.display_list)?;
        Ok(o)
    }
    pub(super) fn ras(&mut self, dl: &g::DisplayList) -> TestResult {
        let _ = ok!(self.c.try_render(dl, &self.r));
        Ok(())
    }
}

/// 1. VS Code 型動的ドッキング＆多色禁則コードエディタ 24 フレーム連続駆動。
pub fn test_v100_vscode_dock_editor_workspace_stress() -> TestResult {
    let mut dk = g::DockState::new(vec![VP::E1, VP::E2]);
    let rl = dk.first_leaf_id().ok_or("lf")?;
    let _ = dk.split_leaf(rl, g::SplitAxis::Horizontal, 2_000, true, vec![VP::E0]);
    let _ = dk.split_leaf(rl, g::SplitAxis::Horizontal, 7_200, false, vec![VP::E3]);
    let _ = dk.split_leaf(rl, g::SplitAxis::Vertical, 7_000, false, vec![VP::E4]);
    let _ = dk.activate_pane(&VP::E1);
    let doc = g::TextDoc::from_text("fn calc() {\n    let s = \"東京、禁則処理。\";\n}");
    doc.set_color_spans(vec![
        g::TextColorSpan::new(0, 2, rgb(86, 156, 214)),
        g::TextColorSpan::new(3, 7, rgb(220, 220, 170)),
        g::TextColorSpan::new(24, 48, rgb(206, 145, 120)),
    ]);
    let (dks, trs) = (Signal::new(dk), Signal::new(g::TreeState::new()));
    let (tbs, sr) = (Signal::new(0usize), Signal::new(String::from("calc")));
    let (alt, pgs) = (
        g::TextDoc::from_text("mod s;"),
        Signal::new(g::PropertyGridState::new()),
    );
    let pge = Signal::new(vec![g::PropertyEntry::bool(1, "E", "M", true)]);
    let (tsc, sts) = (Signal::new(0i32), Signal::new(String::from("Ready")));
    let lf = [
        g::TreeNode::leaf(11u32, "m.rs"),
        g::TreeNode::leaf(12u32, "l.rs"),
    ];
    let tb = [
        g::TabItem::new(1u64, "m.rs").closable(true),
        g::TabItem::new(2u64, "n.rs"),
    ];
    let rt = [
        g::TreeNode::branch(1u32, "src", &lf),
        g::TreeNode::leaf(2u32, "Cargo.toml"),
    ];
    let (mut h, mut rs) = (H::mk(), [RectPx::default(); 8]);
    let (mut hv, mut tp, mut ct, mut ig) = (false, false, 0usize, None);
    for f in 0..24usize {
        let dpi = match f {
            0..=11 => 256u16,
            12..=20 => 384,
            _ => 512,
        };
        let (w, mut ev) = (w0(), Vec::new());
        match f {
            1 => pclk_call(&mut ev, w, false, rat(&rs, 0)?.x + 12, rat(&rs, 0)?.y + 12),
            2 => pclk_call(&mut ev, w, false, rat(&rs, 3)?.x + 115, rat(&rs, 3)?.y + 12),
            3 => pclk_call(&mut ev, w, false, rat(&rs, 3)?.x + 24, rat(&rs, 3)?.y + 12),
            4 => {
                pclk!(ev, w, false, rat(&rs, 4)?.x + 16, rat(&rs, 4)?.y + 12);
                ev.push(kd(KeyCode::End, KeyMod::NONE));
                ptxt!(ev, w, " // 編集OK");
            }
            5 => ev.push(kd(KeyCode::Z, KeyMod::CTRL)),
            6 => ev.push(kd(KeyCode::Y, KeyMod::CTRL)),
            7 | 8 => {
                let x = rat(&rs, 1)?.right() as i32 + if f == 7 { 2 } else { 44 };
                let y = rat(&rs, 1)?.y + 40;
                ev.extend_from_slice(&[pe(w, 0, x, y), pe(w, f as u8 - 6, x, y)]);
            }
            9 => dks.update(|d| {
                if let Some((l, _)) = d.find_pane_leaf(&VP::E3) {
                    let _ = d.dock_pane_to_zone(VP::E2, l, g::DockDropZone::Center);
                }
                let _ = d.activate_pane(&VP::E1);
                let _ = d.activate_pane(&VP::E3);
            }),
            11 => pclk_call(&mut ev, w, false, rat(&rs, 5)?.x + 170, rat(&rs, 5)?.y + 36),
            13 => ev.push(pe(w, 0, rat(&rs, 7)?.x + 16, rat(&rs, 7)?.y + 10)),
            17 => ev.push(pe(w, 0, 2, 790)),
            22 | 23 => ev.extend_from_slice(&[
                pe(w, 0, rat(&rs, 6)?.x + 40, rat(&rs, 6)?.y + 30),
                pe(w, 8, 0, 0),
            ]),
            _ => {}
        }
        if f == 18 {
            ig = Some((dks.generation(), trs.generation(), doc.generation()));
        }
        let prev = rs.get(7).copied().unwrap_or_default();
        let o = h.st((1280, 800), dpi, Theme::dark(), &ev, f, |u| {
            u.dock_top(24, |x| {
                let _ = x.menu_bar(|b| {
                    b.submenu("F", |m| m.item("S", C::A));
                    b.submenu("E", |m| m.item("F", C::A));
                    b.submenu("V", |m| m.item("P", C::A));
                });
            });
            u.dock_top(28, |x| {
                let _ = x.tool_bar("tb", |b| {
                    let br = b.button("S", C::A);
                    (hv, _) = (br.hovered, put_r(&mut rs, 7, br.rect));
                    b.button("F", C::A);
                    b.button("P", C::A);
                });
            });
            u.dock_bottom(22, |x| {
                let _ = x.status_bar(&sts, |b| b.segment("U"));
            });
            u.dock_fill(|x| {
                drop(
                    g::DockWorkspace::new(&dks)
                        .min_leaf_size_logical(50, 40)
                        .show(x, "d", |p, z| match p {
                            VP::E0 => {
                                put_r(&mut rs, 1, z.avail_rect());
                                put_r(
                                    &mut rs,
                                    0,
                                    g::TreeView::new(&trs, &rt)
                                        .size(SizeSpec::FILL)
                                        .show(z)
                                        .control
                                        .rect,
                                );
                            }
                            VP::E1 | VP::E2 => {
                                put_r(&mut rs, 2, z.avail_rect());
                                put_r(
                                    &mut rs,
                                    3,
                                    g::TabControl::new(&tbs, &tb).show_bar(z, "t").response.rect,
                                );
                                let _ = z.text_box(&sr);
                                let ta = g::TextArea::new(if tbs.get() == 0 { &doc } else { &alt })
                                    .wrap_mode(WrapMode::CellWithKinsoku)
                                    .size(SizeSpec::FILL)
                                    .show(z);
                                put_r(&mut rs, 4, ta.response.rect);
                                if tbs.get() == 0 {
                                    ct = ta.caret_byte;
                                }
                            }
                            VP::E3 => {
                                put_r(&mut rs, 5, z.avail_rect());
                                let _ = g::PropertyGrid::new(&pgs, &pge)
                                    .width(220)
                                    .height(180)
                                    .show(z);
                            }
                            VP::E4 => {
                                put_r(&mut rs, 6, z.avail_rect());
                                let _ = g::VirtualList::new(500)
                                    .scroll_offset(&tsc)
                                    .row_height(20)
                                    .show(z, |rw, p| {
                                        rw.paint_background(p);
                                        rw.paint_text(p, "o");
                                    });
                            }
                        }),
                )
            });
            tp |= u
                .tooltip_if_hovered("t", prev, hv, g::TooltipDelay::Frames(2), "S")
                .is_some();
        })?;
        h.ras(&o.display_list)?;
        if f == 5 {
            ensure(!doc.text().contains("編集OK"), "Undo")?;
        } else if f == 20 {
            ensure_eq(
                Some((dks.generation(), trs.generation(), doc.generation())),
                ig,
                "gen",
            )?;
        }
    }
    let mm = pge.with(|v| v.first().and_then(|e| e.value.as_bool()));
    ensure(
        tp && trs.get().is_expanded(&1)
            && tsc.get() > 0
            && doc.text().contains("編集OK")
            && ct > 0
            && mm == Some(false),
        "VS",
    )
}

/// 2. MT5 型単一窓 MDI マルチチャート ＆ 10 万行気配値グリッド 20 フレーム連続駆動。
pub fn test_v100_mt5_mdi_chart_and_100k_grid_stress() -> TestResult {
    let mut md = g::MdiState::new();
    for (i, t, x, y) in [(0u32, "UJ", 12, 12), (1, "EU", 96, 68), (2, "AU", 180, 124)] {
        md.open_window(g::MdiWindowEntry::new(i, t, x, y, 420, 280));
    }
    let (ms, gs) = (Signal::new(md), Signal::new(g::DataGridState::new()));
    let cvs = [
        Signal::new(g::CanvasState::new()),
        Signal::new(g::CanvasState::new()),
        Signal::new(g::CanvasState::new()),
    ];
    let (tfs, lts, aut) = (Signal::new(0usize), Signal::new(10i32), Signal::new(true));
    let (chk, rad, sld) = (Signal::new(true), Signal::new(1u32), Signal::new(50i32));
    let cs = [
        g::DataGridColumn::new("S", 120)
            .min_width(60)
            .max_width(240),
        g::DataGridColumn::new("B", 110),
        g::DataGridColumn::new("A", 110),
        g::DataGridColumn::new("V", 90),
    ];
    let (mut h, mut mcv, mut dgr) = (H::mk(), RectPx::default(), RectPx::default());
    let mut tr = g::CanvasTransform::new((0, 0), (200, 160), g::ZoomScale::ONE, (0, 0));
    let (mut cp, mut ac, mut p0, mut rz, c0) =
        ((0, 0), (0, 0), (0, 0), false, cvs.first().ok_or("c0")?);
    for f in 0..20usize {
        let (w, mut ev) = (w0(), Vec::new());
        match f {
            1 => {
                pclk!(ev, w, false, mcv.x + 48, mcv.y + 24);
            }
            2 => ev.extend_from_slice(&[
                pe(w, 0, mcv.x + 48, mcv.y + 24),
                pe(w, 1, mcv.x + 48, mcv.y + 24),
            ]),
            3 | 4 => ev.push(pe(w, if f == 3 { 0 } else { 2 }, mcv.x + 88, mcv.y + 52)),
            5 => ms.update(|s| s.arrange_tile_vertical(mcv.width as i32, 700)),
            6..=8 => {
                if f == 6 {
                    let (ox, oy) = tr.viewport_origin_px();
                    (cp, ac) = ((ox + 80, oy + 60), tr.screen_to_canvas_px(ox + 80, oy + 60));
                }
                ev.extend_from_slice(&[
                    pe(w, 0, cp.0, cp.1),
                    pe(w, if f < 8 { 7 } else { 8 }, 0, 0),
                ]);
            }
            9 => {
                p0 = c0.get().pan_px();
                ev.push(pe(w, 5, cp.0, cp.1));
            }
            10 | 11 => ev.push(pe(w, if f == 10 { 0 } else { 6 }, cp.0 + 24, cp.1 - 16)),
            12 | 13 => {
                pclk!(ev, w, false, dgr.x + 40, dgr.y + 14);
            }
            14 => ev.extend_from_slice(&[
                pe(w, 0, dgr.x + 121, dgr.y + 14),
                pe(w, 1, dgr.x + 121, dgr.y + 14),
            ]),
            15 | 16 => ev.push(pe(w, if f == 15 { 0 } else { 2 }, dgr.x + 165, dgr.y + 14)),
            17..=19 => {
                let sy = [0i32, 49_950 * 24, 99_990 * 24]
                    .get(f - 17)
                    .copied()
                    .ok_or("s")?;
                gs.update(|s| s.set_scroll_px(0, sy));
            }
            _ => {}
        }
        let (mut calls, mut act, mut r0) = (0usize, None, 0usize);
        let o = h.st::<()>((1440, 900), D100, Theme::dark(), &ev, f, |u| {
            u.dock_top(74, |z| {
                let _ = g::GroupBox::new("B").show(z, |gp| {
                    gp.dock_left(220, |x| {
                        let _ = g::ComboBox::from_index(&tfs, &["M1", "M5"]).show(x);
                        let _ = g::NumericUpDown::new(&lts, 1..=100).show(x);
                    });
                    gp.dock_left(220, |x| {
                        let _ = g::ToggleSwitch::new("A", &aut).show(x);
                        let _ = g::CheckBox::new("C", &chk).show(x);
                    });
                    gp.dock_fill(|x| {
                        let _ = g::RadioButton::new("B", &rad, 1).show(x);
                        let _ = g::ProgressBar::new(65i32, 0..=100).show(x);
                        let _ = g::Slider::new(&sld, 0..=100).show(x);
                    });
                });
            });
            u.dock_left(820, |z| {
                let mr = z.mdi_workspace(&ms, |id, wu| {
                    let cr = g::CanvasView::new(cvs.get(id as usize).unwrap_or(c0))
                        .width(236)
                        .height(200)
                        .wheel_mode(g::CanvasWheelMode::ZoomAtCursor)
                        .pan_buttons(g::CanvasPanButtons::MiddleOnly)
                        .show(wu, |cx| {
                            cx.paint_grid(20, rgb(45, 50, 60), 4, rgb(75, 84, 98));
                            let ((x0, _, x1, _), mut pv) =
                                (cx.transform().visible_canvas_bounds_px(), None);
                            for i in (x0 / 12).max(0)..((x1 / 12) + 1).clamp(0, 50) {
                                let (x, y) = (i * 12 + 8, 40 + ((i * 17) % 70));
                                let col = if i % 2 == 0 {
                                    rgb(40, 190, 110)
                                } else {
                                    rgb(220, 75, 75)
                                };
                                cx.fill_canvas_rect(x, y, 8, 24, col);
                                if let Some(q) = pv {
                                    cx.draw_canvas_line(q, (x + 4, y + 12), 2, rgb(240, 200, 60));
                                }
                                pv = Some((x + 4, y + 12));
                            }
                            let (ox, oy) = cx.viewport_origin_px();
                            cx.paint_crosshair((ox + 60, oy + 50), Col::WHITE);
                        });
                    if id == 0 {
                        tr = cr.transform;
                    }
                });
                (mcv, act) = (mr.canvas_rect, mr.active_id);
            });
            u.dock_fill(|z| {
                let gr = g::DataGridView::new(&gs, &cs, 100_000).show(z, |ri, ci, wr| {
                    calls += 1;
                    match ci {
                        0 => wr.set_text("UJ"),
                        1 | 2 => wr.write_fixed_point(154_200 + (ri as i64 % 500), 3),
                        _ => wr.write_i64(ri as i64 % 50 + 1),
                    }
                });
                (dgr, r0) = (gr.control.rect, gr.first_visible_row);
                rz |= gr.resized_column.is_some();
            });
        })?;
        ensure(calls > 0 && calls <= 240, "eval")?;
        if f == 1 {
            ensure_eq(act, Some(0), "Z")?;
        } else if f == 4 {
            let w1 = ms.get().window(&0).ok_or("c0")?.clone();
            ensure(w1.x_logical > 12 && w1.y_logical > 12, "mv")?;
        } else if matches!(f, 6..=8) {
            let (sx, sy) = tr.canvas_to_screen_px(ac.0, ac.1);
            ensure((sx - cp.0).abs() <= 1 && (sy - cp.1).abs() <= 1, "proj")?;
        } else if f == 11 {
            ensure(c0.get().pan_px() != p0, "pan")?;
        } else if f == 18 {
            ensure((49_940..=49_960).contains(&r0), "mid")?;
        } else if f == 19 {
            ensure(r0 >= 99_940, "end")?;
            h.ras(&o.display_list)?;
        }
    }
    ensure(gs.get().sort().is_some() && rz, "sort/rz")
}
