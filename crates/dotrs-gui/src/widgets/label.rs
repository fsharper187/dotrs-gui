//! 静的文字列およびリアクティブ文字列に対応したテキスト表示ラベルと共通組版補助。

use alloc::string::String;
use alloc::vec::Vec;

use dotrs_font::{GridLayoutConfig, LineSpan, TextGridLayout, WidthProfile, WrapMode};

use crate::color::{ColorBgra8, RectPx};
use crate::dl_types::DlGlyphInstance;
use crate::reactive::Signal;
use crate::resources::FontSlotId;
use crate::ui::context::{ControlCtx, Ui};
use crate::ui::layout::unscale_px_to_logical;
use crate::ui::painter::Painter;
use crate::ui::types::{ControlId, ControlResponse, IntoControlKey, Sense, SizeSpec, UiCmd};

const FNV1A_OFFSET_BASIS: u64 = 0xCBF2_9CE4_8422_2325;
const FNV1A_PRIME: u64 = 0x0100_0000_01B3;
const DERIVED_ID_TAG_BIT: u64 = 1u64 << 63;

/// 静的文字列および `&Signal<String>` をゼロコピーで扱うための文字列入力抽象。
pub trait LabelText {
    /// 保持している文字列スライスをクロージャへ一時借用して渡す。
    fn with_str<R, F: FnOnce(&str) -> R>(&self, f: F) -> R;

    /// リアクティブ文字列の場合は安定した識別子を返す。
    fn signal_key_id(&self) -> Option<u64> {
        None
    }
}

impl LabelText for &str {
    fn with_str<R, F: FnOnce(&str) -> R>(&self, f: F) -> R {
        f(self)
    }
}

impl LabelText for &String {
    fn with_str<R, F: FnOnce(&str) -> R>(&self, f: F) -> R {
        f(self.as_str())
    }
}

impl LabelText for String {
    fn with_str<R, F: FnOnce(&str) -> R>(&self, f: F) -> R {
        f(self.as_str())
    }
}

impl LabelText for &Signal<String> {
    fn with_str<R, F: FnOnce(&str) -> R>(&self, f: F) -> R {
        self.with(|s| f(s.as_str()))
    }

    fn signal_key_id(&self) -> Option<u64> {
        Some(self.id().raw())
    }
}

/// ラベル内の水平テキスト配置。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LabelAlignH {
    #[default]
    Left,
    Center,
    Right,
}

/// `Tier0Font` および登録済み `.dfnt` フォントに対応した標準テキスト表示コントロール。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Label<T> {
    text: T,
    font_slot: FontSlotId,
    ppem_px: u16,
    color: Option<ColorBgra8>,
    align_h: LabelAlignH,
    wrap: bool,
    size: Option<SizeSpec>,
}

impl<T> Label<T> {
    /// 既定スタイル（`Tier0Font`・左揃え・折り返しなし）でラベルを生成する。
    pub const fn new(text: T) -> Self {
        Self {
            text,
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
            color: None,
            align_h: LabelAlignH::Left,
            wrap: false,
            size: None,
        }
    }

    /// 描画に使用するフォントスロットを指定する。
    pub const fn font(mut self, font_slot: FontSlotId) -> Self {
        self.font_slot = font_slot;
        self
    }

    /// フォントサイズ（物理 ppem、`0` は既定ストライク）を指定する。
    pub const fn ppem(mut self, ppem_px: u16) -> Self {
        self.ppem_px = ppem_px;
        self
    }

    /// 文字色を上書きする。
    pub const fn color(mut self, color: ColorBgra8) -> Self {
        self.color = Some(color);
        self
    }

    /// 水平テキスト配置を指定する。
    pub const fn align_h(mut self, align: LabelAlignH) -> Self {
        self.align_h = align;
        self
    }

    /// 割り当て幅での禁則付き自動折り返しを有効／無効にする。
    pub const fn wrap(mut self, wrap: bool) -> Self {
        self.wrap = wrap;
        self
    }

