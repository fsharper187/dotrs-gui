use crate::color::RectPx;

/// オクルージョンカリングが保持する最大不透明矩形数。
pub const MAX_OCCLUDERS: usize = 64;

const EMPTY_RECT: RectPx = RectPx::new(0, 0, 0, 0);

/// 軸並行不透明矩形による軽量オクルージョンカリング器（ヒープ確保なし）。
#[derive(Clone, Debug)]
pub struct OcclusionCuller {
    rects: [RectPx; MAX_OCCLUDERS],
    len: usize,
}

impl Default for OcclusionCuller {
    fn default() -> Self {
        Self::new()
    }
}

impl OcclusionCuller {
    /// 空の `OcclusionCuller` を生成します。
    pub const fn new() -> Self {
        Self {
            rects: [EMPTY_RECT; MAX_OCCLUDERS],
            len: 0,
        }
    }

    /// 登録済みの全オクルーダを消去します。
    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// 現在登録されているオクルーダ数を返します。
    pub const fn occluder_count(&self) -> usize {
        self.len
    }

    /// 対象矩形 `target` が登録済みオクルーダ群によって完全に遮蔽されているかを判定します。
    pub fn is_occluded(&self, target: RectPx) -> bool {
        if target.is_empty() {
            return true;
        }
        let Some(slice) = self.rects.get(..self.len) else {
            return false;
        };
        let mut x0 = target.x as i64;
        let mut y0 = target.y as i64;
        let mut x1 = target.right();
        let mut y1 = target.bottom();

        let mut iter = 0usize;
        while iter < self.len {
            let mut changed = false;
            for occ in slice {
                if occ.is_empty() {
                    continue;
                }
                let ox0 = occ.x as i64;
                let oy0 = occ.y as i64;
                let ox1 = occ.right();
                let oy1 = occ.bottom();

                // 単一矩形による完全包含
                if ox0 <= x0 && oy0 <= y0 && ox1 >= x1 && oy1 >= y1 {
                    return true;
                }

                // 水平辺全域を覆っている場合に上下の残余矩形を切り詰める
                if ox0 <= x0 && ox1 >= x1 {
                    if oy0 <= y0 && oy1 > y0 {
                        y0 = oy1;
                        changed = true;
                    } else if oy1 >= y1 && oy0 < y1 {
                        y1 = oy0;
                        changed = true;
                    }
                }

                // 垂直辺全域を覆っている場合に左右の残余矩形を切り詰める
                if oy0 <= y0 && oy1 >= y1 {
                    if ox0 <= x0 && ox1 > x0 {
                        x0 = ox1;
                        changed = true;
                    } else if ox1 >= x1 && ox0 < x1 {
                        x1 = ox0;
                        changed = true;
                    }
                }

                if x0 >= x1 || y0 >= y1 {
                    return true;
                }
            }
            if !changed {
                break;
            }
            iter = iter.saturating_add(1);
        }
        x0 >= x1 || y0 >= y1
    }

    /// 完全不透明な矩形をオクルーダ表へ登録します。
    pub fn register_opaque_rect(&mut self, rect: RectPx) {
        if rect.is_empty() || self.is_occluded(rect) {
            return;
        }
        let mut candidate = rect;

        // 隣接辺一致マージを繰り返し、結合可能な既存矩形を統合する
        loop {
            let mut merged_idx: Option<usize> = None;
            let mut merged_rect = candidate;
            if let Some(slice) = self.rects.get(..self.len) {
                for (idx, occ) in slice.iter().enumerate() {
                    if let Some(combined) = try_merge_adjacent(candidate, *occ) {
                        merged_idx = Some(idx);
                        merged_rect = combined;
                        break;
                    }
                }
            }
            match merged_idx {
                Some(idx) => {
                    self.remove_swap(idx);
                    candidate = merged_rect;
                }
                None => break,
            }
        }

        // 新候補に完全包含される既存矩形を除去する
        let mut i = 0usize;
        while i < self.len {
            let covered = match self.rects.get(i) {
                Some(occ) => candidate.contains_rect(occ),
                None => false,
            };
            if covered {
                self.remove_swap(i);
            } else {
                i = i.saturating_add(1);
            }
        }

        if self.len < MAX_OCCLUDERS {
            if let Some(slot) = self.rects.get_mut(self.len) {
                *slot = candidate;
                self.len = self.len.saturating_add(1);
            }
            return;
        }

        // 満杯時は最小面積の既存オクルーダより大きい場合のみ置換する
        let cand_area = rect_area(candidate);
        let mut min_idx = 0usize;
        let mut min_area = u64::MAX;
        for (idx, occ) in self.rects.iter().enumerate() {
            let area = rect_area(*occ);
            if area < min_area {
                min_area = area;
                min_idx = idx;
            }
        }
        if cand_area > min_area
            && let Some(slot) = self.rects.get_mut(min_idx)
        {
            *slot = candidate;
        }
    }

