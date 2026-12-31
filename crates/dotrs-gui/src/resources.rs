use alloc::vec;
use alloc::vec::Vec;

use dotrs_font::DfntFont;

use crate::error::{GuiError, GuiErrorKind, GuiResult};

/// フォントスロット識別子（`0` は内蔵 `Tier0Font` 予約）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct FontSlotId(pub u16);

impl FontSlotId {
    /// 内蔵 `Tier0Font` 予約スロット。
    pub const TIER0: Self = Self(0);
}

/// 静的画像リソース識別子。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct ImageId(pub u32);

/// 動的ピクセルストリームスロット識別子。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct StreamSlotId(pub u32);

/// Premultiplied BGRA8 画像データ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageData {
    pub width: u32,
    pub height: u32,
    pub pixels_bgra8_premul: Vec<u8>,
    pub revision: u64,
}

#[derive(Clone, Debug)]
struct FontEntry {
    slot: FontSlotId,
    dfnt_bytes: Vec<u8>,
    revision: u64,
}

/// フォント・静的画像・動的 `StreamSlot` を管理するリソースストア。
#[derive(Clone, Debug, Default)]
pub struct ResourceStore {
    fonts: Vec<FontEntry>,
    images: Vec<(ImageId, ImageData)>,
    streams: Vec<(StreamSlotId, ImageData)>,
    next_image_id: u32,
    next_stream_id: u32,
    next_revision: u64,
}

impl ResourceStore {
    /// 空の `ResourceStore` を生成します。
    pub const fn new() -> Self {
        Self {
            fonts: Vec::new(),
            images: Vec::new(),
            streams: Vec::new(),
            next_image_id: 1,
            next_stream_id: 1,
            next_revision: 1,
        }
    }

    /// 検証済み `.dfnt` バイト列を指定スロットへ登録します（`slot == 0` は拒絶）。
    pub fn try_register_dfnt(&mut self, slot: FontSlotId, dfnt_bytes: Vec<u8>) -> GuiResult<()> {
        if slot == FontSlotId::TIER0 {
            return Err(GuiError::from_static(
                GuiErrorKind::InvalidResourceId,
                "FontSlotId(0) は内蔵 Tier0Font 予約スロットのため登録できません。",
            ));
        }
        // 登録時にフォーマット・チェックサム・圧縮展開可否を事前検証する
        let _loaded = DfntFont::try_load(&dfnt_bytes)?;
        let rev = self.bump_revision();
        for entry in &mut self.fonts {
            if entry.slot == slot {
                entry.dfnt_bytes = dfnt_bytes;
                entry.revision = rev;
                return Ok(());
            }
        }
        self.fonts.push(FontEntry {
            slot,
            dfnt_bytes,
            revision: rev,
        });
        Ok(())
    }

    /// 指定スロットに登録された `.dfnt` バイト列とリビジョンを返します。
    pub fn font_entry(&self, slot: FontSlotId) -> Option<(&[u8], u64)> {
        for entry in &self.fonts {
            if entry.slot == slot {
                return Some((entry.dfnt_bytes.as_slice(), entry.revision));
            }
        }
        None
    }

