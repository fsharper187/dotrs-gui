//! `v1.0.0` パイプライン E2E・動的 DPI/リサイズ・決定論検証（常時有効 3 テスト）。

#[cfg(feature = "gpu")]
pub use self::part2::test_v100_flagship_cpu_gpu_multi_frame_parity;
#[cfg(feature = "compression")]
pub use self::part2::test_v100_zstd_record_and_remote_roundtrip;

use alloc::{format, vec, vec::Vec};
use dotrs::System::IO::Hashing::XxHash64;
use dotrs_gui::{
    AtomicSpscCompositorRing as Spsc, CaptureTriggerKind as Ctk, CapturedFrame as Cf,
    ColorBgra8 as Col, CompositorRingConfig as Rcg, CompositorWindowPlacement as Pl, CpuBackend,
    DataGridColumn as Dgc, DataGridState, DataGridView, DisplayList as Dl,
    DisplayListBuilder as Dlb, DisplayListPlayer as DlP, DisplayListQuota as DlQ,
    DisplayListRecorder as DlR, DockState, DockWorkspace, FrameCaptureConfig, FrameCaptureHub,
    FrameCaptureInfo as Fci, FrameCaptureTap, MenuBar, REMOTE_FLAG_RETRANSMIT,
    RecorderConfig as RecC, RecordingQuota, RectPx, RemoteMtuConfig, RemotePacketView as Rpv,
    RemoteReassembleOutcome as Out, RemoteReassembler as Rx, RemoteUiSender as Tx, ResourceStore,
    Signal, SizeSpec, StatusBar, StreamChunkDesc, TextArea, TextDoc, Theme, ToolBar, TreeNode,
    TreeState, TreeView, Ui, UiCmd, UiMemory, packetize_stream_update,
    try_composite_shared_windows, try_init_shm_ring, try_shm_publish_frame,
};
use dotrs_gui_pal::{
    DPI_SCALE_100_Q8_8 as D100, KeyMod, MouseButton as MB, PalEvent as Ev, PalWindowId,
};

use crate::{TestResult, ensure, ensure_eq};

#[cfg(any(feature = "compression", feature = "gpu"))]
mod part2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PC {
    A,
}
impl UiCmd for PC {}

macro_rules! ok {
    ($e:expr) => {
        $e.map_err(|_| "pipe error")?
    };
}

