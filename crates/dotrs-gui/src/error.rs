use alloc::string::String;
use core::fmt;

/// `dotrs-gui` の共通戻り値型エイリアス。
pub type GuiResult<T> = Result<T, GuiError>;

/// GUI 処理で発生するエラー分類。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GuiErrorKind {
    InvalidMagic,
    UnsupportedVersion,
    UnsupportedPixelFormat,
    InvalidHeader,
    ChecksumMismatch,
    QuotaExceeded,
    TruncatedData,
    InvalidAlignment,
    InvalidOpcode,
    InvalidClipIndex,
    PayloadOutOfBounds,
    CompressionUnsupported,
    CompressionFailed,
    InvalidDimension,
    InvalidResourceId,
    FontError,
    PalError,
    GpuError,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ErrorMessage {
    Static(&'static str),
    Owned(String),
}

impl ErrorMessage {
    fn as_str(&self) -> &str {
        match self {
            Self::Static(s) => s,
            Self::Owned(s) => s.as_str(),
        }
    }
}

/// GUI 処理エラー型。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuiError {
    kind: GuiErrorKind,
    message: ErrorMessage,
}

impl GuiError {
    /// 静的メッセージでヒープ確保なしに `GuiError` を生成します。
    pub const fn from_static(kind: GuiErrorKind, message: &'static str) -> Self {
        Self {
            kind,
            message: ErrorMessage::Static(message),
        }
    }

    /// 任意メッセージから `GuiError` を生成します。
    pub fn new(kind: GuiErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: ErrorMessage::Owned(message.into()),
        }
    }

    /// エラー分類を返します。
    pub const fn kind(&self) -> GuiErrorKind {
        self.kind
    }

    /// エラーメッセージを返します。
    pub fn message(&self) -> &str {
        self.message.as_str()
    }
}

impl fmt::Display for GuiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message.as_str())
    }
}

impl From<dotrs_gui_pal::PalError> for GuiError {
    fn from(err: dotrs_gui_pal::PalError) -> Self {
        Self::from_static(GuiErrorKind::PalError, err.message())
    }
}

impl From<dotrs_font::FontError> for GuiError {
    fn from(err: dotrs_font::FontError) -> Self {
        Self::new(GuiErrorKind::FontError, err.message())
    }
}

#[cfg(feature = "gpu")]
impl From<dotrs_gpu::GpuError> for GuiError {
    fn from(err: dotrs_gpu::GpuError) -> Self {
        Self::new(GuiErrorKind::GpuError, err.message())
    }
}
