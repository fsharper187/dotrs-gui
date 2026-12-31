use alloc::vec;
use alloc::vec::Vec;

use dotrs::System::IO::Hashing::XxHash64;

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::dl_types::{
    CMD_FLAG_LINEAR_FILTER, CMD_FLAG_OPAQUE, CMD_FLAG_SUBPIXEL_AA, DISPLAY_LIST_ABI_VERSION,
    DISPLAY_LIST_HEADER_SIZE, DL_FLAG_BODY_ZSTD, DL_FLAG_KEYFRAME,
    DL_PIXEL_FORMAT_BGRA8_UNORM_PREMUL, DecodedCommand, DisplayListHeader, DisplayListQuota,
    DlClipRect, DlCommand, DlGlyphInstance, DlSrcRect,
};
use crate::error::{GuiError, GuiErrorKind, GuiResult};
use crate::resources::{FontSlotId, ImageId, StreamSlotId};

const fn err(kind: GuiErrorKind, msg: &'static str) -> GuiError {
    GuiError::from_static(kind, msg)
}

/// DisplayList v1 を構築・検証・直列化するビルダー。
#[derive(Clone, Debug)]
pub struct DisplayListBuilder {
    width_px: u32,
    height_px: u32,
    dpi_scale_q8_8: u16,
    clear_color: ColorBgra8,
    keyframe: bool,
    clips: Vec<DlClipRect>,
    commands: Vec<DlCommand>,
    payload: Vec<u8>,
}

impl DisplayListBuilder {
    /// 指定解像度・DPI・背景色でビルダーを初期化し、ルートクリップ（index 0）を自動登録します。
    pub fn new(
        width_px: u32,
        height_px: u32,
        dpi_scale_q8_8: u16,
        clear_color: ColorBgra8,
    ) -> Self {
        let root_clip = DlClipRect {
            x: 0,
            y: 0,
            width: width_px,
            height: height_px,
        };
        Self {
            width_px,
            height_px,
            dpi_scale_q8_8,
            clear_color,
            keyframe: true,
            clips: vec![root_clip],
            commands: Vec::new(),
            payload: Vec::new(),
        }
    }

    /// キーフレームフラグを設定します。
    pub fn set_keyframe(&mut self, keyframe: bool) -> &mut Self {
        self.keyframe = keyframe;
        self
    }

    /// クリップ矩形を追加し、割り当てられた `clip_index` を返します。
    pub fn try_push_clip(&mut self, rect: RectPx) -> GuiResult<u16> {
        let idx = u16::try_from(self.clips.len())
            .map_err(|_| err(GuiErrorKind::QuotaExceeded, "クリップ数が u16 上限超過"))?;
        self.clips.push(DlClipRect::from_rect_px(rect));
        Ok(idx)
    }

    /// 塗りつぶし矩形コマンドを追加します。
    pub fn try_fill_rect(
        &mut self,
        clip_index: u16,
        rect: RectPx,
        fill: ColorBgra8,
    ) -> GuiResult<()> {
        self.validate_clip_index(clip_index)?;
        let flags = if fill.is_opaque() { CMD_FLAG_OPAQUE } else { 0 };
        self.commands
            .push(DlCommand::fill_rect(flags, clip_index, rect, fill));
        Ok(())
    }

    /// 枠線矩形コマンドを追加します。
    pub fn try_border_rect(
        &mut self,
        clip_index: u16,
        rect: RectPx,
        thickness_px: u32,
        color: ColorBgra8,
    ) -> GuiResult<()> {
        self.validate_clip_index(clip_index)?;
        let flags = opaque_flag(color.is_opaque());
        self.commands.push(DlCommand::border_rect(
            flags,
            clip_index,
            rect,
            thickness_px,
            color,
        ));
        Ok(())
    }

    /// 角丸矩形コマンドを追加します。
    pub fn try_rounded_rect(
        &mut self,
        clip_index: u16,
        rect: RectPx,
        radius_px: u16,
        border_width_px: u16,
        fill: ColorBgra8,
        border: ColorBgra8,
    ) -> GuiResult<()> {
        self.validate_clip_index(clip_index)?;
        let flags = opaque_flag(fill.is_opaque() && (border_width_px == 0 || border.is_opaque()));
        self.commands.push(DlCommand::rounded_rect(
            flags,
            clip_index,
            rect,
            radius_px,
            border_width_px,
            fill,
            border,
        ));
        Ok(())
    }

