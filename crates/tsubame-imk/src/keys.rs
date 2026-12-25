//! A macOS key event, as InputMethodKit hands it over, translated into the
//! state machine's [`KeyEvent`].
//!
//! The Swift layer passes three things of an `NSEvent`: its virtual key
//! code (`keyCode`, the key's place on the keyboard), its modifier flags
//! (`modifierFlags.rawValue`), and the characters the keyboard layout
//! produces for it with Shift and Caps Lock alone
//! (`characters(byApplyingModifiers:)`), which is what [`Key::Char`] holds.

use tsubame_frontend::kana_input::Arrangement;
use tsubame_frontend::{Key, KeyEvent};

/// The bits of `NSEvent.ModifierFlags`.
pub mod flags {
    /// Caps Lock is on.
    pub const CAPS_LOCK: u64 = 1 << 16;
    /// Shift.
    pub const SHIFT: u64 = 1 << 17;
    /// Control.
    pub const CONTROL: u64 = 1 << 18;
    /// Option.
    pub const OPTION: u64 = 1 << 19;
    /// Command.
    pub const COMMAND: u64 = 1 << 20;
    /// A key of the number pad.
    pub const NUMERIC_PAD: u64 = 1 << 21;
    /// The Fn key, which macOS also sets for the arrow keys and the
    /// function keys.
    pub const FUNCTION: u64 = 1 << 23;
}

/// Virtual key codes (Carbon's `kVK_*` in `Events.h`), by the key's place
/// on the keyboard.
pub mod code {
    #![allow(missing_docs)]
    pub const RETURN: u16 = 0x24;
    pub const TAB: u16 = 0x30;
    pub const SPACE: u16 = 0x31;
    pub const DELETE: u16 = 0x33;
    pub const ESCAPE: u16 = 0x35;
    pub const CAPS_LOCK: u16 = 0x39;
    pub const KEYPAD_ENTER: u16 = 0x4C;
    pub const JIS_YEN: u16 = 0x5D;
    pub const JIS_UNDERSCORE: u16 = 0x5E;
    pub const JIS_EISU: u16 = 0x66;
    pub const JIS_KANA: u16 = 0x68;
    pub const HELP: u16 = 0x72;
    pub const HOME: u16 = 0x73;
    pub const PAGE_UP: u16 = 0x74;
    pub const FORWARD_DELETE: u16 = 0x75;
    pub const END: u16 = 0x77;
    pub const PAGE_DOWN: u16 = 0x79;
    pub const LEFT: u16 = 0x7B;
    pub const RIGHT: u16 = 0x7C;
    pub const DOWN: u16 = 0x7D;
    pub const UP: u16 = 0x7E;
    /// F1 to F20, in order.
    pub const FUNCTION_KEYS: [u16; 20] = [
        0x7A, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6D, 0x67, 0x6F, 0x69, 0x6B, 0x71,
        0x6A, 0x40, 0x4F, 0x50, 0x5A,
    ];
    /// Shift, Control, Option, Command (each side), Fn.
    pub const MODIFIERS: [u16; 9] = [0x38, 0x3C, 0x3B, 0x3E, 0x3A, 0x3D, 0x37, 0x36, 0x3F];
}

/// What a key event is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Translated {
    /// A key for the state machine.
    Key(KeyEvent),
    /// A key held with Command: the application's shortcut. What is being
    /// composed is committed first, and the key goes to the application.
    Shortcut,
    /// Nothing the state machine knows: a modifier on its own, a key with
    /// no character. It goes to the application.
    Other,
}

/// The keyboard's arrangement, for kana input: the kana are printed on a
/// Japanese (JIS) keyboard where Windows' Japanese layout has them, and
/// on an ANSI or ISO keyboard where its 101/102-key arrangement has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keyboard {
    /// `KBGetLayoutType` says JIS.
    Jis,
    /// ANSI or ISO.
    Other,
}

/// Translates a key press. `kana`: whether kana input is in use
/// ([`tsubame_frontend::Machine::wants_kana`]).
pub fn translate(
    code: u16,
    modifiers: u64,
    chars: &str,
    keyboard: Keyboard,
    kana: bool,
) -> Translated {
    if modifiers & flags::COMMAND != 0 {
        return Translated::Shortcut;
    }
    let Some(key) = key(code, chars) else {
        return Translated::Other;
    };
    let shift = modifiers & flags::SHIFT != 0;
    let ctrl = modifiers & flags::CONTROL != 0;
    let alt = modifiers & flags::OPTION != 0;
    let kana = if kana && !ctrl && !alt && modifiers & flags::NUMERIC_PAD == 0 {
        scan_code(code).and_then(|scan| kana_at(scan, shift, keyboard))
    } else {
        None
    };
    Translated::Key(KeyEvent {
        key,
        shift,
        ctrl,
        alt,
        kana,
    })
}

