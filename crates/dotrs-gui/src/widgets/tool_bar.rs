//! 水平・垂直両対応、アクション／トグル／アイコン／セパレータを備えたツールバー。

use dotrs_gui_pal::{CursorIcon, KeyCode, KeyMod};

use crate::color::{ColorBgra8, RectPx};
use crate::reactive::Signal;
use crate::resources::{FontSlotId, ImageId};
use crate::ui::context::{ControlCtx, Ui};
use crate::ui::painter::Painter;
use crate::ui::popup_overlay::TooltipDelay;
use crate::ui::types::{
    BorderSpec, ControlId, ControlResponse, IntoControlKey, IntoUiAction, Sense, SizeSpec, UiCmd,
    resolve_control_id,
};
use crate::widgets::label::{
    LabelAlignH, RawControlKey, fnv1a_64_extend, render_text_in_rect, scoped_hash_id,
};
use crate::widgets::tooltip::Tooltip;

const DEFAULT_BAR_THICKNESS_LOGICAL: i32 = 28;
const DEFAULT_ICON_SIZE_LOGICAL: i32 = 16;
const BAR_PAD_LOGICAL: i32 = 2;
const ITEM_GAP_LOGICAL: i32 = 2;
const BTN_PAD_X_LOGICAL: i32 = 6;
const BTN_PAD_Y_LOGICAL: i32 = 2;
const ICON_LABEL_GAP_LOGICAL: i32 = 4;
const SEP_SPAN_LOGICAL: i32 = 7;
const SEP_INSET_LOGICAL: i32 = 4;
const DISABLED_ICON_TINT: ColorBgra8 = ColorBgra8::from_premul(128, 128, 128, 128);

/// ツールバーの配置方向。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ToolBarOrientation {
    #[default]
    Horizontal,
    Vertical,
}

/// `ToolBar::show` の戻り値情報。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolBarResponse {
    pub rect: RectPx,
    pub action_triggered: bool,
    pub item_count: usize,
}

/// アクションボタン・トグルボタン・セパレータを配置するツールバービルダー。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolBar {
    key_hash: u64,
    key_stable: bool,
    orientation: ToolBarOrientation,
    bar_thickness_logical: i32,
    size: Option<SizeSpec>,
    icon_size_logical: i32,
    tooltip_delay: TooltipDelay,
    font_slot: FontSlotId,
    ppem_px: u16,
}