    /// 線分コマンドを追加します。
    pub fn try_draw_line(
        &mut self,
        clip_index: u16,
        p0: PointPx,
        p1: PointPx,
        thickness_px: u32,
        color: ColorBgra8,
    ) -> GuiResult<()> {
        self.validate_clip_index(clip_index)?;
        let flags = opaque_flag(color.is_opaque());
        self.commands.push(DlCommand::draw_line(
            flags,
            clip_index,
            p0,
            p1,
            thickness_px,
            color,
        ));
        Ok(())
    }

    /// 塗りつぶし三角形コマンドを追加します。
    pub fn try_fill_triangle(
        &mut self,
        clip_index: u16,
        p0: PointPx,
        p1: PointPx,
        p2: PointPx,
        fill: ColorBgra8,
    ) -> GuiResult<()> {
        self.validate_clip_index(clip_index)?;
        let flags = opaque_flag(fill.is_opaque());
        self.commands.push(DlCommand::fill_triangle(
            flags, clip_index, p0, p1, p2, fill,
        ));
        Ok(())
    }

    /// グリフ列描画コマンドを追加します（`bounds: None` 時は安全側の包含矩形を自動算出）。
    pub fn try_draw_glyph_run(
        &mut self,
        clip_index: u16,
        font_slot: FontSlotId,
        ppem_px: u16,
        bounds: Option<RectPx>,
        glyphs: &[DlGlyphInstance],
        subpixel_aa: bool,
    ) -> GuiResult<()> {
        self.validate_clip_index(clip_index)?;
        let offset = u32::try_from(self.payload.len())
            .map_err(|_| err(GuiErrorKind::QuotaExceeded, "ペイロード長が u32 上限超過"))?;
        let glyph_count = u32::try_from(glyphs.len())
            .map_err(|_| err(GuiErrorKind::QuotaExceeded, "グリフ数が u32 上限超過"))?;
        let byte_add = glyphs
            .len()
            .checked_mul(16)
            .ok_or_else(|| err(GuiErrorKind::QuotaExceeded, "グリフサイズ桁あふれ"))?;
        let add_u32 = u32::try_from(byte_add)
            .map_err(|_| err(GuiErrorKind::QuotaExceeded, "グリフサイズ u32 超過"))?;
        if self.payload.len().checked_add(byte_add).is_none()
            || offset.checked_add(add_u32).is_none()
        {
            return Err(err(GuiErrorKind::QuotaExceeded, "ペイロード終端が上限超過"));
        }

        let computed = match bounds {
            Some(b) => b,
            None => compute_safe_glyph_bounds(glyphs, ppem_px),
        };
        for inst in glyphs {
            self.payload.extend_from_slice(&inst.to_le_bytes());
        }
        let flags = if subpixel_aa { CMD_FLAG_SUBPIXEL_AA } else { 0 };
        self.commands.push(DlCommand::draw_glyph_run(
            flags,
            clip_index,
            font_slot.0,
            ppem_px,
            computed,
            offset,
            glyph_count,
        ));
        Ok(())
    }

    /// 静的画像転送コマンドを追加します。
    pub fn try_blit_image(
        &mut self,
        clip_index: u16,
        dst: RectPx,
        image_id: ImageId,
        src_rect: Option<DlSrcRect>,
        tint: ColorBgra8,
        linear_filter: bool,
    ) -> GuiResult<()> {
        self.validate_clip_index(clip_index)?;
        let src_off = self.push_optional_src_rect(src_rect)?;
        let flags = if linear_filter {
            CMD_FLAG_LINEAR_FILTER
        } else {
            0
        };
        self.commands.push(DlCommand::blit_image(
            flags, clip_index, dst, image_id.0, src_off, tint,
        ));
        Ok(())
    }

