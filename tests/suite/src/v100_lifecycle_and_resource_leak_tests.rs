//! `v1.0.0` ウィンドウ世代・リソースストア・Retained UI 状態のゼロリーク監査（前半 3 テスト）。

pub use self::part2::{
    test_v100_capture_recorder_and_remote_reassembler_quota_audit,
    test_v100_shm_and_atomic_spsc_compositor_wraparound_audit,
};

use alloc::{format, string::String, vec, vec::Vec};
use dotrs_gui::{
    CanvasState, CanvasView, ColorBgra8 as Col, ColorPicker, ColorPickerState, ContextMenu,
    CpuBackend, DataGridColumn, DataGridState, DataGridView, DialogButtons, DialogHost,
    DialogState, DisplayList as Dl, DisplayListBuilder as Dlb, DisplayListQuota as DlQ, DockState,
    DockWorkspace, FontSlotId, ImageId, ListBox, MdiState, MdiWindowEntry, MdiWorkspace,
    MessageBox, MessageBoxKind, PopupMenu, PropertyEntry, PropertyGrid, PropertyGridState, RectPx,
    ResourceStore, Rgba8Straight, Sense, Signal, SizeSpec, StreamSignal, StreamSlotId,
    StreamSyncView, TextArea, TextBox, TextDoc, Theme, Tooltip, TreeNode, TreeState, TreeView, Ui,
    UiCmd, UiMemory,
};
use dotrs_gui_pal::headless::HeadlessPal;
use dotrs_gui_pal::{
    CursorIcon, DPI_SCALE_100_Q8_8 as D100, DirtyRectPx, KeyCode, KeyMod, MouseButton as MB,
    PalErrorKind, PalEvent as Ev, PalWindowId, WindowDescriptor as Wd, WindowKind,
};

use crate::{TestResult, ensure, ensure_eq, read_pixel_bgra8};

mod part2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ACmd {
    Act,
}
impl UiCmd for ACmd {}

macro_rules! ok {
    ($e:expr) => {
        $e.map_err(|_| "audit error")?
    };
}
pub(super) const fn rgb(r: u8, g: u8, b: u8) -> Col {
    Col::from_rgb(r, g, b)
}
const fn rc(x: i32, y: i32, w: u32, h: u32) -> RectPx {
    RectPx::new(x, y, w, h)
}
const fn fx(w: i32, h: i32) -> SizeSpec {
    SizeSpec::fixed(w, h)
}
pub(super) fn px(w: u32, h: u32, c: Col) -> Vec<u8> {
    (0..(w * h) as usize).flat_map(|_| c.to_bytes()).collect()
}
fn empty_st(s: &ResourceStore) -> bool {
    let i = s.image(ImageId(1)).is_none();
    i && s.stream(StreamSlotId(1)).is_none() && s.font_entry(FontSlotId(1)).is_none()
}
fn mv(window: PalWindowId, x_px: i32, y_px: i32) -> Ev {
    Ev::MouseMove {
        window,
        x_px,
        y_px,
        modifiers: KeyMod::NONE,
    }
}
fn clk(w: PalWindowId, button: MB, x: i32, y: i32) -> [Ev; 3] {
    let (window, x_px, y_px, modifiers) = (w, x, y, KeyMod::NONE);
    let d = Ev::MouseDown {
        window,
        button,
        x_px,
        y_px,
        modifiers,
    };
    let u = Ev::MouseUp {
        window,
        button,
        x_px,
        y_px,
        modifiers,
    };
    [mv(w, x, y), d, u]
}
fn stale(pal: &mut HeadlessPal, id: PalWindowId) -> TestResult {
    ensure(!pal.is_window_alive(id), "破棄済み生存")?;
    let st = Some(PalErrorKind::StaleWindowId);
    let (a, b) = (
        pal.try_window_size(id).err(),
        pal.try_destroy_window(id).err(),
    );
    ensure_eq(
        (a.map(|e| e.kind()), b.map(|e| e.kind())),
        (st, st),
        "Stale",
    )
}

