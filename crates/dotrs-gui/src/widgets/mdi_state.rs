//! 単一 HWND 内 MDI ワークスペースの状態・Z 順・復元矩形・純整数整列アルゴリズム。

use alloc::string::String;
use alloc::vec::Vec;

use crate::ui::types::{ControlId, mix_hash};

const SCOPED_ID_TAG_BIT: u64 = 1u64 << 63;
const MDI_STABLE_DOMAIN: u64 = 0x4D44_495F_5749_4E31;
const CASCADE_STEP_LOGICAL: i32 = 28;
const CASCADE_MIN_W_LOGICAL: i32 = 160;
const CASCADE_MIN_H_LOGICAL: i32 = 110;

/// 内部 MDI ウィンドウの表示モード。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MdiWindowMode {
    #[default]
    Normal,
    Minimized,
    Maximized,
}

/// MDI ワークスペース内の 1 枚の内部ウィンドウ定義・現在状態。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MdiWindowEntry<Id> {
    pub id: Id,
    pub title: String,
    pub x_logical: i32,
    pub y_logical: i32,
    pub w_logical: i32,
    pub h_logical: i32,
    pub mode: MdiWindowMode,
    pub closable: bool,
    pub resizable: bool,
}

impl<Id> MdiWindowEntry<Id> {
    pub fn new(
        id: Id,
        title: impl Into<String>,
        x_logical: i32,
        y_logical: i32,
        w_logical: i32,
        h_logical: i32,
    ) -> Self {
        Self {
            id,
            title: title.into(),
            x_logical,
            y_logical,
            w_logical: w_logical.max(1),
            h_logical: h_logical.max(1),
            mode: MdiWindowMode::Normal,
            closable: true,
            resizable: true,
        }
    }
    pub const fn with_mode(mut self, mode: MdiWindowMode) -> Self {
        self.mode = mode;
        self
    }
    pub const fn with_closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }
    pub const fn with_resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RestoreRect {
    x_logical: i32,
    y_logical: i32,
    w_logical: i32,
    h_logical: i32,
}

/// 単一 HWND 型 MDI ワークスペースの Z 順・復元矩形・恒久 `ControlId` 管理コンテナ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MdiState<Id> {
    windows: Vec<MdiWindowEntry<Id>>,
    restore_rects: Vec<(Id, RestoreRect)>,
    stable_tokens: Vec<(Id, u64)>,
    next_token: u64,
}

impl<Id> Default for MdiState<Id> {
    fn default() -> Self {
        Self::new()
    }
}

impl<Id> MdiState<Id> {
    pub fn new() -> Self {
        Self {
            windows: Vec::new(),
            restore_rects: Vec::new(),
            stable_tokens: Vec::new(),
            next_token: 1,
        }
    }
    pub fn len(&self) -> usize {
        self.windows.len()
    }
    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }
    pub fn windows_in_z_order(&self) -> &[MdiWindowEntry<Id>] {
        self.windows.as_slice()
    }
    pub fn active_id(&self) -> Option<&Id> {
        self.windows.last().map(|w| &w.id)
    }

    /// 非最小化ウィンドウを Z 順に階段状カスケード整列します（純整数演算）。
    pub fn arrange_cascade(&mut self, area_w_logical: i32, area_h_logical: i32) {
        let (aw, ah) = (area_w_logical.max(1), area_h_logical.max(1));
        let ww = ((((aw as i64).saturating_mul(65)) / 100).clamp(1, i32::MAX as i64) as i32)
            .max(CASCADE_MIN_W_LOGICAL)
            .min(aw);
        let wh = ((((ah as i64).saturating_mul(65)) / 100).clamp(1, i32::MAX as i64) as i32)
            .max(CASCADE_MIN_H_LOGICAL)
            .min(ah);
        let (max_x, max_y) = (aw.saturating_sub(ww).max(0), ah.saturating_sub(wh).max(0));
        let (mut ox, mut oy) = (0i32, 0i32);
        for w in &mut self.windows {
            if w.mode == MdiWindowMode::Minimized {
                continue;
            }
            (w.mode, w.x_logical, w.y_logical, w.w_logical, w.h_logical) =
                (MdiWindowMode::Normal, ox, oy, ww, wh);
            let (nx, ny) = (
                ox.saturating_add(CASCADE_STEP_LOGICAL),
                oy.saturating_add(CASCADE_STEP_LOGICAL),
            );
            (ox, oy) = if nx > max_x || ny > max_y {
                (0, 0)
            } else {
                (nx, ny)
            };
        }
        self.restore_rects.clear();
    }

    /// 非最小化ウィンドウを上下水平タイルで隙間 0 整列します（純整数分配）。
    pub fn arrange_tile_horizontal(&mut self, area_w_logical: i32, area_h_logical: i32) {
        self.arrange_tile(area_w_logical, area_h_logical, true);
    }

    /// 非最小化ウィンドウを左右垂直タイルで隙間 0 整列します（純整数分配）。
    pub fn arrange_tile_vertical(&mut self, area_w_logical: i32, area_h_logical: i32) {
        self.arrange_tile(area_w_logical, area_h_logical, false);
    }

    fn arrange_tile(&mut self, area_w_logical: i32, area_h_logical: i32, horiz: bool) {
        let count = self
            .windows
            .iter()
            .filter(|w| w.mode != MdiWindowMode::Minimized)
            .count();
        if count == 0 {
            return;
        }
        let n = count.min(i32::MAX as usize) as i32;
        let (aw, ah, total) = if horiz {
            let h = area_h_logical.max(n);
            (area_w_logical.max(1), h, h)
        } else {
            let w = area_w_logical.max(n);
            (w, area_h_logical.max(1), w)
        };
        let (base, rem) = (total / n, total % n);
        let (mut pos, mut idx) = (0i32, 0i32);
        for w in &mut self.windows {
            if w.mode == MdiWindowMode::Minimized {
                continue;
            }
            let span = base.saturating_add(if idx < rem { 1 } else { 0 });
            w.mode = MdiWindowMode::Normal;
            if horiz {
                (w.x_logical, w.y_logical, w.w_logical, w.h_logical) = (0, pos, aw, span);
            } else {
                (w.x_logical, w.y_logical, w.w_logical, w.h_logical) = (pos, 0, span, ah);
            }
            pos = pos.saturating_add(span);
            idx = idx.saturating_add(1);
        }
        self.restore_rects.clear();
    }
}

