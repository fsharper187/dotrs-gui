//! `v1.0.0` Zstd 圧縮往復および `CpuBackend` ⇄ `GpuBackend` 連続フレーム一致検証。

use alloc::vec::Vec;
#[cfg(feature = "gpu")]
use alloc::{string::String, vec};
#[cfg(feature = "gpu")]
use dotrs_fontc::{CompileOptions, MemorySourceResolver, compile_pack_from_toml};
#[cfg(feature = "gpu")]
use dotrs_gui::{
    BorderSpec, ColorBgra8 as Col, ColorPicker, ColorPickerState, CpuBackend,
    DataGridColumn as Dgc, DataGridState, DataGridView, DialogButtons, DialogHost, DialogState,
    DisplayList as Dl, DlGlyphInstance, FontSlotId, GpuBackend, GpuBackendConfig, MdiState,
    MdiWindowEntry, MdiWorkspace, PointPx, PopupMenu, PropertyEntry, PropertyGrid,
    PropertyGridState, ResourceStore, Rgba8Straight, Signal, SizeSpec, StreamScaleMode,
    StreamSignal, StreamView, Theme, Ui, UiMemory, try_sync_stream_bindings,
};
#[cfg(feature = "compression")]
use dotrs_gui::{
    DisplayList as DlC, DisplayListBuilder as Dlb, DisplayListPlayer as DlP,
    DisplayListQuota as DlQ, DisplayListRecorder as DlR, REC_FLAG_ZSTD_FRAMES,
    REMOTE_FLAG_KEYFRAME, REMOTE_FLAG_ZSTD_PAYLOAD, RecorderConfig as RecC, RecordingQuota,
    RemoteChannelKind, RemoteMtuConfig, RemoteReassembler as Rx, RemoteReassemblerQuota,
    packetize_payload,
};

#[cfg(feature = "gpu")]
use super::{PC, ed, px, rc, rgb};
#[cfg(feature = "compression")]
use super::{rc as rc_c, rgb as rgb_c, rx_ui};
#[cfg(any(feature = "compression", feature = "gpu"))]
use crate::{TestResult, ensure, ensure_eq};

macro_rules! ok {
    ($e:expr) => {
        $e.map_err(|_| "parity2")?
    };
}

/// 4. 複合フレーム列の Zstd 圧縮録画 ＆ Zstd UDP ペイロード往復一致検証。
#[cfg(feature = "compression")]
pub fn test_v100_zstd_record_and_remote_roundtrip() -> TestResult {
    let mut rr = DlR::new(RecC::new(640, 400, 256).with_zstd(false));
    let mut zr = DlR::new(
        RecC::new(640, 400, 256)
            .with_zstd(true)
            .with_force_zstd_body(true),
    );
    let (mut orig, q, mtu) = (
        Vec::new(),
        DlQ::new(),
        ok!(RemoteMtuConfig::try_with_mtu(1_200)),
    );
    let mut rx = Rx::with_quota(RemoteReassemblerQuota::new());
    let fl = REMOTE_FLAG_KEYFRAME | REMOTE_FLAG_ZSTD_PAYLOAD;
    for f in 0..8u32 {
        let mut b = Dlb::new(640, 400, 256, rgb_c(16, 20, 32));
        for i in 0..160u32 {
            let r = rc_c(
                ((i * 19 + f * 7) % 600) as i32,
                ((i * 13 + f * 5) % 370) as i32,
                24,
                16,
            );
            ok!(b.try_fill_rect(0, r, rgb_c(60, 120, 200)));
        }
        let (rd, zd) = (ok!(b.try_finish_raw()), ok!(b.try_finish_zstd()));
        let dl = ok!(DlC::try_decode(&rd, &q));
        ok!(rr.try_record_frame(f as u64 + 1, (f as u64 + 1) * 16_000, &dl));
        ok!(zr.try_record_frame(f as u64 + 1, (f as u64 + 1) * 16_000, &dl));
        let mut pk = Vec::new();
        let _ = ok!(packetize_payload(
            RemoteChannelKind::UiDisplayList,
            f + 1,
            fl,
            &zd,
            mtu,
            &mut pk
        ));
        let dec = ok!(DlC::try_decode(&rx_ui(&mut rx, &pk)?, &q));
        ensure_eq(dec.commands(), dl.commands(), "Zstd UDP")?;
        orig.push(dl);
    }
    let (rb, zb) = (ok!(rr.try_finish()), ok!(zr.try_finish()));
    ensure(zb.len() < rb.len(), "圧縮なし")?;
    let mut pl_r = ok!(DlP::try_from_bytes(zb, RecordingQuota::new()));
    ensure((pl_r.header().flags & REC_FLAG_ZSTD_FRAMES) != 0, "REC")?;
    for dl in &orig {
        let got = ok!(pl_r.try_next_frame()).ok_or("EOF")?.display_list;
        ensure_eq(got.commands(), dl.commands(), "Zstd 録画")?;
    }
    Ok(())
}

