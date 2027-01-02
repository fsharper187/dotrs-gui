use alloc::vec;

use dotrs_gui::{
    ColorBgra8, CpuBackend, DisplayList, DisplayListBuilder, DisplayListQuota, DlGlyphInstance,
    FontSlotId, PointPx, RectPx, ResourceStore,
};
use dotrs_gui_pal::{
    BareMetalDisplayInfo, BareMetalGuiDriver, CursorIcon, DPI_SCALE_100_Q8_8, DirtyRectPx, GuiPal,
    KeyCode, KeyMod, MouseButton, PalBackendKind, PalErrorKind, PalEvent, PalResult, PalWindowId,
    RawSurfaceToken, WindowDescriptor, WindowKind, WindowVisibility,
};

#[cfg(feature = "gpu")]
use dotrs_gui::{GuiErrorKind, try_surface_handle_from_token};

use crate::{TestCase, TestResult, ensure, ensure_eq};

pub const CASES: &[TestCase] = &[
    (
        "pal_01_headless_generational_ids",
        pal_01_headless_generational_ids,
    ),
    (
        "pal_02_tool_window_owner_cascade_destroy",
        pal_02_tool_window_owner_cascade_destroy,
    ),
    (
        "pal_03_events_surrogate_char_and_clipboard",
        pal_03_events_surrogate_char_and_clipboard,
    ),
    (
        "pal_04_dirty_rect_bounds_and_stride_guard",
        pal_04_dirty_rect_bounds_and_stride_guard,
    ),
    (
        "pal_05_bare_metal_vtable_trait_object",
        pal_05_bare_metal_vtable_trait_object,
    ),
    (
        "pal_06_default_pal_hidden_hwnd_and_tool_window",
        pal_06_default_pal_hidden_hwnd_and_tool_window,
    ),
    (
        "pal_07_default_pal_dpi_and_raw_surface_token",
        pal_07_default_pal_dpi_and_raw_surface_token,
    ),
    (
        "pal_08_gpu_surface_bridge_validation",
        pal_08_gpu_surface_bridge_validation,
    ),
    (
        "pal_09_reject_zero_sized_window",
        pal_09_reject_zero_sized_window,
    ),
];

struct MockBmDriver;

impl BareMetalGuiDriver for MockBmDriver {
    fn display_info(&self) -> PalResult<BareMetalDisplayInfo> {
        Ok(BareMetalDisplayInfo {
            display_id: 42,
            width_px: 800,
            height_px: 600,
            dpi_scale_q8_8: DPI_SCALE_100_Q8_8,
            framebuffer_token: 0xABCD_0001,
        })
    }

    fn present_rect(
        &self,
        _dst_x: u32,
        _dst_y: u32,
        _width: u32,
        _height: u32,
        _src_bgra8: &[u8],
        _src_stride_bytes: u32,
    ) -> PalResult<()> {
        Ok(())
    }

    fn poll_event(&self) -> PalResult<Option<PalEvent>> {
        Ok(Some(PalEvent::RedrawRequested {
            window: PalWindowId::from_parts(0, 1),
        }))
    }
}

fn pal_01_headless_generational_ids() -> TestResult {
    let mut pal = GuiPal::create_headless(DPI_SCALE_100_Q8_8);
    let desc = WindowDescriptor::new("gen", 64, 64).with_visibility(WindowVisibility::Hidden);
    let w1 = pal.try_create_window(&desc).map_err(|_| "w1 作成失敗")?;
    ensure(pal.is_window_alive(w1), "w1 生存期待")?;
    pal.try_destroy_window(w1).map_err(|_| "w1 破棄失敗")?;
    ensure(!pal.is_window_alive(w1), "破棄後 w1 非生存期待")?;
    let w2 = pal.try_create_window(&desc).map_err(|_| "w2 作成失敗")?;
    ensure_eq(w2.index, w1.index, "スロット再利用期待")?;
    ensure(w2.generation != w1.generation, "generation 更新期待")?;
    ensure_eq(
        pal.try_destroy_window(w1).err().map(|e| e.kind()),
        Some(PalErrorKind::StaleWindowId),
        "旧 ID 拒絶期待",
    )
}