    /// 角丸四隅の AA 領域を除いた十字 2 矩形の内接不透明コアを登録します。
    pub fn register_rounded_rect(&mut self, rect: RectPx, radius_px: u16) {
        if rect.is_empty() {
            return;
        }
        let max_r = (rect.width / 2).min(rect.height / 2);
        let r = (radius_px as u32).min(max_r);
        if r == 0 {
            self.register_opaque_rect(rect);
            return;
        }
        let double_r = r.saturating_mul(2);

        // 水平コア矩形: (x, y + r, w, h - 2r)
        if rect.height > double_r
            && let Ok(r_i32) = i32::try_from(r)
            && let Some(hy) = rect.y.checked_add(r_i32)
        {
            self.register_opaque_rect(RectPx::new(rect.x, hy, rect.width, rect.height - double_r));
        }

        // 垂直コア矩形: (x + r, y, w - 2r, h)
        if rect.width > double_r
            && let Ok(r_i32) = i32::try_from(r)
            && let Some(vx) = rect.x.checked_add(r_i32)
        {
            self.register_opaque_rect(RectPx::new(vx, rect.y, rect.width - double_r, rect.height));
        }
    }

    fn remove_swap(&mut self, idx: usize) {
        if self.len == 0 || idx >= self.len {
            return;
        }
        let last_idx = self.len.saturating_sub(1);
        if idx != last_idx {
            let last_val = match self.rects.get(last_idx) {
                Some(v) => *v,
                None => EMPTY_RECT,
            };
            if let Some(slot) = self.rects.get_mut(idx) {
                *slot = last_val;
            }
        }
        self.len = last_idx;
    }
}

fn rect_area(r: RectPx) -> u64 {
    (r.width as u64) * (r.height as u64)
}

fn try_merge_adjacent(a: RectPx, b: RectPx) -> Option<RectPx> {
    if a.is_empty() || b.is_empty() {
        return None;
    }
    let ax0 = a.x as i64;
    let ay0 = a.y as i64;
    let ax1 = a.right();
    let ay1 = a.bottom();
    let bx0 = b.x as i64;
    let by0 = b.y as i64;
    let bx1 = b.right();
    let by1 = b.bottom();

    // X 範囲が一致し、Y 方向で接するまたは重なる場合
    if a.x == b.x && a.width == b.width && ay0 <= by1 && by0 <= ay1 {
        let ny0 = ay0.min(by0);
        let ny1 = ay1.max(by1);
        let y = i32::try_from(ny0).ok()?;
        let h = u32::try_from(ny1 - ny0).ok()?;
        return Some(RectPx::new(a.x, y, a.width, h));
    }

    // Y 範囲が一致し、X 方向で接するまたは重なる場合
    if a.y == b.y && a.height == b.height && ax0 <= bx1 && bx0 <= ax1 {
        let nx0 = ax0.min(bx0);
        let nx1 = ax1.max(bx1);
        let x = i32::try_from(nx0).ok()?;
        let w = u32::try_from(nx1 - nx0).ok()?;
        return Some(RectPx::new(x, a.y, w, a.height));
    }

    None
}
