use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::error::{GuiError, GuiErrorKind, GuiResult};

/// DisplayList v1 バイナリヘッダマジック（6 バイト）。
pub const DISPLAY_LIST_MAGIC: [u8; 6] = *b"DGUIDL";
/// DisplayList ABI バージョン。
pub const DISPLAY_LIST_ABI_VERSION: u8 = 1;
/// DisplayList 固定ヘッダ長（バイト）。
pub const DISPLAY_LIST_HEADER_SIZE: usize = 48;
/// ピクセル形式識別子：`Bgra8UnormPremul`。
pub const DL_PIXEL_FORMAT_BGRA8_UNORM_PREMUL: u16 = 1;

/// ヘッダフラグ：キーフレーム。
pub const DL_FLAG_KEYFRAME: u8 = 1 << 0;
/// ヘッダフラグ：ボディ領域が Zstandard 圧縮済み。
pub const DL_FLAG_BODY_ZSTD: u8 = 1 << 1;

const DL_KNOWN_FLAGS: u8 = DL_FLAG_KEYFRAME | DL_FLAG_BODY_ZSTD;

/// コマンドフラグ：完全不透明（オクルージョン候補）。
pub const CMD_FLAG_OPAQUE: u8 = 1 << 0;
/// コマンドフラグ：双一次フィルタ補間有効。
pub const CMD_FLAG_LINEAR_FILTER: u8 = 1 << 1;
/// コマンドフラグ：サブピクセル AA 有効。
pub const CMD_FLAG_SUBPIXEL_AA: u8 = 1 << 2;

/// DisplayList v1 全 8 オペコード。
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DlOpcode {
    FillRect = 0x01,
    BorderRect = 0x02,
    RoundedRect = 0x03,
    DrawLine = 0x04,
    FillTriangle = 0x05,
    DrawGlyphRun = 0x06,
    BlitImage = 0x07,
    BlitStream = 0x08,
}

impl DlOpcode {
    /// バイト値から `DlOpcode` へ変換します。
    pub const fn from_u8(value: u8) -> Option<Self> {
        match value {
            0x01 => Some(Self::FillRect),
            0x02 => Some(Self::BorderRect),
            0x03 => Some(Self::RoundedRect),
            0x04 => Some(Self::DrawLine),
            0x05 => Some(Self::FillTriangle),
            0x06 => Some(Self::DrawGlyphRun),
            0x07 => Some(Self::BlitImage),
            0x08 => Some(Self::BlitStream),
            _ => None,
        }
    }
}

/// 48 バイト自己検証封筒ヘッダ（Little-Endian）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayListHeader {
    pub abi_version: u8,
    pub flags: u8,
    pub target_width_px: u32,
    pub target_height_px: u32,
    pub dpi_scale_q8_8: u16,
    pub pixel_format: u16,
    pub clear_bgra8: [u8; 4],
    pub clip_count: u32,
    pub command_count: u32,
    pub payload_byte_len: u32,
    pub stored_body_byte_len: u32,
    pub body_xxhash64: u64,
}

impl DisplayListHeader {
    /// 48 バイトの Little-Endian バイト配列へ直列化します。
    pub fn to_le_bytes(&self) -> [u8; DISPLAY_LIST_HEADER_SIZE] {
        let mut out = [0u8; DISPLAY_LIST_HEADER_SIZE];
        copy_into(&mut out, 0, &DISPLAY_LIST_MAGIC);
        if let Some(slot) = out.get_mut(6) {
            *slot = self.abi_version;
        }
        if let Some(slot) = out.get_mut(7) {
            *slot = self.flags;
        }
        copy_into(&mut out, 8, &self.target_width_px.to_le_bytes());
        copy_into(&mut out, 12, &self.target_height_px.to_le_bytes());
        copy_into(&mut out, 16, &self.dpi_scale_q8_8.to_le_bytes());
        copy_into(&mut out, 18, &self.pixel_format.to_le_bytes());
        copy_into(&mut out, 20, &self.clear_bgra8);
        copy_into(&mut out, 24, &self.clip_count.to_le_bytes());
        copy_into(&mut out, 28, &self.command_count.to_le_bytes());
        copy_into(&mut out, 32, &self.payload_byte_len.to_le_bytes());
        copy_into(&mut out, 36, &self.stored_body_byte_len.to_le_bytes());
        copy_into(&mut out, 40, &self.body_xxhash64.to_le_bytes());
        out
    }

