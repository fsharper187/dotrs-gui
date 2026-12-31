/// メモリ並び `[B, G, R, A]` の乗算済みアルファ（Premultiplied Alpha）カラー。
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct ColorBgra8 {
    pub b: u8,
    pub g: u8,
    pub r: u8,
    pub a: u8,
}

impl ColorBgra8 {
    /// 完全透明黒。
    pub const TRANSPARENT: Self = Self::from_premul(0, 0, 0, 0);
    /// 完全不透明黒。
    pub const BLACK: Self = Self::from_premul(0, 0, 0, 255);
    /// 完全不透明白。
    pub const WHITE: Self = Self::from_premul(255, 255, 255, 255);

    /// 乗算済みアルファ値 `(b, g, r, a)` から直接生成します。
    pub const fn from_premul(b: u8, g: u8, r: u8, a: u8) -> Self {
        Self { b, g, r, a }
    }

    /// 完全不透明色 `(r, g, b)` から生成します。
    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self { b, g, r, a: 255 }
    }

    /// Straight RGBA `(r, g, b, a)` を整数丸めで事前乗算して変換します。
    pub const fn from_rgba_straight(r: u8, g: u8, b: u8, a: u8) -> Self {
        let au = a as u32;
        Self {
            b: ((b as u32 * au + 127) / 255) as u8,
            g: ((g as u32 * au + 127) / 255) as u8,
            r: ((r as u32 * au + 127) / 255) as u8,
            a,
        }
    }

    /// `[B, G, R, A]` バイト配列へ変換します。
    pub const fn to_bytes(self) -> [u8; 4] {
        [self.b, self.g, self.r, self.a]
    }

    /// `[B, G, R, A]` バイト配列から構築します。
    pub const fn from_bytes(bytes: [u8; 4]) -> Self {
        let [b, g, r, a] = bytes;
        Self { b, g, r, a }
    }

    /// リトルエンディアン `u32` 表現へ変換します。
    pub const fn to_u32_le(self) -> u32 {
        u32::from_le_bytes(self.to_bytes())
    }

    /// リトルエンディアン `u32` 表現から構築します。
    pub const fn from_u32_le(word: u32) -> Self {
        Self::from_bytes(word.to_le_bytes())
    }

    /// 完全不透明（`a == 255`）かどうかを返します。
    pub const fn is_opaque(self) -> bool {
        self.a == 255
    }

    /// 完全透明（`a == 0`）かどうかを返します。
    pub const fn is_transparent(self) -> bool {
        self.a == 0
    }

    /// カバレッジ `0..=255` を全 4 成分へ整数丸め乗算します。
    pub const fn scale_coverage(self, cov: u8) -> Self {
        let c = cov as u32;
        Self {
            b: ((self.b as u32 * c + 127) / 255) as u8,
            g: ((self.g as u32 * c + 127) / 255) as u8,
            r: ((self.r as u32 * c + 127) / 255) as u8,
            a: ((self.a as u32 * c + 127) / 255) as u8,
        }
    }

    /// Premultiplied 同士の乗算モジュレートを行います。
    pub const fn modulate_premul(self, tint: Self) -> Self {
        Self {
            b: ((self.b as u32 * tint.b as u32 + 127) / 255) as u8,
            g: ((self.g as u32 * tint.g as u32 + 127) / 255) as u8,
            r: ((self.r as u32 * tint.r as u32 + 127) / 255) as u8,
            a: ((self.a as u32 * tint.a as u32 + 127) / 255) as u8,
        }
    }

    /// Premultiplied Over 合成（`src over dst`）を純整数で計算します。
    pub const fn blend_over_premul(src: Self, dst: Self) -> Self {
        if src.a == 255 {
            return src;
        }
        if src.a == 0 {
            return dst;
        }
        let inv_a = 255u32 - src.a as u32;
        let b = src.b as u32 + (dst.b as u32 * inv_a + 127) / 255;
        let g = src.g as u32 + (dst.g as u32 * inv_a + 127) / 255;
        let r = src.r as u32 + (dst.r as u32 * inv_a + 127) / 255;
        let a = src.a as u32 + (dst.a as u32 * inv_a + 127) / 255;
        Self {
            b: if b > 255 { 255 } else { b as u8 },
            g: if g > 255 { 255 } else { g as u8 },
            r: if r > 255 { 255 } else { r as u8 },
            a: if a > 255 { 255 } else { a as u8 },
        }
    }
}

/// 整数ピクセル座標。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct PointPx {
    pub x: i32,
    pub y: i32,
}

impl PointPx {
    /// 指定座標の `PointPx` を生成します。
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// 整数ピクセル矩形（左上原点・半開区間 `[x, x + width) × [y, y + height)`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct RectPx {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl RectPx {
    /// 指定位置と寸法の `RectPx` を生成します。
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// 面積が 0（幅または高さが 0）かどうかを返します。
    pub const fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// 桁あふれのない半開右端 X 座標（`i64`）を返します。
    pub fn right(&self) -> i64 {
        (self.x as i64).saturating_add(self.width as i64)
    }

    /// 桁あふれのない半開下端 Y 座標（`i64`）を返します。
    pub fn bottom(&self) -> i64 {
        (self.y as i64).saturating_add(self.height as i64)
    }

    /// 2 つの矩形の交差領域を返します（交差しなければ `None`）。
    pub fn intersect(&self, other: &Self) -> Option<Self> {
        if self.is_empty() || other.is_empty() {
            return None;
        }
        let x0 = (self.x as i64).max(other.x as i64);
        let y0 = (self.y as i64).max(other.y as i64);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        if x0 >= x1 || y0 >= y1 {
            return None;
        }
        let w = u32::try_from(x1 - x0).ok()?;
        let h = u32::try_from(y1 - y0).ok()?;
        let x = i32::try_from(x0).ok()?;
        let y = i32::try_from(y0).ok()?;
        Some(Self {
            x,
            y,
            width: w,
            height: h,
        })
    }

    /// `inner` が完全に `self` の内側へ収まるかを返します（`inner` が空なら `true`）。
    pub fn contains_rect(&self, inner: &Self) -> bool {
        if inner.is_empty() {
            return true;
        }
        if self.is_empty() {
            return false;
        }
        (self.x as i64) <= (inner.x as i64)
            && (self.y as i64) <= (inner.y as i64)
            && self.right() >= inner.right()
            && self.bottom() >= inner.bottom()
    }
}
