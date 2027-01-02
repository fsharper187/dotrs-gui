//! `dotrs-image` / `dotrs-video` 直結の確定キャプチャフレーム型とストライド・色形式変換補助です。

use alloc::vec::Vec;

use crate::app::frame_tap::FrameCaptureInfo;
use crate::error::{GuiError, GuiErrorKind, GuiResult};

/// 確定キャプチャフレームの最大許容幅・高さ（ピクセル）。
const MAX_CAPTURE_DIMENSION_PX: u32 = 16_384;

/// キャプチャフレームの正規化ピクセル形式です。
#[repr(u16)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum CapturePixelFormat {
    /// 事前乗算済み BGRA8（1 ピクセル 4 バイト：`[B, G, R, A]`）。
    #[default]
    Bgra8UnormPremul = 1,
}

impl CapturePixelFormat {
    /// 1 ピクセルあたりのバイト数を返します。
    pub const fn bytes_per_pixel(self) -> u32 {
        match self {
            Self::Bgra8UnormPremul => 4,
        }
    }
}

/// キャプチャ要求のトリガ種別です。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum CaptureTriggerKind {
    /// 連続録画・配信向けの継続フレーム取得。
    #[default]
    Continuous,
    /// 単発スクリーンショット向けの 1 フレーム取得。
    OneShot,
}

/// GPU 2〜3 フレーム遅延回収後または CPU 描画直後に確定した 1 フレーム分のピクセルデータです。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedFrame {
    info: FrameCaptureInfo,
    stride_bytes: u32,
    pixel_format: CapturePixelFormat,
    trigger_kind: CaptureTriggerKind,
    data: Vec<u8>,
}

impl CapturedFrame {
    /// 寸法・ストライド・必要バイト長を検証し、ストライド付き BGRA8 スライスを複製して構築します。
    pub fn try_from_strided_bgra8(
        info: FrameCaptureInfo,
        stride_bytes: u32,
        trigger_kind: CaptureTriggerKind,
        src_bytes: &[u8],
    ) -> GuiResult<Self> {
        let required_len = validate_bgra8_layout(info.width_px, info.height_px, stride_bytes)?;
        let Some(slice) = src_bytes.get(..required_len) else {
            return Err(GuiError::from_static(
                GuiErrorKind::TruncatedData,
                "キャプチャ元バッファ長が不足しています。",
            ));
        };
        let mut data = Vec::with_capacity(required_len);
        data.extend_from_slice(slice);
        Ok(Self {
            info,
            stride_bytes,
            pixel_format: CapturePixelFormat::Bgra8UnormPremul,
            trigger_kind,
            data,
        })
    }