    /// 動的 `StreamSlot` 転送コマンドを追加します。
    pub fn try_blit_stream(
        &mut self,
        clip_index: u16,
        dst: RectPx,
        stream_id: StreamSlotId,
        src_rect: Option<DlSrcRect>,
        tint: ColorBgra8,
        linear_filter: bool,
    ) -> GuiResult<()> {
        self.validate_clip_index(clip_index)?;
        let src_off = self.push_optional_src_rect(src_rect)?;
        let flags = if linear_filter {
            CMD_FLAG_LINEAR_FILTER
        } else {
            0
        };
        self.commands.push(DlCommand::blit_stream(
            flags,
            clip_index,
            dst,
            stream_id.0,
            src_off,
            tint,
        ));
        Ok(())
    }

    /// 未圧縮（Raw）DisplayList v1 バイナリへ直列化します。
    pub fn try_finish_raw(&self) -> GuiResult<Vec<u8>> {
        let raw_body = self.encode_raw_body()?;
        let stored_len = u32::try_from(raw_body.len())
            .map_err(|_| err(GuiErrorKind::QuotaExceeded, "ボディ長が u32 上限超過"))?;
        let hash = XxHash64::hash_to_u64(&raw_body);
        let flags = if self.keyframe { DL_FLAG_KEYFRAME } else { 0 };
        let header = self.make_header(flags, stored_len, hash)?;
        let mut out = Vec::with_capacity(DISPLAY_LIST_HEADER_SIZE.saturating_add(raw_body.len()));
        out.extend_from_slice(&header.to_le_bytes());
        out.extend_from_slice(&raw_body);
        Ok(out)
    }

    /// Zstandard 圧縮 DisplayList v1 バイナリへ直列化します。
    pub fn try_finish_zstd(&self) -> GuiResult<Vec<u8>> {
        #[cfg(feature = "compression")]
        {
            use dotrs::System::IO::Compression::{CompressionLevel, zstd_compress};

            let raw_body = self.encode_raw_body()?;
            let comp = zstd_compress(&raw_body, CompressionLevel::Fastest)
                .map_err(|_| err(GuiErrorKind::CompressionFailed, "Zstandard 圧縮に失敗"))?;
            let stored_len = u32::try_from(comp.len())
                .map_err(|_| err(GuiErrorKind::QuotaExceeded, "圧縮後ボディ長 u32 超過"))?;
            let hash = XxHash64::hash_to_u64(&comp);
            let flags = DL_FLAG_BODY_ZSTD | if self.keyframe { DL_FLAG_KEYFRAME } else { 0 };
            let header = self.make_header(flags, stored_len, hash)?;
            let mut out = Vec::with_capacity(DISPLAY_LIST_HEADER_SIZE.saturating_add(comp.len()));
            out.extend_from_slice(&header.to_le_bytes());
            out.extend_from_slice(&comp);
            Ok(out)
        }
        #[cfg(not(feature = "compression"))]
        {
            Err(err(
                GuiErrorKind::CompressionUnsupported,
                "compression Feature が無効です",
            ))
        }
    }

    /// バイナリ直列化を経由せず、検証済みの `DisplayList` を構築します。
    pub fn try_build(&self) -> GuiResult<DisplayList> {
        let raw_len = self.compute_raw_body_len()?;
        let stored_len = u32::try_from(raw_len)
            .map_err(|_| err(GuiErrorKind::QuotaExceeded, "ボディ長が u32 上限超過"))?;
        let flags = if self.keyframe { DL_FLAG_KEYFRAME } else { 0 };
        let header = self.make_header(flags, stored_len, 0)?;
        let quota = DisplayListQuota::new();
        validate_header_dimensions_and_counts(&header, &quota)?;
        validate_commands(&self.commands, header.clip_count, self.payload.len())?;
        let payload_glyphs = decode_payload_glyphs(&self.payload)?;
        Ok(DisplayList {
            header,
            clips: self.clips.clone(),
            commands: self.commands.clone(),
            payload: self.payload.clone(),
            payload_glyphs,
        })
    }

    fn validate_clip_index(&self, clip_index: u16) -> GuiResult<()> {
        if (clip_index as usize) >= self.clips.len() {
            return Err(err(GuiErrorKind::InvalidClipIndex, "clip_index が範囲外"));
        }
        Ok(())
    }