/// The key, by its code; a key that types a character by what it types.
fn key(code: u16, chars: &str) -> Option<Key> {
    let named = match code {
        code::RETURN | code::KEYPAD_ENTER => Key::Enter,
        code::TAB => Key::Tab,
        code::SPACE => Key::Space,
        code::DELETE => Key::Backspace,
        code::ESCAPE => Key::Escape,
        code::FORWARD_DELETE => Key::Delete,
        // A PC keyboard's Insert arrives as Help.
        code::HELP => Key::Insert,
        code::HOME => Key::Home,
        code::END => Key::End,
        code::PAGE_UP => Key::PageUp,
        code::PAGE_DOWN => Key::PageDown,
        code::LEFT => Key::Left,
        code::RIGHT => Key::Right,
        code::UP => Key::Up,
        code::DOWN => Key::Down,
        // On a Mac, 英数 and かな choose the input mode rather than toggle
        // it: what a key table calls OFF and ON.
        code::JIS_EISU => Key::ModeOff,
        code::JIS_KANA => Key::ModeOn,
        code::CAPS_LOCK => Key::CapsLock,
        code if code::MODIFIERS.contains(&code) => Key::Modifier,
        code => match code::FUNCTION_KEYS.iter().position(|&f| f == code) {
            Some(5) => Key::Hiragana,
            Some(6) => Key::Katakana,
            Some(7) => Key::HalfKatakana,
            Some(8) => Key::FullAlphanumeric,
            Some(9) => Key::HalfAlphanumeric,
            Some(index) => Key::Function(index as u8 + 1),
            None => return character(chars).map(Key::Char),
        },
    };
    Some(named)
}

/// The one character a key types, if it types one that is not a control
/// character.
fn character(chars: &str) -> Option<char> {
    let mut iter = chars.chars();
    let c = iter.next()?;
    if iter.next().is_some() || c.is_control() {
        return None;
    }
    // The private-use characters AppKit gives keys without a character
    // (`NSUpArrowFunctionKey` and the like) are not text.
    if ('\u{F700}'..='\u{F8FF}').contains(&c) {
        return None;
    }
    Some(c)
}

/// The scan code (set 1, as Windows reports it) of the key at the same
/// place on a PC keyboard: the kana tables are written by scan code.
fn scan_code(code: u16) -> Option<u32> {
    let scan = match code {
        // The digit row.
        0x12 => 0x02,
        0x13 => 0x03,
        0x14 => 0x04,
        0x15 => 0x05,
        0x17 => 0x06,
        0x16 => 0x07,
        0x1A => 0x08,
        0x1C => 0x09,
        0x19 => 0x0A,
        0x1D => 0x0B,
        0x1B => 0x0C, // - (ほ)
        0x18 => 0x0D, // = on ANSI, ^ on JIS (へ)
        code::JIS_YEN => 0x7D,
        0x32 => 0x29, // ` on ANSI (ろ in the 101-key arrangement)
        // Q to P, then [ and ] (@ and [ on JIS).
        0x0C => 0x10,
        0x0D => 0x11,
        0x0E => 0x12,
        0x0F => 0x13,
        0x11 => 0x14,
        0x10 => 0x15,
        0x20 => 0x16,
        0x22 => 0x17,
        0x1F => 0x18,
        0x23 => 0x19,
        0x21 => 0x1A,
        0x1E => 0x1B,
        // A to L, then ; ' and \ (; : and ] on JIS).
        0x00 => 0x1E,
        0x01 => 0x1F,
        0x02 => 0x20,
        0x03 => 0x21,
        0x05 => 0x22,
        0x04 => 0x23,
        0x26 => 0x24,
        0x28 => 0x25,
        0x25 => 0x26,
        0x29 => 0x27,
        0x27 => 0x28,
        0x2A => 0x2B,
        // The ISO key right of the left Shift, Z to M, then , . / and the
        // ろ key of JIS.
        0x0A => 0x56,
        0x06 => 0x2C,
        0x07 => 0x2D,
        0x08 => 0x2E,
        0x09 => 0x2F,
        0x0B => 0x30,
        0x2D => 0x31,
        0x2E => 0x32,
        0x2B => 0x33,
        0x2F => 0x34,
        0x2C => 0x35,
        code::JIS_UNDERSCORE => 0x73,
        _ => return None,
    };
    Some(scan)
}