impl<Id: Clone + Eq> MdiState<Id> {
    pub fn window(&self, id: &Id) -> Option<&MdiWindowEntry<Id>> {
        self.windows.iter().find(|w| &w.id == id)
    }
    pub fn window_mut(&mut self, id: &Id) -> Option<&mut MdiWindowEntry<Id>> {
        self.windows.iter_mut().find(|w| &w.id == id)
    }
    pub fn open_window(&mut self, entry: MdiWindowEntry<Id>) {
        if let Some(ex) = self.windows.iter_mut().find(|w| w.id == entry.id) {
            (ex.title, ex.closable, ex.resizable) = (entry.title, entry.closable, entry.resizable);
            self.activate(&entry.id);
            return;
        }
        let _ = self.ensure_token(&entry.id);
        self.windows.push(entry);
    }
    pub fn close_window(&mut self, id: &Id) -> bool {
        let Some(pos) = self.windows.iter().position(|w| &w.id == id) else {
            return false;
        };
        let _ = self.windows.remove(pos);
        if let Some(rpos) = self.restore_rects.iter().position(|(rid, _)| rid == id) {
            let _ = self.restore_rects.remove(rpos);
        }
        true
    }
    pub fn activate(&mut self, id: &Id) -> bool {
        let Some(pos) = self.windows.iter().position(|w| &w.id == id) else {
            return false;
        };
        if pos < self.windows.len().saturating_sub(1) {
            let entry = self.windows.remove(pos);
            self.windows.push(entry);
        }
        true
    }
    pub fn set_mode(&mut self, id: &Id, mode: MdiWindowMode) -> bool {
        let Some(pos) = self.windows.iter().position(|w| &w.id == id) else {
            return false;
        };
        let Some(w) = self.windows.get(pos) else {
            return false;
        };
        let (prev, sr) = (
            w.mode,
            RestoreRect {
                x_logical: w.x_logical,
                y_logical: w.y_logical,
                w_logical: w.w_logical,
                h_logical: w.h_logical,
            },
        );
        if prev == MdiWindowMode::Normal && mode != MdiWindowMode::Normal {
            if let Some((_, slot)) = self.restore_rects.iter_mut().find(|(k, _)| k == id) {
                *slot = sr;
            } else {
                self.restore_rects.push((id.clone(), sr));
            }
        }
        let restored = (mode == MdiWindowMode::Normal && prev != MdiWindowMode::Normal)
            .then(|| {
                let rp = self.restore_rects.iter().position(|(k, _)| k == id)?;
                Some(self.restore_rects.remove(rp).1)
            })
            .flatten();
        if let Some(w) = self.windows.get_mut(pos) {
            w.mode = mode;
            if let Some(r) = restored {
                (w.x_logical, w.y_logical, w.w_logical, w.h_logical) = (
                    r.x_logical,
                    r.y_logical,
                    r.w_logical.max(1),
                    r.h_logical.max(1),
                );
            }
        }
        if mode == MdiWindowMode::Maximized
            || (mode == MdiWindowMode::Normal && prev != MdiWindowMode::Normal)
        {
            let _ = self.activate(id);
        }
        true
    }
    pub fn minimize(&mut self, id: &Id) -> bool {
        self.set_mode(id, MdiWindowMode::Minimized)
    }
    pub fn maximize(&mut self, id: &Id) -> bool {
        self.set_mode(id, MdiWindowMode::Maximized)
    }
    pub fn restore(&mut self, id: &Id) -> bool {
        self.set_mode(id, MdiWindowMode::Normal)
    }
    pub(crate) fn stable_control_id(&mut self, id: &Id) -> ControlId {
        ControlId(mix_hash(MDI_STABLE_DOMAIN, self.ensure_token(id)) & !SCOPED_ID_TAG_BIT)
    }
    fn ensure_token(&mut self, id: &Id) -> u64 {
        if let Some((_, tok)) = self.stable_tokens.iter().find(|(k, _)| k == id) {
            return *tok;
        }
        let tok = self.next_token.max(1);
        self.next_token = tok.saturating_add(1).max(1);
        self.stable_tokens.push((id.clone(), tok));
        tok
    }
}
