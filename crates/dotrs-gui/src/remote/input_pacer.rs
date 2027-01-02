//! 24B 固定 `RemoteInputEvent` 直列化および `PalEvent` 相互変換。

use alloc::vec::Vec;
use dotrs_gui_pal::{DPI_SCALE_100_Q8_8, KeyCode, KeyMod, MouseButton, PalEvent, PalWindowId};

use crate::error::{GuiError, GuiErrorKind, GuiResult};
use crate::remote::packet::{
    RemoteChannelKind, RemoteMtuConfig, copy_into, packetize_payload, read_u8, read_u16_le,
    read_u32_le, read_u64_le,
};

/// 入力イベント 1 件あたりの固定バイナリ長（バイト）。
pub const REMOTE_INPUT_RECORD_SIZE: usize = 24;

const KNOWN_KEYS: [KeyCode; 63] = [
    KeyCode::Escape,
    KeyCode::Enter,
    KeyCode::Tab,
    KeyCode::Backspace,
    KeyCode::Delete,
    KeyCode::Insert,
    KeyCode::Space,
    KeyCode::Left,
    KeyCode::Right,
    KeyCode::Up,
    KeyCode::Down,
    KeyCode::Home,
    KeyCode::End,
    KeyCode::PageUp,
    KeyCode::PageDown,
    KeyCode::A,
    KeyCode::B,
    KeyCode::C,
    KeyCode::D,
    KeyCode::E,
    KeyCode::F,
    KeyCode::G,
    KeyCode::H,
    KeyCode::I,
    KeyCode::J,
    KeyCode::K,
    KeyCode::L,
    KeyCode::M,
    KeyCode::N,
    KeyCode::O,
    KeyCode::P,
    KeyCode::Q,
    KeyCode::R,
    KeyCode::S,
    KeyCode::T,
    KeyCode::U,
    KeyCode::V,
    KeyCode::W,
    KeyCode::X,
    KeyCode::Y,
    KeyCode::Z,
    KeyCode::Digit0,
    KeyCode::Digit1,
    KeyCode::Digit2,
    KeyCode::Digit3,
    KeyCode::Digit4,
    KeyCode::Digit5,
    KeyCode::Digit6,
    KeyCode::Digit7,
    KeyCode::Digit8,
    KeyCode::Digit9,
    KeyCode::F1,
    KeyCode::F2,
    KeyCode::F3,
    KeyCode::F4,
    KeyCode::F5,
    KeyCode::F6,
    KeyCode::F7,
    KeyCode::F8,
    KeyCode::F9,
    KeyCode::F10,
    KeyCode::F11,
    KeyCode::F12,
];

/// リモート UI 入力イベント（純整数・FPU ゼロ）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteInputEvent {
    PointerMove {
        window_id: u64,
        x_px: i32,
        y_px: i32,
    },
    PointerButton {
        window_id: u64,
        button: u8,
        pressed: bool,
        modifiers: u16,
        x_px: i32,
        y_px: i32,
    },
    PointerWheel {
        window_id: u64,
        /// `PalEvent::MouseWheel` 変換時は `delta_x_q8` をそのまま保持します。
        delta_x_px: i32,
        /// `PalEvent::MouseWheel` 変換時は `delta_y_q8` をそのまま保持します。
        delta_y_px: i32,
        modifiers: u16,
    },
    Key {
        window_id: u64,
        key_code: u16,
        pressed: bool,
        repeat: bool,
        modifiers: u16,
    },
    TextInput {
        window_id: u64,
        ch: char,
    },
    WindowResized {
        window_id: u64,
        width_px: u32,
        height_px: u32,
        dpi_scale_q8_8: u16,
    },
}