    fn push_optional_src_rect(&mut self, src_rect: Option<DlSrcRect>) -> GuiResult<u32> {
        let Some(sr) = src_rect else {
            return Ok(0);
        };
        // word7 == 0 は「ソース全体」予約値のため、空ペイロード時は 16B ゼロ予約を入れる
        if self.payload.is_empty() {
            self.payload.extend_from_slice(&[0u8; 16]);
        }
        let offset = u32::try_from(self.payload.len())
            .map_err(|_| err(GuiErrorKind::QuotaExceeded, "ペイロード長が u32 上限超過"))?;
        if offset.checked_add(16).is_none() {
            return Err(err(
                GuiErrorKind::QuotaExceeded,
                "ペイロード終端が u32 上限超過",
            ));
        }
        self.payload.extend_from_slice(&sr.to_le_bytes());
        Ok(offset)
    }

    fn compute_raw_body_len(&self) -> GuiResult<usize> {
        checked_body_len(self.clips.len(), self.commands.len(), self.payload.len())
    }

    fn encode_raw_body(&self) -> GuiResult<Vec<u8>> {
        if (self.payload.len() & 15) != 0 {
            return Err(err(GuiErrorKind::InvalidAlignment, "ペイロード非 16B 整列"));
        }
        let mut body = Vec::with_capacity(self.compute_raw_body_len()?);
        for clip in &self.clips {
            body.extend_from_slice(&clip.to_le_bytes());
        }
        for cmd in &self.commands {
            body.extend_from_slice(&cmd.to_le_bytes());
        }
        body.extend_from_slice(&self.payload);
        Ok(body)
    }

    fn make_header(
        &self,
        flags: u8,
        stored_body_byte_len: u32,
        body_xxhash64: u64,
    ) -> GuiResult<DisplayListHeader> {
        if self.width_px == 0 || self.height_px == 0 {
            return Err(err(GuiErrorKind::InvalidDimension, "幅・高さは 1 以上必須"));
        }
        if self.dpi_scale_q8_8 == 0 {
            return Err(err(GuiErrorKind::InvalidHeader, "dpi_scale_q8_8 が 0"));
        }
        let clip_count = u32::try_from(self.clips.len())
            .map_err(|_| err(GuiErrorKind::QuotaExceeded, "クリップ数 u32 超過"))?;
        let command_count = u32::try_from(self.commands.len())
            .map_err(|_| err(GuiErrorKind::QuotaExceeded, "コマンド数 u32 超過"))?;
        let payload_byte_len = u32::try_from(self.payload.len())
            .map_err(|_| err(GuiErrorKind::QuotaExceeded, "ペイロード長 u32 超過"))?;
        Ok(DisplayListHeader {
            abi_version: DISPLAY_LIST_ABI_VERSION,
            flags,
            target_width_px: self.width_px,
            target_height_px: self.height_px,
            dpi_scale_q8_8: self.dpi_scale_q8_8,
            pixel_format: DL_PIXEL_FORMAT_BGRA8_UNORM_PREMUL,
            clear_bgra8: self.clear_color.to_bytes(),
            clip_count,
            command_count,
            payload_byte_len,
            stored_body_byte_len,
            body_xxhash64,
        })
    }
}

/// 検証済みの DisplayList v1。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayList {
    header: DisplayListHeader,
    clips: Vec<DlClipRect>,
    commands: Vec<DlCommand>,
    payload: Vec<u8>,
    payload_glyphs: Vec<DlGlyphInstance>,
}