fn pal_02_tool_window_owner_cascade_destroy() -> TestResult {
    let mut pal = GuiPal::create_headless(DPI_SCALE_100_Q8_8);
    let bad_owner = PalWindowId::from_parts(99, 1);
    let bad_desc = WindowDescriptor::new("bad-tool", 40, 40)
        .with_kind(WindowKind::ToolWindow { owner: bad_owner });
    ensure_eq(
        pal.try_create_window(&bad_desc).err().map(|e| e.kind()),
        Some(PalErrorKind::OwnerNotFound),
        "無効 owner 拒絶期待",
    )?;

    let main_w = pal
        .try_create_window(&WindowDescriptor::new("main", 100, 100))
        .map_err(|_| "main 作成失敗")?;
    let tool_w = pal
        .try_create_window(
            &WindowDescriptor::new("tool", 50, 50)
                .with_kind(WindowKind::ToolWindow { owner: main_w }),
        )
        .map_err(|_| "tool 作成失敗")?;
    ensure(pal.is_window_alive(tool_w), "tool 生存期待")?;
    pal.try_destroy_window(main_w)
        .map_err(|_| "main 破棄失敗")?;
    ensure(!pal.is_window_alive(tool_w), "親破棄時の子連動破棄期待")
}

fn pal_03_events_surrogate_char_and_clipboard() -> TestResult {
    let mut pal = GuiPal::create_headless(DPI_SCALE_100_Q8_8);
    let w = pal
        .try_create_window(&WindowDescriptor::new("ev", 80, 60))
        .map_err(|_| "window 作成失敗")?;
    let events = [
        PalEvent::KeyDown {
            window: w,
            key: KeyCode::A,
            modifiers: KeyMod::CTRL,
            repeat: false,
        },
        PalEvent::KeyUp {
            window: w,
            key: KeyCode::A,
            modifiers: KeyMod::NONE,
        },
        PalEvent::TextInput {
            window: w,
            ch: '🦀',
        },
        PalEvent::MouseMove {
            window: w,
            x_px: 12,
            y_px: 24,
            modifiers: KeyMod::NONE,
        },
        PalEvent::MouseDown {
            window: w,
            button: MouseButton::Left,
            x_px: 12,
            y_px: 24,
            modifiers: KeyMod::SHIFT,
        },
        PalEvent::MouseUp {
            window: w,
            button: MouseButton::Left,
            x_px: 12,
            y_px: 24,
            modifiers: KeyMod::NONE,
        },
        PalEvent::MouseWheel {
            window: w,
            delta_x_q8: 0,
            delta_y_q8: 256,
            modifiers: KeyMod::NONE,
        },
    ];
    for ev in &events {
        pal.try_inject_event(ev.clone())
            .map_err(|_| "イベント注入失敗")?;
    }
    for expected in events {
        let got = pal.try_poll_event().map_err(|_| "poll 失敗")?;
        ensure_eq(got, Some(expected), "イベント順序・内容不一致")?;
    }
    ensure_eq(
        pal.try_poll_event().map_err(|_| "空 poll 失敗")?,
        None,
        "キュー空期待",
    )?;

    pal.try_set_clipboard_text("dotrs-gui 🦀")
        .map_err(|_| "clipboard set 失敗")?;
    let clip = pal.try_clipboard_text().map_err(|_| "clipboard get 失敗")?;
    ensure_eq(
        clip.as_deref(),
        Some("dotrs-gui 🦀"),
        "clipboard 往復不一致",
    )?;

    for icon in [
        CursorIcon::Arrow,
        CursorIcon::IBeam,
        CursorIcon::Crosshair,
        CursorIcon::Hand,
        CursorIcon::ResizeNS,
        CursorIcon::ResizeEW,
        CursorIcon::ResizeNWSE,
        CursorIcon::ResizeNESW,
        CursorIcon::NotAllowed,
    ] {
        pal.try_set_cursor_icon(w, icon)
            .map_err(|_| "cursor 設定失敗")?;
    }
    pal.try_set_ime_cursor_rect(w, 10, 20, 30, 16)
        .map_err(|_| "IME 矩形設定失敗")
}

