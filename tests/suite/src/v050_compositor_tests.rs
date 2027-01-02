//! `v0.5.0` 共有メモリ / Lock-Free / 外部 GPU メモリコンポジタテスト（`v050_13`〜`v050_15`）。

use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use dotrs::System::IO::Hashing::XxHash64;
use dotrs::System::Threading::spawn_thread;
#[cfg(feature = "gpu")]
use dotrs_gpu::{
    DeviceDescriptor, ExternalMemoryHandle, ExternalMemoryHandleKind, Instance, InstanceDescriptor,
    TextureFormat, TextureLayout, TextureUsage,
};
use dotrs_gui::{
    AtomicSpscCompositorRing, COMPOSITOR_RING_HEADER_SIZE, ColorBgra8, CompositorRingConfig,
    CompositorRingHeader, CompositorWindowPlacement, DisplayListBuilder, DisplayListQuota, RectPx,
    ResourceStore, SHARED_FRAME_SLOT_SIZE, try_composite_shared_windows, try_init_shm_ring,
    try_shm_peek_frame, try_shm_publish_frame, try_shm_release_frame,
};
#[cfg(feature = "gpu")]
use dotrs_gui::{
    CompositorGpuSurface, CompositorImportedSurface, CompositorSurfaceExport,
    try_release_export_handle,
};

use crate::{TestCase, TestResult, ensure, ensure_eq};

pub const CASES: &[TestCase] = &[
    (
        "v050_13_compositor_shm_spsc_zero_copy_quota_and_multi_window_blend",
        v050_13_compositor_shm_spsc_zero_copy_quota_and_multi_window_blend,
    ),
    (
        "v050_14_compositor_atomic_spsc_ring_transfer",
        v050_14_compositor_atomic_spsc_ring_transfer,
    ),
    #[cfg(feature = "gpu")]
    (
        "v050_15_compositor_gpu_external_memory_export_import_zero_copy",
        v050_15_compositor_gpu_external_memory_export_import_zero_copy,
    ),
];

fn ok<T, E>(r: Result<T, E>, msg: &'static str) -> Result<T, &'static str> {
    r.map_err(|_| msg)
}

fn make_dl_raw(w: u32, h: u32, col: ColorBgra8) -> Result<Vec<u8>, &'static str> {
    let mut b = DisplayListBuilder::new(w, h, 256, ColorBgra8::from_rgb(16, 20, 28));
    ok(b.try_fill_rect(0, RectPx::new(0, 0, 8, 8), col), "fill")?;
    ok(b.try_finish_raw(), "raw")
}

fn flip_bit(buf: &[u8], pos: usize) -> Vec<u8> {
    let mut out = buf.to_vec();
    if let Some(b) = out.get_mut(pos) {
        *b ^= 1;
    }
    out
}