impl DisplayList {
    /// バイト列とクォータ上限から DisplayList v1 を完全検証付きでデコードします。
    pub fn try_decode(bytes: &[u8], quota: &DisplayListQuota) -> GuiResult<Self> {
        let header = DisplayListHeader::try_from_le_bytes(bytes)?;
        validate_header_dimensions_and_counts(&header, quota)?;

        let clips_bytes = (header.clip_count as usize)
            .checked_mul(16)
            .ok_or_else(|| err(GuiErrorKind::QuotaExceeded, "クリップ長桁あふれ"))?;
        let cmds_bytes = (header.command_count as usize)
            .checked_mul(32)
            .ok_or_else(|| err(GuiErrorKind::QuotaExceeded, "コマンド長桁あふれ"))?;
        let expected_raw_len = checked_body_len(
            header.clip_count as usize,
            header.command_count as usize,
            header.payload_byte_len as usize,
        )?;
        if expected_raw_len > quota.max_body_bytes {
            return Err(err(GuiErrorKind::QuotaExceeded, "ボディ長クォータ超過"));
        }

        let stored_len = header.stored_body_byte_len as usize;
        let expected_total = DISPLAY_LIST_HEADER_SIZE
            .checked_add(stored_len)
            .ok_or_else(|| err(GuiErrorKind::TruncatedData, "総バイト長桁あふれ"))?;
        if bytes.len() != expected_total {
            return Err(err(GuiErrorKind::TruncatedData, "入力長と申告長が不一致"));
        }
        let stored_body = bytes
            .get(DISPLAY_LIST_HEADER_SIZE..expected_total)
            .ok_or_else(|| err(GuiErrorKind::TruncatedData, "ボディ領域不足"))?;
        if XxHash64::hash_to_u64(stored_body) != header.body_xxhash64 {
            return Err(err(
                GuiErrorKind::ChecksumMismatch,
                "XxHash64 チェックサム不一致",
            ));
        }

        let owned_raw: Vec<u8>;
        let raw_body: &[u8] = if (header.flags & DL_FLAG_BODY_ZSTD) != 0 {
            owned_raw = decompress_body_zstd(stored_body, expected_raw_len, quota.max_body_bytes)?;
            &owned_raw
        } else {
            if stored_len != expected_raw_len {
                return Err(err(
                    GuiErrorKind::InvalidHeader,
                    "Raw ボディ長が実長と不一致",
                ));
            }
            stored_body
        };

        let cmds_end = clips_bytes
            .checked_add(cmds_bytes)
            .ok_or_else(|| err(GuiErrorKind::TruncatedData, "コマンド終端桁あふれ"))?;
        let clips_slice = raw_body
            .get(..clips_bytes)
            .ok_or_else(|| err(GuiErrorKind::TruncatedData, "クリップ領域不足"))?;
        let cmds_slice = raw_body
            .get(clips_bytes..cmds_end)
            .ok_or_else(|| err(GuiErrorKind::TruncatedData, "コマンド領域不足"))?;
        let payload_slice = raw_body
            .get(cmds_end..expected_raw_len)
            .ok_or_else(|| err(GuiErrorKind::TruncatedData, "ペイロード領域不足"))?;

        let mut clips = Vec::with_capacity(header.clip_count as usize);
        for chunk in clips_slice.chunks_exact(16) {
            clips.push(DlClipRect::try_from_le_bytes(chunk)?);
        }
        let mut commands = Vec::with_capacity(header.command_count as usize);
        for chunk in cmds_slice.chunks_exact(32) {
            commands.push(DlCommand::try_from_le_bytes(chunk)?);
        }
        validate_commands(&commands, header.clip_count, payload_slice.len())?;

        let payload = payload_slice.to_vec();
        let payload_glyphs = decode_payload_glyphs(&payload)?;
        Ok(Self {
            header,
            clips,
            commands,
            payload,
            payload_glyphs,
        })
    }

    /// 48 バイト封筒ヘッダ参照を返します。
    pub const fn header(&self) -> &DisplayListHeader {
        &self.header
    }

    /// クリップ矩形一覧を返します。
    pub fn clips(&self) -> &[DlClipRect] {
        &self.clips
    }

    /// コマンド一覧を返します。
    pub fn commands(&self) -> &[DlCommand] {
        &self.commands
    }

    /// 16 バイト整列済み生ペイロードを返します。
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    /// `DrawGlyphRun` のグリフ列をゼロコピー参照で返します。
    pub fn try_glyph_run_slice(&self, offset: u32, count: u32) -> GuiResult<&[DlGlyphInstance]> {
        if (offset & 15) != 0 {
            return Err(err(GuiErrorKind::InvalidAlignment, "グリフ列非 16B 整列"));
        }
        let start = (offset / 16) as usize;
        let end = start
            .checked_add(count as usize)
            .ok_or_else(|| err(GuiErrorKind::PayloadOutOfBounds, "グリフ範囲桁あふれ"))?;
        self.payload_glyphs
            .get(start..end)
            .ok_or_else(|| err(GuiErrorKind::PayloadOutOfBounds, "グリフ範囲外"))
    }

