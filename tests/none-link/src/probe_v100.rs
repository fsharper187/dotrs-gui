//! `v1.0.0` Phase D（UEFI GOP）および Phase E（Bare-Metal / `+soft-float`）全公開 API プローブです。

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::hint::black_box;

use dotrs_gui::{
    App, AtomicSpscCompositorRing, CanvasState, CanvasView, CaptureTriggerKind, CapturedFrame,
    ColorBgra8, ColorPicker, ColorPickerState, ComboBox, CompositorRingConfig,
    CompositorWindowPlacement, CpuBackend, DOTRS_GUI_ABI_VERSION, DOTRS_GUI_VERSION,
    DOTRS_GUI_VERSION_MAJOR, DOTRS_GUI_VERSION_MINOR, DOTRS_GUI_VERSION_PATCH, DataGridColumn,
    DataGridState, DataGridView, DialogButtons, DialogHost, DialogState, DisplayList,
    DisplayListPlayer, DisplayListQuota, DisplayListRecorder, DockState, DockWorkspace,
    FloatingWindow, FloatingWindowState, FrameCaptureConfig, FrameCaptureHub, FrameCaptureInfo,
    GuiVersionInfo, MdiState, MdiWindowEntry, MdiWorkspace, MenuBar, MessageBox, MessageBoxKind,
    NumericUpDown, PropertyEntry, PropertyGrid, PropertyGridState, RecordedAssetMeta,
    RecorderConfig, RecordingQuota, RectPx, RemoteMtuConfig, RemoteReassembleOutcome,
    RemoteReassembler, RemoteUiSender, ResourceStore, Rgba8Straight, Signal, SizeSpec, StatusBar,
    TextArea, TextDoc, Theme, ToggleSwitch, ToolBar, ToolWindow, ToolWindowHostMode,
    ToolWindowState, TreeNode, TreeState, TreeView, Ui, UiCmd, UiMemory, dotrs_gui_version_info,
    try_composite_shared_windows, try_init_shm_ring, try_shm_peek_frame, try_shm_publish_frame,
    try_shm_release_frame,
};
use dotrs_gui_pal::DPI_SCALE_100_Q8_8;

#[cfg(feature = "gpu")]
use dotrs_gui::{AUTO_EXTERNAL_HANDLE_KINDS, CompositorSurfaceExport, GpuBackendConfig};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProbeCmd {
    Action,
}

impl UiCmd for ProbeCmd {}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ProbePane {
    Files,
    Editor,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ProbeChart {
    Main,
}

fn mix(acc: u64, value: u64) -> u64 {
    acc.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(value) ^ (value >> 13)
}

fn verify_version_constants(seed: u32) -> Result<u64, &'static str> {
    if DOTRS_GUI_VERSION != "1.1.0" {
        return Err("v110 version string mismatch");
    }
    if DOTRS_GUI_ABI_VERSION != 1
        || DOTRS_GUI_VERSION_MAJOR != 1
        || DOTRS_GUI_VERSION_MINOR != 1
        || DOTRS_GUI_VERSION_PATCH != 0
    {
        return Err("v100 version numeric constants mismatch");
    }
    let info: GuiVersionInfo = black_box(dotrs_gui_version_info());
    let mut acc = mix(seed as u64, info.packed_u64());
    acc = mix(acc, DOTRS_GUI_VERSION.len() as u64);
    Ok(acc)
}

