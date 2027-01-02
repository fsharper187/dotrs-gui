//! `DisplayListRecorder` および決定論的リプレイ `DisplayListPlayer`。

use alloc::vec::Vec;
use dotrs::System::IO::Hashing::XxHash64;

use crate::app::FrameCaptureInfo;
use crate::capture::{CaptureTriggerKind, CapturedFrame};
use crate::cpu_backend::CpuBackend;
use crate::dl_codec::DisplayList;
use crate::error::{GuiError, GuiErrorKind, GuiResult};
use crate::record::format::{
    DecodedRecordedFrame, FRAME_FLAG_BODY_ZSTD, FRAME_KNOWN_FLAGS, REC_FLAG_ZSTD_FRAMES,
    RECORDED_ASSET_ENTRY_SIZE, RECORDED_FRAME_PREFIX_SIZE, RECORDING_HEADER_SIZE,
    RECORDING_VERSION, RecordedAssetKind, RecordedAssetMeta, RecorderConfig, RecordingHeader,
    RecordingQuota, read_u32_le, read_u64_le, try_decode_recorded_dl, try_encode_display_list_raw,
    try_encode_dl_for_record,
};
use crate::resources::ResourceStore;

/// `DisplayList` フレーム列を `DGUIRC` コンテナへ録画するレコーダ。
pub struct DisplayListRecorder {
    config: RecorderConfig,
    assets: Vec<RecordedAssetMeta>,
    frames_buf: Vec<u8>,
    frame_count: u32,
    first_pts_micros: u64,
    last_pts_micros: u64,
    has_frames: bool,
    any_zstd_frame: bool,
}

impl DisplayListRecorder {
    /// 指定設定で空のレコーダを生成します。
    pub fn new(config: RecorderConfig) -> Self {
        Self {
            config,
            assets: Vec::new(),
            frames_buf: Vec::new(),
            frame_count: 0,
            first_pts_micros: 0,
            last_pts_micros: 0,
            has_frames: false,
            any_zstd_frame: false,
        }
    }

    /// 再生時整合検証用のアセットメタデータを登録します。
    pub fn try_register_asset(&mut self, asset: RecordedAssetMeta) -> GuiResult<()> {
        for prev in &self.assets {
            if prev.kind == asset.kind && prev.slot_id == asset.slot_id {
                if prev.content_xxhash64 == asset.content_xxhash64
                    && prev.byte_len == asset.byte_len
                {
                    return Ok(());
                }
                return Err(err(GuiErrorKind::ChecksumMismatch, "アセットハッシュ衝突"));
            }
        }
        if self.assets.len() >= self.config.quota.max_assets as usize {
            return Err(err(GuiErrorKind::QuotaExceeded, "アセット件数上限超過"));
        }
        let next = self
            .assets
            .len()
            .checked_add(1)
            .ok_or(err(GuiErrorKind::QuotaExceeded, "アセット件数桁あふれ"))?;
        if checked_stream_len(next, self.frames_buf.len())? > self.config.quota.max_stream_bytes {
            return Err(err(GuiErrorKind::QuotaExceeded, "総サイズ上限超過"));
        }
        self.assets.push(asset);
        Ok(())
    }

    /// `DisplayList` インスタンスを 1 フレームとして録画します。
    pub fn try_record_frame(
        &mut self,
        frame_seq: u64,
        pts_micros: u64,
        display_list: &DisplayList,
    ) -> GuiResult<()> {
        let raw_dl = try_encode_display_list_raw(display_list)?;
        self.try_record_raw_dl_bytes(frame_seq, pts_micros, &raw_dl)
    }