    /// `BlitImage` / `BlitStream` の転送元サブ矩形を読み出します（`0` は `Ok(None)`）。
    pub fn try_src_rect(&self, offset_or_zero: u32) -> GuiResult<Option<DlSrcRect>> {
        if offset_or_zero == 0 {
            return Ok(None);
        }
        if (offset_or_zero & 15) != 0 {
            return Err(err(GuiErrorKind::InvalidAlignment, "DlSrcRect 非 16B 整列"));
        }
        let start = offset_or_zero as usize;
        let end = start
            .checked_add(16)
            .ok_or_else(|| err(GuiErrorKind::PayloadOutOfBounds, "DlSrcRect 桁あふれ"))?;
        let slice = self
            .payload
            .get(start..end)
            .ok_or_else(|| err(GuiErrorKind::PayloadOutOfBounds, "DlSrcRect 範囲外"))?;
        Ok(Some(DlSrcRect::try_from_le_bytes(slice)?))
    }
}

const fn opaque_flag(opaque: bool) -> u8 {
    if opaque { CMD_FLAG_OPAQUE } else { 0 }
}

fn checked_body_len(clip_count: usize, cmd_count: usize, payload_len: usize) -> GuiResult<usize> {
    let clips_bytes = clip_count
        .checked_mul(16)
        .ok_or_else(|| err(GuiErrorKind::QuotaExceeded, "クリップ長桁あふれ"))?;
    let cmds_bytes = cmd_count
        .checked_mul(32)
        .ok_or_else(|| err(GuiErrorKind::QuotaExceeded, "コマンド長桁あふれ"))?;
    clips_bytes
        .checked_add(cmds_bytes)
        .and_then(|v| v.checked_add(payload_len))
        .ok_or_else(|| err(GuiErrorKind::QuotaExceeded, "ボディ長桁あふれ"))
}

fn validate_header_dimensions_and_counts(
    header: &DisplayListHeader,
    quota: &DisplayListQuota,
) -> GuiResult<()> {
    if header.target_width_px == 0 || header.target_height_px == 0 {
        return Err(err(GuiErrorKind::InvalidDimension, "幅・高さは 1 以上必須"));
    }
    if header.target_width_px > quota.max_width_px || header.target_height_px > quota.max_height_px
    {
        return Err(err(GuiErrorKind::QuotaExceeded, "解像度クォータ超過"));
    }
    if header.clip_count == 0 {
        return Err(err(GuiErrorKind::InvalidHeader, "clip_count が 0"));
    }
    if header.clip_count > quota.max_clips {
        return Err(err(GuiErrorKind::QuotaExceeded, "クリップ数クォータ超過"));
    }
    if header.command_count > quota.max_commands {
        return Err(err(GuiErrorKind::QuotaExceeded, "コマンド数クォータ超過"));
    }
    Ok(())
}

