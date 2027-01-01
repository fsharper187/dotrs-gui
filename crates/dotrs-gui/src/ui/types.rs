use core::ops::{BitAnd, BitAndAssign, BitOr, BitOrAssign};

use dotrs::System::IO::Hashing::XxHash64;

use crate::color::{ColorBgra8, PointPx, RectPx};
use crate::dl_codec::DisplayList;
use crate::reactive::{AsyncAction, Signal, SignalId, StreamSignal, TextDoc, Trigger};
use crate::resources::StreamSlotId;
use dotrs_gui_pal::CursorIcon;

/// 最上位ビットによる Stable（SignalId 系）と Scoped ハッシュの名前空間分離マスク。
const SCOPED_ID_TAG_BIT: u64 = 1u64 << 63;

/// UI からアプリケーション層へ送出するコマンド境界トレイト。
pub trait UiCmd: Clone + Send + Sync + 'static {}

impl UiCmd for () {}

/// フレームやツリー移動を跨いでコントロール状態を識別する固定 ID。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct ControlId(pub u64);

/// コントロール識別子へ変換可能なキー型トレイト。
///
/// 戻り値 `(raw_or_hash, is_stable)` において `is_stable == true` のキーは
/// 親コンテナのスコープハッシュを混ぜず、ツリー階層変化後も同一 `ControlId` を維持します。
pub trait IntoControlKey {
    fn into_control_key(self) -> (u64, bool);
}

impl IntoControlKey for ControlId {
    fn into_control_key(self) -> (u64, bool) {
        (self.0, true)
    }
}

impl IntoControlKey for SignalId {
    fn into_control_key(self) -> (u64, bool) {
        (self.raw() & !SCOPED_ID_TAG_BIT, true)
    }
}

impl<T> IntoControlKey for &Signal<T> {
    fn into_control_key(self) -> (u64, bool) {
        self.id().into_control_key()
    }
}

impl IntoControlKey for &Trigger {
    fn into_control_key(self) -> (u64, bool) {
        self.id().into_control_key()
    }
}

impl IntoControlKey for &AsyncAction {
    fn into_control_key(self) -> (u64, bool) {
        self.id().into_control_key()
    }
}

impl IntoControlKey for &StreamSignal {
    fn into_control_key(self) -> (u64, bool) {
        self.id().into_control_key()
    }
}

impl IntoControlKey for &TextDoc {
    fn into_control_key(self) -> (u64, bool) {
        self.id().into_control_key()
    }
}

impl IntoControlKey for &str {
    fn into_control_key(self) -> (u64, bool) {
        (XxHash64::hash_to_u64(self.as_bytes()), false)
    }
}

impl IntoControlKey for u64 {
    fn into_control_key(self) -> (u64, bool) {
        (self, false)
    }
}

impl IntoControlKey for u32 {
    fn into_control_key(self) -> (u64, bool) {
        (self as u64, false)
    }
}

impl IntoControlKey for usize {
    fn into_control_key(self) -> (u64, bool) {
        (self as u64, false)
    }
}

impl IntoControlKey for (&str, u64) {
    fn into_control_key(self) -> (u64, bool) {
        (
            mix_hash(XxHash64::hash_to_u64(self.0.as_bytes()), self.1),
            false,
        )
    }
}