    /// 非圧縮 48B `DGUIDL` バイト列を 1 フレームとして録画します。
    pub fn try_record_raw_dl_bytes(
        &mut self,
        frame_seq: u64,
        pts_micros: u64,
        raw_dl_bytes: &[u8],
    ) -> GuiResult<()> {
        check_config_dims(&self.config)?;
        if self.frame_count >= self.config.quota.max_frame_count {
            return Err(err(GuiErrorKind::QuotaExceeded, "フレーム数上限超過"));
        }
        if self.has_frames && pts_micros < self.last_pts_micros {
            return Err(err(GuiErrorKind::InvalidHeader, "タイムスタンプ逆転"));
        }
        let interval = self.config.keyframe_interval;
        let is_kf = self.frame_count == 0 || (interval > 0 && self.frame_count % interval == 0);
        let (encoded, rec_flags) = try_encode_dl_for_record(
            raw_dl_bytes,
            is_kf,
            self.config.use_zstd,
            self.config.force_zstd_body,
            &self.config.quota.display_list_quota,
        )?;
        if encoded.len() > (u32::MAX as usize) {
            return Err(err(GuiErrorKind::QuotaExceeded, "フレーム長 u32 超過"));
        }
        let enc_len_u32 = encoded.len() as u32;
        let add_len = RECORDED_FRAME_PREFIX_SIZE
            .checked_add(encoded.len())
            .ok_or(err(GuiErrorKind::QuotaExceeded, "フレーム長桁あふれ"))?;
        let next_frames = self
            .frames_buf
            .len()
            .checked_add(add_len)
            .ok_or(err(GuiErrorKind::QuotaExceeded, "フレーム領域桁あふれ"))?;
        if next_frames > (u32::MAX as usize)
            || checked_stream_len(self.assets.len(), next_frames)?
                > self.config.quota.max_stream_bytes
        {
            return Err(err(GuiErrorKind::QuotaExceeded, "総サイズ上限超過"));
        }

        self.frames_buf.reserve(add_len);
        self.frames_buf.extend_from_slice(&frame_seq.to_le_bytes());
        self.frames_buf.extend_from_slice(&pts_micros.to_le_bytes());
        self.frames_buf
            .extend_from_slice(&enc_len_u32.to_le_bytes());
        self.frames_buf.extend_from_slice(&rec_flags.to_le_bytes());
        self.frames_buf.extend_from_slice(&encoded);
        if !self.has_frames {
            self.first_pts_micros = pts_micros;
            self.has_frames = true;
        }
        self.last_pts_micros = pts_micros;
        self.frame_count = self.frame_count.saturating_add(1);
        if (rec_flags & FRAME_FLAG_BODY_ZSTD) != 0 {
            self.any_zstd_frame = true;
        }
        Ok(())
    }

    /// 録画済みフレーム数を返します。
    pub const fn frame_count(&self) -> u32 {
        self.frame_count
    }

    /// 登録済みアセット数を返します。
    pub fn asset_count(&self) -> u16 {
        let len = self.assets.len();
        if len > (u16::MAX as usize) {
            u16::MAX
        } else {
            len as u16
        }
    }

    /// 先頭フレームから最終フレームまでの総時間（マイクロ秒）を返します。
    pub const fn total_duration_micros(&self) -> u64 {
        if self.frame_count <= 1 {
            0
        } else {
            self.last_pts_micros.saturating_sub(self.first_pts_micros)
        }
    }

    /// 自己検証 `XxHash64` を付与した `DGUIRC` バイト列を完成させます。
    pub fn try_finish(&self) -> GuiResult<Vec<u8>> {
        check_config_dims(&self.config)?;
        if self.assets.len() > (u16::MAX as usize) {
            return Err(err(GuiErrorKind::QuotaExceeded, "アセット数 u16 超過"));
        }
        let asset_count = self.assets.len() as u16;
        let manifest_len = self
            .assets
            .len()
            .checked_mul(RECORDED_ASSET_ENTRY_SIZE)
            .ok_or(err(GuiErrorKind::QuotaExceeded, "マニフェスト長桁あふれ"))?;
        if manifest_len > (u32::MAX as usize) {
            return Err(err(GuiErrorKind::QuotaExceeded, "マニフェスト u32 超過"));
        }
        let manifest_u32 = manifest_len as u32;
        if self.frames_buf.len() > (u32::MAX as usize) {
            return Err(err(GuiErrorKind::QuotaExceeded, "フレーム長 u32 超過"));
        }
        let frames_u32 = self.frames_buf.len() as u32;
        let total = checked_stream_len(self.assets.len(), self.frames_buf.len())?;
        if total > self.config.quota.max_stream_bytes {
            return Err(err(GuiErrorKind::QuotaExceeded, "総サイズ上限超過"));
        }

        let mut manifest = Vec::with_capacity(manifest_len);
        for asset in &self.assets {
            manifest.extend_from_slice(&asset.to_le_bytes());
        }
        let mut hdr = RecordingHeader {
            version: RECORDING_VERSION,
            flags: if self.any_zstd_frame {
                REC_FLAG_ZSTD_FRAMES
            } else {
                0
            },
            initial_width_px: self.config.initial_width_px,
            initial_height_px: self.config.initial_height_px,
            initial_dpi_scale_q8_8: self.config.initial_dpi_scale_q8_8,
            asset_count,
            frame_count: self.frame_count,
            total_duration_micros: self.total_duration_micros(),
            manifest_byte_len: manifest_u32,
            frames_byte_len: frames_u32,
            stream_xxhash64: 0,
        };
        let pre = hdr.to_le_bytes();
        let prefix40 = pre
            .get(..40)
            .ok_or(err(GuiErrorKind::InvalidHeader, "ヘッダ先頭不足"))?;
        let mut hasher = XxHash64::new();
        hasher.update(prefix40);
        hasher.update(&manifest);
        hasher.update(&self.frames_buf);
        hdr.stream_xxhash64 = hasher.finalize();

        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(&hdr.to_le_bytes());
        out.extend_from_slice(&manifest);
        out.extend_from_slice(&self.frames_buf);
        Ok(out)
    }
}