    /// バイトスライス先頭 48 バイトからヘッダを検証・復元します。
    pub fn try_from_le_bytes(bytes: &[u8]) -> GuiResult<Self> {
        let h = bytes
            .get(..DISPLAY_LIST_HEADER_SIZE)
            .ok_or_else(|| err_static(GuiErrorKind::TruncatedData, "DisplayList ヘッダ不足"))?;
        if read_bytes::<6>(h, 0)? != DISPLAY_LIST_MAGIC {
            return Err(err_static(GuiErrorKind::InvalidMagic, "マジック不一致"));
        }
        let abi_version = read_u8(h, 6)?;
        if abi_version != DISPLAY_LIST_ABI_VERSION {
            return Err(err_static(GuiErrorKind::UnsupportedVersion, "未対応 ABI"));
        }
        let flags = read_u8(h, 7)?;
        if (flags & !DL_KNOWN_FLAGS) != 0 {
            return Err(err_static(GuiErrorKind::InvalidHeader, "未知ヘッダフラグ"));
        }
        let dpi_scale_q8_8 = u16::from_le_bytes(read_bytes::<2>(h, 16)?);
        if dpi_scale_q8_8 == 0 {
            return Err(err_static(GuiErrorKind::InvalidHeader, "dpi が 0"));
        }
        let pixel_format = u16::from_le_bytes(read_bytes::<2>(h, 18)?);
        if pixel_format != DL_PIXEL_FORMAT_BGRA8_UNORM_PREMUL {
            return Err(err_static(
                GuiErrorKind::UnsupportedPixelFormat,
                "未対応形式",
            ));
        }
        let clip_count = read_u32_le(h, 24)?;
        if clip_count == 0 {
            return Err(err_static(GuiErrorKind::InvalidHeader, "clip_count が 0"));
        }
        let payload_byte_len = read_u32_le(h, 32)?;
        if (payload_byte_len & 15) != 0 {
            return Err(err_static(GuiErrorKind::InvalidAlignment, "非 16B 整列"));
        }
        Ok(Self {
            abi_version,
            flags,
            target_width_px: read_u32_le(h, 8)?,
            target_height_px: read_u32_le(h, 12)?,
            dpi_scale_q8_8,
            pixel_format,
            clear_bgra8: read_bytes::<4>(h, 20)?,
            clip_count,
            command_count: read_u32_le(h, 28)?,
            payload_byte_len,
            stored_body_byte_len: read_u32_le(h, 36)?,
            body_xxhash64: u64::from_le_bytes(read_bytes::<8>(h, 40)?),
        })
    }
}

/// 16 バイトクリップ矩形。
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct DlClipRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl DlClipRect {
    /// `RectPx` から構築します。
    pub const fn from_rect_px(rect: RectPx) -> Self {
        Self {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        }
    }

    /// `RectPx` へ変換します。
    pub const fn to_rect_px(&self) -> RectPx {
        RectPx::new(self.x, self.y, self.width, self.height)
    }

    /// 16 バイト Little-Endian 配列へ変換します。
    pub fn to_le_bytes(&self) -> [u8; 16] {
        pack_u32x4(self.x as u32, self.y as u32, self.width, self.height)
    }

    /// 16 バイトスライスから復元します。
    pub fn try_from_le_bytes(bytes: &[u8]) -> GuiResult<Self> {
        let [x, y, width, height] = read_u32x4(bytes)?;
        Ok(Self {
            x: x as i32,
            y: y as i32,
            width,
            height,
        })
    }
}

/// 16 バイト文字単位カラー付きグリフインスタンス。
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct DlGlyphInstance {
    pub glyph_id: u32,
    pub x_px: i32,
    pub baseline_y_px: i32,
    pub fg_bgra8: [u8; 4],
}

impl DlGlyphInstance {
    /// 16 バイト Little-Endian 配列へ変換します。
    pub fn to_le_bytes(&self) -> [u8; 16] {
        pack_u32x4(
            self.glyph_id,
            self.x_px as u32,
            self.baseline_y_px as u32,
            u32::from_le_bytes(self.fg_bgra8),
        )
    }

