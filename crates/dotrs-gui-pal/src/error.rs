//! プラットフォーム抽象化層（PAL）共通エラー型。

use core::fmt;

/// PAL 操作の戻り値型です。
pub type PalResult<T> = Result<T, PalError>;

/// PAL エラーの分類です。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PalErrorKind {
    Unsupported,
    LoaderNotFound,
    SymbolNotFound,
    InvalidInput,
    StaleWindowId,
    WindowCreationFailed,
    OwnerNotFound,
    AlreadyInitialized,
    NotInitialized,
    OutOfBounds,
    OsError,
}

/// PAL 操作で発生する構造化エラーです。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PalError {
    kind: PalErrorKind,
    code: i32,
    message: &'static str,
}

impl PalError {
    /// 静的メッセージとエラー種別からエラーを生成します。
    pub const fn from_static(kind: PalErrorKind, message: &'static str) -> Self {
        Self {
            kind,
            code: 0,
            message,
        }
    }

    /// OS または下位ドライバ由来のエラーコードを付与します。
    pub const fn with_code(self, code: i32) -> Self {
        Self {
            kind: self.kind,
            code,
            message: self.message,
        }
    }

    /// 未対応機能エラーを生成します。
    pub const fn unsupported(message: &'static str) -> Self {
        Self::from_static(PalErrorKind::Unsupported, message)
    }

    /// 不正入力エラーを生成します。
    pub const fn invalid_input(message: &'static str) -> Self {
        Self::from_static(PalErrorKind::InvalidInput, message)
    }

    /// エラー種別を返します。
    pub const fn kind(&self) -> PalErrorKind {
        self.kind
    }

    /// 付随する数値エラーコードを返します（未設定時は `0`）。
    pub const fn code(&self) -> i32 {
        self.code
    }

    /// 日本語または静的診断メッセージを返します。
    pub const fn message(&self) -> &'static str {
        self.message
    }
}

impl fmt::Display for PalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.code != 0 {
            write!(f, "{:?} ({}): {}", self.kind, self.code, self.message)
        } else {
            write!(f, "{:?}: {}", self.kind, self.message)
        }
    }
}