fn pal_04_dirty_rect_bounds_and_stride_guard() -> TestResult {
    let mut pal = GuiPal::create_headless(DPI_SCALE_100_Q8_8);
    let w = pal
        .try_create_window(&WindowDescriptor::new("dirty", 32, 32))
        .map_err(|_| "window 作成失敗")?;
    let buf = vec![0xAAu8; 32 * 32 * 4];
    pal.try_present_dirty_rects(w, &buf, 32, 32, 32 * 4, &[DirtyRectPx::new(24, 24, 20, 20)])
        .map_err(|_| "はみ出しクリップ転送失敗")?;

    let bad_stride = pal
        .try_present_dirty_rects(w, &buf, 32, 32, 16, &[DirtyRectPx::new(0, 0, 8, 8)])
        .err()
        .map(|e| e.kind());
    ensure(
        matches!(
            bad_stride,
            Some(PalErrorKind::InvalidInput | PalErrorKind::OutOfBounds)
        ),
        "不正 stride 拒絶期待",
    )
}

fn pal_05_bare_metal_vtable_trait_object() -> TestResult {
    let drv: &dyn BareMetalGuiDriver = &MockBmDriver;
    let info = drv.display_info().map_err(|_| "display_info 失敗")?;
    ensure_eq(info.display_id, 42, "display_id 不一致")?;
    ensure_eq(info.width_px, 800, "width 不一致")?;
    drv.present_rect(0, 0, 4, 4, &[0u8; 64], 16)
        .map_err(|_| "present_rect 失敗")?;
    ensure(
        drv.poll_event().map_err(|_| "poll_event 失敗")?.is_some(),
        "poll 期待",
    )?;
    ensure(
        drv.wait_event_timeout(1000)
            .map_err(|_| "wait_event_timeout 失敗")?
            .is_some(),
        "wait 期待",
    )?;
    ensure_eq(
        drv.clipboard_text().err().map(|e| e.kind()),
        Some(PalErrorKind::Unsupported),
        "clipboard 既定 Unsupported 期待",
    )?;
    drv.set_cursor_icon(CursorIcon::Hand)
        .map_err(|_| "set_cursor_icon 失敗")?;
    drv.set_ime_cursor_rect(1, 2, 3, 4)
        .map_err(|_| "set_ime_cursor_rect 失敗")
}