    /// 16 バイトスライスから復元します。
    pub fn try_from_le_bytes(bytes: &[u8]) -> GuiResult<Self> {
        let [glyph_id, x, by, fg] = read_u32x4(bytes)?;
        Ok(Self {
            glyph_id,
            x_px: x as i32,
            baseline_y_px: by as i32,
            fg_bgra8: fg.to_le_bytes(),
        })
    }
}

/// 16 バイト転送元サブ矩形（`BlitImage` / `BlitStream` 用）。
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct DlSrcRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl DlSrcRect {
    /// 16 バイト Little-Endian 配列へ変換します。
    pub fn to_le_bytes(&self) -> [u8; 16] {
        pack_u32x4(self.x, self.y, self.width, self.height)
    }

    /// 16 バイトスライスから復元します。
    pub fn try_from_le_bytes(bytes: &[u8]) -> GuiResult<Self> {
        let [x, y, width, height] = read_u32x4(bytes)?;
        Ok(Self {
            x,
            y,
            width,
            height,
        })
    }
}

/// デコード済み型安全コマンドビュー。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodedCommand {
    FillRect {
        flags: u8,
        clip_index: u16,
        fill: ColorBgra8,
        rect: RectPx,
    },
    BorderRect {
        flags: u8,
        clip_index: u16,
        color: ColorBgra8,
        rect: RectPx,
        thickness_px: u32,
    },
    RoundedRect {
        flags: u8,
        clip_index: u16,
        fill: ColorBgra8,
        rect: RectPx,
        border: ColorBgra8,
        radius_px: u16,
        border_width_px: u16,
    },
    DrawLine {
        flags: u8,
        clip_index: u16,
        color: ColorBgra8,
        p0: PointPx,
        p1: PointPx,
        thickness_px: u32,
    },
    FillTriangle {
        flags: u8,
        clip_index: u16,
        fill: ColorBgra8,
        p0: PointPx,
        p1: PointPx,
        p2: PointPx,
    },
    DrawGlyphRun {
        flags: u8,
        clip_index: u16,
        font_slot: u16,
        ppem_px: u16,
        bounds: RectPx,
        payload_offset: u32,
        glyph_count: u32,
    },
    BlitImage {
        flags: u8,
        clip_index: u16,
        tint: ColorBgra8,
        dst: RectPx,
        image_id: u32,
        src_rect_offset_or_0: u32,
    },
    BlitStream {
        flags: u8,
        clip_index: u16,
        tint: ColorBgra8,
        dst: RectPx,
        stream_slot_id: u32,
        src_rect_offset_or_0: u32,
    },
}

/// 32 バイト均一コマンドスロット。
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct DlCommand {
    pub words: [u32; 8],
}

impl DlCommand {
    /// 各ワードを指定して構築します。
    pub const fn from_words(words: [u32; 8]) -> Self {
        Self { words }
    }

    /// word0 から生オペコード値を取り出します。
    pub const fn opcode_raw(&self) -> u8 {
        let [w0, ..] = self.words;
        (w0 & 0xFF) as u8
    }

    /// word0 からコマンドフラグを取り出します。
    pub const fn flags(&self) -> u8 {
        let [w0, ..] = self.words;
        ((w0 >> 8) & 0xFF) as u8
    }

    /// word0 からクリップ矩形インデックスを取り出します。
    pub const fn clip_index(&self) -> u16 {
        let [w0, ..] = self.words;
        (w0 >> 16) as u16
    }

    /// `FillRect` コマンドを構築します。
    pub const fn fill_rect(flags: u8, clip: u16, r: RectPx, fill: ColorBgra8) -> Self {
        make_rect_cmd(DlOpcode::FillRect, flags, clip, fill.to_u32_le(), r, 0, 0)
    }

    /// `BorderRect` コマンドを構築します。
    pub const fn border_rect(f: u8, c: u16, r: RectPx, thickness_px: u32, col: ColorBgra8) -> Self {
        make_rect_cmd(
            DlOpcode::BorderRect,
            f,
            c,
            col.to_u32_le(),
            r,
            thickness_px,
            0,
        )
    }

    /// `RoundedRect` コマンドを構築します。
    pub const fn rounded_rect(
        f: u8,
        c: u16,
        r: RectPx,
        rad: u16,
        bw: u16,
        fill: ColorBgra8,
        border: ColorBgra8,
    ) -> Self {
        let w7 = (rad as u32) | ((bw as u32) << 16);
        make_rect_cmd(
            DlOpcode::RoundedRect,
            f,
            c,
            fill.to_u32_le(),
            r,
            border.to_u32_le(),
            w7,
        )
    }