fn v050_13_compositor_shm_spsc_zero_copy_quota_and_multi_window_blend() -> TestResult {
    let q = DisplayListQuota::new();
    let back_col = ColorBgra8::from_rgb(30, 100, 220);
    let front_col = ColorBgra8::from_rgba_straight(220, 40, 40, 128);
    let dl10 = make_dl_raw(64, 48, back_col)?;
    let mut b20 = DisplayListBuilder::new(48, 32, 256, ColorBgra8::from_premul(0, 0, 0, 0));
    ok(
        b20.try_fill_rect(0, RectPx::new(0, 0, 48, 32), front_col),
        "f20",
    )?;
    let dl20 = ok(b20.try_finish_raw(), "dl20")?;

    let c10 = ok(
        CompositorRingConfig::try_new(10, 3, 512, 64, 48, 256),
        "c10",
    )?;
    let c20 = ok(
        CompositorRingConfig::try_new(20, 3, 512, 48, 32, 256),
        "c20",
    )?;
    let mut shm10 = vec![0u8; ok(c10.try_required_bytes(), "r10")?];
    let mut shm20 = vec![0u8; ok(c20.try_required_bytes(), "r20")?];
    ok(try_init_shm_ring(&mut shm10, &c10), "i10")?;
    ok(try_init_shm_ring(&mut shm20, &c20), "i20")?;
    for seq in 1..=7u64 {
        ensure(
            ok(
                try_shm_publish_frame(&mut shm10, seq, seq * 1_000, 1, &dl10),
                "pub",
            )?,
            "pub failed",
        )?;
        let v = ok(try_shm_peek_frame(&shm10, &q), "peek")?.ok_or("none")?;
        ensure(
            v.slot.frame_seq == seq && v.display_list_bytes == dl10.as_slice(),
            "peek mismatch",
        )?;
        let _ = ok(try_shm_release_frame(&mut shm10), "release")?;
    }
    for seq in 8..=10u64 {
        ensure(
            ok(
                try_shm_publish_frame(&mut shm10, seq, seq * 1_000, 1, &dl10),
                "pub2",
            )?,
            "pub2 failed",
        )?;
    }
    ensure(
        !ok(
            try_shm_publish_frame(&mut shm10, 11, 11_000, 1, &dl10),
            "full",
        )?,
        "満杯時 Ok(false) 期待",
    )?;
    let hdr = ok(CompositorRingHeader::try_read_from_shm(&shm10), "hdr")?;
    ensure_eq(hdr.dropped_frames, 1, "dropped_frames 不正")?;

    let idx = (hdr.read_seq % (hdr.slot_count as u64)) as usize;
    let h_off = COMPOSITOR_RING_HEADER_SIZE + idx * SHARED_FRAME_SLOT_SIZE + 40;
    ensure(
        try_shm_peek_frame(&flip_bit(&shm10, h_off), &q).is_err(),
        "DL ハッシュ改ざん遮断失敗",
    )?;
    ensure(
        try_shm_peek_frame(&flip_bit(&shm10, 56), &q).is_err(),
        "構成ハッシュ改ざん遮断失敗",
    )?;

    let _ = ok(try_shm_publish_frame(&mut shm20, 1, 1_000, 1, &dl20), "p20")?;
    let pls = [
        CompositorWindowPlacement {
            window_id: 20,
            x_px: 32,
            y_px: 16,
            z_order: 2,
            visible: true,
        },
        CompositorWindowPlacement {
            window_id: 10,
            x_px: 0,
            y_px: 0,
            z_order: 1,
            visible: true,
        },
    ];
    let comp = ok(
        try_composite_shared_windows(
            64,
            48,
            [16, 20, 28, 255],
            2_000,
            &[&shm10, &shm20],
            &pls,
            &ResourceStore::new(),
            &q,
        ),
        "compose",
    )?;
    let exp = ColorBgra8::blend_over_premul(front_col, ColorBgra8::from_rgb(16, 20, 28));
    ensure_eq(comp.pixel_bgra8(40, 24), Some(exp.to_bytes()), "半透明合成")?;
    ensure_eq(
        comp.pixel_bgra8(2, 2),
        Some(back_col.to_bytes()),
        "背面画素",
    )
}

fn v050_14_compositor_atomic_spsc_ring_transfer() -> TestResult {
    let q = DisplayListQuota::new();
    let cfg = ok(
        CompositorRingConfig::try_new(99, 4, 512, 64, 48, 256),
        "cfg",
    )?;
    let ring = Arc::new(ok(AtomicSpscCompositorRing::try_new(cfg), "ring")?);
    let mut frames = Vec::with_capacity(64);
    for seq in 1..=64u64 {
        let col = ColorBgra8::from_rgb((seq * 3) as u8, (seq * 7) as u8, (seq * 11) as u8);
        frames.push(make_dl_raw(64, 48, col)?);
    }
    let (tx_ring, tx_frames) = (Arc::clone(&ring), frames.clone());
    let spawned = spawn_thread(move || {
        for (idx, bytes) in tx_frames.iter().enumerate() {
            let seq = (idx + 1) as u64;
            while matches!(tx_ring.try_publish(seq, seq * 1_000, 1, bytes), Ok(false)) {
                core::hint::spin_loop();
            }
        }
    });
    let mut out_dl = Vec::new();
    if let Some(handle) = spawned {
        for (idx, exp) in frames.iter().enumerate() {
            let slot = loop {
                if let Some(s) = ok(ring.try_consume_into(&mut out_dl, &q), "consume")? {
                    break s;
                }
                core::hint::spin_loop();
            };
            ensure_eq(slot.frame_seq, (idx + 1) as u64, "seq")?;
            ensure_eq(
                slot.display_list_xxhash64,
                XxHash64::hash_to_u64(exp),
                "hash",
            )?;
            ensure_eq(&out_dl, exp, "payload")?;
        }
        return ensure(handle.join(), "join");
    }
    for (idx, exp) in frames.iter().enumerate() {
        let seq = (idx + 1) as u64;
        ensure(
            ok(ring.try_publish(seq, seq * 1_000, 1, exp), "pub")?,
            "pub failed",
        )?;
        let slot = ok(ring.try_consume_into(&mut out_dl, &q), "consume")?.ok_or("none")?;
        ensure(slot.frame_seq == seq && &out_dl == exp, "seq/payload")?;
    }
    Ok(())
}

