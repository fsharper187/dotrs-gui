//! `v0.3.0` `ui.control` 自作基盤・Stable ID・4 段 `LayerId`・内部 DnD テスト群です。

use core::cell::Cell;

use dotrs_gui::{
    ColorBgra8, ControlId, LayerId, PointPx, RectPx, Sense, Signal, SizeSpec, Theme, Ui, UiMemory,
};
use dotrs_gui_pal::{
    CursorIcon, DPI_SCALE_100_Q8_8, KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId,
};

use crate::{TestCase, TestResult, ensure, ensure_eq, read_pixel_bgra8};

pub const CASES: &[TestCase] = &[
    (
        "v03_control_mouse_interactions_cursor_and_ime",
        v03_control_mouse_interactions_cursor_and_ime,
    ),
    (
        "v03_control_pointer_capture_outside_rect",
        v03_control_pointer_capture_outside_rect,
    ),
    (
        "v03_control_focus_tab_cycle_and_text_input",
        v03_control_focus_tab_cycle_and_text_input,
    ),
    (
        "v03_control_stable_id_preserves_state_across_tree_reorder",
        v03_control_stable_id_preserves_state_across_tree_reorder,
    ),
    (
        "v03_layer_id_pointer_blocking_and_z_draw_order",
        v03_layer_id_pointer_blocking_and_z_draw_order,
    ),
    (
        "v03_internal_drag_and_drop_payload_with_overlay_preview",
        v03_internal_drag_and_drop_payload_with_overlay_preview,
    ),
];

const WIN: PalWindowId = PalWindowId::from_parts(0, 1);

fn run_frame<F>(
    mem: &mut UiMemory,
    w: u32,
    h: u32,
    events: &[PalEvent],
    now_us: u64,
    build: F,
) -> Result<dotrs_gui::UiFrameOutput<()>, &'static str>
where
    F: FnOnce(&mut Ui<()>),
{
    Ui::<()>::try_run_frame(
        mem,
        w,
        h,
        DPI_SCALE_100_Q8_8,
        Theme::dark(),
        events,
        now_us,
        build,
    )
    .map_err(|_| "Ui::try_run_frame 失敗")
}

fn v03_control_mouse_interactions_cursor_and_ime() -> TestResult {
    let mut mem = UiMemory::new();
    let ime_rect = RectPx::new(12, 16, 4, 16);
    let draw = |m: &mut UiMemory, ev: &[PalEvent], t: u64| {
        let state = Cell::new((false, false, false, false));
        let out = run_frame(m, 160, 80, ev, t, |ui| {
            let r = ui.control(
                "editor_box",
                SizeSpec::fixed(100, 40),
                Sense::CLICK | Sense::HOVER,
                |ctx, p| {
                    p.fill_rect(ctx.rect(), ctx.theme().surface);
                    if ctx.is_hovered() {
                        ctx.set_cursor(CursorIcon::IBeam);
                    }
                    ctx.set_ime_spot(ime_rect);
                },
            );
            state.set((r.hovered, r.clicked, r.double_clicked, r.secondary_clicked));
        })?;
        Ok::<_, &'static str>((out, state.get()))
    };

    // 初回フレームでヒット表を構築
    let _ = draw(&mut mem, &[], 1_000)?;

    let (hover_out, (hov, clk, dbl, sec)) = draw(
        &mut mem,
        &[PalEvent::MouseMove {
            window: WIN,
            x_px: 20,
            y_px: 20,
            modifiers: KeyMod::NONE,
        }],
        2_000,
    )?;
    ensure(hov && !clk && !dbl && !sec, "ホバー応答不一致")?;
    ensure_eq(
        hover_out.requested_cursor,
        CursorIcon::IBeam,
        "IBeam カーソル要求不一致",
    )?;
    ensure_eq(hover_out.ime_spot_px, Some(ime_rect), "IME 矩形不一致")?;

    let down = PalEvent::MouseDown {
        window: WIN,
        button: MouseButton::Left,
        x_px: 20,
        y_px: 20,
        modifiers: KeyMod::NONE,
    };
    let up = PalEvent::MouseUp {
        window: WIN,
        button: MouseButton::Left,
        x_px: 20,
        y_px: 20,
        modifiers: KeyMod::NONE,
    };
    let (_, (_, clk1, dbl1, _)) = draw(&mut mem, &[down.clone(), up.clone()], 100_000)?;
    ensure(clk1 && !dbl1, "1 回目左クリック不一致")?;

    let (_, (_, clk2, dbl2, _)) = draw(&mut mem, &[down, up], 300_000)?;
    ensure(clk2 && dbl2, "500ms 以内ダブルクリック不一致")?;

    let rdown = PalEvent::MouseDown {
        window: WIN,
        button: MouseButton::Right,
        x_px: 20,
        y_px: 20,
        modifiers: KeyMod::NONE,
    };
    let rup = PalEvent::MouseUp {
        window: WIN,
        button: MouseButton::Right,
        x_px: 20,
        y_px: 20,
        modifiers: KeyMod::NONE,
    };
    let (_, (_, _, _, sec_clk)) = draw(&mut mem, &[rdown, rup], 400_000)?;
    ensure(sec_clk, "右クリック応答不一致")
}