    /// 静的 Premultiplied BGRA8 画像を登録し、割り当てられた `ImageId` を返します。
    pub fn try_register_image_bgra8(
        &mut self,
        width: u32,
        height: u32,
        pixels_premul: Vec<u8>,
    ) -> GuiResult<ImageId> {
        let expected = checked_rgba_len(width, height)?;
        if pixels_premul.len() != expected {
            return Err(GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "画像ピクセルバッファ長が width * height * 4 と一致しません。",
            ));
        }
        let id = ImageId(self.next_image_id);
        self.next_image_id = self.next_image_id.checked_add(1).ok_or_else(|| {
            GuiError::from_static(
                GuiErrorKind::InvalidResourceId,
                "ImageId が上限を超過しました。",
            )
        })?;
        let rev = self.bump_revision();
        self.images.push((
            id,
            ImageData {
                width,
                height,
                pixels_bgra8_premul: pixels_premul,
                revision: rev,
            },
        ));
        Ok(id)
    }

    /// 静的画像データを取得します。
    pub fn image(&self, id: ImageId) -> Option<&ImageData> {
        for (stored_id, data) in &self.images {
            if *stored_id == id {
                return Some(data);
            }
        }
        None
    }

    /// 動的 `StreamSlot` を新規作成し、割り当てられた `StreamSlotId` を返します。
    pub fn try_create_stream_slot(&mut self, width: u32, height: u32) -> GuiResult<StreamSlotId> {
        let byte_len = checked_rgba_len(width, height)?;
        let id = StreamSlotId(self.next_stream_id);
        self.next_stream_id = self.next_stream_id.checked_add(1).ok_or_else(|| {
            GuiError::from_static(
                GuiErrorKind::InvalidResourceId,
                "StreamSlotId が上限を超過しました。",
            )
        })?;
        let rev = self.bump_revision();
        self.streams.push((
            id,
            ImageData {
                width,
                height,
                pixels_bgra8_premul: vec![0u8; byte_len],
                revision: rev,
            },
        ));
        Ok(id)
    }

    /// 動的 `StreamSlot` を全領域更新し、`revision` をインクリメントします。
    pub fn try_update_stream_full(
        &mut self,
        id: StreamSlotId,
        width: u32,
        height: u32,
        pixels_premul: &[u8],
    ) -> GuiResult<()> {
        let expected = checked_rgba_len(width, height)?;
        if pixels_premul.len() != expected {
            return Err(GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "StreamSlot 更新バッファ長が width * height * 4 と一致しません。",
            ));
        }
        let rev = self.bump_revision();
        let data = self.find_stream_mut(id)?;
        if data.width != width || data.height != height {
            data.width = width;
            data.height = height;
            data.pixels_bgra8_premul.resize(expected, 0);
        }
        data.pixels_bgra8_premul.copy_from_slice(pixels_premul);
        data.revision = rev;
        Ok(())
    }

    /// 動的 `StreamSlot` の指定矩形のみを部分更新し、`revision` をインクリメントします。
    #[allow(clippy::too_many_arguments)]
    pub fn try_update_stream_rect(
        &mut self,
        id: StreamSlotId,
        dst_x: u32,
        dst_y: u32,
        width: u32,
        height: u32,
        src_pixels_premul: &[u8],
        src_stride_bytes: u32,
    ) -> GuiResult<()> {
        if width == 0 || height == 0 {
            return Ok(());
        }
        let row_bytes = (width as usize).checked_mul(4).ok_or_else(|| {
            GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "StreamSlot 部分更新の行バイト数がオーバーフローしました。",
            )
        })?;
        let src_stride = src_stride_bytes as usize;
        if src_stride < row_bytes {
            return Err(GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "src_stride_bytes が width * 4 を下回っています。",
            ));
        }
        let required_src = (height as usize)
            .saturating_sub(1)
            .checked_mul(src_stride)
            .and_then(|v| v.checked_add(row_bytes))
            .ok_or_else(|| {
                GuiError::from_static(
                    GuiErrorKind::InvalidDimension,
                    "StreamSlot 部分更新の転送元サイズ計算がオーバーフローしました。",
                )
            })?;
        if src_pixels_premul.len() < required_src {
            return Err(GuiError::from_static(
                GuiErrorKind::TruncatedData,
                "StreamSlot 部分更新の転送元バッファが不足しています。",
            ));
        }

        let rev = self.bump_revision();
        let data = self.find_stream_mut(id)?;
        let end_x = dst_x.checked_add(width).ok_or_else(|| {
            GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "StreamSlot 部分更新の X 終端がオーバーフローしました。",
            )
        })?;
        let end_y = dst_y.checked_add(height).ok_or_else(|| {
            GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "StreamSlot 部分更新の Y 終端がオーバーフローしました。",
            )
        })?;
        if end_x > data.width || end_y > data.height {
            return Err(GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "StreamSlot 部分更新の矩形がスロット範囲を超過しています。",
            ));
        }
        let dst_stride = (data.width as usize).checked_mul(4).ok_or_else(|| {
            GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "StreamSlot ストライド計算がオーバーフローしました。",
            )
        })?;
        let dst_x_off = (dst_x as usize).checked_mul(4).ok_or_else(|| {
            GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "StreamSlot X オフセット計算がオーバーフローしました。",
            )
        })?;

        for row in 0..(height as usize) {
            let src_start = row.saturating_mul(src_stride);
            let src_end = src_start.saturating_add(row_bytes);
            let dst_start = ((dst_y as usize).saturating_add(row))
                .saturating_mul(dst_stride)
                .saturating_add(dst_x_off);
            let dst_end = dst_start.saturating_add(row_bytes);
            if let (Some(src_row), Some(dst_row)) = (
                src_pixels_premul.get(src_start..src_end),
                data.pixels_bgra8_premul.get_mut(dst_start..dst_end),
            ) {
                dst_row.copy_from_slice(src_row);
            } else {
                return Err(GuiError::from_static(
                    GuiErrorKind::TruncatedData,
                    "StreamSlot 行コピー中にバッファ境界外を検出しました。",
                ));
            }
        }
        data.revision = rev;
        Ok(())
    }

    /// 動的 `StreamSlot` データを取得します。
    pub fn stream(&self, id: StreamSlotId) -> Option<&ImageData> {
        for (stored_id, data) in &self.streams {
            if *stored_id == id {
                return Some(data);
            }
        }
        None
    }

    fn find_stream_mut(&mut self, id: StreamSlotId) -> GuiResult<&mut ImageData> {
        for (stored_id, data) in &mut self.streams {
            if *stored_id == id {
                return Ok(data);
            }
        }
        Err(GuiError::from_static(
            GuiErrorKind::InvalidResourceId,
            "指定された StreamSlotId が登録されていません。",
        ))
    }

    fn bump_revision(&mut self) -> u64 {
        let rev = self.next_revision;
        self.next_revision = self.next_revision.wrapping_add(1).max(1);
        rev
    }
}

fn checked_rgba_len(width: u32, height: u32) -> GuiResult<usize> {
    if width == 0 || height == 0 {
        return Err(GuiError::from_static(
            GuiErrorKind::InvalidDimension,
            "幅と高さは 1 以上である必要があります。",
        ));
    }
    (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| {
            GuiError::from_static(
                GuiErrorKind::InvalidDimension,
                "ピクセルバッファサイズ計算がオーバーフローしました。",
            )
        })
}
