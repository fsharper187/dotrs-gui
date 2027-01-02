//! 左側可変ストレッチ主ステータスパネルと右側セグメント群を純整数配置するステータスバー。

use alloc::string::String;
use alloc::vec::Vec;

use crate::color::RectPx;
use crate::resources::FontSlotId;
use crate::ui::context::Ui;
use crate::ui::types::{ControlResponse, IntoControlKey, Sense, SizeSpec, UiCmd};
use crate::widgets::label::{
    LabelAlignH, LabelText, RawControlKey, fnv1a_64_tagged, render_text_in_rect,
};

const DEFAULT_HEIGHT_LOGICAL: i32 = 22;
const SEG_PAD_X_LOGICAL: i32 = 8;
const FIXED_PAD_X_LOGICAL: i32 = 4;
const DIVIDER_INSET_Y_LOGICAL: i32 = 3;

/// ステータスバー右寄せセグメントの幅決定方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StatusSegmentWidth {
    #[default]
    AutoContent,
    FixedLogical(i32),
}

struct StatusSegment {
    width: StatusSegmentWidth,
    text: String,
}

/// ステータスバー右側セグメント群を登録するスコープ。
#[derive(Default)]
pub struct StatusBarScope {
    segments: Vec<StatusSegment>,
}

impl StatusBarScope {
    /// 内容文字列の計測幅＋左右パディングで右寄せセグメントを追加する。
    pub fn segment<L: LabelText>(&mut self, text: L) {
        self.segment_with_width(StatusSegmentWidth::AutoContent, text);
    }

    /// 論理ピクセル固定幅（DPI スナップ）で右寄せセグメントを追加する。
    pub fn segment_fixed<L: LabelText>(&mut self, width_logical_px: i32, text: L) {
        self.segment_with_width(StatusSegmentWidth::FixedLogical(width_logical_px), text);
    }

    /// `StatusSegmentWidth` を明示指定して右寄せセグメントを追加する。
    pub fn segment_with_width<L: LabelText>(&mut self, width: StatusSegmentWidth, text: L) {
        let copied = text.with_str(|s| String::from(s));
        self.segments.push(StatusSegment {
            width,
            text: copied,
        });
    }
}

/// `dock_bottom` に自然連携する純整数レイアウトのステータスバービルダー。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusBar<L> {
    key_hash: u64,
    key_stable: bool,
    main_text: L,
    height_logical: i32,
    size: Option<SizeSpec>,
    font_slot: FontSlotId,
    ppem_px: u16,
}

impl<L: LabelText> StatusBar<L> {
    /// キーと主ステータステキストを指定してステータスバーを生成する（既定高 22 論理 px）。
    pub fn new<K: IntoControlKey>(key: K, main_text: L) -> Self {
        let (key_hash, key_stable) = key.into_control_key();
        Self {
            key_hash,
            key_stable,
            main_text,
            height_logical: DEFAULT_HEIGHT_LOGICAL,
            size: None,
            font_slot: FontSlotId::TIER0,
            ppem_px: 0,
        }
    }

    /// バー高（論理 px）を指定する。
    pub const fn height(mut self, height_logical_px: i32) -> Self {
        self.height_logical = height_logical_px;
        self
    }