pub(super) const fn rgb(r: u8, g: u8, b: u8) -> Col {
    Col::from_rgb(r, g, b)
}
pub(super) const fn rc(x: i32, y: i32, w: u32, h: u32) -> RectPx {
    RectPx::new(x, y, w, h)
}
const fn pl(window_id: u32, x_px: i32, y_px: i32, z_order: i32) -> Pl {
    Pl {
        window_id,
        x_px,
        y_px,
        z_order,
        visible: true,
    }
}
pub(super) fn px(w: u32, h: u32, p: [u8; 4]) -> Vec<u8> {
    (0..(w * h) as usize).flat_map(|_| p).collect()
}
fn xh(b: &[u8]) -> u64 {
    XxHash64::hash_to_u64(b)
}
fn enc(dl: &Dl) -> Result<Vec<u8>, &'static str> {
    let mut b = Vec::new();
    for c in dl.clips() {
        b.extend_from_slice(&c.to_le_bytes());
    }
    for c in dl.commands() {
        b.extend_from_slice(&c.to_le_bytes());
    }
    b.extend_from_slice(dl.payload());
    let mut h = *dl.header();
    h.stored_body_byte_len = ok!(u32::try_from(b.len()));
    h.body_xxhash64 = xh(&b);
    let mut out = Vec::with_capacity(48 + b.len());
    out.extend_from_slice(&h.to_le_bytes());
    out.extend_from_slice(&b);
    Ok(out)
}
pub(super) fn rx_ui(rx: &mut Rx, pks: &[Vec<u8>]) -> Result<Vec<u8>, &'static str> {
    let mut got = None;
    for p in pks {
        if let Out::UiDisplayListReady {
            display_list_bytes, ..
        } = ok!(rx.try_ingest_datagram(p))
        {
            got = Some(display_list_bytes);
        }
    }
    got.ok_or("UDP 未完")
}
fn shm(id: u32, cap: u32, w: u32, h: u32, raw: &[u8]) -> Result<Vec<u8>, &'static str> {
    let cfg = ok!(Rcg::try_new(id, 2, cap, w, h, 256));
    let mut buf = vec![0u8; ok!(cfg.try_required_bytes())];
    ok!(try_init_shm_ring(&mut buf, &cfg));
    let _ = ok!(try_shm_publish_frame(&mut buf, 1, 1_000, 1, raw));
    Ok(buf)
}
pub(super) fn ed(
    m: &mut UiMemory,
    w: u32,
    h: u32,
    d: u16,
    s: u32,
) -> Result<(Dl, Vec<u8>), &'static str> {
    let (dk, tr) = (
        Signal::new(DockState::new(vec![0u8, 1u8])),
        Signal::new(TreeState::with_expanded(vec![1u32])),
    );
    let (lf, st) = (
        [TreeNode::leaf(2u32, "lib.rs")],
        Signal::new(format!("F{s}")),
    );
    let rt = [TreeNode::branch(1u32, "src", &lf)];
    let doc = TextDoc::from_text(if s % 2 == 0 { "fn a(){}" } else { "fn b(){}" });
    let ts = (s as u64 + 1) * 16_000;
    let o = ok!(Ui::<PC>::try_run_frame(
        m,
        w,
        h,
        d,
        Theme::dark(),
        &[],
        ts,
        |u| {
            u.dock_top(22, |x| {
                let _ = MenuBar::new("mb").show(x, |a| a.submenu("F", |b| b.item("O", PC::A)));
            });
            u.dock_top(26, |x| {
                let _ = ToolBar::new("tb").show(x, |a| {
                    let _ = a.button("R", PC::A);
                });
            });
            u.dock_bottom(20, |x| {
                let _ = StatusBar::new("sb", &st).show(x, |a| a.segment("1.0"));
            });
            u.dock_fill(|x| {
                let _ = DockWorkspace::new(&dk).show(x, "dk", |p, z| {
                    if p == 0 {
                        let _ = TreeView::new(&tr, &rt).size(SizeSpec::FILL).show(z);
                    } else {
                        let _ = TextArea::new(&doc).size(SizeSpec::FILL).show(z);
                    }
                });
            });
        }
    ));
    let r = enc(&o.display_list)?;
    Ok((o.display_list, r))
}
fn ch_raw(w: u32, h: u32, st: u32) -> Result<Vec<u8>, &'static str> {
    let mut b = Dlb::new(w, h, D100, rgb(16, 22, 34));
    let (sw, sh) = (w.saturating_sub(24).max(1), h.saturating_sub(24).max(1));
    for i in 0..180u32 {
        let r = rc(
            ((i * 11 + st * 5) % sw) as i32,
            ((i * 7 + st * 3) % sh) as i32,
            16,
            12,
        );
        ok!(b.try_fill_rect(0, r, rgb(30 + (i % 180) as u8, 120, 210)));
    }
    Ok(ok!(b.try_finish_raw()))
}
fn meta_eq(dl: &Dl, w: u32, h: u32, d: u16) -> TestResult {
    let hd = dl.header();
    ensure_eq(
        (hd.target_width_px, hd.target_height_px, hd.dpi_scale_q8_8),
        (w, h, d),
        "メタ",
    )
}

