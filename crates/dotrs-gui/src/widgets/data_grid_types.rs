//! `DataGridView` の公開データ型・列定義・セル出力器・状態型。

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crate::color::ColorBgra8;

/// セル内テキストの水平配置。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GridTextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// 列ソート方向。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SortDirection {
    #[default]
    Ascending,
    Descending,
}

impl SortDirection {
    /// 昇順と降順を反転した方向を返します。
    pub const fn toggled(self) -> Self {
        match self {
            Self::Ascending => Self::Descending,
            Self::Descending => Self::Ascending,
        }
    }
}

/// アクティブなソート列と方向。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataGridSort {
    pub column_index: usize,
    pub direction: SortDirection,
}

impl DataGridSort {
    pub const fn new(column_index: usize, direction: SortDirection) -> Self {
        Self {
            column_index,
            direction,
        }
    }
}

/// 行選択モード。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GridSelectionMode {
    None,
    #[default]
    SingleRow,
    MultiRow,
}

/// 列定義（見出し・幅制約・配置・操作可否）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataGridColumn<'a> {
    pub title: &'a str,
    pub initial_width_px: u32,
    pub min_width_px: u32,
    pub max_width_px: u32,
    pub align: GridTextAlign,
    pub resizable: bool,
    pub sortable: bool,
}

macro_rules! col_set {
    ($name:ident($arg:ident: $ty:ty) => $field:ident) => {
        pub const fn $name(mut self, $arg: $ty) -> Self {
            self.$field = $arg;
            self
        }
    };
}

impl<'a> DataGridColumn<'a> {
    pub const fn new(title: &'a str, initial_width_px: u32) -> Self {
        Self {
            title,
            initial_width_px,
            min_width_px: 36,
            max_width_px: 1200,
            align: GridTextAlign::Left,
            resizable: true,
            sortable: true,
        }
    }
    col_set!(min_width(min_width_px: u32) => min_width_px);
    col_set!(max_width(max_width_px: u32) => max_width_px);
    col_set!(align(align: GridTextAlign) => align);
    col_set!(resizable(resizable: bool) => resizable);
    col_set!(sortable(sortable: bool) => sortable);
}

/// フレーム内ヒープ再確保ゼロでセル文字列・色・配置を受け取るライター。
pub struct DataGridCellWriter<'a> {
    pub(crate) buf: &'a mut String,
    pub(crate) fg_override: Option<ColorBgra8>,
    pub(crate) bg_override: Option<ColorBgra8>,
    pub(crate) align_override: Option<GridTextAlign>,
}

impl<'a> DataGridCellWriter<'a> {
    pub(crate) fn new(buf: &'a mut String) -> Self {
        buf.clear();
        Self {
            buf,
            fg_override: None,
            bg_override: None,
            align_override: None,
        }
    }

    /// バッファおよび色・配置の上書きを初期化します。
    pub fn clear(&mut self) {
        self.buf.clear();
        self.fg_override = None;
        self.bg_override = None;
        self.align_override = None;
    }

    pub fn set_text(&mut self, text: &str) {
        self.buf.clear();
        self.buf.push_str(text);
    }

    pub fn append_text(&mut self, text: &str) {
        self.buf.push_str(text);
    }

    pub fn text(&self) -> &str {
        self.buf.as_str()
    }

    pub fn set_fg(&mut self, color: ColorBgra8) {
        self.fg_override = Some(color);
    }

    pub fn set_bg(&mut self, color: ColorBgra8) {
        self.bg_override = Some(color);
    }

    pub fn set_align(&mut self, align: GridTextAlign) {
        self.align_override = Some(align);
    }

    /// 浮動小数点命令ゼロで符号付き 64 bit 整数を 10 進出力します。
    pub fn write_i64(&mut self, value: i64) {
        if value < 0 {
            self.buf.push('-');
        }
        push_u64_decimal(self.buf, value.unsigned_abs());
    }