fn validate_commands(commands: &[DlCommand], clip_count: u32, payload_len: usize) -> GuiResult<()> {
    let payload_len_u64 = payload_len as u64;
    for cmd in commands {
        let decoded = cmd.try_decode()?;
        if (cmd.clip_index() as u32) >= clip_count {
            return Err(err(GuiErrorKind::InvalidClipIndex, "clip_index が範囲外"));
        }
        match decoded {
            DecodedCommand::DrawGlyphRun {
                payload_offset,
                glyph_count,
                ..
            } => check_payload_span(payload_offset, glyph_count, 16, payload_len_u64)?,
            DecodedCommand::BlitImage {
                src_rect_offset_or_0,
                ..
            }
            | DecodedCommand::BlitStream {
                src_rect_offset_or_0,
                ..
            } if src_rect_offset_or_0 != 0 => {
                check_payload_span(src_rect_offset_or_0, 1, 16, payload_len_u64)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn check_payload_span(offset: u32, count: u32, elem_size: u64, payload_len: u64) -> GuiResult<()> {
    if (offset & 15) != 0 {
        return Err(err(GuiErrorKind::InvalidAlignment, "ペイロード非 16B 整列"));
    }
    let span = (count as u64)
        .checked_mul(elem_size)
        .ok_or_else(|| err(GuiErrorKind::PayloadOutOfBounds, "要素バイト長桁あふれ"))?;
    let end = (offset as u64)
        .checked_add(span)
        .ok_or_else(|| err(GuiErrorKind::PayloadOutOfBounds, "ペイロード終端桁あふれ"))?;
    if end > payload_len {
        return Err(err(GuiErrorKind::PayloadOutOfBounds, "ペイロード範囲外"));
    }
    Ok(())
}

fn decode_payload_glyphs(payload: &[u8]) -> GuiResult<Vec<DlGlyphInstance>> {
    if (payload.len() & 15) != 0 {
        return Err(err(GuiErrorKind::InvalidAlignment, "ペイロード非 16B 整列"));
    }
    let mut out = Vec::with_capacity(payload.len() / 16);
    for chunk in payload.chunks_exact(16) {
        out.push(DlGlyphInstance::try_from_le_bytes(chunk)?);
    }
    Ok(out)
}

fn compute_safe_glyph_bounds(glyphs: &[DlGlyphInstance], ppem_px: u16) -> RectPx {
    let Some(first) = glyphs.first() else {
        return RectPx::new(0, 0, 0, 0);
    };
    let ppem = (ppem_px.max(1)) as i64;
    let expand = |inst: &DlGlyphInstance| -> (i64, i64, i64, i64) {
        let x = inst.x_px as i64;
        let y = inst.baseline_y_px as i64;
        (
            x.saturating_sub(ppem),
            y.saturating_sub(ppem.saturating_mul(2)),
            x.saturating_add(ppem.saturating_mul(2)).saturating_add(4),
            y.saturating_add(ppem),
        )
    };
    let (mut min_x, mut min_y, mut max_x, mut max_y) = expand(first);
    for inst in glyphs.iter().skip(1) {
        let (gx0, gy0, gx1, gy1) = expand(inst);
        min_x = min_x.min(gx0);
        min_y = min_y.min(gy0);
        max_x = max_x.max(gx1);
        max_y = max_y.max(gy1);
    }
    let cx0 = min_x.clamp(i32::MIN as i64, i32::MAX as i64);
    let cy0 = min_y.clamp(i32::MIN as i64, i32::MAX as i64);
    let cx1 = max_x.clamp(cx0, i32::MAX as i64 + 1);
    let cy1 = max_y.clamp(cy0, i32::MAX as i64 + 1);
    RectPx::new(
        cx0 as i32,
        cy0 as i32,
        (cx1 - cx0).clamp(0, u32::MAX as i64) as u32,
        (cy1 - cy0).clamp(0, u32::MAX as i64) as u32,
    )
}

#[cfg(feature = "compression")]
fn decompress_body_zstd(
    compressed: &[u8],
    expected_len: usize,
    max_body_bytes: usize,
) -> GuiResult<Vec<u8>> {
    use dotrs::System::IO::Compression::{CompressionErrorKind, ZstdDecoder, ZstdDecoderOptions};

    let opts = ZstdDecoderOptions::new()
        .with_max_window_size(max_body_bytes.max(65_536))
        .with_max_output_size(Some(expected_len as u64));
    let mut decoder = ZstdDecoder::with_options(opts);
    let mut out = Vec::with_capacity(expected_len.min(65_536));
    let mut offset = 0usize;

    loop {
        let remaining = match compressed.get(offset..) {
            Some(s) => s,
            None => &[],
        };
        match decoder.decode_step(remaining, &mut out, true) {
            Ok((consumed, finished)) => {
                offset = offset.saturating_add(consumed);
                if finished {
                    break;
                }
                if consumed == 0 {
                    return Err(err(GuiErrorKind::CompressionFailed, "Zstd 途中終端"));
                }
            }
            Err(e) => {
                return Err(match e.kind() {
                    CompressionErrorKind::WindowLimitExceeded
                    | CompressionErrorKind::QuotaExceeded => {
                        err(GuiErrorKind::QuotaExceeded, "Zstd クォータ超過")
                    }
                    _ => err(GuiErrorKind::CompressionFailed, "Zstd 展開失敗"),
                });
            }
        }
    }

    if out.len() != expected_len {
        return Err(err(GuiErrorKind::CompressionFailed, "Zstd 展開長不一致"));
    }
    Ok(out)
}

#[cfg(not(feature = "compression"))]
fn decompress_body_zstd(
    _compressed: &[u8],
    _expected_len: usize,
    _max_body_bytes: usize,
) -> GuiResult<Vec<u8>> {
    Err(err(
        GuiErrorKind::CompressionUnsupported,
        "compression Feature が無効です",
    ))
}