fn build_full_scene_dl(
    width: u32,
    height: u32,
    resources: &mut ResourceStore,
) -> Result<DisplayList, &'static str> {
    let img_id = resources
        .try_register_image_bgra8(4, 4, vec![0xCCu8; 64])
        .map_err(|_| "img 登録失敗")?;
    let sid = resources
        .try_create_stream_slot(4, 4)
        .map_err(|_| "stream 作成失敗")?;
    let _ = resources.try_update_stream_full(sid, 4, 4, &vec![0x77u8; 64]);

    let mut b = DisplayListBuilder::new(
        width,
        height,
        DPI_SCALE_100_Q8_8,
        ColorBgra8::from_rgb(16, 20, 32),
    );
    b.try_fill_rect(
        0,
        RectPx::new(8, 8, 40, 30),
        ColorBgra8::from_rgb(200, 60, 60),
    )
    .map_err(|_| "fill 失敗")?;
    b.try_border_rect(
        0,
        RectPx::new(60, 8, 40, 30),
        2,
        ColorBgra8::from_rgb(60, 200, 80),
    )
    .map_err(|_| "border 失敗")?;
    b.try_rounded_rect(
        0,
        RectPx::new(112, 8, 64, 36),
        8,
        2,
        ColorBgra8::from_rgb(40, 90, 210),
        ColorBgra8::WHITE,
    )
    .map_err(|_| "round 失敗")?;
    b.try_draw_line(
        0,
        PointPx::new(8, 80),
        PointPx::new(180, 120),
        2,
        ColorBgra8::from_rgb(255, 220, 0),
    )
    .map_err(|_| "line 失敗")?;
    b.try_fill_triangle(
        0,
        PointPx::new(200, 20),
        PointPx::new(260, 80),
        PointPx::new(170, 80),
        ColorBgra8::from_rgb(190, 70, 210),
    )
    .map_err(|_| "tri 失敗")?;
    b.try_draw_glyph_run(
        0,
        FontSlotId::TIER0,
        16,
        None,
        &[DlGlyphInstance {
            glyph_id: b'G' as u32,
            x_px: 16,
            baseline_y_px: 140,
            fg_bgra8: ColorBgra8::WHITE.to_bytes(),
        }],
        false,
    )
    .map_err(|_| "glyph 失敗")?;
    b.try_blit_image(
        0,
        RectPx::new(80, 110, 16, 16),
        img_id,
        None,
        ColorBgra8::WHITE,
        false,
    )
    .map_err(|_| "img 失敗")?;
    b.try_blit_stream(
        0,
        RectPx::new(120, 110, 16, 16),
        sid,
        None,
        ColorBgra8::WHITE,
        true,
    )
    .map_err(|_| "stream 失敗")?;
    let raw = b.try_finish_raw().map_err(|_| "raw 失敗")?;
    DisplayList::try_decode(&raw, &DisplayListQuota::new()).map_err(|_| "decode 失敗")
}

fn pal_06_default_pal_hidden_hwnd_and_tool_window() -> TestResult {
    let mut pal = GuiPal::try_create_default().map_err(|_| "try_create_default 失敗")?;
    let main_desc =
        WindowDescriptor::new("default-main", 320, 200).with_visibility(WindowVisibility::Hidden);
    let main_w = pal
        .try_create_window(&main_desc)
        .map_err(|_| "MainWindow 生成失敗")?;
    let tool_desc = WindowDescriptor::new("default-tool", 160, 120)
        .with_kind(WindowKind::ToolWindow { owner: main_w })
        .with_visibility(WindowVisibility::Hidden);
    let tool_w = pal
        .try_create_window(&tool_desc)
        .map_err(|_| "ToolWindow 生成失敗")?;

    let mut resources = ResourceStore::new();
    let dl = build_full_scene_dl(320, 200, &mut resources)?;
    let mut cpu = CpuBackend::new();
    let stats = cpu
        .try_present_to_pal(&mut pal, main_w, &dl, &resources)
        .map_err(|_| "try_present_to_pal 失敗")?;
    ensure(stats.dirty_tiles > 0, "初回転送 dirty_tiles > 0 期待")?;

    let _ = pal.try_poll_event().map_err(|_| "poll_event 失敗")?;
    pal.try_set_cursor_icon(main_w, CursorIcon::IBeam)
        .map_err(|_| "set_cursor_icon 失敗")?;
    pal.try_set_ime_cursor_rect(main_w, 10, 10, 20, 16)
        .map_err(|_| "set_ime_cursor_rect 失敗")?;

    pal.try_destroy_window(main_w)
        .map_err(|_| "MainWindow 破棄失敗")?;
    ensure(!pal.is_window_alive(tool_w), "ToolWindow 連動破棄期待")
}