    /// 密充填（パディングなし）の所有済み BGRA8 バッファを再コピーなしで受け取って構築します。
    pub fn try_from_tight_bgra8(
        info: FrameCaptureInfo,
        trigger_kind: CaptureTriggerKind,
        tight_bytes: Vec<u8>,
    ) -> GuiResult<Self> {
        let stride_bytes = info.width_px.checked_mul(4).ok_or(GuiError::from_static(
            GuiErrorKind::InvalidDimension,
            "キャプチャ行バイト数がオーバーフローしました。",
        ))?;
        let required_len = validate_bgra8_layout(info.width_px, info.height_px, stride_bytes)?;
        if tight_bytes.len() != required_len {
            return Err(GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "密充填 BGRA8 バッファ長が寸法と一致しません。",
            ));
        }
        Ok(Self {
            info,
            stride_bytes,
            pixel_format: CapturePixelFormat::Bgra8UnormPremul,
            trigger_kind,
            data: tight_bytes,
        })
    }

    /// GPU リードバック等で所有済みのストライド付き BGRA8 バッファを再コピーなしで受け取って構築します。
    pub fn try_from_owned_strided_bgra8(
        info: FrameCaptureInfo,
        stride_bytes: u32,
        trigger_kind: CaptureTriggerKind,
        mut owned_bytes: Vec<u8>,
    ) -> GuiResult<Self> {
        let required_len = validate_bgra8_layout(info.width_px, info.height_px, stride_bytes)?;
        if owned_bytes.len() < required_len {
            return Err(GuiError::from_static(
                GuiErrorKind::TruncatedData,
                "所有済み BGRA8 バッファ長が不足しています。",
            ));
        }
        owned_bytes.truncate(required_len);
        Ok(Self {
            info,
            stride_bytes,
            pixel_format: CapturePixelFormat::Bgra8UnormPremul,
            trigger_kind,
            data: owned_bytes,
        })
    }

    /// 提示フレームメタデータ全体（`FrameCaptureInfo`）を返します。
    pub const fn info(&self) -> FrameCaptureInfo {
        self.info
    }

    /// 1 始まりの累計フレーム番号を返します。
    pub const fn frame_seq(&self) -> u64 {
        self.info.frame_seq
    }

    /// 厳密単調増加が保証された提示タイムスタンプ（マイクロ秒）を返します。
    pub const fn pts_micros(&self) -> u64 {
        self.info.pts_micros
    }

    /// フレーム幅（ピクセル）を返します。
    pub const fn width_px(&self) -> u32 {
        self.info.width_px
    }

    /// フレーム高さ（ピクセル）を返します。
    pub const fn height_px(&self) -> u32 {
        self.info.height_px
    }

    /// 1 行あたりの実バイト幅（GPU の 256B アライン余白を含む）を返します。
    pub const fn stride_bytes(&self) -> u32 {
        self.stride_bytes
    }

    /// ピクセル形式を返します。
    pub const fn pixel_format(&self) -> CapturePixelFormat {
        self.pixel_format
    }

    /// このフレームで更新された Dirty タイル数を返します。
    pub const fn dirty_tile_count(&self) -> u32 {
        self.info.dirty_tile_count
    }

    /// このフレームを生成させたトリガ種別を返します。
    pub const fn trigger_kind(&self) -> CaptureTriggerKind {
        self.trigger_kind
    }

    /// パディングを除いた 1 行あたりの有効ピクセルバイト幅を返します。
    pub const fn tight_row_bytes(&self) -> usize {
        (self.info.width_px as usize).saturating_mul(4)
    }

    /// `tight_row_bytes` の別名アクセサです。
    pub const fn row_byte_len(&self) -> usize {
        self.tight_row_bytes()
    }

    /// 行末パディングが存在せず密充填されているかを返します。
    pub const fn is_tightly_packed(&self) -> bool {
        (self.stride_bytes as usize) == self.tight_row_bytes()
    }

    /// ストライド付きの生ピクセルバッファを参照します。
    pub fn pixels(&self) -> &[u8] {
        self.data.as_slice()
    }

    /// ストライド付きの生ピクセルバッファをムーブして取り出します。
    pub fn into_pixels(self) -> Vec<u8> {
        self.data
    }

    /// 指定行 `y` の有効ピクセル領域（行パディング除外）をゼロコピー参照します。
    pub fn row_bytes(&self, y: u32) -> Option<&[u8]> {
        if y >= self.info.height_px {
            return None;
        }
        let start = (y as usize).checked_mul(self.stride_bytes as usize)?;
        let end = start.checked_add(self.tight_row_bytes())?;
        self.data.get(start..end)
    }

    /// 指定座標 `(x, y)` の Premultiplied BGRA8 画素値を返します。
    pub fn pixel_bgra8(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.info.width_px {
            return None;
        }
        let row = self.row_bytes(y)?;
        let off = (x as usize).checked_mul(4)?;
        let end = off.checked_add(4)?;
        let px = row.get(off..end)?;
        let [b, g, r, a] = px else {
            return None;
        };
        Some([*b, *g, *r, *a])
    }

    /// 行パディングを除去した密充填 BGRA8 バイト列を `out` へ上書き出力します。
    pub fn write_tight_bgra8(&self, out: &mut Vec<u8>) {
        out.clear();
        if self.is_tightly_packed() {
            out.extend_from_slice(self.data.as_slice());
            return;
        }
        let tight_row = self.tight_row_bytes();
        let total = tight_row.saturating_mul(self.info.height_px as usize);
        out.reserve(total);
        for y in 0..self.info.height_px {
            if let Some(row) = self.row_bytes(y) {
                out.extend_from_slice(row);
            }
        }
    }

    /// 行パディングを除去した密充填 BGRA8 バイト列を新規 `Vec<u8>` で返します。
    pub fn to_tight_bgra8(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write_tight_bgra8(&mut out);
        out
    }

    /// 任意サブ矩形をタイトな BGRA8 フレームとして切り出します（範囲外は `Err`）。
    pub fn try_crop_rect(
        &self,
        x_px: u32,
        y_px: u32,
        width_px: u32,
        height_px: u32,
    ) -> GuiResult<Self> {
        if width_px == 0 || height_px == 0 {
            return Err(GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "切り出し矩形の幅・高さは 1 以上が必要です。",
            ));
        }
        let end_x = x_px.checked_add(width_px).ok_or(GuiError::from_static(
            GuiErrorKind::InvalidDimension,
            "切り出し矩形の右端座標がオーバーフローしました。",
        ))?;
        let end_y = y_px.checked_add(height_px).ok_or(GuiError::from_static(
            GuiErrorKind::InvalidDimension,
            "切り出し矩形の下端座標がオーバーフローしました。",
        ))?;
        if end_x > self.info.width_px || end_y > self.info.height_px {
            return Err(GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "切り出し矩形が元フレームの範囲外です。",
            ));
        }
        let row_bytes_out = (width_px as usize)
            .checked_mul(4)
            .ok_or(GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "切り出し行バイト数がオーバーフローしました。",
            ))?;
        let total_out =
            row_bytes_out
                .checked_mul(height_px as usize)
                .ok_or(GuiError::from_static(
                    GuiErrorKind::InvalidDimension,
                    "切り出し全体バイト数がオーバーフローしました。",
                ))?;
        let byte_x = (x_px as usize).checked_mul(4).ok_or(GuiError::from_static(
            GuiErrorKind::InvalidDimension,
            "切り出し開始バイト位置がオーバーフローしました。",
        ))?;
        let byte_end = byte_x
            .checked_add(row_bytes_out)
            .ok_or(GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "切り出し終端バイト位置がオーバーフローしました。",
            ))?;
        let mut cropped = Vec::with_capacity(total_out);
        for dy in 0..height_px {
            let src_row = self
                .row_bytes(y_px.saturating_add(dy))
                .ok_or(GuiError::from_static(
                    GuiErrorKind::TruncatedData,
                    "切り出し元行データが不足しています。",
                ))?;
            let slice = src_row.get(byte_x..byte_end).ok_or(GuiError::from_static(
                GuiErrorKind::TruncatedData,
                "切り出し元行スライスが不足しています。",
            ))?;
            cropped.extend_from_slice(slice);
        }
        let info = FrameCaptureInfo {
            width_px,
            height_px,
            ..self.info
        };
        Self::try_from_tight_bgra8(info, self.trigger_kind, cropped)
    }

    /// 密充填時は再コピーゼロで内部バッファを返し、パディングあり時のみ詰めて返します。
    pub fn into_tight_bgra8(self) -> Vec<u8> {
        if self.is_tightly_packed() {
            self.data
        } else {
            self.to_tight_bgra8()
        }
    }

    /// Premultiplied BGRA8 を純整数逆乗算で Straight Alpha RGBA8 へ変換し `out` へ書き出します。
    pub fn write_unpremultiplied_rgba8(&self, out: &mut Vec<u8>) {
        out.clear();
        let tight_row = self.tight_row_bytes();
        let total = tight_row.saturating_mul(self.info.height_px as usize);
        out.reserve(total);
        for y in 0..self.info.height_px {
            let Some(row) = self.row_bytes(y) else {
                break;
            };
            for px in row.chunks_exact(4) {
                let [b, g, r, a] = px else {
                    continue;
                };
                let (b, g, r, a) = (*b, *g, *r, *a);
                if a == 0 {
                    out.extend_from_slice(&[0, 0, 0, 0]);
                } else if a == 255 {
                    out.extend_from_slice(&[r, g, b, 255]);
                } else {
                    let a_u = a as u32;
                    let half = a_u / 2;
                    let r_u = unpremul_u8(r, a_u, half);
                    let g_u = unpremul_u8(g, a_u, half);
                    let b_u = unpremul_u8(b, a_u, half);
                    out.extend_from_slice(&[r_u, g_u, b_u, a]);
                }
            }
        }
    }
}