fn run_mini_workspace_frames(acc_in: u64) -> Result<(u64, DisplayList), &'static str> {
    let mut acc = acc_in;
    let dock_sig = Signal::new(DockState::new(vec![ProbePane::Files, ProbePane::Editor]));
    let mut mdi = MdiState::new();
    mdi.open_window(MdiWindowEntry::new(ProbeChart::Main, "C", 0, 0, 160, 110));
    let mdi_sig = Signal::new(mdi);
    let tree_sig = Signal::new(TreeState::with_expanded(vec![1u32]));
    let tree_leaves = [TreeNode::leaf(2u32, "lib.rs")];
    let tree_nodes = [TreeNode::branch(1u32, "src", &tree_leaves)];
    let doc = TextDoc::from_text("fn main() {}");
    let grid_sig = Signal::new(DataGridState::new());
    let cols = [
        DataGridColumn::new("Sym", 56),
        DataGridColumn::new("Px", 56),
    ];
    let cnv_sig = Signal::new(CanvasState::new());
    let clr_sig = Signal::new(ColorPickerState::new(Rgba8Straight::rgb(64, 156, 255)));
    let pg_sig = Signal::new(PropertyGridState::new());
    let prop_sig = Signal::new(vec![PropertyEntry::bool(1, "G", "On", true)]);
    let tog_sig = Signal::new(true);
    let cmb_sig = Signal::new(0usize);
    let num_sig = Signal::new(10i32);
    let status_sig = Signal::new(String::from("v1.0.0"));
    let float_sig = Signal::new(FloatingWindowState::new(4, 4, 120, 80));
    let tool_sig = Signal::new(ToolWindowState::new(8, 8, 120, 80));
    let dlg_sig = Signal::new(DialogState::closed());
    let msg_sig = Signal::new(DialogState::closed());

    let mut mem = UiMemory::new();
    let out1 = Ui::<ProbeCmd>::try_run_frame(
        &mut mem,
        320,
        240,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        &[],
        1_000,
        |ui| {
            ui.dock_top(20, |ui| {
                let _ = MenuBar::new("v100-mb").show(ui, |b| {
                    b.submenu("File", |m| m.item("Ok", ProbeCmd::Action));
                });
            });
            ui.dock_top(22, |ui| {
                let _ = ToolBar::new("v100-tb").show(ui, |b| {
                    b.button("Run", ProbeCmd::Action);
                });
            });
            ui.dock_bottom(18, |ui| {
                let _ = StatusBar::new("v100-sb", &status_sig).show(ui, |b| {
                    b.segment("1.0.0");
                });
            });
            ui.dock_fill(|ui| {
                let _ = DockWorkspace::new(&dock_sig).show(ui, "v100-dk", |pane, ui| match pane {
                    ProbePane::Files => {
                        let _ = TreeView::new(&tree_sig, &tree_nodes)
                            .size(SizeSpec::FILL)
                            .show(ui);
                    }
                    ProbePane::Editor => {
                        let _ = TextArea::new(&doc).size(SizeSpec::fixed(120, 64)).show(ui);
                    }
                });
            });
        },
    )
    .map_err(|_| "v100 frame 1 failed")?;
    acc = mix(acc, out1.display_list.commands().len() as u64);

    let out2 = Ui::<ProbeCmd>::try_run_frame(
        &mut mem,
        320,
        240,
        DPI_SCALE_100_Q8_8,
        Theme::light(),
        &[],
        2_000,
        |ui| {
            let _ = MdiWorkspace::new(&mdi_sig).show(ui, "v100-mdi", |_id, ui| {
                let _ = DataGridView::new(&grid_sig, &cols, 64)
                    .size(SizeSpec::fixed(116, 48))
                    .show(ui, |ri, ci, w| {
                        if ci == 0 {
                            w.set_text("P");
                        } else {
                            w.write_i64(ri as i64);
                        }
                    });
                let _ = CanvasView::new(&cnv_sig)
                    .width(96)
                    .height(40)
                    .show(ui, |c| {
                        c.fill_canvas_rect(0, 0, 24, 16, ColorBgra8::from_rgb(64, 156, 255));
                    });
            });
            let _ = FloatingWindow::new("F", &float_sig).show(ui, "v100-fw", |ui| {
                let _ = ToggleSwitch::new("T", &tog_sig).show(ui);
                let _ = ComboBox::from_index(&cmb_sig, &["A", "B"]).show(ui);
                let _ = NumericUpDown::new(&num_sig, 0..=100).show(ui);
            });
            let _ = ToolWindow::new("TW", &tool_sig)
                .host_mode(ToolWindowHostMode::ForceFloatingFallback)
                .show(ui, "v100-tw", |ui| {
                    let _ = ColorPicker::new(&clr_sig).width(110).sv_height(40).show(ui);
                    let _ = PropertyGrid::new(&pg_sig, &prop_sig).height(32).show(ui);
                });
            let _ = DialogHost::new(&dlg_sig, "D").show(ui, |_| {});
            let _ = MessageBox::new(&msg_sig, "M", "ok")
                .kind(MessageBoxKind::Info)
                .buttons(DialogButtons::Ok)
                .show(ui);
        },
    )
    .map_err(|_| "v100 frame 2 failed")?;
    acc = mix(acc, out2.display_list.commands().len() as u64);
    Ok((acc, out2.display_list))
}