impl ToolBar {
    /// 水平ツールバーを生成する（既定厚み 28 論理 px・アイコン 16 論理 px）。
    pub fn new<K: IntoControlKey>(key: K) -> Self {
        let (key_hash, key_stable) = key.into_control_key();
        Self {
            key_hash,
            key_stable,
            orientation: ToolBarOrientation::Horizontal,
            bar_thickness_logical: DEFAULT_BAR_THICKNESS_LOGICAL,
            size: None,
            icon_size_logical: DEFAULT_ICON_SIZE_LOGICAL,
            tooltip_delay: TooltipDelay::default(),
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
        }
    }
    /// 垂直ツールバーを生成する。
    pub fn vertical<K: IntoControlKey>(key: K) -> Self {
        Self::new(key).orientation(ToolBarOrientation::Vertical)
    }
    /// 配置方向（水平／垂直）を指定する。
    pub const fn orientation(mut self, o: ToolBarOrientation) -> Self {
        self.orientation = o;
        self
    }
    /// バー交差軸の厚み（論理 px）を指定する。
    pub const fn bar_thickness(mut self, logical_px: i32) -> Self {
        self.bar_thickness_logical = logical_px;
        self
    }
    /// 要求サイズを明示指定する。
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = Some(size);
        self
    }
    /// アイコン描画寸法（論理 px）を指定する。
    pub const fn icon_size(mut self, logical_px: i32) -> Self {
        self.icon_size_logical = logical_px;
        self
    }
    /// 内包ボタンのツールチップ遅延条件を指定する。
    pub const fn tooltip_delay(mut self, delay: TooltipDelay) -> Self {
        self.tooltip_delay = delay;
        self
    }
    /// ラベル描画フォントスロットを指定する。
    pub const fn font(mut self, font_slot: FontSlotId) -> Self {
        self.font_slot = font_slot;
        self
    }
    /// ラベルフォントサイズ（物理 ppem、`0` は既定ストライク）を指定する。
    pub const fn ppem(mut self, ppem_px: u16) -> Self {
        self.ppem_px = ppem_px;
        self
    }
    /// ツールバー外枠を描画し、`build` 内で各ボタン／セパレータを即時配置する。
    pub fn show<C: UiCmd>(
        self,
        ui: &mut Ui<C>,
        build: impl FnOnce(&mut ToolBarScope<'_, '_, C>),
    ) -> ToolBarResponse {
        let key = RawControlKey(self.key_hash, self.key_stable);
        let bar_id = resolve_control_id(ui.scope_salt, key);
        let thick_l = self.bar_thickness_logical.max(1);
        let thick_px = ui.scale_px(thick_l).max(1) as u32;
        let avail = ui.avail_rect();
        let horiz = self.orientation == ToolBarOrientation::Horizontal;
        let bar_size = self.size.unwrap_or_else(|| {
            if ui.layout.has_precomputed_cell() {
                SizeSpec::Fill
            } else if horiz && (avail.height == 0 || avail.height >= thick_px) {
                SizeSpec::fill_width(thick_l)
            } else if !horiz && (avail.width == 0 || avail.width >= thick_px) {
                SizeSpec::fill_height(thick_l)
            } else {
                SizeSpec::Fill
            }
        });
        let rect = ui.allocate_space(bar_size);
        let theme = *ui.theme();
        let bw = ui.scale_px(theme.border_width_logical as i32).max(1) as u32;
        let pad = ui.scale_px(BAR_PAD_LOGICAL).max(0) as u32;
        let gap_px = ui.scale_px(ITEM_GAP_LOGICAL).max(0) as u32;
        let ipx_raw = ui.scale_px(self.icon_size_logical.max(1)).max(1) as u32;
        ui.paint(|p| {
            p.fill_rect(rect, theme.panel_bg);
            let bd = if horiz {
                let lh = bw.min(rect.height);
                RectPx::new(rect.x, add_u32(rect.y, rect.height - lh), rect.width, lh)
            } else {
                let lw = bw.min(rect.width);
                RectPx::new(add_u32(rect.x, rect.width - lw), rect.y, lw, rect.height)
            };
            p.fill_rect(bd, theme.border);
        });
        let (pr, pb) = if horiz {
            (pad, pad + bw)
        } else {
            (pad + bw, pad)
        };
        let inner = RectPx::new(
            add_u32(rect.x, pad.min(rect.width / 2)),
            add_u32(rect.y, pad.min(rect.height / 2)),
            rect.width.saturating_sub(pad.saturating_add(pr)),
            rect.height.saturating_sub(pad.saturating_add(pb)),
        );
        let (cursor_px, cross_px) = if horiz {
            (inner.x, inner.height)
        } else {
            (inner.y, inner.width)
        };
        let style = ItemStyle {
            horiz,
            font: self.font_slot,
            ppem: self.ppem_px,
            icon_px: ipx_raw.min(cross_px).max(1),
        };
        let (action_triggered, item_count) = ui.scope_rect(inner, true, |inner_ui| {
            let mut scope = ToolBarScope {
                ui: inner_ui,
                bar_id,
                style,
                inner_rect: inner,
                cross_px,
                cursor_px,
                gap_px,
                has_placed: false,
                tooltip_delay: self.tooltip_delay,
                action_triggered: false,
                item_count: 0,
                item_seq: 0,
            };
            build(&mut scope);
            (scope.action_triggered, scope.item_count)
        });
        ToolBarResponse {
            rect,
            action_triggered,
            item_count,
        }
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 水平ツールバーを配置するショートハンド。
    pub fn tool_bar<K: IntoControlKey>(
        &mut self,
        key: K,
        build: impl FnOnce(&mut ToolBarScope<'_, '_, C>),
    ) -> ToolBarResponse {
        ToolBar::new(key).show(self, build)
    }
    /// 垂直ツールバーを配置するショートハンド。
    pub fn tool_bar_vertical<K: IntoControlKey>(
        &mut self,
        key: K,
        build: impl FnOnce(&mut ToolBarScope<'_, '_, C>),
    ) -> ToolBarResponse {
        ToolBar::vertical(key).show(self, build)
    }
}

#[derive(Clone, Copy)]
struct ItemStyle {
    horiz: bool,
    font: FontSlotId,
    ppem: u16,
    icon_px: u32,
}