fn v03_control_pointer_capture_outside_rect() -> TestResult {
    let mut mem = UiMemory::new();
    let frame = |m: &mut UiMemory, ev: &[PalEvent], t: u64| {
        let s_res = Cell::new((false, false, PointPx::new(0, 0), false));
        let b_res = Cell::new((false, false));
        let _ = run_frame(m, 200, 160, ev, t, |ui| {
            let sr = ui.control(
                "slider",
                SizeSpec::fixed(80, 24),
                Sense::CLICK_AND_DRAG,
                |ctx, p| {
                    p.fill_rect(ctx.rect(), ctx.theme().accent);
                },
            );
            s_res.set((sr.dragged, sr.drag_released, sr.drag_delta_px, sr.clicked));
            let br = ui.control(
                "other_btn",
                SizeSpec::fixed(80, 24),
                Sense::CLICK | Sense::HOVER,
                |ctx, p| {
                    p.fill_rect(ctx.rect(), ctx.theme().surface);
                },
            );
            b_res.set((br.hovered, br.clicked));
        })?;
        Ok::<_, &'static str>((s_res.get(), b_res.get()))
    };

    // 初回レイアウト確定（slider: y=0..24, other_btn: y=24..48）
    let _ = frame(&mut mem, &[], 1_000)?;

    let _ = frame(
        &mut mem,
        &[PalEvent::MouseDown {
            window: WIN,
            button: MouseButton::Left,
            x_px: 20,
            y_px: 10,
            modifiers: KeyMod::NONE,
        }],
        2_000,
    )?;

    // 大きく外側（かつ other_btn 上座標 x=20, y=35）へ移動
    let ((dragged, released, delta, _), (other_hov, other_clk)) = frame(
        &mut mem,
        &[PalEvent::MouseMove {
            window: WIN,
            x_px: 20,
            y_px: 35,
            modifiers: KeyMod::NONE,
        }],
        3_000,
    )?;
    ensure(dragged && !released, "矩形外移動中もドラッグ継続期待")?;
    ensure_eq(
        delta,
        PointPx::new(0, 25),
        "キャプチャ中の drag_delta_px 不一致",
    )?;
    ensure(
        !other_hov && !other_clk,
        "他コントロールが誤ホバー・誤クリック",
    )?;

    // 矩形外でボタン解放
    let ((dragged_end, released_end, _, s_clk), (_, other_clk_end)) = frame(
        &mut mem,
        &[PalEvent::MouseUp {
            window: WIN,
            button: MouseButton::Left,
            x_px: 20,
            y_px: 35,
            modifiers: KeyMod::NONE,
        }],
        4_000,
    )?;
    ensure(!dragged_end && released_end, "解放フレーム応答不一致")?;
    ensure(!s_clk, "矩形外解放時は clicked=false 期待")?;
    ensure(!other_clk_end, "解放先他コントロールは clicked=false 期待")
}