#[cfg(feature = "gpu")]
fn synth_dfnt() -> Result<Vec<u8>, &'static str> {
    let mut r = MemorySourceResolver::new();
    let mut dg = String::from(
        "DGLYPH 1\nUNITS_PER_EM 1024\nGLYPH U+0041\nWIDTH 2\nFIT stretch_full_cell\nBITMAP 16 16\n",
    );
    for y in 0..16usize {
        for x in 0..16usize {
            let on = y == 0 || y == 15 || x == 0 || x == 15 || x == y;
            dg.push(if on { '#' } else { '.' });
        }
        dg.push('\n');
    }
    dg.push_str(
        "END_BITMAP\nCONTOUR\nM 64 64\nL 960 64\nL 960 960\nL 64 960\nZ\nEND_CONTOUR\nEND_GLYPH\n",
    );
    r.insert_text("a.dglyph", dg.as_str());
    let toml = concat!(
        "[pack]\nname = \"V100P\"\nversion = \"1.0.0\"\nlicense = \"public_domain\"\n",
        "width_profile = \"ms_gothic_strict\"\ncompress_zstd = false\n[metrics]\n",
        "units_per_em = 1024\nhalf_advance_units = 512\nascender_units = 832\n",
        "descender_units = -192\nline_gap_units = 0\n[[strikes]]\nppem_y = 16\nhalf_cell_w = 8\n",
        "line_height_px = 16\nascender_px = 13\ndescender_px = -3\npixel_format = \"alpha_8bpp\"\n",
        "rasterize_vectors = false\n[[layers]]\nkind = \"tier0_builtin\"\nonly_notdef = true\n",
        "[[layers]]\nkind = \"dglyph\"\npath = \"a.dglyph\"\n",
    );
    Ok(ok!(compile_pack_from_toml(toml, &r, CompileOptions::default())).dfnt_bytes)
}