impl RemoteInputEvent {
    /// 24 バイト固定 Little-Endian 配列へ直列化します。
    pub fn try_encode_bytes(&self) -> GuiResult<[u8; REMOTE_INPUT_RECORD_SIZE]> {
        let mut out = [0u8; REMOTE_INPUT_RECORD_SIZE];
        let (tag, sub, aux, window_id, a, b) = match *self {
            Self::PointerMove {
                window_id,
                x_px,
                y_px,
            } => (1u8, 0u8, 0u16, window_id, x_px as u32, y_px as u32),
            Self::PointerButton {
                window_id,
                button,
                pressed,
                modifiers,
                x_px,
                y_px,
            } => {
                if button > 0x7F {
                    return Err(err(GuiErrorKind::InvalidHeader, "ボタン番号範囲外"));
                }
                let sub = button | if pressed { 0x80 } else { 0 };
                (2u8, sub, modifiers, window_id, x_px as u32, y_px as u32)
            }
            Self::PointerWheel {
                window_id,
                delta_x_px,
                delta_y_px,
                modifiers,
            } => (
                3u8,
                0u8,
                modifiers,
                window_id,
                delta_x_px as u32,
                delta_y_px as u32,
            ),
            Self::Key {
                window_id,
                key_code,
                pressed,
                repeat,
                modifiers,
            } => {
                let sub = if pressed { 1 } else { 0 } | if repeat { 2 } else { 0 };
                (4u8, sub, modifiers, window_id, key_code as u32, 0u32)
            }
            Self::TextInput { window_id, ch } => (5u8, 0u8, 0u16, window_id, ch as u32, 0u32),
            Self::WindowResized {
                window_id,
                width_px,
                height_px,
                dpi_scale_q8_8,
            } => (6u8, 0u8, dpi_scale_q8_8, window_id, width_px, height_px),
        };
        if let Some(s) = out.get_mut(0) {
            *s = tag;
        }
        if let Some(s) = out.get_mut(1) {
            *s = sub;
        }
        copy_into(&mut out, 2, &aux.to_le_bytes());
        copy_into(&mut out, 4, &window_id.to_le_bytes());
        copy_into(&mut out, 12, &a.to_le_bytes());
        copy_into(&mut out, 16, &b.to_le_bytes());
        Ok(out)
    }

    /// 24 バイトスライスから入力イベントを検証・復元します。
    pub fn try_decode_bytes(bytes: &[u8]) -> GuiResult<Self> {
        let s = bytes
            .get(..REMOTE_INPUT_RECORD_SIZE)
            .ok_or(err(GuiErrorKind::TruncatedData, "入力レコード不足"))?;
        let tag = read_u8(s, 0)?;
        let sub = read_u8(s, 1)?;
        let aux = read_u16_le(s, 2)?;
        let window_id = read_u64_le(s, 4)?;
        let a = read_u32_le(s, 12)?;
        let b = read_u32_le(s, 16)?;
        if read_u32_le(s, 20)? != 0 {
            return Err(err(GuiErrorKind::InvalidHeader, "予約領域が非ゼロ"));
        }
        match tag {
            1 => Ok(Self::PointerMove {
                window_id,
                x_px: a as i32,
                y_px: b as i32,
            }),
            2 => Ok(Self::PointerButton {
                window_id,
                button: sub & 0x7F,
                pressed: (sub & 0x80) != 0,
                modifiers: aux,
                x_px: a as i32,
                y_px: b as i32,
            }),
            3 => Ok(Self::PointerWheel {
                window_id,
                delta_x_px: a as i32,
                delta_y_px: b as i32,
                modifiers: aux,
            }),
            4 => {
                if a > (u16::MAX as u32) {
                    return Err(err(GuiErrorKind::InvalidHeader, "キーコード範囲外"));
                }
                Ok(Self::Key {
                    window_id,
                    key_code: a as u16,
                    pressed: (sub & 1) != 0,
                    repeat: (sub & 2) != 0,
                    modifiers: aux,
                })
            }
            5 => Ok(Self::TextInput {
                window_id,
                ch: char::from_u32(a).ok_or(err(GuiErrorKind::InvalidHeader, "不正 Unicode 値"))?,
            }),
            6 => Ok(Self::WindowResized {
                window_id,
                width_px: a,
                height_px: b,
                dpi_scale_q8_8: aux,
            }),
            _ => Err(err(GuiErrorKind::InvalidHeader, "未知入力イベント種別")),
        }
    }