/// 2 つの 64bit ハッシュ値を決定論的に合成します。
pub(crate) fn mix_hash(a: u64, b: u64) -> u64 {
    let mut x = a ^ b
        .wrapping_add(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(a << 6)
        .wrapping_add(a >> 2);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// 親スコープハッシュとキーから最終的な `ControlId` を解決します。
pub(crate) fn resolve_control_id(scope_salt: u64, key: impl IntoControlKey) -> ControlId {
    let (raw, is_stable) = key.into_control_key();
    if is_stable {
        ControlId(raw)
    } else {
        ControlId(mix_hash(scope_salt, raw) | SCOPED_ID_TAG_BIT)
    }
}

/// スコープハッシュとローカルキーを合成して新しいスコープハッシュを返します。
pub(crate) fn push_scope_salt(parent_salt: u64, key: impl IntoControlKey) -> u64 {
    let (raw, _is_stable) = key.into_control_key();
    mix_hash(parent_salt, raw)
}

/// 安定 `SignalId` 等から衝突しない派生 `ControlId`（スプリッタ等用）を作成します。
pub(crate) fn derive_scoped_id(seed: u64, tag: u64) -> ControlId {
    ControlId(mix_hash(seed, tag) | SCOPED_ID_TAG_BIT)
}

/// コントロールが受け付ける入力感度ビットフラグ。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Sense(pub u16);

impl Sense {
    pub const NONE: Self = Self(0);
    pub const HOVER: Self = Self(1 << 0);
    pub const CLICK: Self = Self(1 << 1);
    pub const DRAG: Self = Self(1 << 2);
    pub const SCROLL: Self = Self(1 << 3);
    pub const KEY_FOCUS: Self = Self(1 << 4);
    pub const CLICK_AND_FOCUS: Self = Self((1 << 1) | (1 << 4));
    pub const CLICK_AND_DRAG: Self = Self((1 << 1) | (1 << 2));

    /// `other` の全ビットを含むかを返します。
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// `other` と 1 ビット以上重なるかを返します。
    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }
}

impl BitOr for Sense {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for Sense {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl BitAnd for Sense {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}

impl BitAndAssign for Sense {
    fn bitand_assign(&mut self, rhs: Self) {
        self.0 &= rhs.0;
    }
}

/// 描画および入力ヒットテストを貫く 4 段 Z オーダーレイヤ。
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LayerId {
    #[default]
    Base = 0,
    Floating = 1,
    Popup = 2,
    Overlay = 3,
}

impl LayerId {
    /// 描画順（奥 → 手前）。
    pub const ALL_ASC: [Self; 4] = [Self::Base, Self::Floating, Self::Popup, Self::Overlay];
    /// ヒットテスト・オクルージョン走査順（手前 → 奥）。
    pub const ALL_DESC: [Self; 4] = [Self::Overlay, Self::Popup, Self::Floating, Self::Base];
}

/// 96 DPI 基準論理ピクセルのサイズ指定。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SizeSpec {
    Fixed {
        w_logical: i32,
        h_logical: i32,
    },
    Fill,
    FillWidth(i32),
    FillHeight(i32),
    Flex {
        weight: u16,
        cross_logical: Option<i32>,
    },
}

/// `SizeSpec` の短縮エイリアス。
pub type Size = SizeSpec;

impl SizeSpec {
    /// 残余領域いっぱいに広がるサイズ指定。
    pub const FILL: Self = Self::Fill;

    /// 固定論理幅・論理高さのサイズ指定を生成します。
    pub const fn fixed(w_logical: i32, h_logical: i32) -> Self {
        Self::Fixed {
            w_logical,
            h_logical,
        }
    }

    /// 幅を親領域いっぱいに広げ、高さを固定論理値にします。
    pub const fn fill_width(h_logical: i32) -> Self {
        Self::FillWidth(h_logical)
    }

    /// 高さを親領域いっぱいに広げ、幅を固定論理値にします。
    pub const fn fill_height(w_logical: i32) -> Self {
        Self::FillHeight(w_logical)
    }

    /// 主軸の比例重み付きサイズ指定を生成します。
    pub const fn flex(weight: u16) -> Self {
        Self::Flex {
            weight,
            cross_logical: None,
        }
    }

    /// 主軸の比例重みと交差軸の固定論理サイズを指定します。
    pub const fn flex_with_cross(weight: u16, cross_logical: i32) -> Self {
        Self::Flex {
            weight,
            cross_logical: Some(cross_logical),
        }
    }
}

/// 枠線幅（物理ピクセル）と色の指定。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BorderSpec {
    pub width_px: u16,
    pub color: ColorBgra8,
}

/// `BorderSpec` の短縮エイリアス。
pub type Border = BorderSpec;

impl Default for BorderSpec {
    fn default() -> Self {
        Self::NONE
    }
}

impl BorderSpec {
    /// 枠線なし。
    pub const NONE: Self = Self {
        width_px: 0,
        color: ColorBgra8::TRANSPARENT,
    };

    /// 物理ピクセル単位の枠線仕様を生成します。
    pub const fn px(width_px: u16, color: ColorBgra8) -> Self {
        Self { width_px, color }
    }
}

/// 親矩形リサイズ時のアンカー固定フラグ。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AnchorFlags(pub u8);

impl Default for AnchorFlags {
    fn default() -> Self {
        Self::TOP_LEFT
    }
}

impl AnchorFlags {
    pub const TOP: Self = Self(1 << 0);
    pub const BOTTOM: Self = Self(1 << 1);
    pub const LEFT: Self = Self(1 << 2);
    pub const RIGHT: Self = Self(1 << 3);
    pub const TOP_LEFT: Self = Self(Self::TOP.0 | Self::LEFT.0);
    pub const TOP_RIGHT: Self = Self(Self::TOP.0 | Self::RIGHT.0);
    pub const BOTTOM_LEFT: Self = Self(Self::BOTTOM.0 | Self::LEFT.0);
    pub const BOTTOM_RIGHT: Self = Self(Self::BOTTOM.0 | Self::RIGHT.0);
    pub const HORIZONTAL_STRETCH: Self = Self(Self::LEFT.0 | Self::RIGHT.0);
    pub const VERTICAL_STRETCH: Self = Self(Self::TOP.0 | Self::BOTTOM.0);
    pub const ALL: Self = Self(Self::TOP.0 | Self::BOTTOM.0 | Self::LEFT.0 | Self::RIGHT.0);

    /// `other` の全ビットを含むかを返します。
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// `other` と 1 ビット以上重なるかを返します。
    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }
}