fn v03_control_focus_tab_cycle_and_text_input() -> TestResult {
    let mut mem = UiMemory::new();
    let frame = |m: &mut UiMemory, ev: &[PalEvent], t: u64| {
        let focus_flags = Cell::new([false; 3]);
        let recv_counts = Cell::new([0usize; 3]);
        let enter_flags = Cell::new([false; 3]);
        let _ = run_frame(m, 200, 120, ev, t, |ui| {
            let mut f = [false; 3];
            let mut rc = [0usize; 3];
            let mut ef = [false; 3];
            let keys = ["f1", "f2", "f3"];
            for (idx, k) in keys.into_iter().enumerate() {
                let r = ui.control(
                    k,
                    SizeSpec::fixed(100, 24),
                    Sense::CLICK_AND_FOCUS,
                    |ctx, p| {
                        p.fill_rect(ctx.rect(), ctx.theme().surface);
                        if let Some(slot) = rc.get_mut(idx) {
                            *slot = ctx.text_inputs().len();
                        }
                        if let Some(slot) = ef.get_mut(idx) {
                            *slot = ctx.key_pressed(KeyCode::Enter);
                        }
                    },
                );
                if let Some(slot) = f.get_mut(idx) {
                    *slot = r.has_focus;
                }
            }
            focus_flags.set(f);
            recv_counts.set(rc);
            enter_flags.set(ef);
        })?;
        Ok::<_, &'static str>((focus_flags.get(), recv_counts.get(), enter_flags.get()))
    };

    let tab = PalEvent::KeyDown {
        window: WIN,
        key: KeyCode::Tab,
        modifiers: KeyMod::NONE,
        repeat: false,
    };
    let shift_tab = PalEvent::KeyDown {
        window: WIN,
        key: KeyCode::Tab,
        modifiers: KeyMod::SHIFT,
        repeat: false,
    };

    let _ = frame(&mut mem, &[], 1_000)?;
    let (f1, _, _) = frame(&mut mem, &[tab.clone()], 2_000)?;
    ensure_eq(f1, [true, false, false], "Tab 1 回目で f1 フォーカス期待")?;
    let (f2, _, _) = frame(&mut mem, &[tab.clone()], 3_000)?;
    ensure_eq(f2, [false, true, false], "Tab 2 回目で f2 フォーカス期待")?;
    let (f3, _, _) = frame(&mut mem, &[tab.clone()], 4_000)?;
    ensure_eq(f3, [false, false, true], "Tab 3 回目で f3 フォーカス期待")?;
    let (f_wrap, _, _) = frame(&mut mem, &[tab], 5_000)?;
    ensure_eq(f_wrap, [true, false, false], "Tab 4 回目で f1 へ循環期待")?;

    let (sr1, _, _) = frame(&mut mem, &[shift_tab.clone()], 6_000)?;
    ensure_eq(sr1, [false, false, true], "Shift+Tab で f3 へ逆順期待")?;
    let (sr2, _, _) = frame(&mut mem, &[shift_tab], 7_000)?;
    ensure_eq(
        sr2,
        [false, true, false],
        "Shift+Tab 2 回目で f2 へ逆順期待",
    )?;

    let (_, recv, enter) = frame(
        &mut mem,
        &[
            PalEvent::TextInput {
                window: WIN,
                ch: 'あ',
            },
            PalEvent::KeyDown {
                window: WIN,
                key: KeyCode::Enter,
                modifiers: KeyMod::NONE,
                repeat: false,
            },
        ],
        8_000,
    )?;
    ensure_eq(recv, [0, 1, 0], "フォーカス保持枠のみ text_inputs 受信期待")?;
    ensure_eq(
        enter,
        [false, true, false],
        "フォーカス保持枠のみ Enter 受信期待",
    )
}