/// 1. `HeadlessPal` 親窓＋複数 `ToolWindow` 生成・連動破棄 128 反復＆世代 ABA 防止監査。
pub fn test_v100_pal_window_and_tool_window_generation_leak_audit() -> TestResult {
    let (mut pal, mut ids) = (HeadlessPal::new(D100), Vec::with_capacity(516));
    let (p, drt) = (
        px(64, 48, rgb(40, 120, 200)),
        [DirtyRectPx::new(0, 0, 16, 16)],
    );
    let md = Wd::new("m", 320, 240);
    for cy in 0..128u32 {
        let (eg, mid) = (cy + 1, ok!(pal.try_create_window(&md)));
        ensure((mid.index, mid.generation) == (0, eg), "親世代")?;
        let td = Wd::new("t", 64, 48).with_kind(WindowKind::ToolWindow { owner: mid });
        let ta = ok!(pal.try_create_window(&td));
        let tb = ok!(pal.try_create_window(&td));
        let tc = ok!(pal.try_create_window(&td));
        let og = (ta.index, tb.index, tc.index) == (1, 2, 3)
            && (ta.generation, tb.generation, tc.generation) == (eg, eg, eg);
        ensure(og, "子世代")?;
        ids.extend_from_slice(&[mid, ta, tb, tc]);
        for w in [mid, ta, tb, tc] {
            ensure(pal.is_window_alive(w), "生存")?;
            ok!(pal.try_set_cursor_icon(w, CursorIcon::Hand));
            ok!(pal.try_set_ime_cursor_rect(w, 8, 12, 2, 16));
        }
        ok!(pal.try_present_dirty_rects(ta, &p, 64, 48, 256, &drt));
        let [m0, m1, m2] = clk(tc, MB::Left, 12, 14);
        let evs = [
            Ev::Resized {
                window: mid,
                width_px: 360,
                height_px: 260,
            },
            Ev::Moved {
                window: ta,
                x_px: 24,
                y_px: 32,
            },
            Ev::Focused {
                window: tb,
                focused: true,
            },
            m0,
            m1,
            m2,
        ];
        for ev in evs {
            ok!(pal.try_inject_event(ev));
        }
        let mut n = 0usize;
        while ok!(pal.try_poll_event()).is_some() {
            n += 1;
        }
        ensure_eq(n, 6, "消費数")?;
        ok!(pal.try_destroy_window(ta));
        stale(&mut pal, ta)?;
        ensure(
            pal.is_window_alive(mid) && pal.is_window_alive(tb) && pal.is_window_alive(tc),
            "誤破棄",
        )?;
        ok!(pal.try_destroy_window(mid));
        for s in [mid, tb, tc] {
            stale(&mut pal, s)?;
        }
        ensure_eq(
            pal.try_create_window(&td).err().map(|e| e.kind()),
            Some(PalErrorKind::OwnerNotFound),
            "親なし",
        )?;
    }
    let pr = ok!(pal.try_create_window(&md));
    ensure((pr.index, pr.generation) == (0, 129), "g129")?;
    ok!(pal.try_destroy_window(pr));
    ids.push(pr);
    for old in ids {
        stale(&mut pal, old)?;
    }
    ensure(ok!(pal.try_poll_event()).is_none(), "残存")
}

/// 2. `ResourceStore` 動的画像・`StreamSignal`・`StreamSlot` 256 反復監査。
pub fn test_v100_resource_store_image_and_stream_churn_audit() -> TestResult {
    let (mut sr, mut cpu, bg) = (ResourceStore::new(), CpuBackend::new(), rgb(10, 14, 20));
    ensure(empty_st(&sr), "初期非空")?;
    for cy in 0..256u32 {
        let ci = rgb(((cy * 7) % 200 + 30) as u8, 90, 180);
        let cp = rgb(230, 70, ((cy * 11) % 200 + 20) as u8);
        let mut ids = Vec::with_capacity(3);
        for (w, h) in [(32u32, 32u32), (64, 48), (96, 64)] {
            ids.push(ok!(sr.try_register_image_bgra8(w, h, px(w, h, ci))));
        }
        let (sid, sig) = (ok!(sr.try_create_stream_slot(64, 48)), StreamSignal::new());
        let (fpx, ppx) = (px(64, 48, rgb(30, 150, 70)), px(16, 16, cp));
        ok!(sig.submit_bgra8(64, 48, &fpx));
        ok!(sig.submit_rect_bgra8(8, 8, 16, 16, &ppx));
        if cy % 64 == 0 {
            let tn = px(4, 4, cp);
            for s in 0..70u32 {
                ok!(sig.submit_rect_bgra8((s % 12) * 4, ((s / 12) % 8) * 4, 4, 4, &tn));
            }
            ensure(
                sig.with_frame_data(|_, _, _, _, r| r.len()) <= 64,
                "Dirty>64",
            )?;
        }
        let sy = sig.with_sync_view(0, |_, v| match v {
            StreamSyncView::Full { pixels_bgra8, .. } => {
                sr.try_update_stream_full(sid, 64, 48, pixels_bgra8).is_ok()
            }
            _ => false,
        });
        ensure(sy, "sync")?;
        ok!(sr.try_update_stream_rect(sid, 8, 8, 16, 16, &ppx, 64));
        let mut b = Dlb::new(128, 96, 256, bg);
        for (i, &id) in ids.iter().enumerate() {
            ok!(b.try_blit_image(
                0,
                rc((i as i32) * 32, 0, 32, 32),
                id,
                None,
                Col::WHITE,
                false
            ));
        }
        ok!(b.try_blit_stream(0, rc(0, 32, 64, 48), sid, None, Col::WHITE, false));
        let dl = ok!(Dl::try_decode(&ok!(b.try_finish_raw()), &DlQ::new()));
        ok!(cpu.try_render(&dl, &sr));
        let (fb, sd) = (cpu.framebuffer_bgra8(), cpu.stride_bytes());
        ensure_eq(
            (
                read_pixel_bgra8(fb, sd, 4, 4)?,
                read_pixel_bgra8(fb, sd, 12, 44)?,
            ),
            (ci, cp),
            "画素",
        )?;
        sr = ResourceStore::new();
        let gone = ids.iter().all(|&id| sr.image(id).is_none())
            && sr.stream(sid).is_none()
            && sr.try_update_stream_full(sid, 64, 48, &fpx).is_err()
            && sr
                .try_update_stream_rect(sid, 0, 0, 4, 4, &ppx, 16)
                .is_err();
        ensure(gone, "旧ID")?;
        cpu.force_full_invalidate();
        ok!(cpu.try_render(&dl, &sr));
        let c0 = read_pixel_bgra8(cpu.framebuffer_bgra8(), cpu.stride_bytes(), 4, 4)?;
        ensure_eq(c0, bg, "クリア")?;
    }
    ensure(empty_st(&sr), "残存")
}