    /// 浮動小数点命令ゼロでスケール済み整数を固定小数点 10 進出力します。
    pub fn write_fixed_point(&mut self, scaled_value: i64, decimals: u8) {
        let dec = decimals.min(18);
        if dec == 0 {
            self.write_i64(scaled_value);
            return;
        }
        let mut scale = 1u64;
        for _ in 0..dec {
            scale = scale.saturating_mul(10);
        }
        if scaled_value < 0 {
            self.buf.push('-');
        }
        let mag = scaled_value.unsigned_abs();
        push_u64_decimal(self.buf, mag / scale);
        self.buf.push('.');
        let (mut rem, mut div) = (mag % scale, scale / 10);
        while div > 0 {
            self.buf
                .push((b'0'.saturating_add((rem / div) as u8)) as char);
            rem %= div;
            div /= 10;
        }
    }
}

impl fmt::Write for DataGridCellWriter<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.buf.push_str(s);
        Ok(())
    }
}

fn push_u64_decimal(buf: &mut String, value: u64) {
    let mut div = 1u64;
    while value / div >= 10 {
        div = div.saturating_mul(10);
    }
    let mut rem = value;
    while div > 0 {
        buf.push((b'0'.saturating_add((rem / div) as u8)) as char);
        rem %= div;
        div /= 10;
    }
}

/// `DataGridView` の列幅・ソート・選択行・スクロール位置を保持する状態。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DataGridState {
    column_widths_px: Vec<u32>,
    sort: Option<DataGridSort>,
    pub(crate) selected_rows: Vec<usize>,
    scroll_x_px: i32,
    scroll_y_px: i32,
}

impl DataGridState {
    pub const fn new() -> Self {
        Self {
            column_widths_px: Vec::new(),
            sort: None,
            selected_rows: Vec::new(),
            scroll_x_px: 0,
            scroll_y_px: 0,
        }
    }

    pub fn column_widths_px(&self) -> &[u32] {
        &self.column_widths_px
    }

    pub fn column_width(&self, column_index: usize) -> Option<u32> {
        self.column_widths_px.get(column_index).copied()
    }

    pub fn set_column_width(&mut self, column_index: usize, width_px: u32) {
        if column_index >= self.column_widths_px.len() {
            self.column_widths_px
                .resize(column_index.saturating_add(1), 0);
        }
        if let Some(slot) = self.column_widths_px.get_mut(column_index) {
            *slot = width_px;
        }
    }

    pub const fn sort(&self) -> Option<DataGridSort> {
        self.sort
    }

    pub fn set_sort(&mut self, sort: Option<DataGridSort>) {
        self.sort = sort;
    }

    pub fn selected_row(&self) -> Option<usize> {
        self.selected_rows.first().copied()
    }

    pub fn selected_rows(&self) -> &[usize] {
        &self.selected_rows
    }

    pub fn is_row_selected(&self, row_index: usize) -> bool {
        self.selected_rows.binary_search(&row_index).is_ok()
    }

    pub fn select_single_row(&mut self, row: Option<usize>) -> bool {
        match row {
            None if self.selected_rows.is_empty() => false,
            None => {
                self.selected_rows.clear();
                true
            }
            Some(r) if self.selected_rows.len() == 1 && self.selected_row() == Some(r) => false,
            Some(r) => {
                self.selected_rows.clear();
                self.selected_rows.push(r);
                true
            }
        }
    }

    pub fn clear_selection(&mut self) {
        self.selected_rows.clear();
    }

    pub const fn scroll_x_px(&self) -> i32 {
        self.scroll_x_px
    }

    pub const fn scroll_y_px(&self) -> i32 {
        self.scroll_y_px
    }

    pub fn set_scroll_px(&mut self, scroll_x_px: i32, scroll_y_px: i32) {
        self.scroll_x_px = scroll_x_px.max(0);
        self.scroll_y_px = scroll_y_px.max(0);
    }
}