    /// `DrawLine` コマンドを構築します。
    pub const fn draw_line(
        f: u8,
        c: u16,
        p0: PointPx,
        p1: PointPx,
        thick: u32,
        col: ColorBgra8,
    ) -> Self {
        let w0 = pack_w0(DlOpcode::DrawLine, f, c);
        Self {
            words: [
                w0,
                col.to_u32_le(),
                p0.x as u32,
                p0.y as u32,
                p1.x as u32,
                p1.y as u32,
                thick,
                0,
            ],
        }
    }

    /// `FillTriangle` コマンドを構築します。
    pub const fn fill_triangle(
        f: u8,
        c: u16,
        p0: PointPx,
        p1: PointPx,
        p2: PointPx,
        fill: ColorBgra8,
    ) -> Self {
        let w0 = pack_w0(DlOpcode::FillTriangle, f, c);
        Self {
            words: [
                w0,
                fill.to_u32_le(),
                p0.x as u32,
                p0.y as u32,
                p1.x as u32,
                p1.y as u32,
                p2.x as u32,
                p2.y as u32,
            ],
        }
    }

    /// `DrawGlyphRun` コマンドを構築します。
    pub const fn draw_glyph_run(
        f: u8,
        c: u16,
        font_slot: u16,
        ppem: u16,
        b: RectPx,
        off: u32,
        count: u32,
    ) -> Self {
        let w1 = (font_slot as u32) | ((ppem as u32) << 16);
        make_rect_cmd(DlOpcode::DrawGlyphRun, f, c, w1, b, off, count)
    }

    /// `BlitImage` コマンドを構築します。
    pub const fn blit_image(
        f: u8,
        c: u16,
        dst: RectPx,
        image_id: u32,
        src_off: u32,
        tint: ColorBgra8,
    ) -> Self {
        make_rect_cmd(
            DlOpcode::BlitImage,
            f,
            c,
            tint.to_u32_le(),
            dst,
            image_id,
            src_off,
        )
    }

    /// `BlitStream` コマンドを構築します。
    pub const fn blit_stream(
        f: u8,
        c: u16,
        dst: RectPx,
        stream_id: u32,
        src_off: u32,
        tint: ColorBgra8,
    ) -> Self {
        make_rect_cmd(
            DlOpcode::BlitStream,
            f,
            c,
            tint.to_u32_le(),
            dst,
            stream_id,
            src_off,
        )
    }

    /// 32 バイト Little-Endian 配列へ直列化します。
    pub fn to_le_bytes(&self) -> [u8; 32] {
        let mut out = [0u8; 32];
        for (i, w) in self.words.iter().enumerate() {
            copy_into(&mut out, i.saturating_mul(4), &w.to_le_bytes());
        }
        out
    }

    /// 32 バイトスライスから復元します。
    pub fn try_from_le_bytes(bytes: &[u8]) -> GuiResult<Self> {
        let s = bytes
            .get(..32)
            .ok_or_else(|| err_static(GuiErrorKind::TruncatedData, "DlCommand データ不足"))?;
        Ok(Self {
            words: [
                read_u32_le(s, 0)?,
                read_u32_le(s, 4)?,
                read_u32_le(s, 8)?,
                read_u32_le(s, 12)?,
                read_u32_le(s, 16)?,
                read_u32_le(s, 20)?,
                read_u32_le(s, 24)?,
                read_u32_le(s, 28)?,
            ],
        })
    }