struct RetSigs {
    dk: Signal<DockState<u8>>,
    md: Signal<MdiState<u8>>,
    tr: Signal<TreeState<u32>>,
    gd: Signal<DataGridState>,
    dc: TextDoc,
    tb: Signal<String>,
    cp: Signal<ColorPickerState>,
    pg: Signal<PropertyGridState>,
    pr: Signal<Vec<PropertyEntry>>,
    cv: Signal<CanvasState>,
    ls: Signal<Option<usize>>,
    dl: Signal<DialogState>,
    ms: Signal<DialogState>,
}
fn draw_ret(
    s: &RetSigs,
    it: &[&str],
    u: &mut Ui<ACmd>,
    tbr: &mut RectPx,
    cxr: &mut RectPx,
    tid: &mut Option<dotrs_gui::ControlId>,
) {
    let lf = [TreeNode::leaf(2u32, "L")];
    let rt = [TreeNode::branch(1u32, "R", &lf)];
    let cs = [DataGridColumn::new("K", 72), DataGridColumn::new("V", 72)];
    u.dock_top(30, |x| {
        let r = TextBox::new(&s.tb)
            .key("fixed-tb")
            .size(fx(140, 24))
            .show(x);
        (*tbr, *tid) = (r.response.rect, Some(r.response.id));
    });
    u.dock_bottom(120, |x| {
        let _ = MdiWorkspace::new(&s.md).show(x, "m", |w, m| {
            if w == 0 {
                let cv = CanvasView::new(&s.cv).width(120).height(70);
                let _ = cv.show(m, |c| c.fill_canvas_rect(4, 4, 24, 16, rgb(60, 140, 220)));
            } else {
                let _ = ColorPicker::new(&s.cp).width(150).sv_height(60).show(m);
            }
        });
    });
    u.dock_left(170, |x| {
        let trg = x.control("ta", fx(150, 22), Sense::HOVER | Sense::CLICK, |c, p| {
            p.fill_rect(c.rect(), rgb(44, 52, 68));
        });
        *cxr = trg.rect;
        let _ = Tooltip::new("T").immediate().show_for(x, &trg);
        let _ = ContextMenu::new(&trg).show(x, |m| m.item("A", ACmd::Act));
        let _ = PopupMenu::new("p").show(x, |m| m.item("B", ACmd::Act));
        let _ = ListBox::new(&s.ls, it).size(fx(150, 64)).show(x);
        let dg = DataGridView::new(&s.gd, &cs, 32).size(fx(150, 100));
        let _ = dg.show(x, |r, c, w| w.write_i64((r as i64) * 10 + c as i64));
    });
    u.dock_fill(|x| {
        let _ = DockWorkspace::new(&s.dk).show(x, "d", |p, d| {
            if p == 0 {
                let _ = TreeView::new(&s.tr, &rt).size(fx(140, 80)).show(d);
                let _ = PropertyGrid::new(&s.pg, &s.pr).height(80).show(d);
            } else {
                let _ = TextArea::new(&s.dc).size(fx(200, 120)).show(d);
            }
        });
    });
    let _ = DialogHost::new(&s.dl, "H")
        .buttons(DialogButtons::Ok)
        .show(u, |_| {});
    let _ = MessageBox::new(&s.ms, "N", "B")
        .kind(MessageBoxKind::Info)
        .show(u);
}