/// `ToolBar::show` の構築クロージャ内へ渡される即時配置スコープ。
pub struct ToolBarScope<'u, 'm, C: UiCmd> {
    ui: &'u mut Ui<'m, C>,
    bar_id: ControlId,
    style: ItemStyle,
    inner_rect: RectPx,
    cross_px: u32,
    cursor_px: i32,
    gap_px: u32,
    has_placed: bool,
    tooltip_delay: TooltipDelay,
    action_triggered: bool,
    item_count: usize,
    item_seq: u64,
}

impl<C: UiCmd> ToolBarScope<'_, '_, C> {
    /// ラベル付きアクションボタンを追加する。
    pub fn button<'a>(&mut self, label: &str, act: impl IntoUiAction<'a, C>) -> ControlResponse {
        self.button_enabled(None, Some(label), None, true, act)
    }
    /// ツールチップ付きアクションボタンを追加する。
    pub fn button_with_tooltip<'a>(
        &mut self,
        label: &str,
        tip: &str,
        act: impl IntoUiAction<'a, C>,
    ) -> ControlResponse {
        self.button_enabled(None, Some(label), Some(tip), true, act)
    }
    /// アイコンのみのコンパクトアクションボタンを追加する。
    pub fn icon_button<'a>(
        &mut self,
        icon: ImageId,
        tip: Option<&str>,
        act: impl IntoUiAction<'a, C>,
    ) -> ControlResponse {
        self.button_enabled(Some(icon), None, tip, true, act)
    }
    /// アイコン＋ラベル付きアクションボタンを追加する。
    pub fn icon_label_button<'a>(
        &mut self,
        icon: ImageId,
        label: &str,
        tip: Option<&str>,
        act: impl IntoUiAction<'a, C>,
    ) -> ControlResponse {
        self.button_enabled(Some(icon), Some(label), tip, true, act)
    }
    /// 有効可否を明示してアクションボタンを追加する（無効時もツールチップは維持）。
    pub fn button_enabled<'a>(
        &mut self,
        icon: Option<ImageId>,
        label: Option<&str>,
        tip: Option<&str>,
        enabled: bool,
        act: impl IntoUiAction<'a, C>,
    ) -> ControlResponse {
        let eff = enabled && !act.is_action_disabled() && !self.ui.disabled;
        let (resp, fired) = self.draw_item_box(icon, label, tip, eff, false);
        if eff && fired && self.ui.trigger_action(act) {
            self.action_triggered = true;
        }
        resp
    }
    /// `&Signal<bool>` 直結のラベル付きトグルボタンを追加する。
    pub fn toggle(&mut self, label: &str, active: &Signal<bool>) -> ControlResponse {
        self.toggle_enabled(None, Some(label), None, true, active)
    }
    /// ツールチップ付きの `&Signal<bool>` 直結トグルボタンを追加する。
    pub fn toggle_with_tooltip(
        &mut self,
        label: &str,
        tip: &str,
        active: &Signal<bool>,
    ) -> ControlResponse {
        self.toggle_enabled(None, Some(label), Some(tip), true, active)
    }
    /// アイコンのみの `&Signal<bool>` 直結トグルボタンを追加する。
    pub fn icon_toggle(
        &mut self,
        icon: ImageId,
        tip: Option<&str>,
        active: &Signal<bool>,
    ) -> ControlResponse {
        self.toggle_enabled(Some(icon), None, tip, true, active)
    }
    /// アイコン＋ラベル付きの `&Signal<bool>` 直結トグルボタンを追加する。
    pub fn icon_label_toggle(
        &mut self,
        icon: ImageId,
        label: &str,
        tip: Option<&str>,
        active: &Signal<bool>,
    ) -> ControlResponse {
        self.toggle_enabled(Some(icon), Some(label), tip, true, active)
    }
    /// 有効可否を明示して `&Signal<bool>` 直結トグルボタンを追加する。
    pub fn toggle_enabled(
        &mut self,
        icon: Option<ImageId>,
        label: Option<&str>,
        tip: Option<&str>,
        enabled: bool,
        active: &Signal<bool>,
    ) -> ControlResponse {
        let eff = enabled && !self.ui.disabled;
        let is_on = active.get();
        let (resp, fired) = self.draw_item_box(icon, label, tip, eff, is_on);
        if eff && fired {
            active.set(!is_on);
            self.action_triggered = true;
            self.ui.request_repaint();
        }
        resp
    }
    /// 項目間の区切りセパレータ罫線を挿入する。
    pub fn separator(&mut self) {
        let span = self.ui.scale_px(SEP_SPAN_LOGICAL).max(3) as u32;
        let inset = self.ui.scale_px(SEP_INSET_LOGICAL).max(1) as u32;
        let (r, horiz) = (self.alloc_item_rect(span), self.style.horiz);
        let color = self.ui.theme().border;
        self.ui.paint(|p| {
            let line = if horiz {
                let (x, y) = (
                    add_u32(r.x, r.width / 2),
                    add_u32(r.y, inset.min(r.height / 2)),
                );
                RectPx::new(x, y, 1, r.height.saturating_sub(inset.saturating_mul(2)))
            } else {
                let (x, y) = (
                    add_u32(r.x, inset.min(r.width / 2)),
                    add_u32(r.y, r.height / 2),
                );
                RectPx::new(x, y, r.width.saturating_sub(inset.saturating_mul(2)), 1)
            };
            p.fill_rect(line, color);
        });
    }

    fn alloc_item_rect(&mut self, main_px: u32) -> RectPx {
        if self.has_placed {
            self.cursor_px = add_u32(self.cursor_px, self.gap_px);
        }
        let rect = if self.style.horiz {
            RectPx::new(self.cursor_px, self.inner_rect.y, main_px, self.cross_px)
        } else {
            RectPx::new(self.inner_rect.x, self.cursor_px, self.cross_px, main_px)
        };
        self.cursor_px = add_u32(self.cursor_px, main_px);
        self.has_placed = true;
        rect
    }

    fn item_main_px(&self, icon: Option<ImageId>, label: Option<&str>) -> u32 {
        let px = self.ui.scale_px(BTN_PAD_X_LOGICAL).max(2) as u32;
        let py = self.ui.scale_px(BTN_PAD_Y_LOGICAL).max(1) as u32;
        let gap = self.ui.scale_px(ICON_LABEL_GAP_LOGICAL).max(1) as u32;
        let (st, cross) = (self.style, self.cross_px);
        let lh = (self.ui.font_cell_metrics(st.font, st.ppem).line_height_px as u32).max(1);
        let (tw, th) = label.map_or((0, 0), |t| self.ui.measure_text_px(st.font, st.ppem, t));
        match (icon.is_some(), label.is_some(), st.horiz) {
            (false, true, true) => tw.saturating_add(px * 2).max(cross),
            (false, true, false) => th.max(lh).saturating_add(py * 2),
            (true, true, true) => st.icon_px.saturating_add(gap + tw + px * 2),
            (true, true, false) => st.icon_px.saturating_add(gap + th.max(lh) + py * 2),
            _ => cross.max(st.icon_px),
        }
    }

    fn draw_item_box(
        &mut self,
        icon: Option<ImageId>,
        label: Option<&str>,
        tip: Option<&str>,
        eff: bool,
        is_on: bool,
    ) -> (ControlResponse, bool) {
        let seq = self.item_seq;
        self.item_seq = seq.saturating_add(1);
        self.item_count = self.item_count.saturating_add(1);
        let id = scoped_hash_id(fnv1a_64_extend(self.bar_id.0, &seq.to_le_bytes()));
        let rect = self.alloc_item_rect(self.item_main_px(icon, label));
        // 無効時も Sense::HOVER のみ残しツールチップ表示を維持しつつ操作を遮断する。
        let sense = if eff {
            Sense::HOVER | Sense::CLICK | Sense::KEY_FOCUS
        } else {
            Sense::HOVER
        };
        let st = self.style;
        let mut fired = false;
        let mut resp = self.ui.control_at_rect(id, rect, sense, true, |ctx, p| {
            draw_button_surface(ctx, p, rect, eff, is_on);
            let t = *ctx.theme();
            let fg = if eff { t.fg } else { t.fg_disabled };
            let tint = if eff {
                ColorBgra8::WHITE
            } else {
                DISABLED_ICON_TINT
            };
            draw_button_contents(ctx, p, rect, st, icon, label, fg, tint);
            if eff {
                let key = ctx.has_focus()
                    && (ctx.key_pressed_with_mods(KeyMod::NONE, KeyCode::Space)
                        || ctx.key_pressed_with_mods(KeyMod::NONE, KeyCode::Enter));
                fired = ctx.clicked() || key;
            }
        });
        resp.disabled = !eff;
        if let Some(t) = tip
            && !t.is_empty()
        {
            Tooltip::new(t)
                .delay(self.tooltip_delay)
                .font(st.font)
                .ppem(st.ppem)
                .show_for(self.ui, &resp);
        }
        (resp, fired)
    }
}