/// 1. 複合 UI → キャプチャ → 録画/再生 → ロス再送 UDP → SPSC マルチ窓コンポジタ E2E。
pub fn test_v100_full_capture_record_udp_compositor_e2e() -> TestResult {
    let (q, res, mut cpu) = (DlQ::new(), ResourceStore::new(), CpuBackend::new());
    let (mut m1, mut hub) = (
        UiMemory::new(),
        FrameCaptureHub::new(FrameCaptureConfig::new(8)),
    );
    hub.set_continuous(true);
    let mut rec = DlR::new(RecC::new(480, 320, 256).with_zstd(false));
    let (mut live, mut w1, ct) = (Vec::new(), Vec::new(), Ctk::Continuous);
    for f in 0..6u32 {
        let (dl, raw) = ed(&mut m1, 480, 320, 256, f)?;
        let dt = ok!(cpu.try_render(&dl, &res)).dirty_tiles;
        let inf = Fci {
            window_id: PalWindowId::from_parts(0, 0),
            frame_seq: f as u64 + 1,
            pts_micros: (f as u64 + 1) * 16_666,
            width_px: 480,
            height_px: 320,
            dirty_tile_count: dt,
            dropped_frames_delta: 0,
        };
        let cf = Cf::try_from_strided_bgra8(inf, cpu.stride_bytes(), ct, cpu.framebuffer_bgra8());
        hub.on_readback_scheduled(ct);
        hub.on_captured_frame(ok!(cf));
        ok!(rec.try_record_frame(inf.frame_seq, inf.pts_micros, &dl));
        live.push(cpu.framebuffer_bgra8().to_vec());
        w1 = raw;
    }
    let (mut pp, mut n) = (0u64, 0usize);
    while let Some(cf) = hub.try_pop_frame() {
        ensure(
            cf.width_px() == 480 && cf.height_px() == 320 && cf.pts_micros() > pp,
            "cap",
        )?;
        (pp, n) = (cf.pts_micros(), n + 1);
    }
    ensure_eq(n, 6, "cap n")?;
    let mut pl_r = ok!(DlP::try_from_bytes(
        ok!(rec.try_finish()),
        RecordingQuota::new()
    ));
    let mut cr = CpuBackend::new();
    for fb in &live {
        let cf = ok!(pl_r.try_replay_next_cpu_frame(&mut cr, &res)).ok_or("EOF")?;
        ensure_eq(xh(&cf.to_tight_bgra8()), xh(fb), "replay")?;
    }
    let (w2, mtu) = (
        ch_raw(480, 320, 3)?,
        ok!(RemoteMtuConfig::try_with_mtu(1_200)),
    );
    let (mut tx, mut rx, mut pk) = (
        Tx::new(mtu).with_keyframe_interval(0),
        Rx::new(),
        Vec::new(),
    );
    let _ = ok!(tx.try_send_ui_frame(1, true, &w2, &mut pk));
    ensure(pk.len() >= 4, "pk<4")?;
    for (i, p) in pk.iter().enumerate() {
        if i != 1 {
            let _ = ok!(rx.try_ingest_datagram(p));
        }
    }
    let nacks = rx.build_selective_nacks(1);
    let ndg = ok!(nacks.first().ok_or("nack")?.try_encode_datagram(1));
    let Out::SelectiveNackReceived(dec) = ok!(rx.try_ingest_datagram(&ndg)) else {
        return Err("nack");
    };
    let mut rt = Vec::new();
    ensure_eq(ok!(tx.try_collect_retransmits(&dec, &mut rt)), 1, "rt")?;
    for r in &rt {
        let fl = ok!(Rpv::try_parse(r)).header.packet_flags;
        ensure((fl & REMOTE_FLAG_RETRANSMIT) != 0, "RETX")?;
    }
    ensure_eq(&rx_ui(&mut rx, &rt)?, &w2, "再送")?;
    let sd = StreamChunkDesc {
        slot_id: 1,
        full_width_px: 32,
        full_height_px: 16,
        rect_x_px: 0,
        rect_y_px: 0,
        rect_w_px: 32,
        rect_h_px: 16,
        stride_bytes: 128,
    };
    let mut sp = Vec::new();
    let _ = ok!(packetize_stream_update(
        1,
        &sd,
        &px(32, 16, [20, 180, 240, 255]),
        0,
        mtu,
        &mut sp
    ));
    ensure(!sp.is_empty(), "sp")?;
    let mut b3 = Dlb::new(320, 240, 256, rgb(220, 60, 40));
    ok!(b3.try_fill_rect(0, rc(0, 0, 320, 240), rgb(220, 60, 40)));
    let w3 = ok!(b3.try_finish_raw());
    let cap = w1.len().max(w2.len()).max(w3.len()).max(512) as u32;
    let s1 = shm(1, cap, 480, 320, &w1)?;
    let s2 = shm(2, cap, 480, 320, &w2)?;
    let s3 = shm(3, cap, 320, 240, &w3)?;
    let pa = [pl(1, 20, 20, 1), pl(2, 300, 240, 2), pl(3, 100, 80, 3)];
    let pb = [pl(1, 20, 20, 3), pl(2, 300, 240, 2), pl(3, 100, 80, 1)];
    let bg = [16, 20, 28, 255];
    let ca = ok!(try_composite_shared_windows(
        800,
        600,
        bg,
        1_000,
        &[&s1, &s2, &s3],
        &pa,
        &res,
        &q
    ));
    let cb = ok!(try_composite_shared_windows(
        800,
        600,
        bg,
        2_000,
        &[&s1, &s2, &s3],
        &pb,
        &res,
        &q
    ));
    ensure_eq(
        ca.pixel_bgra8(120, 100),
        Some(rgb(220, 60, 40).to_bytes()),
        "w3",
    )?;
    ensure(ca.pixel_bgra8(120, 100) != cb.pixel_bgra8(120, 100), "Z")
}