#[cfg(feature = "gpu")]
fn parity_dl(
    f: usize,
    mem: &mut UiMemory,
    st: &StreamSignal,
    res: &mut ResourceStore,
) -> Result<Dl, &'static str> {
    if f == 0 {
        return Ok(ed(mem, 640, 400, 256, 0)?.0);
    }
    let mut mdi = MdiState::new();
    mdi.open_window(MdiWindowEntry::new(0u32, "C", 12, 12, 260, 180));
    let (ms, gd) = (Signal::new(mdi), Signal::new(DataGridState::new()));
    let cps = Signal::new(ColorPickerState::new(Rgba8Straight::rgb(80, 180, 240)));
    let (pgs, prs) = (
        Signal::new(PropertyGridState::new()),
        Signal::new(vec![PropertyEntry::bool(1, "V", "On", true)]),
    );
    let (dlg, cols) = (
        Signal::new(DialogState::open_default()),
        [Dgc::new("K", 90), Dgc::new("V", 90)],
    );
    let ts = (f as u64 + 2) * 16_000;
    let o = ok!(Ui::<PC>::try_run_frame(
        mem,
        640,
        400,
        256,
        Theme::dark(),
        &[],
        ts,
        |ui| match f {
            1 => {
                ui.dock_left(280, |u| {
                    let _ = MdiWorkspace::new(&ms).show(u, "m", |_, mu| {
                        mu.paint(|p| {
                            p.rounded_rect(
                                rc(8, 8, 120, 48),
                                6,
                                rgb(50, 90, 160),
                                BorderSpec::px(2, Col::WHITE),
                            );
                            p.line(
                                PointPx::new(12, 80),
                                PointPx::new(140, 120),
                                2,
                                rgb(240, 200, 40),
                            );
                            p.fill_triangle(
                                PointPx::new(160, 110),
                                PointPx::new(190, 60),
                                PointPx::new(220, 110),
                                rgb(220, 80, 60),
                            );
                        });
                    });
                });
                ui.dock_fill(|u| {
                    let dg = DataGridView::new(&gd, &cols, 12).size(SizeSpec::FILL);
                    let _ = dg.show(u, |ri, _, w| w.write_i64(ri as i64));
                });
            }
            2 => {
                ui.open_popup_menu("pm", (400, 120));
                ui.dock_left(220, |u| {
                    let sv = StreamView::new(st).scale_mode(StreamScaleMode::Stretch);
                    let _ = sv.size(SizeSpec::fixed(160, 120)).show(u);
                });
                ui.dock_fill(|u| {
                    let _ = ColorPicker::new(&cps).width(220).sv_height(90).show(u);
                    let _ = PropertyGrid::new(&pgs, &prs).height(80).show(u);
                });
                let _ = PopupMenu::new("pm").show(ui, |m| m.item("Item", PC::A));
            }
            _ => {
                ui.dock_fill(|u| {
                    u.paint(|p| {
                        p.fill_rect(rc(0, 0, 640, 400), rgb(18, 22, 32));
                        p.fill_rect(rc(40, 40, 240, 180), rgb(40, 120, 200));
                        let g = [DlGlyphInstance {
                            glyph_id: b'A' as u32,
                            x_px: 60,
                            baseline_y_px: 80,
                            fg_bgra8: Col::WHITE.to_bytes(),
                        }];
                        p.glyph_run(FontSlotId::TIER0, 16, rc(56, 60, 24, 24), &g, false);
                    });
                });
                let _ = DialogHost::new(&dlg, "Modal")
                    .buttons(DialogButtons::Ok)
                    .show(ui, |_| {});
            }
        }
    ));
    ok!(try_sync_stream_bindings(&o.stream_bindings, res));
    Ok(o.display_list)
}

#[cfg(feature = "gpu")]
fn check_p(cfb: &[u8], gfb: &[u8], name: &'static str) -> TestResult {
    ensure_eq(cfb.len(), gfb.len(), "長")?;
    let (mut ok_p, mut tot, mut vary, f0) = (0u64, 0u64, false, cfb.get(..4));
    for (c, g) in cfb.chunks_exact(4).zip(gfb.chunks_exact(4)) {
        (tot, vary) = (tot + 1, vary || Some(c) != f0);
        let d = c
            .iter()
            .zip(g.iter())
            .map(|(&a, &b)| a.abs_diff(b))
            .max()
            .unwrap_or(255);
        if d <= 8 {
            ok_p += 1;
        }
    }
    ensure(
        vary && ok_p.saturating_mul(100) >= tot.saturating_mul(98),
        name,
    )
}

/// 5. 複合 5 大アプリ連続 4 フレームの `CpuBackend` ⇄ `GpuBackend` 描画一致検証。
#[cfg(feature = "gpu")]
pub fn test_v100_flagship_cpu_gpu_multi_frame_parity() -> TestResult {
    let (mut res, st) = (ResourceStore::new(), StreamSignal::new());
    ok!(res.try_register_dfnt(FontSlotId(1), synth_dfnt()?));
    ok!(st.submit_bgra8(32, 24, &px(32, 24, [240, 140, 60, 255])));
    let (mut cpu, mut mem, mut gb) = (CpuBackend::new(), UiMemory::new(), Vec::new());
    let gc = GpuBackendConfig {
        allow_subpixel_glyphs: false,
        ..GpuBackendConfig::new()
    };
    let mut gpu = ok!(GpuBackend::try_create(gc));
    for (f, nm) in ["F0", "F1", "F2", "F3"].into_iter().enumerate() {
        let dl = parity_dl(f, &mut mem, &st, &mut res)?;
        ok!(cpu.try_render(&dl, &res));
        let cl = Col::from_bytes(dl.header().clear_bgra8);
        ok!(gpu.try_render_offscreen_bgra8(640, 400, &dl, &res, cl, &mut gb));
        check_p(cpu.framebuffer_bgra8(), &gb, nm)?;
    }
    Ok(())
}
