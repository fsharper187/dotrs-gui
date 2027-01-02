//! `v1.0.0` 5 大想定アプリ横断総合ストレステスト群（後半 3 テスト）。

use alloc::{string::String, vec, vec::Vec};
use dotrs_font::WrapMode;
use dotrs_gui as g;
use dotrs_gui::{ColorBgra8 as Col, RectPx, Signal, Theme, Ui};
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8 as D100, KeyCode, KeyMod, PalEvent as Ev};

use super::{C, H, fx, kd, pe, rat, rc, rgb, w0};
use crate::{TestResult, ensure};

macro_rules! ok {
    ($e:expr) => {
        $e.map_err(|_| "stress2")?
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

/// 3. Paint.NET 型マルチパレット ＋ モーダル入力完全遮断ストレス。
pub fn test_v100_paintnet_palettes_and_modal_shield_stress() -> TestResult {
    let mut h = H::mk();
    let img = ok!(h.r.try_register_image_bgra8(32, 32, vec![180u8; 4096]));
    let st = g::StreamSignal::new();
    ok!(st.submit_bgra8(16, 16, &vec![200u8; 1024]));
    let cvs = Signal::new(g::CanvasState::with_zoom(g::ZoomScale::from_percent(150)));
    let (cps, ls) = (
        Signal::new(g::ColorPickerState::default()),
        Signal::new(Some(0usize)),
    );
    let (opa, pg) = (
        Signal::new(220i32),
        Signal::new(g::PropertyGridState::new()),
    );
    let pge = Signal::new(vec![g::PropertyEntry::int(1, "B", "S", 8, 1, 64, 1)]);
    let ft = Signal::new(g::FloatingWindowState::new(680, 36, 200, 110));
    let fc = Signal::new(g::FloatingWindowState::new(680, 160, 280, 320));
    let fl = Signal::new(g::FloatingWindowState::new(970, 36, 290, 420));
    let (dlg, msg) = (
        Signal::new(g::DialogState::closed()),
        Signal::new(g::DialogState::closed()),
    );
    let (mut tbr, mut cpr, mut lbr) = (RectPx::default(), RectPx::default(), RectPx::default());
    let (ic, mut pre, mut post) = (cps.get().rgba(), false, false);
    let (mut svc, mut svz, mut svp) = (ic, cvs.get().zoom(), cvs.get().pan_q8());
    for f in 0..18usize {
        if f == 4 {
            dlg.update(g::DialogState::open);
        } else if f == 9 {
            msg.update(g::DialogState::open);
        }
        let (w, mut ev) = (w0(), Vec::new());
        match f {
            1 => {
                pclk!(ev, w, false, cpr.x + 130, cpr.y + 232);
            }
            2 => {
                cvs.update(|s| s.set_pan_px(18, -12));
                (svc, svz, svp) = (cps.get().rgba(), cvs.get().zoom(), cvs.get().pan_q8());
                ensure(svc != ic, "ic")?;
            }
            3 | 5 | 11 | 15 => {
                pclk!(ev, w, false, 200, 200);
            }
            6 => {
                pclk!(ev, w, false, cpr.x + 72, cpr.y + 232);
            }
            7 => {
                pclk!(ev, w, false, lbr.x + 40, lbr.y + 36);
            }
            8 => {
                pclk!(ev, w, false, tbr.x + 20, tbr.y + 12);
            }
            9 => {
                ev.extend_from_slice(&[pe(w, 0, 200, 200), pe(w, 7, 0, 0)]);
                ptxt!(ev, w, "#FF0000");
            }
            10 => ev.extend_from_slice(&[
                pe(w, 0, cpr.x + 80, cpr.y + 50),
                pe(w, 1, cpr.x + 80, cpr.y + 50),
                pe(w, 0, cpr.x + 140, cpr.y + 90),
                pe(w, 2, cpr.x + 140, cpr.y + 90),
            ]),
            12 | 13 => {
                pclk!(ev, w, false, 780, 456);
            }
            16 => {
                pclk!(ev, w, false, cpr.x + 40, cpr.y + 232);
            }
            _ => {}
        }
        let mut cc = None;
        let o = h.st((1280, 800), D100, Theme::dark(), &ev, f, |u| {
            u.dock_top(28, |x| {
                let _ = x.tool_bar("tb", |b| tbr = b.button("B", C::A).rect);
            });
            u.dock_fill(|x| {
                let cv = g::CanvasView::new(&cvs)
                    .width(620)
                    .height(500)
                    .on_canvas_click(C::P);
                cc = cv
                    .show(x, |cx| {
                        cx.paint_checkerboard_canvas_rect(
                            0,
                            0,
                            240,
                            180,
                            12,
                            rgb(210, 214, 220),
                            rgb(165, 170, 178),
                        );
                        cx.painter()
                            .image(rc(80, 80, 64, 64), img, None, Col::WHITE, false);
                    })
                    .clicked_canvas_px;
                let _ = g::StreamView::new(&st)
                    .scale_mode(g::StreamScaleMode::IntegerScale)
                    .size(fx(64, 48))
                    .show(x);
            });
            let _ = g::FloatingWindow::new("T", &ft).show(u, "ft", |x| {
                let _ = g::Button::new("B", C::A).show(x);
            });
            let _ = g::FloatingWindow::new("C", &fc).show(u, "fc", |x| {
                cpr = x.avail_rect();
                let _ = g::ColorPicker::new(&cps).on_change(C::R).show(x);
            });
            let _ = g::FloatingWindow::new("L", &fl).show(u, "fl", |x| {
                lbr = g::ListBox::new(&ls, &["BG", "In", "FX"])
                    .size(fx(240, 80))
                    .show(x)
                    .control
                    .rect;
                let _ = g::Slider::new(&opa, 0..=255).size(fx(240, 24)).show(x);
                let _ = g::PropertyGrid::new(&pg, &pge)
                    .width(240)
                    .height(120)
                    .show(x);
            });
            let _ = u.dialog_host(&dlg, "R", g::DialogButtons::Ok, |_| {});
            let _ = u.message_box(
                &msg,
                "S",
                "確認",
                g::MessageBoxKind::Question,
                g::DialogButtons::Ok,
            );
        })?;
        let intact =
            cps.get().rgba() == svc && cvs.get().zoom() == svz && cvs.get().pan_q8() == svp;
        if f == 3 {
            pre = cc.is_some() && !o.emitted_cmds.is_empty();
        } else if matches!(f, 5..=11) {
            ensure(
                o.emitted_cmds.is_empty() && cc.is_none() && intact && ls.get() == Some(0),
                "貫通",
            )?;
        } else if f == 14 {
            ensure(
                !dlg.get().is_open() && !msg.get().is_open() && intact,
                "状態",
            )?;
        } else if f == 15 {
            post = cc.is_some();
        } else if f == 17 {
            h.ras(&o.display_list)?;
        }
    }
    let sw0 = g::DEFAULT_COLOR_SWATCHES.first().copied().ok_or("sw0")?;
    ensure(
        pre && post && (cps.get().rgba() != svc || cps.get().rgba() == sw0),
        "再開",
    )
}

/// 4. 複合ワークスペース ＋ `AppSession` 非同期 ＆ Dark/Light ＆ 極端リサイズ連続ストレス。
pub fn test_v100_unified_flagship_async_theme_resize_stress() -> TestResult {
    type U = (
        g::AsyncAction,
        g::Trigger,
        Signal<usize>,
        Signal<String>,
        Signal<u32>,
        g::StreamSignal,
        Signal<[RectPx; 3]>,
    );
    let m0: U = (
        g::AsyncAction::new(),
        g::Trigger::new(),
        Signal::new(0),
        Signal::new(String::from("init")),
        Signal::new(0),
        g::StreamSignal::new(),
        Signal::new([RectPx::default(); 3]),
    );
    ok!(m0.5.submit_bgra8(8, 8, &vec![120u8; 256]));
    let vw = |m: &U, u: &mut Ui<()>| {
        let bs = m.0.is_running();
        let b = g::Button::new("R", &m.0).size(fx(100, 28)).show(u);
        let c = g::ComboBox::from_index(&m.2, &["C", "M"])
            .enabled(!bs)
            .show(u);
        let t = g::TextBox::new(&m.3).enabled(!bs).show(u);
        let _ = g::StreamView::new(&m.5).size(fx(48, 36)).show(u);
        m.6.set_if_changed([b.rect, c.control.rect, t.response.rect]);
    };
    let app = g::App::<_, ()>::new("u", 800, 600, m0.clone())
        .with_execution_policy(g::AsyncExecutionPolicy::SingleThreadCooperative)
        .with_prefer_cpu_renderer(true)
        .bind_async(
            |m| &m.0,
            |m| async move {
                m.1.wait_async().await;
                m.4.update(|v| *v += 1);
                let _ = m.5.submit_bgra8(8, 8, &vec![220u8; 256]);
                Ok(())
            },
        );
    let mut ses = ok!(app.try_into_headless_session(vw));
    let (w, mut ev) = (ses.main_window(), Vec::new());
    for s in 0..10usize {
        let rs = ses.model().6.get();
        ev.clear();
        let (br, cr, tr) = (rat(&rs, 0)?, rat(&rs, 1)?, rat(&rs, 2)?);
        match s {
            1 => {
                pclk!(ev, w, false, br.x + 20, br.y + 12);
            }
            2 | 3 => {
                ensure(ses.model().0.is_running(), "b")?;
                pclk!(ev, w, false, cr.x + 24, cr.y + 12);
                pclk!(ev, w, false, tr.x + 16, tr.y + 10);
                ptxt!(ev, w, "X");
            }
            4 => ses.model().1.fire(),
            6 => {
                ensure(!ses.model().0.is_running(), "u")?;
                pclk!(ev, w, false, tr.x + 16, tr.y + 10);
                ptxt!(ev, w, "!");
            }
            7 => ses.set_theme(Theme::light()),
            8 => ev.push(Ev::Resized {
                window: w,
                width_px: 120,
                height_px: 90,
            }),
            9 => {
                ses.set_theme(Theme::dark());
                ev.push(Ev::Resized {
                    window: w,
                    width_px: 800,
                    height_px: 600,
                });
            }
            _ => {}
        }
        for e in &ev {
            let _ = ses.try_inject_event(e.clone());
        }
        let _ = ok!(ses.try_tick((s as u64 + 1) * 16_000));
        if s == 3 {
            ensure(
                ses.model().3.get() == "init" && ses.model().2.get() == 0,
                "lk",
            )?;
        }
    }
    ensure(
        ses.model().4.get() == 1 && ses.model().3.get().contains('!'),
        "done",
    )?;
    let sp = [
        (1280u32, 720u32, Theme::dark(), false),
        (120, 90, Theme::light(), true),
        (320, 1080, Theme::dark(), false),
        (3840, 2160, Theme::light(), false),
        (800, 600, Theme::dark(), true),
    ];
    let (mut h, mut dk, mut lt) = (H::mk(), false, false);
    for i in 0..10usize {
        let &(ww, hh, th, rs) = sp.get(i % 5).ok_or("s")?;
        let dl = h
            .st((ww, hh), D100, th, &[], i + 10, |u| vw(&m0, u))?
            .display_list;
        let fg = dl.commands().iter().any(|c| {
            let Ok(g::DecodedCommand::DrawGlyphRun {
                payload_offset,
                glyph_count,
                ..
            }) = c.try_decode()
            else {
                return false;
            };
            dl.try_glyph_run_slice(payload_offset, glyph_count)
                .is_ok_and(|gs| gs.iter().any(|x| x.fg_bgra8 == th.fg.to_bytes()))
        });
        dk |= dl.header().clear_bgra8 == Theme::dark().window_bg.to_bytes() && fg;
        lt |= dl.header().clear_bgra8 == Theme::light().window_bg.to_bytes() && fg;
        if rs {
            h.ras(&dl)?;
        }
    }
    ensure(dk && lt, "theme")
}

/// 5. 境界値・異常入力・ポップアップ／モーダル競合耐性 16 フレーム連続テスト。
pub fn test_v100_extreme_inputs_and_cascade_conflict_stress() -> TestResult {
    let mut gi = g::DataGridState::new();
    gi.set_scroll_px(0, 99_995 * 24);
    let (gs, vs) = (Signal::new(gi), Signal::new(99_995i32 * 24));
    let (tbs, tad) = (
        Signal::new(String::from("初期")),
        g::TextDoc::from_text("先頭行\n2行目"),
    );
    let dlg = Signal::new(g::DialogState::closed());
    let cols = [
        g::DataGridColumn::new("K", 100),
        g::DataGridColumn::new("V", 100),
    ];
    let (mx, mut h) = ("価格: ¥12,345 🚀 東京・禁則処理テスト！", H::mk());
    let (mut tbr, mut tar) = (RectPx::default(), RectPx::default());
    for f in 0..16usize {
        let sz = if matches!(f, 6..=9) {
            (160u32, 120u32)
        } else {
            (640, 480)
        };
        let rows = match f {
            0 | 1 => 100_000usize,
            2 | 3 => 0,
            4 | 5 => 1,
            _ => 100_000,
        };
        if f == 7 {
            dlg.update(g::DialogState::open);
        } else if f == 10 {
            dlg.set(g::DialogState::closed());
        }
        let (w, mut ev) = (w0(), Vec::new());
        match f {
            1 => {
                pclk!(ev, w, false, 20, 12);
            }
            5 => {
                pclk!(ev, w, true, 300, 220);
            }
            6 => ev.extend_from_slice(&[
                pe(w, 0, -4096, -2048),
                pe(w, 1, -4096, -2048),
                pe(w, 0, 32767, 32767),
                pe(w, 2, 32767, 32767),
            ]),
            8 => {
                pclk!(ev, w, false, -500, 20_000);
            }
            11 | 13 => {
                let t = if f == 11 { tbr } else { tar };
                pclk!(ev, w, false, t.x + 12, t.y + 8);
                ptxt!(ev, w, mx);
            }
            12 => {
                ev.extend_from_slice(&[
                    kd(KeyCode::Left, KeyMod::NONE),
                    kd(KeyCode::Backspace, KeyMod::NONE),
                ]);
                ptxt!(ev, w, "🚀");
            }
            14 => ev.extend_from_slice(&[
                kd(KeyCode::Home, KeyMod::NONE),
                kd(KeyCode::Right, KeyMod::NONE),
                kd(KeyCode::Delete, KeyMod::NONE),
            ]),
            _ => {}
        }
        let (mut dc, mut vc, mut tc, mut ac, mut pr) = (0usize, 0usize, 0usize, 0usize, None);
        let o = h.st::<()>(sz, D100, Theme::dark(), &ev, f, |u| {
            if f == 5 {
                u.open_popup_menu("e", (620, 460));
            }
            u.dock_top(24, |x| {
                let _ = x.menu_bar(|b| b.submenu("F", |m| m.submenu("S", |s| s.item("A", ()))));
            });
            let r1 = u.text_box(&tbs);
            let r2 = g::TextArea::new(&tad)
                .wrap_mode(WrapMode::CellWithKinsoku)
                .size(fx(260, 72))
                .show(u);
            (tbr, tc, tar, ac) = (
                r1.response.rect,
                r1.caret_byte,
                r2.response.rect,
                r2.caret_byte,
            );
            let _ = g::DataGridView::new(&gs, &cols, rows)
                .size(fx(260, 96))
                .show(u, |ri, _, w| {
                    dc += 1;
                    w.write_i64(ri as i64);
                });
            let _ = g::VirtualList::new(rows)
                .scroll_offset(&vs)
                .size(fx(260, 72))
                .show(u, |rw, p| {
                    vc += 1;
                    rw.paint_background(p);
                });
            pr = u
                .popup_menu("e", |m| m.submenu("S", |s| s.item("L", ())))
                .root_rect;
            let _ = u.dialog_host(&dlg, "C", g::DialogButtons::Ok, |_| {});
        })?;
        if rows == 0 {
            ensure(dc == 0 && vc == 0, "0件")?;
        }
        if let Some(p) = pr {
            ensure(
                p.x >= 0 && p.y >= 0 && p.right() <= sz.0 as i64 && p.bottom() <= sz.1 as i64,
                "pop",
            )?;
        }
        ensure(
            h.m.captured_id().is_none()
                && tbs.get().is_char_boundary(tc)
                && tad.text().is_char_boundary(ac),
            "u8",
        )?;
        if f == 15 {
            h.ras(&o.display_list)?;
        }
    }
    ensure(
        tbs.get().contains("東京") && tad.text().contains('🚀'),
        "cjk",
    )
}