/// 3. Retained `ControlId` 状態・Undo 履歴・ポップアップ／モーダル 512F 有界性監査。
pub fn test_v100_retained_ui_control_state_boundedness_audit() -> TestResult {
    let mut md = MdiState::new();
    md.open_window(MdiWindowEntry::new(0u8, "Cv", 0, 0, 150, 110));
    md.open_window(MdiWindowEntry::new(1u8, "Cp", 155, 0, 180, 110));
    let mut tr = TreeState::<u32>::new();
    let _ = tr.select(Some(1));
    let s = RetSigs {
        dk: Signal::new(DockState::new(vec![0u8, 1u8])),
        md: Signal::new(md),
        tr: Signal::new(tr),
        gd: Signal::new(DataGridState::new()),
        dc: TextDoc::from_text("0123456789ABCDEF"),
        tb: Signal::new(String::from("keep-")),
        cp: Signal::new(ColorPickerState::new(Rgba8Straight::rgb(64, 156, 255))),
        pg: Signal::new(PropertyGridState::new()),
        pr: Signal::new(vec![PropertyEntry::int(1, "G", "S", 10, 0, 100, 1)]),
        cv: Signal::new(CanvasState::new()),
        ls: Signal::new(Some(0usize)),
        dl: Signal::new(DialogState::closed()),
        ms: Signal::new(DialogState::closed()),
    };
    let (mut mem, win) = (UiMemory::new(), PalWindowId::from_parts(0, 1));
    let (pool, toks) = (
        ["I0", "I1", "I2", "I3", "I4", "I5", "I6", "I7"],
        ["AA", "BB", "CC", "DD"],
    );
    let (mut tbr, mut cxr, mut tid, mut sn, mut fc) =
        (RectPx::default(), RectPx::default(), None, None, None);
    for f in 1..=512u32 {
        let (off, ph) = (((f as usize) % 7) * 2, f % 16);
        ok!(s.dc.try_replace_range(
            off,
            off + 2,
            toks.get((f as usize) % 4).copied().unwrap_or("AA")
        ));
        if f > 8 && ph == 8 {
            s.dl.set(DialogState::open_default());
        } else if f > 8 && ph == 12 {
            s.ms.set(DialogState::open_default());
        }
        let esc = Ev::KeyDown {
            window: win,
            key: KeyCode::Escape,
            modifiers: KeyMod::NONE,
            repeat: false,
        };
        let evs = match (f, ph) {
            (2, _) => clk(win, MB::Left, tbr.x + 120, tbr.y + 10).to_vec(),
            (3, _) => vec![
                Ev::TextInput {
                    window: win,
                    ch: 'V',
                },
                Ev::TextInput {
                    window: win,
                    ch: '1',
                },
            ],
            (_, 4) if f > 8 => clk(win, MB::Right, cxr.x + 8, cxr.y + 8).to_vec(),
            (_, 5 | 9 | 13) if f > 8 => vec![esc],
            (_, 2) => vec![mv(win, cxr.x + 6, cxr.y + 6)],
            _ => vec![mv(win, 630, 470)],
        };
        let it = pool.get(..((ph as usize) % 8) + 1).unwrap_or(&pool);
        let ts = f as u64 * 16_000;
        let o = ok!(Ui::<ACmd>::try_run_frame(
            &mut mem,
            640,
            480,
            256,
            Theme::dark(),
            &evs,
            ts,
            |u| {
                draw_ret(&s, it, u, &mut tbr, &mut cxr, &mut tid);
            }
        ));
        let cur = (
            o.display_list.commands().len(),
            o.display_list.clips().len(),
            o.display_list.payload().len(),
        );
        if f == 64 {
            (sn, fc) = (Some(cur), mem.focused_id());
        } else if f == 300 || f == 512 {
            ensure(format!("{:?}", s.dc).contains("undo_depth: 256"), "Undo")?;
            if f == 512 {
                ensure_eq(Some(cur), sn, "DL増殖")?;
            }
        }
    }
    let ef = tid.ok_or("tid")?;
    ensure(fc == Some(ef) && mem.focused_id() == Some(ef), "フォーカス")?;
    ensure_eq(
        (s.tb.get().as_str(), s.tr.get().selected()),
        ("keep-V1", Some(&1u32)),
        "状態",
    )?;
    ensure(s.dc.len_bytes() == 16 && s.dc.undo(), "Undo")
}