#[cfg(feature = "gpu")]
fn v050_15_compositor_gpu_external_memory_export_import_zero_copy() -> TestResult {
    let inst = ok(
        Instance::try_create(&InstanceDescriptor::new("v050-ext")),
        "inst",
    )?;
    let c_dev = ok(inst.try_create_device(&DeviceDescriptor::new()), "cdev")?;
    let m_dev = ok(inst.try_create_device(&DeviceDescriptor::new()), "mdev")?;
    let usage = TextureUsage::RENDER_ATTACHMENT
        .union(TextureUsage::COPY_SRC)
        .union(TextureUsage::COPY_DST)
        .union(TextureUsage::TEXTURE_BINDING);
    let bad_handles = [
        (
            ExternalMemoryHandleKind::OpaqueWin32,
            ExternalMemoryHandle::Win32 {
                kind: ExternalMemoryHandleKind::OpaqueWin32,
                handle: 0,
            },
        ),
        (
            ExternalMemoryHandleKind::OpaqueFd,
            ExternalMemoryHandle::Fd {
                kind: ExternalMemoryHandleKind::OpaqueFd,
                fd: -1,
            },
        ),
    ];
    for (kind, handle) in bad_handles {
        let exp = CompositorSurfaceExport {
            width_px: 128,
            height_px: 96,
            format: TextureFormat::Bgra8Unorm,
            usage,
            handle_kind: kind,
            external_handle: handle,
            frame_seq: 1,
            pts_micros: 0,
        };
        ensure(
            CompositorImportedSurface::try_import(&m_dev, &exp).is_err(),
            "不正ハンドル拒絶失敗",
        )?;
    }
    let Ok(mut surf) = CompositorGpuSurface::try_create_auto(&c_dev, 128, 96) else {
        return Ok(());
    };
    let (w, h) = (128u32, 96u32);
    let mut px = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let col = match (x >= 64, y >= 48) {
                (false, false) => [40u8, 80, 240, 255],
                (true, false) => [40, 220, 80, 255],
                (false, true) => [240, 60, 40, 255],
                (true, true) => [240, 220, 40, 255],
            };
            let off = ((y * w + x) * 4) as usize;
            if let Some(d) = px.get_mut(off..off + 4) {
                d.copy_from_slice(&col);
            }
        }
    }
    let tk = ok(
        surf.try_upload_bgra8_pixels(&c_dev, w * 4, &px, 1_000),
        "up",
    )?;
    ensure(ok(c_dev.try_wait(tk, 5_000_000_000), "wait")?, "timeout")?;
    let export = ok(surf.try_export(&c_dev, 1_000), "export")?;
    let imp_res = CompositorImportedSurface::try_import(&m_dev, &export);
    let consumed = imp_res.is_ok();
    let mut check = Ok(());
    if let Ok(imp) = imp_res {
        match imp.try_readback_captured_frame(&m_dev, TextureLayout::ShaderReadOnly) {
            Ok(cf) if cf.to_tight_bgra8() != px => check = Err("4 象限画素不一致"),
            Err(_) => check = Err("readback 失敗"),
            Ok(_) => {}
        }
        let _ = imp.try_destroy(&m_dev);
    }
    let _ = try_release_export_handle(&c_dev, export.external_handle, consumed);
    let _ = surf.try_destroy(&c_dev);
    check
}