    /// `PalEvent` から `RemoteInputEvent` へ変換します（対象外イベントは `None`）。
    pub fn from_pal_event(ev: &PalEvent) -> Option<Self> {
        match *ev {
            PalEvent::MouseMove {
                window, x_px, y_px, ..
            } => Some(Self::PointerMove {
                window_id: pack_window_id(window),
                x_px,
                y_px,
            }),
            PalEvent::MouseDown {
                window,
                button,
                x_px,
                y_px,
                modifiers,
            } => Some(Self::PointerButton {
                window_id: pack_window_id(window),
                button: mouse_button_to_u8(button),
                pressed: true,
                modifiers: modifiers.0 as u16,
                x_px,
                y_px,
            }),
            PalEvent::MouseUp {
                window,
                button,
                x_px,
                y_px,
                modifiers,
            } => Some(Self::PointerButton {
                window_id: pack_window_id(window),
                button: mouse_button_to_u8(button),
                pressed: false,
                modifiers: modifiers.0 as u16,
                x_px,
                y_px,
            }),
            PalEvent::MouseWheel {
                window,
                delta_x_q8,
                delta_y_q8,
                modifiers,
            } => Some(Self::PointerWheel {
                window_id: pack_window_id(window),
                delta_x_px: delta_x_q8,
                delta_y_px: delta_y_q8,
                modifiers: modifiers.0 as u16,
            }),
            PalEvent::KeyDown {
                window,
                key,
                modifiers,
                repeat,
            } => Some(Self::Key {
                window_id: pack_window_id(window),
                key_code: key_code_to_u16(key),
                pressed: true,
                repeat,
                modifiers: modifiers.0 as u16,
            }),
            PalEvent::KeyUp {
                window,
                key,
                modifiers,
            } => Some(Self::Key {
                window_id: pack_window_id(window),
                key_code: key_code_to_u16(key),
                pressed: false,
                repeat: false,
                modifiers: modifiers.0 as u16,
            }),
            PalEvent::TextInput { window, ch } => Some(Self::TextInput {
                window_id: pack_window_id(window),
                ch,
            }),
            PalEvent::Resized {
                window,
                width_px,
                height_px,
            } => Some(Self::WindowResized {
                window_id: pack_window_id(window),
                width_px,
                height_px,
                dpi_scale_q8_8: DPI_SCALE_100_Q8_8,
            }),
            _ => None,
        }
    }

    /// `RemoteInputEvent` を `PalEvent` へ復元します。
    pub fn to_pal_event(&self) -> Option<PalEvent> {
        match *self {
            Self::PointerMove {
                window_id,
                x_px,
                y_px,
            } => Some(PalEvent::MouseMove {
                window: unpack_window_id(window_id),
                x_px,
                y_px,
                modifiers: KeyMod::NONE,
            }),
            Self::PointerButton {
                window_id,
                button,
                pressed,
                modifiers,
                x_px,
                y_px,
            } => {
                let button = mouse_button_from_u8(button)?;
                let modifiers = KeyMod((modifiers & 0x0F) as u8);
                let window = unpack_window_id(window_id);
                if pressed {
                    Some(PalEvent::MouseDown {
                        window,
                        button,
                        x_px,
                        y_px,
                        modifiers,
                    })
                } else {
                    Some(PalEvent::MouseUp {
                        window,
                        button,
                        x_px,
                        y_px,
                        modifiers,
                    })
                }
            }
            Self::PointerWheel {
                window_id,
                delta_x_px,
                delta_y_px,
                modifiers,
            } => Some(PalEvent::MouseWheel {
                window: unpack_window_id(window_id),
                delta_x_q8: delta_x_px,
                delta_y_q8: delta_y_px,
                modifiers: KeyMod((modifiers & 0x0F) as u8),
            }),
            Self::Key {
                window_id,
                key_code,
                pressed,
                repeat,
                modifiers,
            } => {
                let window = unpack_window_id(window_id);
                let key = key_code_from_u16(key_code);
                let modifiers = KeyMod((modifiers & 0x0F) as u8);
                if pressed {
                    Some(PalEvent::KeyDown {
                        window,
                        key,
                        modifiers,
                        repeat,
                    })
                } else {
                    Some(PalEvent::KeyUp {
                        window,
                        key,
                        modifiers,
                    })
                }
            }
            Self::TextInput { window_id, ch } => Some(PalEvent::TextInput {
                window: unpack_window_id(window_id),
                ch,
            }),
            Self::WindowResized {
                window_id,
                width_px,
                height_px,
                ..
            } => Some(PalEvent::Resized {
                window: unpack_window_id(window_id),
                width_px,
                height_px,
            }),
        }
    }
}