    /// 要求サイズを明示指定する。
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = Some(size);
        self
    }

    /// ラベルをレイアウト・描画する。
    pub fn show<C: UiCmd>(self, ui: &mut Ui<C>) -> ControlResponse
    where
        T: LabelText,
    {
        let size = self.size.unwrap_or_else(|| {
            compute_label_size(ui, &self.text, self.font_slot, self.ppem_px, self.wrap)
        });
        let key = default_text_key(b"DG:LBL", &self.text);
        let text = self.text;
        let font_slot = self.font_slot;
        let ppem_px = self.ppem_px;
        let color_opt = self.color;
        let align_h = self.align_h;
        let wrap = self.wrap;

        ui.control_enabled(key, size, Sense::NONE, true, |ctx, painter| {
            let color = color_opt.unwrap_or(ctx.theme().fg);
            let rect = ctx.rect();
            text.with_str(|s| {
                render_text_in_rect(
                    ctx, painter, rect, font_slot, ppem_px, s, color, align_h, wrap,
                );
            });
        })
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 既定フォントでラベルを描画するショートハンド。
    pub fn label<T: LabelText>(&mut self, text: T) -> ControlResponse {
        Label::new(text).show(self)
    }

    /// フォントスロットとサイズを指定してラベルを描画するショートハンド。
    pub fn label_with_font<T: LabelText>(
        &mut self,
        text: T,
        font_slot: FontSlotId,
        ppem_px: u16,
    ) -> ControlResponse {
        Label::new(text).font(font_slot).ppem(ppem_px).show(self)
    }
}

/// 任意の生キーと安定性フラグをそのまま保持する内部変換ラッパー。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RawControlKey(pub(crate) u64, pub(crate) bool);

impl IntoControlKey for RawControlKey {
    fn into_control_key(self) -> (u64, bool) {
        (self.0, self.1)
    }
}

/// ドメインタグ付き 64-bit FNV-1a ハッシュを計算する。
pub(crate) fn fnv1a_64_tagged(tag: &[u8], data: &[u8]) -> u64 {
    let mut hash = FNV1A_OFFSET_BASIS;
    for &b in tag {
        hash ^= b as u64;
        hash = hash.wrapping_mul(FNV1A_PRIME);
    }
    hash ^= 0xFF;
    hash = hash.wrapping_mul(FNV1A_PRIME);
    for &b in data {
        hash ^= b as u64;
        hash = hash.wrapping_mul(FNV1A_PRIME);
    }
    hash
}

/// 既存値にバイト列を継続ハッシュする。
pub(crate) fn fnv1a_64_extend(mut hash: u64, data: &[u8]) -> u64 {
    hash ^= 0xFE;
    hash = hash.wrapping_mul(FNV1A_PRIME);
    for &b in data {
        hash ^= b as u64;
        hash = hash.wrapping_mul(FNV1A_PRIME);
    }
    hash
}

/// `SignalId` 空間と衝突しないよう上位ビットを立てた派生 `ControlId` を作る。
pub(crate) const fn scoped_hash_id(hash: u64) -> ControlId {
    ControlId(hash | DERIVED_ID_TAG_BIT)
}

/// ラベル文字列（またはリアクティブ ID）からスコープ付き既定キーを生成する。
pub(crate) fn default_text_key<T: LabelText>(tag: &[u8], text: &T) -> RawControlKey {
    if let Some(sig_id) = text.signal_key_id() {
        let h = fnv1a_64_extend(fnv1a_64_tagged(tag, b"S"), &sig_id.to_le_bytes());
        RawControlKey(h, false)
    } else {
        let h = text.with_str(|s| fnv1a_64_tagged(tag, s.as_bytes()));
        RawControlKey(h, false)
    }
}

fn compute_label_size<C: UiCmd, T: LabelText>(
    ui: &Ui<C>,
    text: &T,
    font_slot: FontSlotId,
    ppem_px: u16,
    wrap: bool,
) -> SizeSpec {
    let metrics = ui.font_cell_metrics(font_slot, ppem_px);
    let dpi = ui.dpi_scale_q8_8();
    let min_h_px = metrics.line_height_px.max(1) as u32;

    if wrap {
        let avail_w = ui.avail_rect().width;
        let half_w = (metrics.half_width_px as u32).max(1);
        let max_cols = (avail_w / half_w).max(1);
        let cfg = GridLayoutConfig::new(
            metrics.half_width_px.max(1),
            metrics.line_height_px.max(1),
            metrics.ascender_px,
        )
        .with_wrap(WrapMode::CellWithKinsoku, Some(max_cols))
        .with_width_profile(WidthProfile::MsGothicStrict);
        let mut grid = TextGridLayout::new();
        let h_px = text.with_str(|s| {
            if s.is_empty() {
                return min_h_px;
            }
            match ui.layout_text_grid(&mut grid, font_slot, s, &cfg) {
                Ok((_, summary)) => summary.content_height_px.max(min_h_px),
                Err(_) => ui.measure_text_px(font_slot, ppem_px, s).1.max(min_h_px),
            }
        });
        let h_logical = unscale_px_to_logical(h_px.min(i32::MAX as u32) as i32, dpi).max(1);
        return SizeSpec::fill_width(h_logical);
    }

    let (w_px, h_px) = text.with_str(|s| {
        let (tw, th) = ui.measure_text_px(font_slot, ppem_px, s);
        (tw, th.max(min_h_px))
    });
    let w_logical = unscale_px_to_logical(w_px.min(i32::MAX as u32) as i32, dpi).max(0);
    let h_logical = unscale_px_to_logical(h_px.min(i32::MAX as u32) as i32, dpi).max(1);
    SizeSpec::fixed(w_logical, h_logical)
}