    /// 要求サイズを明示指定する。
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = Some(size);
        self
    }

    /// テキスト描画フォントスロットを指定する。
    pub const fn font(mut self, font_slot: FontSlotId) -> Self {
        self.font_slot = font_slot;
        self
    }

    /// テキストフォントサイズ（物理 ppem、`0` は既定ストライク）を指定する。
    pub const fn ppem(mut self, ppem_px: u16) -> Self {
        self.ppem_px = ppem_px;
        self
    }

    /// ステータスバーをレイアウト・クリップ描画する。
    pub fn show<C: UiCmd>(
        self,
        ui: &mut Ui<C>,
        build: impl FnOnce(&mut StatusBarScope),
    ) -> ControlResponse {
        let mut scope = StatusBarScope::default();
        build(&mut scope);

        let height_logical = self.height_logical.max(1);
        let h_px = ui.scale_px(height_logical).max(1) as u32;
        let avail = ui.avail_rect();
        let bar_size = self.size.unwrap_or_else(|| {
            if ui.layout.has_precomputed_cell() || (avail.height > 0 && avail.height < h_px) {
                SizeSpec::Fill
            } else {
                SizeSpec::fill_width(height_logical)
            }
        });

        let key = RawControlKey(self.key_hash, self.key_stable);
        let main_text = self.main_text;
        let font_slot = self.font_slot;
        let ppem_px = self.ppem_px;
        let segments = scope.segments;

        ui.control_enabled(key, bar_size, Sense::HOVER, true, |ctx, painter| {
            let bar_rect = ctx.rect();
            if bar_rect.is_empty() {
                return;
            }
            let theme = *ctx.theme();
            let bw = (ctx.scale_px(theme.border_width_logical as i32).max(1) as u32)
                .min(bar_rect.height);

            painter.fill_rect(bar_rect, theme.panel_bg);
            painter.fill_rect(
                RectPx::new(bar_rect.x, bar_rect.y, bar_rect.width, bw),
                theme.border,
            );

            let content_y = bar_rect.y.saturating_add(bw as i32);
            let content_h = bar_rect.height.saturating_sub(bw);
            if content_h == 0 {
                return;
            }

            let seg_pad_x = ctx.scale_px(SEG_PAD_X_LOGICAL).max(2) as u32;
            let fixed_pad_x = ctx.scale_px(FIXED_PAD_X_LOGICAL).max(1) as u32;
            let div_inset_y = ctx.scale_px(DIVIDER_INSET_Y_LOGICAL).max(0) as u32;
            let div_y = content_y.saturating_add(div_inset_y.min(content_h / 2) as i32);
            let div_h = content_h.saturating_sub(div_inset_y.saturating_mul(2));

            let bar_left = bar_rect.x as i64;
            let bar_right = bar_rect.right();
            let mut cursor_right = bar_right;

            // 右端から逆順に割り当てることで、宣言順そのままに右寄せ表示される。
            for seg in segments.iter().rev() {
                let req_w = match seg.width {
                    StatusSegmentWidth::AutoContent => {
                        let (tw, _) = ctx.measure_text_px(font_slot, ppem_px, &seg.text);
                        tw.saturating_add(seg_pad_x.saturating_mul(2)) as i64
                    }
                    StatusSegmentWidth::FixedLogical(w) => ctx.scale_px(w.max(0)).max(0) as i64,
                };
                let seg_left = cursor_right.saturating_sub(req_w).max(bar_left);
                let seg_w = cursor_right.saturating_sub(seg_left).max(0);
                if seg_w > 0 {
                    let seg_x = seg_left.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
                    let seg_rect = RectPx::new(
                        seg_x,
                        content_y,
                        seg_w.min(u32::MAX as i64) as u32,
                        content_h,
                    );
                    if div_h > 0 && seg_left > bar_left && seg_left < bar_right {
                        painter.fill_rect(RectPx::new(seg_x, div_y, 1, div_h), theme.border);
                    }
                    let (pad, align) = match seg.width {
                        StatusSegmentWidth::AutoContent => (seg_pad_x, LabelAlignH::Left),
                        StatusSegmentWidth::FixedLogical(_) => (fixed_pad_x, LabelAlignH::Center),
                    };
                    let seg_inner = inset_x(seg_rect, pad);
                    if !seg_inner.is_empty() && !seg.text.is_empty() {
                        painter.with_clip(seg_inner, |p| {
                            render_text_in_rect(
                                ctx,
                                p,
                                seg_inner,
                                font_slot,
                                ppem_px,
                                &seg.text,
                                theme.fg_muted,
                                align,
                                false,
                            );
                        });
                    }
                }
                cursor_right = seg_left;
            }

            let main_w = cursor_right
                .saturating_sub(bar_left)
                .max(0)
                .min(u32::MAX as i64) as u32;
            let main_rect = RectPx::new(bar_rect.x, content_y, main_w, content_h);
            let main_inner = inset_x(main_rect, seg_pad_x);
            if !main_inner.is_empty() {
                main_text.with_str(|s| {
                    if !s.is_empty() {
                        painter.with_clip(main_inner, |p| {
                            render_text_in_rect(
                                ctx,
                                p,
                                main_inner,
                                font_slot,
                                ppem_px,
                                s,
                                theme.fg,
                                LabelAlignH::Left,
                                false,
                            );
                        });
                    }
                });
            }
        })
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 既定キーと既定高（22 論理 px）でステータスバーを配置するショートハンド。
    pub fn status_bar<L: LabelText>(
        &mut self,
        main_text: L,
        build: impl FnOnce(&mut StatusBarScope),
    ) -> ControlResponse {
        let key = RawControlKey(fnv1a_64_tagged(b"DG:STB", b"default"), false);
        StatusBar::new(key, main_text).show(self, build)
    }
}

fn inset_x(rect: RectPx, pad_x: u32) -> RectPx {
    let dx = pad_x.min(rect.width / 2) as i32;
    RectPx::new(
        rect.x.saturating_add(dx),
        rect.y,
        rect.width.saturating_sub(pad_x.saturating_mul(2)),
        rect.height,
    )
}
