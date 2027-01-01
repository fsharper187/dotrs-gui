//! `&StreamSignal` に直結し、純整数スケーリングで `BlitStream` を発行する映像表示コントロール。

use crate::color::{ColorBgra8, RectPx};
use crate::dl_types::DlSrcRect;
use crate::reactive::StreamSignal;
use crate::ui::context::Ui;
use crate::ui::types::{ControlResponse, Sense, SizeSpec, UiCmd};

/// 映像ストリームの配置スケーリングモード。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StreamScaleMode {
    /// ピクセルアート・エミュレータ向け：収まる最大の整数倍率（1x, 2x, 3x...）で中央配置。
    /// 割り当て領域が 1x 未満のときのみ `AspectFit` へ安全縮小して枠外はみ出しを防ぐ。
    #[default]
    IntegerScale,
    /// 縦横比（`src_w : src_h`）を厳密維持した最大内接矩形で中央配置。
    AspectFit,
    /// 割り当て領域全体へ引き伸ばし表示。
    Stretch,
}

impl StreamScaleMode {
    /// 外側矩形とソース寸法から配置先物理矩形を `u64` 純整数演算で計算する。
    pub fn compute_dest_rect(self, outer: RectPx, src_w: u32, src_h: u32) -> Option<RectPx> {
        if src_w == 0 || src_h == 0 || outer.is_empty() {
            return None;
        }
        match self {
            Self::Stretch => Some(outer),
            Self::AspectFit => compute_aspect_fit(outer, src_w, src_h),
            Self::IntegerScale => {
                let scale = (outer.width / src_w).min(outer.height / src_h);
                if scale == 0 {
                    return compute_aspect_fit(outer, src_w, src_h);
                }
                let dst_w = src_w.saturating_mul(scale);
                let dst_h = src_h.saturating_mul(scale);
                let dst_x = outer
                    .x
                    .saturating_add((outer.width.saturating_sub(dst_w) / 2) as i32);
                let dst_y = outer
                    .y
                    .saturating_add((outer.height.saturating_sub(dst_h) / 2) as i32);
                Some(RectPx::new(dst_x, dst_y, dst_w, dst_h))
            }
        }
    }
}

fn compute_aspect_fit(outer: RectPx, src_w: u32, src_h: u32) -> Option<RectPx> {
    let avail_w = outer.width as u64;
    let avail_h = outer.height as u64;
    let sw = src_w as u64;
    let sh = src_h as u64;
    let (dst_w, dst_h) = if avail_w.saturating_mul(sh) <= avail_h.saturating_mul(sw) {
        (avail_w, (avail_w.saturating_mul(sh) / sw).max(1))
    } else {
        ((avail_h.saturating_mul(sw) / sh).max(1), avail_h)
    };
    let dst_w_u32 = dst_w.min(outer.width as u64) as u32;
    let dst_h_u32 = dst_h.min(outer.height as u64) as u32;
    let dst_x = outer
        .x
        .saturating_add((outer.width.saturating_sub(dst_w_u32) / 2) as i32);
    let dst_y = outer
        .y
        .saturating_add((outer.height.saturating_sub(dst_h_u32) / 2) as i32);
    Some(RectPx::new(dst_x, dst_y, dst_w_u32, dst_h_u32))
}

/// 動的 BGRA8 映像フレーム（エミュレータ・カメラ・描画キャンバス）を表示するコントロール。
#[derive(Clone, Debug)]
pub struct StreamView<'a> {
    stream: &'a StreamSignal,
    scale_mode: StreamScaleMode,
    linear_filter: bool,
    background: Option<ColorBgra8>,
    tint: ColorBgra8,
    src_rect: Option<RectPx>,
    sense: Sense,
    size: Option<SizeSpec>,
}

impl<'a> StreamView<'a> {
    /// 対象 `StreamSignal` を指定して映像ビューを生成する。
    pub const fn new(stream: &'a StreamSignal) -> Self {
        Self {
            stream,
            scale_mode: StreamScaleMode::IntegerScale,
            linear_filter: false,
            background: Some(ColorBgra8::BLACK),
            tint: ColorBgra8::WHITE,
            src_rect: None,
            sense: Sense::HOVER,
            size: None,
        }
    }

    /// スケーリングモードを指定する。
    pub const fn scale_mode(mut self, mode: StreamScaleMode) -> Self {
        self.scale_mode = mode;
        self
    }

    /// 双一次フィルタ補間の有効／無効を指定する（既定は `false`＝ニアレストネイバー）。
    pub const fn linear_filter(mut self, linear: bool) -> Self {
        self.linear_filter = linear;
        self
    }

    /// 余白背景色を指定する（`None` で背景塗りなし）。
    pub const fn background(mut self, color: Option<ColorBgra8>) -> Self {
        self.background = color;
        self
    }

    /// 乗算ティント色を指定する（既定は白＝乗算なし）。
    pub const fn tint(mut self, color: ColorBgra8) -> Self {
        self.tint = color;
        self
    }

    /// 転送元サブ矩形を指定する（`None` で全フレーム）。
    pub const fn src_rect(mut self, src_rect: Option<RectPx>) -> Self {
        self.src_rect = src_rect;
        self
    }

    /// 受け付ける入力感度フラグを指定する。
    pub const fn sense(mut self, sense: Sense) -> Self {
        self.sense = sense;
        self
    }

    /// 要求サイズを明示指定する。
    pub const fn size(mut self, size: SizeSpec) -> Self {
        self.size = Some(size);
        self
    }

    /// 映像ビューをレイアウト・描画する。
    pub fn show<C: UiCmd>(self, ui: &mut Ui<C>) -> ControlResponse {
        let stream = self.stream;
        let scale_mode = self.scale_mode;
        let linear_filter = self.linear_filter;
        let background = self.background;
        let tint = self.tint;
        let src_rect_opt = self.src_rect;
        let sense = self.sense;
        let size = self.size.unwrap_or(SizeSpec::Fill);

        ui.control_enabled(stream, size, sense, true, |ctx, painter| {
            let outer = ctx.rect();
            if outer.is_empty() {
                return;
            }
            if let Some(bg) = background {
                painter.fill_rect(outer, bg);
            }

            let (stream_w, stream_h) = stream.dimensions_px();
            if stream_w == 0 || stream_h == 0 {
                return;
            }

            let (eff_src_w, eff_src_h, dl_src) = match src_rect_opt {
                Some(sr) => {
                    if sr.is_empty() {
                        return;
                    }
                    let sx = sr.x.max(0) as u32;
                    let sy = sr.y.max(0) as u32;
                    if sx >= stream_w || sy >= stream_h {
                        return;
                    }
                    let sw = sr.width.min(stream_w.saturating_sub(sx));
                    let sh = sr.height.min(stream_h.saturating_sub(sy));
                    if sw == 0 || sh == 0 {
                        return;
                    }
                    (
                        sw,
                        sh,
                        Some(DlSrcRect {
                            x: sx,
                            y: sy,
                            width: sw,
                            height: sh,
                        }),
                    )
                }
                None => (stream_w, stream_h, None),
            };

            if let Some(dst_rect) = scale_mode.compute_dest_rect(outer, eff_src_w, eff_src_h) {
                painter.with_clip(outer, |p| {
                    p.stream_signal(dst_rect, stream, dl_src, tint, linear_filter);
                });
            }
        })
    }
}

impl<C: UiCmd> Ui<'_, C> {
    /// 既定設定の `StreamView` を配置するショートハンド。
    pub fn stream_view(&mut self, stream: &StreamSignal) -> ControlResponse {
        StreamView::new(stream).show(self)
    }
}
