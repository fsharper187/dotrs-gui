//! `dotrs-gui` `v1.0.0` で凍結されるバージョン情報およびバイナリ ABI 定数です。

/// `DisplayList` v1 / `DGUIRC` / `DGUIRP` / コンポジタ共有リングの安定バイナリ ABI 世代番号です。
pub const DOTRS_GUI_ABI_VERSION: u32 = 1;

/// `dotrs-gui` のセマンティックバージョン文字列です。
pub const DOTRS_GUI_VERSION: &str = "1.0.0";

/// セマンティックバージョンのメジャー番号です。
pub const DOTRS_GUI_VERSION_MAJOR: u16 = 1;

/// セマンティックバージョンのマイナー番号です。
pub const DOTRS_GUI_VERSION_MINOR: u16 = 0;

/// セマンティックバージョンのパッチ番号です。
pub const DOTRS_GUI_VERSION_PATCH: u16 = 0;

/// コンパイル時に確定する `dotrs-gui` バージョン記述子です。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GuiVersionInfo {
    pub abi: u32,
    pub major: u16,
    pub minor: u16,
    pub patch: u16,
}

impl GuiVersionInfo {
    /// `(abi << 48) | (major << 32) | (minor << 16) | patch` 形式のパック済み `u64` 値を返します。
    pub const fn packed_u64(self) -> u64 {
        ((self.abi as u64) << 48)
            | ((self.major as u64) << 32)
            | ((self.minor as u64) << 16)
            | (self.patch as u64)
    }
}

/// コンパイル時確定の [`GuiVersionInfo`] を返します。
pub const fn dotrs_gui_version_info() -> GuiVersionInfo {
    GuiVersionInfo {
        abi: DOTRS_GUI_ABI_VERSION,
        major: DOTRS_GUI_VERSION_MAJOR,
        minor: DOTRS_GUI_VERSION_MINOR,
        patch: DOTRS_GUI_VERSION_PATCH,
    }
}