#[derive(Clone, Copy)]
struct FrameIndexEntry {
    frame_seq: u64,
    pts_micros: u64,
    record_flags: u32,
    dl_offset: usize,
    dl_len: usize,
}

/// `DGUIRC` 録画ストリームを検証し、決定論的に再生するプレーヤ。
pub struct DisplayListPlayer {
    stream: Vec<u8>,
    header: RecordingHeader,
    assets: Vec<RecordedAssetMeta>,
    frame_index: Vec<FrameIndexEntry>,
    quota: RecordingQuota,
    cursor: u32,
}

impl DisplayListPlayer {
    /// 録画バイト列とクォータ上限からプレーヤを検証・初期化します。
    pub fn try_from_bytes(stream: Vec<u8>, quota: RecordingQuota) -> GuiResult<Self> {
        if stream.len() > quota.max_stream_bytes {
            return Err(err(GuiErrorKind::QuotaExceeded, "ストリーム上限超過"));
        }
        let header = RecordingHeader::try_from_le_bytes(&stream)?;
        if header.asset_count > quota.max_assets || header.frame_count > quota.max_frame_count {
            return Err(err(GuiErrorKind::QuotaExceeded, "件数クォータ超過"));
        }
        let m_end = RECORDING_HEADER_SIZE
            .checked_add(header.manifest_byte_len as usize)
            .ok_or(err(GuiErrorKind::TruncatedData, "マニフェスト桁あふれ"))?;
        let f_end = m_end
            .checked_add(header.frames_byte_len as usize)
            .ok_or(err(GuiErrorKind::TruncatedData, "フレーム桁あふれ"))?;
        if f_end != stream.len() {
            return Err(err(GuiErrorKind::InvalidHeader, "ストリーム長不一致"));
        }
        let prefix40 = stream
            .get(..40)
            .ok_or(err(GuiErrorKind::TruncatedData, "ヘッダ先頭不足"))?;
        let body = stream
            .get(RECORDING_HEADER_SIZE..f_end)
            .ok_or(err(GuiErrorKind::TruncatedData, "本体領域不足"))?;
        let mut hasher = XxHash64::new();
        hasher.update(prefix40);
        hasher.update(body);
        if hasher.finalize() != header.stream_xxhash64 {
            return Err(err(GuiErrorKind::ChecksumMismatch, "全体ハッシュ不一致"));
        }
        let manifest = stream
            .get(RECORDING_HEADER_SIZE..m_end)
            .ok_or(err(GuiErrorKind::TruncatedData, "マニフェスト不足"))?;
        let mut assets: Vec<RecordedAssetMeta> = Vec::with_capacity(header.asset_count as usize);
        for chunk in manifest.chunks_exact(RECORDED_ASSET_ENTRY_SIZE) {
            let meta = RecordedAssetMeta::try_from_le_bytes(chunk)?;
            for prev in &assets {
                if prev.kind == meta.kind && prev.slot_id == meta.slot_id {
                    return Err(err(GuiErrorKind::InvalidHeader, "アセットスロット重複"));
                }
            }
            assets.push(meta);
        }
        let frame_index = build_frame_index(&stream, m_end, f_end, &header)?;
        Ok(Self {
            stream,
            header,
            assets,
            frame_index,
            quota,
            cursor: 0,
        })
    }

    /// 検証済み録画ヘッダ参照を返します。
    pub const fn header(&self) -> &RecordingHeader {
        &self.header
    }

    /// 登録アセットメタデータ一覧を返します。
    pub fn assets(&self) -> &[RecordedAssetMeta] {
        &self.assets
    }

