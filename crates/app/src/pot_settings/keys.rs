//! PotPlayer's own keys and mouse actions.
//!
//! `MainShortCutList` and `PlayShortCutList` hold a text for each key the
//! user set, `72,2,10369,0`: the virtual key, the modifiers (Shift 1, Ctrl
//! 2, Alt 4, added up), the command's number and whether the key works
//! while another window has the keyboard. The numbers are those of
//! PotPlayer's menus, which `Action::from_potplayer_id` knows.
//!
//! The mouse page writes the index of the chosen entry; the first one is
//! the gesture's own default.

use serde_json::json;

use super::parts::Part;
use super::{Group, Raw, Reason, Stored};
use crate::action::{Action, ListAction};
use crate::input::{Key, KeyChord};

/// The main window's keys and the playlist's.
pub(super) fn keys(stored: &Stored, parts: &mut Vec<Part>) {
    for (section, field) in [
        ("MainShortCutList", "keys"),
        ("PlayShortCutList", "playlist-keys"),
    ] {
        let mut rows: Vec<(u32, &Raw)> = stored
            .section(section)
            .filter_map(|(name, raw)| Some((name.parse().ok()?, raw)))
            .collect();
        rows.sort_unstable_by_key(|(number, _)| *number);
        let first = parts.len();
        for (_, raw) in rows {
            // The list ends with an empty text.
            let Some(text) = raw.text().filter(|text| !text.is_empty()) else {
                continue;
            };
            let Some((chord, command)) = key(text) else {
                let name = text.chars().take(40).collect();
                parts.push(Part {
                    name,
                    ..Part::new(Group::Keys, "", field, Err(Reason::Unexpected))
                });
                continue;
            };
            let path = format!("{field}.{chord}");
            // A key named twice works as its first row says.
            if parts[first..].iter().any(|part| part.path == path) {
                continue;
            }
            let action = if field == "keys" {
                Action::from_potplayer_id(command).map(Action::name)
            } else {
                ListAction::from_potplayer_id(command).map(ListAction::name)
            };
            let value = action.map(|name| json!(name)).ok_or(Reason::NoCounterpart);
            parts.push(Part::new(Group::Keys, &chord.to_string(), &path, value));
        }
    }
}

/// A row's key and command.
fn key(text: &str) -> Option<(KeyChord, u32)> {
    let mut numbers = text.split(',').map(|number| number.trim().parse::<u32>());
    let mut next = || numbers.next()?.ok();
    let (code, modifiers, command) = (next()?, next()?, next()?);
    if modifiers > 7 {
        return None;
    }
    let chord = KeyChord {
        shift: modifiers & 1 != 0,
        ctrl: modifiers & 2 != 0,
        alt: modifiers & 4 != 0,
        key: virtual_key(u16::try_from(code).ok()?)?,
    };
    Some((chord, command))
}

/// The key of a Windows virtual key code; signs as on a US keyboard, which
/// is how PotPlayer's own table names them.
fn virtual_key(code: u16) -> Option<Key> {
    let low = u8::try_from(code).ok()?;
    Some(match low {
        b'0'..=b'9' | b'A'..=b'Z' => Key::Char(low.into()),
        0x60..=0x69 => Key::Numpad(low - 0x60),
        0x70..=0x87 => Key::F(low - 0x6f),
        0x08 => Key::Backspace,
        0x09 => Key::Tab,
        0x0d => Key::Enter,
        0x13 => Key::Pause,
        0x1b => Key::Escape,
        0x20 => Key::Space,
        0x21 => Key::PageUp,
        0x22 => Key::PageDown,
        0x23 => Key::End,
        0x24 => Key::Home,
        0x25 => Key::Left,
        0x26 => Key::Up,
        0x27 => Key::Right,
        0x28 => Key::Down,
        0x2c => Key::PrintScreen,
        0x2d => Key::Insert,
        0x2e => Key::Delete,
        0x6a => Key::NumpadMultiply,
        0x6b => Key::NumpadAdd,
        0x6d => Key::NumpadSubtract,
        0x6e => Key::NumpadDecimal,
        0x6f => Key::NumpadDivide,
        0x91 => Key::ScrollLock,
        0xa6 => Key::BrowserBack,
        0xa7 => Key::BrowserForward,
        0xad => Key::VolumeMute,
        0xae => Key::VolumeDown,
        0xaf => Key::VolumeUp,
        0xb0 => Key::MediaNext,
        0xb1 => Key::MediaPrevious,
        0xb2 => Key::MediaStop,
        0xb3 => Key::MediaPlayPause,
        0xba => Key::Punct(';'),
        0xbb => Key::Punct('='),
        0xbc => Key::Punct(','),
        0xbd => Key::Punct('-'),
        0xbe => Key::Punct('.'),
        0xbf => Key::Punct('/'),
        0xc0 => Key::Punct('`'),
        0xdb => Key::Punct('['),
        0xdc => Key::Punct('\\'),
        0xdd => Key::Punct(']'),
        0xde => Key::Punct('\''),
        // Mouse buttons, modifiers alone and codes Windows gives nobody.
        0..=0x07 | 0x10..=0x12 | 0x5b..=0x5d | 0xa0..=0xa5 | 0xff => return None,
        other => Key::Other(other.into()),
    })
}