fn draw_button_surface<C: UiCmd>(
    ctx: &mut ControlCtx<'_, C>,
    p: &mut Painter<'_>,
    r: RectPx,
    eff: bool,
    is_on: bool,
) {
    let t = *ctx.theme();
    let bw = ctx
        .scale_px(t.border_width_logical as i32)
        .clamp(1, u16::MAX as i32) as u16;
    let rad = ctx
        .scale_px(t.corner_radius_logical as i32)
        .clamp(0, u16::MAX as i32) as u16;
    let (hov, act, foc) = (ctx.is_hovered(), ctx.is_active(), ctx.has_focus());
    if eff && (hov || act) {
        ctx.set_cursor(CursorIcon::Hand);
    }
    let bg = match (eff, is_on, act, hov) {
        (false, true, _, _) => t.surface_disabled,
        (true, true, true, _) => t.accent_pressed,
        (true, true, false, _) => t.selection_bg,
        (true, false, true, _) => t.surface_active,
        (true, false, false, true) => t.surface_hover,
        _ => ColorBgra8::TRANSPARENT,
    };
    let bd = match (eff, foc, is_on, act, hov) {
        (false, _, true, _, _) => BorderSpec::px(bw, t.border),
        (true, true, _, _, _) => BorderSpec::px(bw.max(2), t.focus_ring),
        (true, false, true, _, _) => BorderSpec::px(bw, t.accent),
        (true, false, false, true, _) => BorderSpec::px(bw, t.border_strong),
        (true, false, false, false, true) => BorderSpec::px(bw, t.border),
        _ => BorderSpec::NONE,
    };
    if rad > 0 {
        p.rounded_rect(r, rad, bg, bd);
    } else {
        p.fill_rect(r, bg);
        p.border_rect(r, bd.width_px as u32, bd.color);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_button_contents<C: UiCmd>(
    ctx: &ControlCtx<'_, C>,
    p: &mut Painter<'_>,
    r: RectPx,
    st: ItemStyle,
    icon: Option<ImageId>,
    label: Option<&str>,
    fg: ColorBgra8,
    tint: ColorBgra8,
) {
    let px = ctx.scale_px(BTN_PAD_X_LOGICAL).max(2) as u32;
    let py = ctx.scale_px(BTN_PAD_Y_LOGICAL).max(1) as u32;
    let gap = ctx.scale_px(ICON_LABEL_GAP_LOGICAL).max(1) as u32;
    let ipx = st.icon_px;
    if let Some(id) = icon {
        let (ix, iy) = match (label.is_some(), st.horiz) {
            (true, true) => (
                add_u32(r.x, px.min(r.width / 2)),
                center(r.y, r.height, ipx),
            ),
            (true, false) => (
                center(r.x, r.width, ipx),
                add_u32(r.y, py.min(r.height / 2)),
            ),
            _ => (center(r.x, r.width, ipx), center(r.y, r.height, ipx)),
        };
        p.image(RectPx::new(ix, iy, ipx, ipx), id, None, tint, false);
    }
    if let Some(s) = label {
        let (tr, align) = match (icon.is_some(), st.horiz) {
            (true, true) => {
                let off = px.saturating_add(ipx).saturating_add(gap);
                let w = r.width.saturating_sub(off.saturating_add(px));
                let x = add_u32(r.x, off.min(r.width));
                (RectPx::new(x, r.y, w, r.height), LabelAlignH::Left)
            }
            (true, false) => {
                let off = py.saturating_add(ipx).saturating_add(gap);
                let h = r.height.saturating_sub(off.saturating_add(py));
                let y = add_u32(r.y, off.min(r.height));
                (RectPx::new(r.x, y, r.width, h), LabelAlignH::Center)
            }
            _ => {
                let x = add_u32(r.x, px.min(r.width / 2));
                let w = r.width.saturating_sub(px.saturating_mul(2));
                (RectPx::new(x, r.y, w, r.height), LabelAlignH::Center)
            }
        };
        render_text_in_rect(ctx, p, tr, st.font, st.ppem, s, fg, align, false);
    }
}

fn add_u32(base: i32, delta: u32) -> i32 {
    base.saturating_add(delta.min(i32::MAX as u32) as i32)
}

fn center(origin: i32, span: u32, child: u32) -> i32 {
    let diff = (span as i64).saturating_sub(child as i64) / 2;
    (origin as i64)
        .saturating_add(diff)
        .clamp(i32::MIN as i64, i32::MAX as i64) as i32
}