/// 2. 動的 DPI 変更（100%/150%/200%）＆リサイズ横断ストリーム連続整合。
pub fn test_v100_dynamic_dpi_and_resize_stream_continuity() -> TestResult {
    let stgs = [(640u32, 400u32, 256u16), (720, 450, 384), (800, 500, 512)];
    let (mut mem, mut cpu, res) = (UiMemory::new(), CpuBackend::new(), ResourceStore::new());
    let mut rec = DlR::new(RecC::new(640, 400, 256).with_zstd(false));
    let mtu = ok!(RemoteMtuConfig::try_with_mtu(1_200));
    let (mut tx, mut rx) = (Tx::new(mtu).with_keyframe_interval(0), Rx::new());
    let spsc = ok!(Spsc::try_new(ok!(Rcg::try_new(
        9, 4, 65_536, 800, 500, 256
    ))));
    let (q, mut pk, mut od) = (DlQ::new(), Vec::new(), Vec::new());
    for f in 0..9u32 {
        let &(w, h, d) = stgs.get((f / 3) as usize).ok_or("s")?;
        let (dl, raw) = ed(&mut mem, w, h, d, f)?;
        meta_eq(&dl, w, h, d)?;
        ok!(rec.try_record_frame(f as u64 + 1, (f as u64 + 1) * 16_000, &dl));
        pk.clear();
        let _ = ok!(tx.try_send_ui_frame(f + 1, true, &raw, &mut pk));
        let (rb, hr) = (rx_ui(&mut rx, &pk)?, xh(&raw));
        ensure_eq(xh(&rb), hr, "UDP")?;
        ensure(
            ok!(spsc.try_publish(f as u64 + 1, (f as u64 + 1) * 16_000, 1, &rb)),
            "pub",
        )?;
        let sl = ok!(spsc.try_consume_into(&mut od, &q)).ok_or("e")?;
        ensure_eq(sl.display_list_xxhash64, hr, "SPSC")?;
        ok!(cpu.try_render(&ok!(Dl::try_decode(&od, &q)), &res));
    }
    let mut pl_r = ok!(DlP::try_from_bytes(
        ok!(rec.try_finish()),
        RecordingQuota::new()
    ));
    for f in 0..9u32 {
        let &(w, h, d) = stgs.get((f / 3) as usize).ok_or("s2")?;
        meta_eq(
            &ok!(pl_r.try_next_frame()).ok_or("EOF")?.display_list,
            w,
            h,
            d,
        )?;
    }
    Ok(())
}

fn run_det() -> Result<Vec<(u64, u64)>, &'static str> {
    let (window, modifiers) = (PalWindowId::from_parts(0, 1), KeyMod::NONE);
    let (mut mem, mut cpu, res) = (UiMemory::new(), CpuBackend::new(), ResourceStore::new());
    let (grid, doc) = (
        Signal::new(DataGridState::new()),
        TextDoc::from_text("fn det(){}"),
    );
    let (cols, mut out) = ([Dgc::new("S", 100), Dgc::new("P", 100)], Vec::new());
    for f in 0..12u32 {
        let evs = match f {
            1..=3 => vec![
                Ev::MouseMove {
                    window,
                    x_px: 40,
                    y_px: 14,
                    modifiers,
                },
                Ev::MouseDown {
                    window,
                    button: MB::Left,
                    x_px: 40,
                    y_px: 14,
                    modifiers,
                },
                Ev::MouseUp {
                    window,
                    button: MB::Left,
                    x_px: 40,
                    y_px: 14,
                    modifiers,
                },
            ],
            4..=6 => vec![Ev::TextInput { window, ch: 'A' }],
            7..=9 => vec![Ev::MouseWheel {
                window,
                delta_x_q8: 0,
                delta_y_q8: -256,
                modifiers,
            }],
            _ => Vec::new(),
        };
        let ts = (f as u64 + 1) * 16_000;
        let o = ok!(Ui::<PC>::try_run_frame(
            &mut mem,
            400,
            260,
            256,
            Theme::dark(),
            &evs,
            ts,
            |ui| {
                ui.dock_left(180, |u| {
                    let _ = TextArea::new(&doc).size(SizeSpec::FILL).show(u);
                });
                ui.dock_fill(|u| {
                    let dg = DataGridView::new(&grid, &cols, 200).size(SizeSpec::FILL);
                    let _ = dg.show(u, |ri, ci, w| {
                        if ci == 0 {
                            w.set_text("SYM");
                        } else {
                            w.write_i64(ri as i64 * 10);
                        }
                    });
                });
            }
        ));
        ok!(cpu.try_render(&o.display_list, &res));
        out.push((xh(&enc(&o.display_list)?), xh(cpu.framebuffer_bgra8())));
    }
    Ok(out)
}

/// 3. 2 独立セッション完全決定論的 `DisplayList` ＆ ピクセル `XxHash64` 一致証明。
pub fn test_v100_deterministic_two_session_hash_identity() -> TestResult {
    ensure_eq(run_det()?, run_det()?, "決定論不一致")
}