    /// 総フレーム数を返します。
    pub const fn frame_count(&self) -> u32 {
        self.header.frame_count
    }

    /// 現在の再生カーソル位置を返します。
    pub const fn cursor(&self) -> u32 {
        self.cursor
    }

    /// 再生位置が終端に達しているかを返します。
    pub const fn is_eof(&self) -> bool {
        self.cursor >= self.header.frame_count
    }

    /// 再生カーソルを先頭フレームへ巻き戻します。
    pub fn rewind(&mut self) {
        self.cursor = 0;
    }

    /// 再生カーソルを指定フレーム番号へ移動します。
    pub fn try_seek_frame(&mut self, frame_index: u32) -> GuiResult<()> {
        if frame_index >= self.header.frame_count {
            return Err(err(GuiErrorKind::PayloadOutOfBounds, "フレーム番号範囲外"));
        }
        self.cursor = frame_index;
        Ok(())
    }

    /// 登録アセットの `XxHash64` 一致を検証します。
    pub fn try_verify_asset_hash(
        &self,
        kind: RecordedAssetKind,
        slot_id: u32,
        content_xxhash64: u64,
    ) -> GuiResult<bool> {
        Ok(self.find_asset(kind, slot_id)?.content_xxhash64 == content_xxhash64)
    }

    /// 登録アセットの生バイト列長と `XxHash64` 一致を検証します。
    pub fn try_verify_asset_bytes(
        &self,
        kind: RecordedAssetKind,
        slot_id: u32,
        bytes: &[u8],
    ) -> GuiResult<bool> {
        let meta = self.find_asset(kind, slot_id)?;
        let len_ok = bytes.len() <= (u32::MAX as usize) && (bytes.len() as u32) == meta.byte_len;
        Ok(len_ok && XxHash64::hash_to_u64(bytes) == meta.content_xxhash64)
    }

    /// 指定フレーム番号のフレームを検証・デコードします。
    pub fn try_decode_frame_at(&self, frame_index: u32) -> GuiResult<DecodedRecordedFrame> {
        let e = self
            .frame_index
            .get(frame_index as usize)
            .ok_or(err(GuiErrorKind::PayloadOutOfBounds, "フレーム番号範囲外"))?;
        let dl_end = e
            .dl_offset
            .checked_add(e.dl_len)
            .ok_or(err(GuiErrorKind::TruncatedData, "フレーム終端桁あふれ"))?;
        let enc = self
            .stream
            .get(e.dl_offset..dl_end)
            .ok_or(err(GuiErrorKind::TruncatedData, "フレームデータ不足"))?;
        try_decode_recorded_dl(
            frame_index,
            e.frame_seq,
            e.pts_micros,
            e.record_flags,
            enc,
            &self.quota.display_list_quota,
        )
    }

    /// `try_decode_frame_at` の別名です。
    pub fn try_frame_at(&self, frame_index: u32) -> GuiResult<DecodedRecordedFrame> {
        self.try_decode_frame_at(frame_index)
    }

    /// 現在カーソル位置のフレームをデコードしてカーソルを 1 つ進めます。
    pub fn try_next_frame(&mut self) -> GuiResult<Option<DecodedRecordedFrame>> {
        if self.is_eof() {
            return Ok(None);
        }
        let frame = self.try_decode_frame_at(self.cursor)?;
        self.cursor = self.cursor.saturating_add(1);
        Ok(Some(frame))
    }

    /// 次フレームを `CpuBackend` へオフライン描画し、`CapturedFrame` として返します。
    pub fn try_replay_next_cpu_frame(
        &mut self,
        cpu_backend: &mut CpuBackend,
        resources: &ResourceStore,
    ) -> GuiResult<Option<CapturedFrame>> {
        let Some(frame) = self.try_next_frame()? else {
            return Ok(None);
        };
        let stats = cpu_backend.try_render(&frame.display_list, resources)?;
        let info = FrameCaptureInfo {
            window_id: dotrs_gui_pal::PalWindowId::from_parts(0, 0),
            frame_seq: frame.frame_seq,
            pts_micros: frame.pts_micros,
            width_px: cpu_backend.width_px(),
            height_px: cpu_backend.height_px(),
            dirty_tile_count: stats.dirty_tiles,
            dropped_frames_delta: 0,
        };
        CapturedFrame::try_from_strided_bgra8(
            info,
            cpu_backend.stride_bytes(),
            CaptureTriggerKind::Continuous,
            cpu_backend.framebuffer_bgra8(),
        )
        .map(Some)
    }