fn v03_control_stable_id_preserves_state_across_tree_reorder() -> TestResult {
    let input_sig = Signal::new(0u32);
    let scroll_sig = Signal::new(PointPx::new(0, 0));
    let mut mem = UiMemory::new();

    let render_pane = |m: &mut UiMemory, moved: bool, ev: &[PalEvent], t: u64| {
        let id_cell = Cell::new(ControlId(0));
        let focus_cell = Cell::new(false);
        let scroll_cell = Cell::new(PointPx::new(0, 0));
        let _ = run_frame(m, 240, 160, ev, t, |ui| {
            let scope_name = if moved {
                "right_floating_pane"
            } else {
                "left_pane"
            };
            ui.with_id(scope_name, |ui| {
                let inner = |ui: &mut Ui<()>| {
                    let r = ui.control(
                        &input_sig,
                        SizeSpec::fixed(120, 28),
                        Sense::CLICK_AND_FOCUS,
                        |ctx, p| {
                            p.fill_rect(ctx.rect(), ctx.theme().surface);
                        },
                    );
                    id_cell.set(r.id);
                    focus_cell.set(r.has_focus);
                    let off =
                        ui.scroll_area_with_signal(&scroll_sig, SizeSpec::fixed(160, 60), |ui| {
                            for i in 0..20u32 {
                                ui.control(i, SizeSpec::fixed(140, 20), Sense::NONE, |ctx, p| {
                                    p.fill_rect(ctx.rect(), ctx.theme().panel_bg);
                                });
                            }
                        });
                    scroll_cell.set(off);
                };
                if moved {
                    ui.with_id("nested_wrapper", inner);
                } else {
                    inner(ui);
                }
            });
        })?;
        Ok::<_, &'static str>((id_cell.get(), focus_cell.get(), scroll_cell.get()))
    };

    // フレーム 1: 左ペインで初回レイアウト確定
    let (id_before, _, _) = render_pane(&mut mem, false, &[], 1_000)?;
    // フレーム 2: 入力枠クリックでフォーカス付与 + スクロール位置変更
    let (_, foc_on, sc_after) = render_pane(
        &mut mem,
        false,
        &[
            PalEvent::MouseDown {
                window: WIN,
                button: MouseButton::Left,
                x_px: 20,
                y_px: 10,
                modifiers: KeyMod::NONE,
            },
            PalEvent::MouseUp {
                window: WIN,
                button: MouseButton::Left,
                x_px: 20,
                y_px: 10,
                modifiers: KeyMod::NONE,
            },
            PalEvent::MouseMove {
                window: WIN,
                x_px: 20,
                y_px: 40,
                modifiers: KeyMod::NONE,
            },
            PalEvent::MouseWheel {
                window: WIN,
                delta_x_q8: 0,
                delta_y_q8: -256,
                modifiers: KeyMod::NONE,
            },
        ],
        2_000,
    )?;
    ensure(foc_on, "移動前のフォーカス付与失敗")?;
    ensure(sc_after.y > 0, "移動前のスクロール更新失敗")?;

    // フレーム 3: 右ペインの別ネスト階層へ移動後も ControlId・フォーカス・スクロール維持
    let (id_after, foc_after, sc_preserved) = render_pane(&mut mem, true, &[], 3_000)?;
    ensure_eq(
        id_after,
        id_before,
        "ツリー移動後に Stable ControlId が変化",
    )?;
    ensure(foc_after, "ツリー移動後にフォーカスが失われました")?;
    ensure_eq(
        sc_preserved,
        sc_after,
        "ツリー移動後にスクロールオフセットが失われました",
    )
}