impl BitOr for AnchorFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for AnchorFlags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl BitAnd for AnchorFlags {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}

impl BitAndAssign for AnchorFlags {
    fn bitand_assign(&mut self, rhs: Self) {
        self.0 &= rhs.0;
    }
}

/// UI 操作から発火可能な統合アクション表現。
pub enum UiAction<'a, C: UiCmd> {
    Cmd(C),
    Trigger(&'a Trigger),
    Async(&'a AsyncAction),
}

/// コマンド・`Trigger`・`AsyncAction` を単一 API へ統一する変換トレイト。
pub trait IntoUiAction<'a, C: UiCmd> {
    fn into_ui_action(self) -> UiAction<'a, C>;

    fn is_action_disabled(&self) -> bool {
        false
    }
}

impl<'a, C: UiCmd> IntoUiAction<'a, C> for C {
    fn into_ui_action(self) -> UiAction<'a, C> {
        UiAction::Cmd(self)
    }
}

impl<'a, C: UiCmd> IntoUiAction<'a, C> for &'a Trigger {
    fn into_ui_action(self) -> UiAction<'a, C> {
        UiAction::Trigger(self)
    }
}

impl<'a, C: UiCmd> IntoUiAction<'a, C> for &'a AsyncAction {
    fn into_ui_action(self) -> UiAction<'a, C> {
        UiAction::Async(self)
    }

    fn is_action_disabled(&self) -> bool {
        self.is_running()
    }
}

/// `Painter::stream_signal` で参照された `StreamSignal` と自動採番スロットの対応。
#[derive(Clone, Debug)]
pub struct StreamBindingRef {
    pub signal: StreamSignal,
    pub assigned_slot: StreamSlotId,
}

/// 1 フレーム分の UI 構築結果（Sub-3 `AppSession` への出力契約）。
#[derive(Debug)]
pub struct UiFrameOutput<C: UiCmd> {
    pub display_list: DisplayList,
    pub emitted_cmds: alloc::vec::Vec<C>,
    pub requested_cursor: CursorIcon,
    pub ime_spot_px: Option<RectPx>,
    pub needs_repaint: bool,
    pub stream_bindings: alloc::vec::Vec<StreamBindingRef>,
}