    fn find_asset(&self, kind: RecordedAssetKind, slot_id: u32) -> GuiResult<&RecordedAssetMeta> {
        for m in &self.assets {
            if m.kind == kind && m.slot_id == slot_id {
                return Ok(m);
            }
        }
        Err(err(GuiErrorKind::InvalidResourceId, "未登録アセット"))
    }
}

fn check_config_dims(cfg: &RecorderConfig) -> GuiResult<()> {
    if cfg.initial_width_px == 0 || cfg.initial_height_px == 0 {
        return Err(err(GuiErrorKind::InvalidDimension, "初期解像度が 0"));
    }
    if cfg.initial_dpi_scale_q8_8 == 0 {
        return Err(err(GuiErrorKind::InvalidHeader, "初期 DPI が 0"));
    }
    Ok(())
}

fn build_frame_index(
    stream: &[u8],
    frames_start: usize,
    frames_end: usize,
    header: &RecordingHeader,
) -> GuiResult<Vec<FrameIndexEntry>> {
    let mut entries = Vec::with_capacity(header.frame_count as usize);
    let mut offset = frames_start;
    let (mut first_pts, mut last_pts, mut has_zstd) = (0u64, 0u64, false);

    for idx in 0..header.frame_count {
        let p_end = offset
            .checked_add(RECORDED_FRAME_PREFIX_SIZE)
            .ok_or(err(GuiErrorKind::TruncatedData, "プレフィックス桁あふれ"))?;
        let p = stream
            .get(offset..p_end)
            .ok_or(err(GuiErrorKind::TruncatedData, "プレフィックス不足"))?;
        let frame_seq = read_u64_le(p, 0)?;
        let pts_micros = read_u64_le(p, 8)?;
        let dl_len = read_u32_le(p, 16)? as usize;
        let record_flags = read_u32_le(p, 20)?;
        if (record_flags & !FRAME_KNOWN_FLAGS) != 0 {
            return Err(err(GuiErrorKind::InvalidHeader, "未知フレームフラグ"));
        }
        if idx == 0 {
            first_pts = pts_micros;
        } else if pts_micros < last_pts {
            return Err(err(GuiErrorKind::InvalidHeader, "タイムスタンプ逆転"));
        }
        last_pts = pts_micros;
        has_zstd |= (record_flags & FRAME_FLAG_BODY_ZSTD) != 0;
        let dl_end = p_end
            .checked_add(dl_len)
            .ok_or(err(GuiErrorKind::TruncatedData, "フレーム終端桁あふれ"))?;
        if dl_end > frames_end {
            return Err(err(GuiErrorKind::TruncatedData, "フレーム領域超過"));
        }
        entries.push(FrameIndexEntry {
            frame_seq,
            pts_micros,
            record_flags,
            dl_offset: p_end,
            dl_len,
        });
        offset = dl_end;
    }

    if offset != frames_end {
        return Err(err(GuiErrorKind::InvalidHeader, "フレーム末尾余剰"));
    }
    let dur = if header.frame_count <= 1 {
        0
    } else {
        last_pts.saturating_sub(first_pts)
    };
    if header.total_duration_micros != dur {
        return Err(err(GuiErrorKind::InvalidHeader, "総録画時間不一致"));
    }
    if has_zstd && (header.flags & REC_FLAG_ZSTD_FRAMES) == 0 {
        return Err(err(GuiErrorKind::InvalidHeader, "Zstd フラグ矛盾"));
    }
    Ok(entries)
}

fn checked_stream_len(asset_count: usize, frames_byte_len: usize) -> GuiResult<usize> {
    let manifest_len = asset_count
        .checked_mul(RECORDED_ASSET_ENTRY_SIZE)
        .ok_or(err(GuiErrorKind::QuotaExceeded, "総サイズ桁あふれ"))?;
    RECORDING_HEADER_SIZE
        .checked_add(manifest_len)
        .ok_or(err(GuiErrorKind::QuotaExceeded, "総サイズ桁あふれ"))?
        .checked_add(frames_byte_len)
        .ok_or(err(GuiErrorKind::QuotaExceeded, "総サイズ桁あふれ"))
}

const fn err(kind: GuiErrorKind, msg: &'static str) -> GuiError {
    GuiError::from_static(kind, msg)
}