fn pal_07_default_pal_dpi_and_raw_surface_token() -> TestResult {
    let mut pal = GuiPal::try_create_default().map_err(|_| "try_create_default 失敗")?;
    let desc = WindowDescriptor::new("dpi-win", 200, 160).with_visibility(WindowVisibility::Hidden);
    let w = pal
        .try_create_window(&desc)
        .map_err(|_| "window 生成失敗")?;
    let sz = pal.try_window_size(w).map_err(|_| "try_window_size 失敗")?;
    ensure(sz.dpi_scale_q8_8 >= 128, "DPI スケール下限違反")?;
    let tok = pal
        .try_raw_surface_token(w)
        .map_err(|_| "try_raw_surface_token 失敗")?;
    match pal.backend_kind() {
        PalBackendKind::Win32 => match tok {
            RawSurfaceToken::Win32 { hinstance, hwnd } => {
                ensure(hinstance != 0 && hwnd != 0, "Win32 token 非ゼロ期待")?;
            }
            _ => return Err("Win32 バックエンドなのに別トークン"),
        },
        PalBackendKind::Headless => {
            ensure_eq(tok, RawSurfaceToken::Headless, "Headless token 期待")?;
        }
        _ => {}
    }
    pal.try_destroy_window(w).map_err(|_| "window 破棄失敗")
}

fn pal_08_gpu_surface_bridge_validation() -> TestResult {
    #[cfg(feature = "gpu")]
    {
        let valid_tokens = [
            RawSurfaceToken::Win32 {
                hinstance: 1,
                hwnd: 2,
            },
            RawSurfaceToken::Xcb {
                connection: 3,
                window: 4,
            },
            RawSurfaceToken::Wayland {
                display: 5,
                surface: 6,
            },
            RawSurfaceToken::Headless,
            RawSurfaceToken::BareMetal {
                display_id: 1,
                framebuffer_token: 0x1000,
            },
        ];
        for tok in valid_tokens {
            ensure(
                try_surface_handle_from_token(tok).is_ok(),
                "有効サーフェストークン変換失敗",
            )?;
        }

        let invalid_tokens = [
            RawSurfaceToken::Win32 {
                hinstance: 0,
                hwnd: 0,
            },
            RawSurfaceToken::Wayland {
                display: 0,
                surface: 0,
            },
            RawSurfaceToken::BareMetal {
                display_id: 0,
                framebuffer_token: 0,
            },
        ];
        for tok in invalid_tokens {
            ensure_eq(
                try_surface_handle_from_token(tok).err().map(|e| e.kind()),
                Some(GuiErrorKind::GpuError),
                "ゼロ値サーフェストークン拒絶期待",
            )?;
        }
        Ok(())
    }
    #[cfg(not(feature = "gpu"))]
    {
        Ok(())
    }
}

fn pal_09_reject_zero_sized_window() -> TestResult {
    let mut hl = GuiPal::create_headless(DPI_SCALE_100_Q8_8);
    ensure_eq(
        hl.try_create_window(&WindowDescriptor::new("z1", 0, 100))
            .err()
            .map(|e| e.kind()),
        Some(PalErrorKind::InvalidInput),
        "Headless 幅 0 拒絶期待",
    )?;
    ensure_eq(
        hl.try_create_window(&WindowDescriptor::new("z2", 100, 0))
            .err()
            .map(|e| e.kind()),
        Some(PalErrorKind::InvalidInput),
        "Headless 高 0 拒絶期待",
    )?;

    let mut def = GuiPal::try_create_default().map_err(|_| "default PAL 初期化失敗")?;
    ensure_eq(
        def.try_create_window(
            &WindowDescriptor::new("z3", 0, 100).with_visibility(WindowVisibility::Hidden),
        )
        .err()
        .map(|e| e.kind()),
        Some(PalErrorKind::InvalidInput),
        "Default 幅 0 拒絶期待",
    )?;
    ensure_eq(
        def.try_create_window(
            &WindowDescriptor::new("z4", 100, 0).with_visibility(WindowVisibility::Hidden),
        )
        .err()
        .map(|e| e.kind()),
        Some(PalErrorKind::InvalidInput),
        "Default 高 0 拒絶期待",
    )
}