/// 入力イベント列を MTU 内の `DGUIRP` データグラム列へ直列化します。
pub fn try_encode_input_datagrams(
    frame_seq: u32,
    events: &[RemoteInputEvent],
    mtu: RemoteMtuConfig,
) -> GuiResult<Vec<Vec<u8>>> {
    let total = events
        .len()
        .checked_mul(REMOTE_INPUT_RECORD_SIZE)
        .ok_or(err(GuiErrorKind::QuotaExceeded, "入力長桁あふれ"))?;
    let mut payload = Vec::with_capacity(total);
    for ev in events {
        payload.extend_from_slice(&ev.try_encode_bytes()?);
    }
    let mut out = Vec::new();
    packetize_payload(
        RemoteChannelKind::InputEvent,
        frame_seq,
        0,
        &payload,
        mtu,
        &mut out,
    )?;
    Ok(out)
}

/// `InputEvent` チャネルペイロードを入力イベント列へ復元します。
pub fn try_decode_input_payload(payload: &[u8]) -> GuiResult<Vec<RemoteInputEvent>> {
    if payload.len() % REMOTE_INPUT_RECORD_SIZE != 0 {
        return Err(err(GuiErrorKind::InvalidAlignment, "非 24B 倍数"));
    }
    let mut out = Vec::with_capacity(payload.len() / REMOTE_INPUT_RECORD_SIZE);
    for chunk in payload.chunks_exact(REMOTE_INPUT_RECORD_SIZE) {
        out.push(RemoteInputEvent::try_decode_bytes(chunk)?);
    }
    Ok(out)
}

const fn pack_window_id(w: PalWindowId) -> u64 {
    (w.index as u64) | ((w.generation as u64) << 32)
}

const fn unpack_window_id(id: u64) -> PalWindowId {
    PalWindowId::from_parts(id as u32, (id >> 32) as u32)
}

const fn mouse_button_to_u8(btn: MouseButton) -> u8 {
    match btn {
        MouseButton::Left => 1,
        MouseButton::Right => 2,
        MouseButton::Middle => 3,
        MouseButton::X1 => 4,
        MouseButton::X2 => 5,
    }
}

const fn mouse_button_from_u8(val: u8) -> Option<MouseButton> {
    match val {
        1 => Some(MouseButton::Left),
        2 => Some(MouseButton::Right),
        3 => Some(MouseButton::Middle),
        4 => Some(MouseButton::X1),
        5 => Some(MouseButton::X2),
        _ => None,
    }
}

fn key_code_to_u16(key: KeyCode) -> u16 {
    if let KeyCode::Unknown(raw) = key {
        return raw;
    }
    for (idx, &known) in KNOWN_KEYS.iter().enumerate() {
        if known == key {
            return (idx as u16).saturating_add(1);
        }
    }
    0
}

fn key_code_from_u16(val: u16) -> KeyCode {
    if val == 0 {
        return KeyCode::Unknown(0);
    }
    match KNOWN_KEYS.get((val as usize).saturating_sub(1)) {
        Some(&key) => key,
        None => KeyCode::Unknown(val),
    }
}

const fn err(kind: GuiErrorKind, msg: &'static str) -> GuiError {
    GuiError::from_static(kind, msg)
}