/// `Ui::control` 呼び出しが返す今フレームの操作応答。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControlResponse {
    pub id: ControlId,
    pub layer: LayerId,
    pub rect: RectPx,
    pub hovered: bool,
    pub active: bool,
    pub has_focus: bool,
    pub clicked: bool,
    pub double_clicked: bool,
    pub secondary_clicked: bool,
    pub dragged: bool,
    pub drag_started: bool,
    pub drag_released: bool,
    pub drag_delta_px: PointPx,
    pub scroll_delta_px: PointPx,
    pub disabled: bool,
}

impl ControlResponse {
    pub(crate) const fn empty(id: ControlId, layer: LayerId, rect: RectPx, disabled: bool) -> Self {
        Self {
            id,
            layer,
            rect,
            hovered: false,
            active: false,
            has_focus: false,
            clicked: false,
            double_clicked: false,
            secondary_clicked: false,
            dragged: false,
            drag_started: false,
            drag_released: false,
            drag_delta_px: PointPx::new(0, 0),
            scroll_delta_px: PointPx::new(0, 0),
            disabled,
        }
    }
}

pub(crate) fn dispatch_action<C: UiCmd>(
    action: UiAction<'_, C>,
    emitted_cmds: &mut alloc::vec::Vec<C>,
) -> bool {
    match action {
        UiAction::Cmd(cmd) => {
            emitted_cmds.push(cmd);
            true
        }
        UiAction::Trigger(tr) => {
            tr.fire();
            true
        }
        UiAction::Async(act) => act.trigger(),
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct HitRegion {
    pub(crate) id: Option<ControlId>,
    pub(crate) rect: RectPx,
    pub(crate) clip: RectPx,
    pub(crate) sense: Sense,
    pub(crate) blocks: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct HitTable {
    pub(crate) base: alloc::vec::Vec<HitRegion>,
    pub(crate) floating: alloc::vec::Vec<HitRegion>,
    pub(crate) popup: alloc::vec::Vec<HitRegion>,
    pub(crate) overlay: alloc::vec::Vec<HitRegion>,
}

impl HitTable {
    pub(crate) fn clear(&mut self) {
        self.base.clear();
        self.floating.clear();
        self.popup.clear();
        self.overlay.clear();
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.base.is_empty()
            && self.floating.is_empty()
            && self.popup.is_empty()
            && self.overlay.is_empty()
    }

    pub(crate) fn get(&self, l: LayerId) -> &alloc::vec::Vec<HitRegion> {
        match l {
            LayerId::Base => &self.base,
            LayerId::Floating => &self.floating,
            LayerId::Popup => &self.popup,
            LayerId::Overlay => &self.overlay,
        }
    }

    pub(crate) fn get_mut(&mut self, l: LayerId) -> &mut alloc::vec::Vec<HitRegion> {
        match l {
            LayerId::Base => &mut self.base,
            LayerId::Floating => &mut self.floating,
            LayerId::Popup => &mut self.popup,
            LayerId::Overlay => &mut self.overlay,
        }
    }

    pub(crate) fn find_eff(&self, target: ControlId) -> Option<RectPx> {
        LayerId::ALL_DESC
            .into_iter()
            .find_map(|l| self.get(l).iter().rev().find(|h| h.id == Some(target)))
            .and_then(|h| h.rect.intersect(&h.clip))
    }
}

/// 半開区間 `[x, x + width) × [y, y + height)` で `pos` が `rect` 内にあるかを `i64` で判定します。
pub(crate) fn rect_contains_point(rect: RectPx, pos: PointPx) -> bool {
    if rect.is_empty() {
        return false;
    }
    let px = pos.x as i64;
    let py = pos.y as i64;
    px >= (rect.x as i64) && px < rect.right() && py >= (rect.y as i64) && py < rect.bottom()
}
