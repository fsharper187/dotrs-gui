//! 4 辺個別論理余白 `Insets`（`Padding` / `Margin` エイリアス）と純整数スナップ控除。

use crate::color::RectPx;
use crate::ui::layout::scale_logical_to_px;

/// 内側余白を表す論理ピクセル 4 辺指定です。
pub type Padding = Insets;
/// 外側余白を表す論理ピクセル 4 辺指定です。
pub type Margin = Insets;

/// 4 辺個別の論理ピクセル余白（左・上・右・下）です。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Insets {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Insets {
    /// 全辺 `0` の余白です。
    pub const ZERO: Self = Self {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };

    /// 4 辺共通の余白を構成します。
    pub const fn all(v: i32) -> Self {
        Self {
            left: v,
            top: v,
            right: v,
            bottom: v,
        }
    }

    /// 水平（左右）・垂直（上下）の余白を構成します。
    pub const fn xy(horizontal: i32, vertical: i32) -> Self {
        Self {
            left: horizontal,
            top: vertical,
            right: horizontal,
            bottom: vertical,
        }
    }

    /// 垂直（上下）・水平（左右）の余白を構成します。
    pub const fn vh(vertical: i32, horizontal: i32) -> Self {
        Self {
            left: horizontal,
            top: vertical,
            right: horizontal,
            bottom: vertical,
        }
    }

    /// 左・上・右・下を個別指定して構成します。
    pub const fn ltrb(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn only_left(v: i32) -> Self {
        Self::ltrb(v, 0, 0, 0)
    }

    pub const fn only_top(v: i32) -> Self {
        Self::ltrb(0, v, 0, 0)
    }

    pub const fn only_right(v: i32) -> Self {
        Self::ltrb(0, 0, v, 0)
    }

    pub const fn only_bottom(v: i32) -> Self {
        Self::ltrb(0, 0, 0, v)
    }

    pub const fn with_left(mut self, v: i32) -> Self {
        self.left = v;
        self
    }

    pub const fn with_top(mut self, v: i32) -> Self {
        self.top = v;
        self
    }

    pub const fn with_right(mut self, v: i32) -> Self {
        self.right = v;
        self
    }

    pub const fn with_bottom(mut self, v: i32) -> Self {
        self.bottom = v;
        self
    }

    /// 各辺を DPI Q8.8 スケールで物理ピクセル `(left, top, right, bottom)` へ個別整数変換します。
    pub const fn to_px(self, dpi_scale_q8_8: u16) -> (u32, u32, u32, u32) {
        let l = scale_logical_to_px(if self.left > 0 { self.left } else { 0 }, dpi_scale_q8_8);
        let t = scale_logical_to_px(if self.top > 0 { self.top } else { 0 }, dpi_scale_q8_8);
        let r = scale_logical_to_px(if self.right > 0 { self.right } else { 0 }, dpi_scale_q8_8);
        let b = scale_logical_to_px(
            if self.bottom > 0 { self.bottom } else { 0 },
            dpi_scale_q8_8,
        );
        (
            if l > 0 { l as u32 } else { 0 },
            if t > 0 { t as u32 } else { 0 },
            if r > 0 { r as u32 } else { 0 },
            if b > 0 { b as u32 } else { 0 },
        )
    }
}

impl From<i32> for Insets {
    fn from(value: i32) -> Self {
        Self::all(value)
    }
}

impl From<(i32, i32)> for Insets {
    fn from(pair: (i32, i32)) -> Self {
        Self::xy(pair.0, pair.1)
    }
}

impl From<(i32, i32, i32, i32)> for Insets {
    fn from(tuple: (i32, i32, i32, i32)) -> Self {
        Self::ltrb(tuple.0, tuple.1, tuple.2, tuple.3)
    }
}

/// 論理 4 辺余白を物理ピクセルへ整数変換し、対象矩形から安全に飽和控除します。
pub(crate) fn apply_insets_px(rect: RectPx, insets: Insets, dpi_scale_q8_8: u16) -> RectPx {
    let (l, t, r, b) = insets.to_px(dpi_scale_q8_8);
    let cl = l.min(rect.width);
    let cr = r.min(rect.width.saturating_sub(cl));
    let ct = t.min(rect.height);
    let cb = b.min(rect.height.saturating_sub(ct));
    RectPx::new(
        rect.x.saturating_add(cl.min(i32::MAX as u32) as i32),
        rect.y.saturating_add(ct.min(i32::MAX as u32) as i32),
        rect.width.saturating_sub(cl).saturating_sub(cr),
        rect.height.saturating_sub(ct).saturating_sub(cb),
    )
}