    /// 型安全な `DecodedCommand` へデコードします。
    pub fn try_decode(&self) -> GuiResult<DecodedCommand> {
        let [w0, w1, w2, w3, w4, w5, w6, w7] = self.words;
        let opcode = DlOpcode::from_u8((w0 & 0xFF) as u8)
            .ok_or_else(|| err_static(GuiErrorKind::InvalidOpcode, "未定義のオペコード"))?;
        let flags = ((w0 >> 8) & 0xFF) as u8;
        let clip_index = (w0 >> 16) as u16;
        let rect = RectPx::new(w2 as i32, w3 as i32, w4, w5);
        match opcode {
            DlOpcode::FillRect => Ok(DecodedCommand::FillRect {
                flags,
                clip_index,
                fill: ColorBgra8::from_u32_le(w1),
                rect,
            }),
            DlOpcode::BorderRect => Ok(DecodedCommand::BorderRect {
                flags,
                clip_index,
                color: ColorBgra8::from_u32_le(w1),
                rect,
                thickness_px: w6,
            }),
            DlOpcode::RoundedRect => Ok(DecodedCommand::RoundedRect {
                flags,
                clip_index,
                fill: ColorBgra8::from_u32_le(w1),
                rect,
                border: ColorBgra8::from_u32_le(w6),
                radius_px: (w7 & 0xFFFF) as u16,
                border_width_px: (w7 >> 16) as u16,
            }),
            DlOpcode::DrawLine => Ok(DecodedCommand::DrawLine {
                flags,
                clip_index,
                color: ColorBgra8::from_u32_le(w1),
                p0: PointPx::new(w2 as i32, w3 as i32),
                p1: PointPx::new(w4 as i32, w5 as i32),
                thickness_px: w6,
            }),
            DlOpcode::FillTriangle => Ok(DecodedCommand::FillTriangle {
                flags,
                clip_index,
                fill: ColorBgra8::from_u32_le(w1),
                p0: PointPx::new(w2 as i32, w3 as i32),
                p1: PointPx::new(w4 as i32, w5 as i32),
                p2: PointPx::new(w6 as i32, w7 as i32),
            }),
            DlOpcode::DrawGlyphRun => Ok(DecodedCommand::DrawGlyphRun {
                flags,
                clip_index,
                font_slot: (w1 & 0xFFFF) as u16,
                ppem_px: (w1 >> 16) as u16,
                bounds: rect,
                payload_offset: w6,
                glyph_count: w7,
            }),
            DlOpcode::BlitImage => Ok(DecodedCommand::BlitImage {
                flags,
                clip_index,
                tint: ColorBgra8::from_u32_le(w1),
                dst: rect,
                image_id: w6,
                src_rect_offset_or_0: w7,
            }),
            DlOpcode::BlitStream => Ok(DecodedCommand::BlitStream {
                flags,
                clip_index,
                tint: ColorBgra8::from_u32_le(w1),
                dst: rect,
                stream_slot_id: w6,
                src_rect_offset_or_0: w7,
            }),
        }
    }

    /// クリップ適用前のコマンドバウンディングボックスを算出します。
    pub fn try_unclipped_bounds(&self) -> GuiResult<RectPx> {
        match self.try_decode()? {
            DecodedCommand::FillRect { rect, .. }
            | DecodedCommand::BorderRect { rect, .. }
            | DecodedCommand::RoundedRect { rect, .. }
            | DecodedCommand::DrawGlyphRun { bounds: rect, .. }
            | DecodedCommand::BlitImage { dst: rect, .. }
            | DecodedCommand::BlitStream { dst: rect, .. } => Ok(rect),
            DecodedCommand::DrawLine {
                p0,
                p1,
                thickness_px,
                ..
            } => {
                if thickness_px == 0 {
                    return Ok(RectPx::new(0, 0, 0, 0));
                }
                let pad = (thickness_px as i64) / 2 + 1;
                let x0 = (p0.x as i64).min(p1.x as i64).saturating_sub(pad);
                let y0 = (p0.y as i64).min(p1.y as i64).saturating_sub(pad);
                let x1 = (p0.x as i64).max(p1.x as i64).saturating_add(pad + 1);
                let y1 = (p0.y as i64).max(p1.y as i64).saturating_add(pad + 1);
                Ok(span_to_rect_clamped(x0, y0, x1, y1))
            }
            DecodedCommand::FillTriangle { p0, p1, p2, .. } => {
                let x0 = (p0.x as i64).min(p1.x as i64).min(p2.x as i64);
                let y0 = (p0.y as i64).min(p1.y as i64).min(p2.y as i64);
                let x1 = (p0.x as i64)
                    .max(p1.x as i64)
                    .max(p2.x as i64)
                    .saturating_add(1);
                let y1 = (p0.y as i64)
                    .max(p1.y as i64)
                    .max(p2.y as i64)
                    .saturating_add(1);
                Ok(span_to_rect_clamped(x0, y0, x1, y1))
            }
        }
    }
}