/// 指定矩形内に `Tier0Font` / `.dfnt` 共通でテキストを組版・クリップ描画する。
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_text_in_rect<C: UiCmd>(
    ctx: &ControlCtx<'_, C>,
    painter: &mut Painter<'_>,
    rect: RectPx,
    font_slot: FontSlotId,
    ppem_px: u16,
    text: &str,
    color: ColorBgra8,
    align_h: LabelAlignH,
    wrap: bool,
) {
    if rect.is_empty() || text.is_empty() || color.is_transparent() {
        return;
    }
    let metrics = ctx.font_cell_metrics(font_slot, ppem_px);
    if metrics.half_width_px == 0 || metrics.line_height_px == 0 {
        return;
    }
    let (wrap_mode, max_columns) = if wrap {
        let cols = (rect.width / (metrics.half_width_px as u32).max(1)).max(1);
        (WrapMode::CellWithKinsoku, Some(cols))
    } else {
        (WrapMode::NoWrap, None)
    };
    let config = GridLayoutConfig::new(
        metrics.half_width_px,
        metrics.line_height_px,
        metrics.ascender_px,
    )
    .with_origin(rect.x, rect.y)
    .with_wrap(wrap_mode, max_columns)
    .with_width_profile(WidthProfile::MsGothicStrict)
    .with_emit_whitespace_glyphs(false);

    let mut grid = TextGridLayout::new();
    let Ok((resolved_slot, summary)) = ctx.layout_text_grid(&mut grid, font_slot, text, &config)
    else {
        return;
    };
    let glyphs = grid.glyphs();
    if glyphs.is_empty() {
        return;
    }

    let resolved_metrics = if resolved_slot == metrics.resolved_slot {
        metrics
    } else {
        ctx.font_cell_metrics(resolved_slot, ppem_px)
    };
    let dy = if !wrap && summary.total_rows <= 1 {
        ((rect.height as i64).saturating_sub(summary.content_height_px as i64)) / 2
    } else {
        0
    };
    let fg = color.to_bytes();
    let lines = grid.lines();
    let mut instances = Vec::with_capacity(glyphs.len());

    for g in glyphs {
        let dx = align_offset_x(
            align_h,
            rect.width,
            g.row,
            lines,
            summary.content_width_px,
            resolved_metrics.half_width_px,
        );
        let x_px = (g.x_px as i64)
            .saturating_add(dx)
            .clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        let baseline_y_px = (g.baseline_y_px as i64)
            .saturating_add(dy)
            .clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        instances.push(DlGlyphInstance {
            glyph_id: resolved_metrics.dl_glyph_id(g),
            x_px,
            baseline_y_px,
            fg_bgra8: fg,
        });
    }

    painter.with_clip(rect, |p| {
        p.glyph_run(
            resolved_slot,
            resolved_metrics.ppem_px,
            rect,
            &instances,
            false,
        );
    });
}

fn align_offset_x(
    align_h: LabelAlignH,
    rect_width: u32,
    row: u32,
    lines: &[LineSpan],
    fallback_width: u32,
    half_width_px: u16,
) -> i64 {
    if align_h == LabelAlignH::Left {
        return 0;
    }
    let line_w = lines
        .get(row as usize)
        .map(|span| span.used_columns.saturating_mul(half_width_px as u32))
        .unwrap_or(fallback_width);
    let diff = (rect_width as i64).saturating_sub(line_w as i64);
    match align_h {
        LabelAlignH::Left => 0,
        LabelAlignH::Center => diff / 2,
        LabelAlignH::Right => diff,
    }
}