fn probe_pipeline_roundtrip(acc_in: u64, dl: &DisplayList) -> Result<u64, &'static str> {
    let mut acc = acc_in;
    let res = ResourceStore::new();
    let mut cpu = CpuBackend::new();
    let stats = cpu
        .try_render(dl, &res)
        .map_err(|_| "v100 cpu render failed")?;
    acc = mix(acc, stats.dirty_tiles as u64);

    let hub = FrameCaptureHub::new(FrameCaptureConfig::new(2).with_drop_oldest_on_full(true));
    hub.set_continuous(true);
    let sig = Signal::new(ColorBgra8::from_rgb(32, 96, 192));
    let mut session = App::<_, ()>::new("v100-cap", 64, 48, sig)
        .with_prefer_cpu_renderer(true)
        .with_capture_hub(&hub)
        .try_into_headless_session(|s, ui| {
            let c = s.get();
            ui.dock_fill(|ui| {
                ui.paint(|p| p.fill_rect(RectPx::new(0, 0, 64, 48), c));
            });
        })
        .map_err(|_| "v100 session failed")?;
    let _ = session.try_tick(10_000).map_err(|_| "v100 tick failed")?;
    if let Some(cf) = hub.try_pop_frame() {
        acc = mix(acc, cf.pts_micros());
        if let Some(px) = cf.pixel_bgra8(4, 4) {
            acc = mix(acc, u32::from_le_bytes(px) as u64);
        }
    }
    let info = FrameCaptureInfo {
        window_id: dotrs_gui_pal::PalWindowId::from_parts(0, 0),
        frame_seq: 1,
        pts_micros: 16_000,
        width_px: cpu.width_px(),
        height_px: cpu.height_px(),
        dirty_tile_count: stats.dirty_tiles,
        dropped_frames_delta: 0,
    };
    let cap_cpu = CapturedFrame::try_from_strided_bgra8(
        info,
        cpu.stride_bytes(),
        CaptureTriggerKind::OneShot,
        cpu.framebuffer_bgra8(),
    )
    .map_err(|_| "v100 capture frame failed")?;
    acc = mix(
        acc,
        (cap_cpu.width_px() as u64) << 16 | cap_cpu.height_px() as u64,
    );

    let rec_cfg = RecorderConfig::new(320, 240, DPI_SCALE_100_Q8_8);
    let mut recorder = DisplayListRecorder::new(rec_cfg);
    let asset = vec![0xA5u8; 16];
    recorder
        .try_register_asset(RecordedAssetMeta::from_image_bytes(1, 2, 2, &asset))
        .map_err(|_| "v100 asset failed")?;
    recorder
        .try_record_frame(1, 16_000, dl)
        .map_err(|_| "v100 record failed")?;
    let stream = recorder.try_finish().map_err(|_| "v100 finish failed")?;
    let mut player = DisplayListPlayer::try_from_bytes(stream, RecordingQuota::new())
        .map_err(|_| "v100 player failed")?;
    let decoded = player
        .try_next_frame()
        .map_err(|_| "v100 decode failed")?
        .ok_or("v100 empty frame")?;
    acc = mix(acc, decoded.display_list.commands().len() as u64);

    let mtu = RemoteMtuConfig::try_with_mtu(1_200).map_err(|_| "v100 mtu failed")?;
    let mut sender = RemoteUiSender::new(mtu);
    let mut datagrams = Vec::new();
    let _ = sender
        .try_send_ui_frame(1, true, &decoded.raw_display_list_bytes, &mut datagrams)
        .map_err(|_| "v100 remote send failed")?;
    let mut reassembler = RemoteReassembler::new();
    let mut rebuilt = None;
    for dg in &datagrams {
        if let RemoteReassembleOutcome::UiDisplayListReady {
            display_list_bytes, ..
        } = reassembler
            .try_ingest_datagram(dg)
            .map_err(|_| "v100 remote recv failed")?
        {
            rebuilt = Some(display_list_bytes);
        }
    }
    let remote_bytes = rebuilt.ok_or("v100 remote incomplete")?;
    acc = mix(acc, remote_bytes.len() as u64);

    let cap_bytes = remote_bytes.len().max(512) as u32;
    let ring_cfg = CompositorRingConfig::try_new(100, 2, cap_bytes, 320, 240, DPI_SCALE_100_Q8_8)
        .map_err(|_| "v100 ring cfg failed")?;
    let mut shm = vec![
        0u8;
        ring_cfg
            .try_required_bytes()
            .map_err(|_| "v100 req failed")?
    ];
    let _ = try_init_shm_ring(&mut shm, &ring_cfg).map_err(|_| "v100 init shm failed")?;
    let _ = try_shm_publish_frame(&mut shm, 1, 16_000, 1, &remote_bytes)
        .map_err(|_| "v100 pub shm failed")?;
    let quota = DisplayListQuota::new();
    if let Some(view) = try_shm_peek_frame(&shm, &quota).map_err(|_| "v100 peek shm failed")? {
        acc = mix(acc, view.slot.frame_seq);
    }
    let placement = CompositorWindowPlacement {
        window_id: 100,
        x_px: 0,
        y_px: 0,
        z_order: 0,
        visible: true,
    };
    let comp = try_composite_shared_windows(
        64,
        48,
        [16, 20, 28, 255],
        16_000,
        &[&shm],
        &[placement],
        &res,
        &quota,
    )
    .map_err(|_| "v100 composite failed")?;
    acc = mix(acc, comp.width_px() as u64);
    let _ = try_shm_release_frame(&mut shm).map_err(|_| "v100 rel shm failed")?;

    let spsc = AtomicSpscCompositorRing::try_new(ring_cfg).map_err(|_| "v100 spsc failed")?;
    let _ = spsc
        .try_publish(2, 32_000, 1, &remote_bytes)
        .map_err(|_| "v100 spsc pub failed")?;
    let mut out_dl = Vec::new();
    if let Some(slot) = spsc
        .try_consume_into(&mut out_dl, &quota)
        .map_err(|_| "v100 spsc consume failed")?
    {
        acc = mix(acc, slot.display_list_xxhash64);
    }

    #[cfg(feature = "gpu")]
    {
        acc = mix(
            acc,
            core::mem::size_of::<GpuBackendConfig<'static>>() as u64,
        );
        acc = mix(acc, core::mem::size_of::<CompositorSurfaceExport>() as u64);
        acc = mix(acc, AUTO_EXTERNAL_HANDLE_KINDS.len() as u64);
    }

    Ok(acc)
}

/// Phase D / Phase E で `v1.0.0` 全サブシステム公開 API を FPU ゼロで検証します。
pub fn run_v100_full_api_probe(seed: u32) -> Result<u64, &'static str> {
    let acc = verify_version_constants(black_box(seed))?;
    let (acc, dl) = run_mini_workspace_frames(acc)?;
    let acc = probe_pipeline_roundtrip(acc, &dl)?;
    Ok(black_box(acc))
}