/// DisplayList デコード時の安全クォータ上限。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayListQuota {
    pub max_width_px: u32,
    pub max_height_px: u32,
    pub max_clips: u32,
    pub max_commands: u32,
    pub max_body_bytes: usize,
}

impl Default for DisplayListQuota {
    fn default() -> Self {
        Self::new()
    }
}

impl DisplayListQuota {
    /// 既定上限（16384×16384, clips 4096, commands 262144, body 32 MiB）を返します。
    pub const fn new() -> Self {
        Self {
            max_width_px: 16_384,
            max_height_px: 16_384,
            max_clips: 4_096,
            max_commands: 262_144,
            max_body_bytes: 33_554_432,
        }
    }
}

const fn pack_w0(opcode: DlOpcode, flags: u8, clip: u16) -> u32 {
    (opcode as u32) | ((flags as u32) << 8) | ((clip as u32) << 16)
}

const fn make_rect_cmd(
    op: DlOpcode,
    flags: u8,
    clip: u16,
    w1: u32,
    r: RectPx,
    w6: u32,
    w7: u32,
) -> DlCommand {
    DlCommand {
        words: [
            pack_w0(op, flags, clip),
            w1,
            r.x as u32,
            r.y as u32,
            r.width,
            r.height,
            w6,
            w7,
        ],
    }
}

const fn err_static(kind: GuiErrorKind, msg: &'static str) -> GuiError {
    GuiError::from_static(kind, msg)
}

fn span_to_rect_clamped(x0: i64, y0: i64, x1: i64, y1: i64) -> RectPx {
    let cx0 = x0.clamp(i32::MIN as i64, i32::MAX as i64);
    let cy0 = y0.clamp(i32::MIN as i64, i32::MAX as i64);
    let cx1 = x1.clamp(cx0, i32::MAX as i64 + 1);
    let cy1 = y1.clamp(cy0, i32::MAX as i64 + 1);
    let w = (cx1 - cx0).clamp(0, u32::MAX as i64) as u32;
    let h = (cy1 - cy0).clamp(0, u32::MAX as i64) as u32;
    RectPx::new(cx0 as i32, cy0 as i32, w, h)
}

fn copy_into(dst: &mut [u8], offset: usize, src: &[u8]) {
    if let Some(end) = offset.checked_add(src.len())
        && let Some(slot) = dst.get_mut(offset..end)
    {
        slot.copy_from_slice(src);
    }
}

fn pack_u32x4(a: u32, b: u32, c: u32, d: u32) -> [u8; 16] {
    let mut out = [0u8; 16];
    copy_into(&mut out, 0, &a.to_le_bytes());
    copy_into(&mut out, 4, &b.to_le_bytes());
    copy_into(&mut out, 8, &c.to_le_bytes());
    copy_into(&mut out, 12, &d.to_le_bytes());
    out
}

fn read_u32x4(bytes: &[u8]) -> GuiResult<[u32; 4]> {
    let s = bytes
        .get(..16)
        .ok_or_else(|| err_static(GuiErrorKind::TruncatedData, "16B 要素データ不足"))?;
    Ok([
        read_u32_le(s, 0)?,
        read_u32_le(s, 4)?,
        read_u32_le(s, 8)?,
        read_u32_le(s, 12)?,
    ])
}

fn read_u8(src: &[u8], offset: usize) -> GuiResult<u8> {
    src.get(offset)
        .copied()
        .ok_or_else(|| err_static(GuiErrorKind::TruncatedData, "バイト読み取り終端超過"))
}

fn read_u32_le(src: &[u8], offset: usize) -> GuiResult<u32> {
    Ok(u32::from_le_bytes(read_bytes::<4>(src, offset)?))
}

fn read_bytes<const N: usize>(src: &[u8], offset: usize) -> GuiResult<[u8; N]> {
    let end = offset
        .checked_add(N)
        .ok_or_else(|| err_static(GuiErrorKind::TruncatedData, "オフセット桁あふれ"))?;
    let slice = src
        .get(offset..end)
        .ok_or_else(|| err_static(GuiErrorKind::TruncatedData, "読み取り終端超過"))?;
    <[u8; N]>::try_from(slice)
        .map_err(|_| err_static(GuiErrorKind::TruncatedData, "固定長配列長が不正"))
}
