//! PAL 共通の 2 層クローム・状態・スクリーン幾何・ファイルドロップクォータ型。

use alloc::string::String;
use alloc::vec::Vec;

/// ウィンドウ外枠の描画主体モードです。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WindowChromeMode {
    /// OS 標準のタイトルバー・枠を持たない全面描画サーフェス（既定）。
    #[default]
    Frameless,
    /// ホスト OS 純正の標準タイトルバー・枠を使用します。
    NativeOs,
}

/// ウィンドウの表示・全画面状態です。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WindowState {
    #[default]
    Normal,
    Minimized,
    Maximized,
    Fullscreen,
}

/// スクリーン空間の物理ピクセル座標です（マルチモニター負座標対応）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ScreenPointPx {
    pub x_px: i32,
    pub y_px: i32,
}

impl ScreenPointPx {
    /// 物理ピクセル座標を構成します。
    pub const fn new(x_px: i32, y_px: i32) -> Self {
        Self { x_px, y_px }
    }

    /// 指定デルタだけ平行移動した座標を返します（飽和演算）。
    pub const fn offset(self, dx_px: i32, dy_px: i32) -> Self {
        Self {
            x_px: self.x_px.saturating_add(dx_px),
            y_px: self.y_px.saturating_add(dy_px),
        }
    }
}

/// スクリーン空間の物理ピクセル矩形です。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ScreenRectPx {
    pub x_px: i32,
    pub y_px: i32,
    pub width_px: u32,
    pub height_px: u32,
}

impl ScreenRectPx {
    /// 物理ピクセル矩形を構成します。
    pub const fn new(x_px: i32, y_px: i32, width_px: u32, height_px: u32) -> Self {
        Self {
            x_px,
            y_px,
            width_px,
            height_px,
        }
    }

    /// 指定座標が矩形内（左・上含む、右・下含まず）にあるかを `i64` 比較で安全に判定します。
    pub const fn contains(self, pt: ScreenPointPx) -> bool {
        let x = pt.x_px as i64;
        let y = pt.y_px as i64;
        let left = self.x_px as i64;
        let top = self.y_px as i64;
        let right = left.saturating_add(self.width_px as i64);
        let bottom = top.saturating_add(self.height_px as i64);
        x >= left && x < right && y >= top && y < bottom
    }
}

/// OS ファイルドロップ受信時の件数・総バイト数上限です。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileDropQuota {
    pub max_files: usize,
    pub max_total_path_bytes: usize,
}

impl FileDropQuota {
    /// 通常アプリ向けの既定クォータ（1,024 件 / 64 KiB）です。
    pub const DEFAULT: Self = Self {
        max_files: 1_024,
        max_total_path_bytes: 64 * 1024,
    };

    /// 大量素材ドロップ向けクォータ（65,536 件 / 16 MiB）です。
    pub const MULTIMEDIA: Self = Self {
        max_files: 65_536,
        max_total_path_bytes: 16 * 1024 * 1024,
    };

    /// 任意の件数・総 UTF-8 バイト数上限を構成します。
    pub const fn new(max_files: usize, max_total_path_bytes: usize) -> Self {
        Self {
            max_files,
            max_total_path_bytes,
        }
    }
}

impl Default for FileDropQuota {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// 現在のクォータに収まる範囲へドロップパス配列を安全に切り詰めます。
pub(crate) fn clamp_dropped_paths(paths: Vec<String>, quota: FileDropQuota) -> Vec<String> {
    if quota.max_files == 0 || quota.max_total_path_bytes == 0 || paths.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut used_bytes = 0usize;
    for path in paths {
        if out.len() >= quota.max_files {
            break;
        }
        let Some(next_bytes) = used_bytes.checked_add(path.len()) else {
            break;
        };
        if next_bytes > quota.max_total_path_bytes {
            break;
        }
        used_bytes = next_bytes;
        out.push(path);
    }
    out
}

/// クォータ確認付きでドロップパス 1 件の追加を試みます。
#[allow(dead_code)]
pub(crate) fn try_push_dropped_path(
    out: &mut Vec<String>,
    used_bytes: &mut usize,
    path: String,
    quota: FileDropQuota,
) -> bool {
    if out.len() >= quota.max_files {
        return false;
    }
    let Some(next_bytes) = used_bytes.checked_add(path.len()) else {
        return false;
    };
    if next_bytes > quota.max_total_path_bytes {
        return false;
    }
    *used_bytes = next_bytes;
    out.push(path);
    true
}