/// 寸法・ストライド・必要バイト長を検証します（オーバーフローと異常寸法を遮断）。
fn validate_bgra8_layout(width_px: u32, height_px: u32, stride_bytes: u32) -> GuiResult<usize> {
    if width_px == 0
        || height_px == 0
        || width_px > MAX_CAPTURE_DIMENSION_PX
        || height_px > MAX_CAPTURE_DIMENSION_PX
    {
        return Err(GuiError::from_static(
            GuiErrorKind::InvalidDimension,
            "キャプチャ解像度が許容範囲（1..=16384）外です。",
        ));
    }
    let tight_row = (width_px as usize)
        .checked_mul(4)
        .ok_or(GuiError::from_static(
            GuiErrorKind::InvalidDimension,
            "キャプチャ行バイト数がオーバーフローしました。",
        ))?;
    let stride = stride_bytes as usize;
    if stride < tight_row {
        return Err(GuiError::from_static(
            GuiErrorKind::InvalidDimension,
            "キャプチャ行ストライドが有効幅を下回っています。",
        ));
    }
    stride
        .checked_mul(height_px as usize)
        .ok_or(GuiError::from_static(
            GuiErrorKind::InvalidDimension,
            "キャプチャ全体バイト数がオーバーフローしました。",
        ))
}

#[inline]
const fn unpremul_u8(channel: u8, alpha: u32, half_alpha: u32) -> u8 {
    if alpha == 0 {
        return 0;
    }
    let num = (channel as u32)
        .saturating_mul(255)
        .saturating_add(half_alpha);
    let val = num / alpha;
    if val > 255 { 255 } else { val as u8 }
}