/// The kana on the key at `scan` for this keyboard.
fn kana_at(scan: u32, shift: bool, keyboard: Keyboard) -> Option<char> {
    match keyboard {
        Keyboard::Jis => Arrangement::Jis.kana(scan, shift),
        Keyboard::Other => Arrangement::Us.kana(scan, shift),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(code: u16, chars: &str) -> Translated {
        translate(code, 0, chars, Keyboard::Other, false)
    }

    #[test]
    fn letters_are_what_the_layout_types() {
        assert_eq!(
            plain(0x00, "a"),
            Translated::Key(KeyEvent::plain(Key::Char('a')))
        );
        let shifted = translate(0x00, flags::SHIFT, "A", Keyboard::Other, false);
        assert_eq!(shifted, Translated::Key(KeyEvent::shifted(Key::Char('A'))));
        // Control does not change the character (the Swift layer applies
        // Shift and Caps Lock only).
        let Translated::Key(event) = translate(0x26, flags::CONTROL, "j", Keyboard::Other, false)
        else {
            panic!("a key");
        };
        assert_eq!((event.key, event.ctrl), (Key::Char('j'), true));
    }

    #[test]
    fn named_keys_go_by_their_place() {
        for (code, key) in [
            (code::RETURN, Key::Enter),
            (code::KEYPAD_ENTER, Key::Enter),
            (code::SPACE, Key::Space),
            (code::DELETE, Key::Backspace),
            (code::FORWARD_DELETE, Key::Delete),
            (code::ESCAPE, Key::Escape),
            (code::LEFT, Key::Left),
            (code::DOWN, Key::Down),
            (code::JIS_EISU, Key::ModeOff),
            (code::JIS_KANA, Key::ModeOn),
            (0x61, Key::Hiragana),
            (0x6D, Key::HalfAlphanumeric),
            (0x7A, Key::Function(1)),
            (0x5A, Key::Function(20)),
            (0x38, Key::Modifier),
        ] {
            // AppKit gives the arrows and the like a private-use character,
            // and Return a control character: neither decides the key.
            assert_eq!(
                plain(code, "\u{F702}"),
                Translated::Key(KeyEvent::plain(key)),
                "{code:#x}"
            );
            assert_eq!(
                plain(code, "\r"),
                Translated::Key(KeyEvent::plain(key)),
                "{code:#x}"
            );
        }
    }

    #[test]
    fn command_is_the_applications_and_a_key_without_a_character_is_left_alone() {
        assert_eq!(
            translate(0x08, flags::COMMAND, "c", Keyboard::Other, false),
            Translated::Shortcut
        );
        assert_eq!(plain(0x00, ""), Translated::Other);
        assert_eq!(plain(0x00, "\u{F704}"), Translated::Other);
        assert_eq!(plain(0x00, "ab"), Translated::Other);
    }

    #[test]
    fn kana_input_types_the_kana_printed_on_the_key() {
        let kana = |code, modifiers, keyboard| match translate(code, modifiers, "x", keyboard, true)
        {
            Translated::Key(event) => event.kana,
            other => panic!("{other:?}"),
        };
        // A is ち, Shift+Z is っ, on both arrangements.
        assert_eq!(kana(0x00, 0, Keyboard::Jis), Some('ち'));
        assert_eq!(kana(0x06, flags::SHIFT, Keyboard::Other), Some('っ'));
        // The keys only a JIS keyboard has: ¥ is ー, the one left of the
        // right Shift is ろ.
        assert_eq!(kana(code::JIS_YEN, 0, Keyboard::Jis), Some('ー'));
        assert_eq!(kana(code::JIS_UNDERSCORE, 0, Keyboard::Jis), Some('ろ'));
        // ` is ろ on an ANSI keyboard.
        assert_eq!(kana(0x32, 0, Keyboard::Other), Some('ろ'));
        // Not with Control or Option, and not on the number pad.
        assert_eq!(kana(0x00, flags::CONTROL, Keyboard::Jis), None);
        assert_eq!(kana(0x00, flags::OPTION, Keyboard::Jis), None);
        assert_eq!(kana(0x53, flags::NUMERIC_PAD, Keyboard::Jis), None);
        // And never when kana input is off.
        let Translated::Key(event) = translate(0x00, 0, "a", Keyboard::Jis, false) else {
            panic!("a key");
        };
        assert_eq!(event.kana, None);
    }

    #[test]
    fn every_letter_and_digit_key_has_a_place_on_a_pc_keyboard() {
        for code in (0x00..=0x2F).filter(|&c| c != code::RETURN) {
            assert!(scan_code(code).is_some(), "{code:#x}");
        }
    }
}