fn v03_layer_id_pointer_blocking_and_z_draw_order() -> TestResult {
    let red = ColorBgra8::from_rgb(230, 30, 30);
    let blue = ColorBgra8::from_rgb(30, 80, 230);
    let mut mem = UiMemory::new();
    let popup_rect = RectPx::new(16, 16, 64, 40);

    let frame = |m: &mut UiMemory, ev: &[PalEvent], t: u64| {
        let hits = Cell::new((false, false, false));
        let out = run_frame(m, 128, 96, ev, t, |ui| {
            let base_r = ui.control(
                "base_btn",
                SizeSpec::fixed(96, 72),
                Sense::CLICK | Sense::HOVER,
                |ctx, p| {
                    p.fill_rect(ctx.rect(), red);
                },
            );
            let pop_clicked = Cell::new(false);
            ui.with_layer_rect(LayerId::Popup, popup_rect, true, |ui| {
                let pr = ui.control(
                    "popup_item",
                    SizeSpec::fixed(64, 40),
                    Sense::CLICK | Sense::HOVER,
                    |ctx, p| {
                        p.fill_rect(ctx.rect(), blue);
                    },
                );
                pop_clicked.set(pr.clicked);
            });
            hits.set((base_r.hovered, base_r.clicked, pop_clicked.get()));
        })?;
        Ok::<_, &'static str>((out, hits.get()))
    };

    // 初回フレームでレイヤ表を構築
    let (out1, _) = frame(&mut mem, &[], 1_000)?;
    // 完全不透明 Popup が背面 Base ボタンを完全包含していないため両方残るか確認しつつ、
    // 別途完全包含ケースでカリングコマンド数削減を確認する
    let mut mem_occ = UiMemory::new();
    let out_occ = run_frame(&mut mem_occ, 128, 96, &[], 1_000, |ui| {
        ui.control(
            "hidden_base",
            SizeSpec::fixed(40, 30),
            Sense::NONE,
            |ctx, p| {
                p.fill_rect(ctx.rect(), red);
            },
        );
        ui.with_layer_rect(LayerId::Popup, RectPx::new(0, 0, 80, 60), true, |ui| {
            ui.control(
                "opaque_pop",
                SizeSpec::fixed(80, 60),
                Sense::NONE,
                |ctx, p| {
                    p.fill_rect(ctx.rect(), blue);
                },
            );
        });
    })?;
    ensure_eq(
        out_occ.display_list.commands().len(),
        1,
        "手前不透明 Popup に完全包含された背面コマンドがカリングされていません",
    )?;

    // 重なり座標 (32, 32) をクリック → Popup のみ反応し Base は完全遮断
    let (_, (base_hov, base_clk, pop_clk)) = frame(
        &mut mem,
        &[
            PalEvent::MouseMove {
                window: WIN,
                x_px: 32,
                y_px: 32,
                modifiers: KeyMod::NONE,
            },
            PalEvent::MouseDown {
                window: WIN,
                button: MouseButton::Left,
                x_px: 32,
                y_px: 32,
                modifiers: KeyMod::NONE,
            },
            PalEvent::MouseUp {
                window: WIN,
                button: MouseButton::Left,
                x_px: 32,
                y_px: 32,
                modifiers: KeyMod::NONE,
            },
        ],
        2_000,
    )?;
    ensure(pop_clk, "Popup 項目がクリックされていません")?;
    ensure(
        !base_hov && !base_clk,
        "背面 Base ボタンが遮断されていません",
    )?;

    let mut cpu = dotrs_gui::CpuBackend::new();
    let _ = cpu
        .try_render(&out1.display_list, &dotrs_gui::ResourceStore::new())
        .map_err(|_| "CPU 描画失敗")?;
    let fb = cpu.framebuffer_bgra8();
    ensure_eq(
        read_pixel_bgra8(fb, 128 * 4, 32, 32)?,
        blue,
        "重なり領域が Popup の青色になっていません",
    )?;
    ensure_eq(
        read_pixel_bgra8(fb, 128 * 4, 8, 8)?,
        red,
        "重なり外領域が Base の赤色になっていません",
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DockPayload {
    pane_id: u32,
}

fn v03_internal_drag_and_drop_payload_with_overlay_preview() -> TestResult {
    let mut mem = UiMemory::new();
    let frame = |m: &mut UiMemory, ev: &[PalEvent], t: u64| {
        let saw_preview = Cell::new(false);
        let dropped = Cell::new(None);
        let out = run_frame(m, 200, 120, ev, t, |ui| {
            ui.row(0, |ui| {
                ui.control(
                    "pane_a",
                    SizeSpec::fixed(80, 60),
                    Sense::CLICK_AND_DRAG,
                    |ctx, p| {
                        p.fill_rect(ctx.rect(), ctx.theme().surface);
                        if ctx.drag_started() {
                            ctx.set_drag_payload(DockPayload { pane_id: 7 });
                        }
                    },
                );
                ui.control(
                    "pane_b",
                    SizeSpec::fixed(80, 60),
                    Sense::CLICK | Sense::HOVER,
                    |ctx, p| {
                        p.fill_rect(ctx.rect(), ctx.theme().panel_bg);
                        if ctx.is_pointer_over_unoccluded()
                            && let Some(payload) = ctx.drag_payload::<DockPayload>()
                            && payload.pane_id == 7
                        {
                            saw_preview.set(true);
                            p.with_layer(LayerId::Overlay, |ov| {
                                ov.fill_rect(ctx.rect(), ctx.theme().overlay_preview_fill);
                            });
                        }
                        if let Some(d) = ctx.take_dropped_payload::<DockPayload>() {
                            dropped.set(Some(d));
                        }
                    },
                );
            });
        })?;
        Ok::<_, &'static str>((out, saw_preview.get(), dropped.get()))
    };

    // フレーム 1: レイアウト確定（pane_a: x=0..80, pane_b: x=80..160）
    let _ = frame(&mut mem, &[], 1_000)?;
    // フレーム 2: pane_a 上でドラッグ開始 → DockPayload { pane_id: 7 } 登録
    let _ = frame(
        &mut mem,
        &[PalEvent::MouseDown {
            window: WIN,
            button: MouseButton::Left,
            x_px: 20,
            y_px: 20,
            modifiers: KeyMod::NONE,
        }],
        2_000,
    )?;
    // フレーム 3: pane_b 上へ移動 → Overlay プレビュー描画
    let (mid_out, preview_ok, mid_drop) = frame(
        &mut mem,
        &[PalEvent::MouseMove {
            window: WIN,
            x_px: 100,
            y_px: 20,
            modifiers: KeyMod::NONE,
        }],
        3_000,
    )?;
    ensure(preview_ok, "中間フレームで Overlay プレビューが描画されず")?;
    ensure(mid_drop.is_none(), "移動中にドロップが確定しました")?;
    ensure(
        mid_out.display_list.commands().len() >= 3,
        "Overlay プレビュー描画コマンドが出力されていません",
    )?;
    // フレーム 4: pane_b 上で解放 → ペイロード受領
    let (_, _, got_drop) = frame(
        &mut mem,
        &[PalEvent::MouseUp {
            window: WIN,
            button: MouseButton::Left,
            x_px: 100,
            y_px: 20,
            modifiers: KeyMod::NONE,
        }],
        4_000,
    )?;
    ensure_eq(
        got_drop,
        Some(DockPayload { pane_id: 7 }),
        "ドロップ先でペイロードを受領できません",
    )?;
    // フレーム 5: 次フレームでペイロードがクリーン消去
    let (_, preview_after, drop_after) = frame(&mut mem, &[], 5_000)?;
    ensure(
        !preview_after && drop_after.is_none(),
        "次フレームにペイロードが残留",
    )
}
