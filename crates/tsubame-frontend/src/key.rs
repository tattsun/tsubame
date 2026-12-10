//! Keys as the state machine sees them, and the translation from Windows
//! virtual-key codes.
//!
//! The translation is plain arithmetic on numbers (a virtual-key code, the
//! modifier state and the character the keyboard layout produces), so it
//! lives here, where it is tested on every platform, and not in the text
//! service.

/// What a key means to the composition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A key that types a character: letters, digits, punctuation. The
    /// character is what the keyboard layout produces with the current Shift
    /// and Caps Lock state, ignoring Ctrl and Alt.
    Char(char),
    /// The space bar.
    Space,
    /// Return or the keypad's Enter.
    Enter,
    /// Escape.
    Escape,
    /// Backspace.
    Backspace,
    /// Tab.
    Tab,
    /// Delete.
    Delete,
    /// Cursor left.
    Left,
    /// Cursor right.
    Right,
    /// Cursor up.
    Up,
    /// Cursor down.
    Down,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// Home.
    Home,
    /// End.
    End,
    /// The convert key of a Japanese keyboard (変換).
    Convert,
    /// The non-convert key of a Japanese keyboard (無変換).
    NonConvert,
    /// F6 (or Ctrl+U): write the reading in hiragana.
    Hiragana,
    /// F7 (or Ctrl+I): write the reading in katakana.
    Katakana,
    /// F8 (or Ctrl+O): write the reading in half-width katakana.
    HalfKatakana,
    /// F9 (or Ctrl+P): write the typed keys as full-width letters.
    FullAlphanumeric,
    /// F10 (or Ctrl+T): write the typed keys as they are.
    HalfAlphanumeric,
    /// Switch between Japanese and direct input (半角/全角, or Alt+` on a
    /// keyboard without that key).
    ToggleMode,
    /// Switch to Japanese input.
    ModeOn,
    /// Switch to direct input.
    ModeOff,
    /// Reconversion (再変換) as an action of its own, for key bindings
    /// that put it somewhere else than 変換 (ATOK's Shift+変換, Kotoeri's
    /// Ctrl+Shift+R). No key produces it in the bindings of this crate:
    /// there 変換 with nothing composed reconverts.
    Reconvert,
    /// Shift, Ctrl, Alt, the Windows keys and the lock keys on their own.
    Modifier,
    /// Any other key: function keys, media keys, keys the input method has
    /// no use for. Never eaten.
    Other,
}

/// A key press with its modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    /// The key.
    pub key: Key,
    /// Whether Shift is held.
    pub shift: bool,
    /// Whether Ctrl is held.
    pub ctrl: bool,
    /// Whether Alt is held.
    pub alt: bool,
}

impl KeyEvent {
    /// A key without modifiers.
    pub const fn plain(key: Key) -> KeyEvent {
        KeyEvent {
            key,
            shift: false,
            ctrl: false,
            alt: false,
        }
    }

    /// A key with Shift held.
    pub const fn shifted(key: Key) -> KeyEvent {
        KeyEvent {
            key,
            shift: true,
            ctrl: false,
            alt: false,
        }
    }
}

/// A key press as Windows reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawKey {
    /// The virtual-key code (the `WPARAM` of `WM_KEYDOWN`).
    pub vk: u32,
    /// Whether Shift is held.
    pub shift: bool,
    /// Whether Ctrl is held.
    pub ctrl: bool,
    /// Whether Alt is held.
    pub alt: bool,
    /// The character the keyboard layout produces for this key with the
    /// current Shift and lock state, computed as if Ctrl and Alt were not
    /// held; `None` if the key types nothing.
    pub character: Option<char>,
}

/// Windows virtual-key codes used by [`translate`].
pub mod vk {
    #![allow(missing_docs)]
    pub const BACK: u32 = 0x08;
    pub const TAB: u32 = 0x09;
    pub const RETURN: u32 = 0x0D;
    pub const SHIFT: u32 = 0x10;
    pub const CONTROL: u32 = 0x11;
    pub const MENU: u32 = 0x12;
    pub const PAUSE: u32 = 0x13;
    pub const CAPITAL: u32 = 0x14;
    pub const KANA: u32 = 0x15;
    pub const IME_ON: u32 = 0x16;
    pub const KANJI: u32 = 0x19;
    pub const IME_OFF: u32 = 0x1A;
    pub const ESCAPE: u32 = 0x1B;
    pub const CONVERT: u32 = 0x1C;
    pub const NONCONVERT: u32 = 0x1D;
    pub const SPACE: u32 = 0x20;
    pub const PRIOR: u32 = 0x21;
    pub const NEXT: u32 = 0x22;
    pub const END: u32 = 0x23;
    pub const HOME: u32 = 0x24;
    pub const LEFT: u32 = 0x25;
    pub const UP: u32 = 0x26;
    pub const RIGHT: u32 = 0x27;
    pub const DOWN: u32 = 0x28;
    pub const DELETE: u32 = 0x2E;
    pub const LWIN: u32 = 0x5B;
    pub const RWIN: u32 = 0x5C;
    pub const F6: u32 = 0x75;
    pub const F7: u32 = 0x76;
    pub const F8: u32 = 0x77;
    pub const F9: u32 = 0x78;
    pub const F10: u32 = 0x79;
    pub const NUMLOCK: u32 = 0x90;
    pub const SCROLL: u32 = 0x91;
    pub const LSHIFT: u32 = 0xA0;
    pub const RMENU: u32 = 0xA5;
    /// The key left of `1` on a US keyboard (`` ` ``).
    pub const OEM_3: u32 = 0xC0;
    /// The key the system reports while an input method is processing one.
    pub const PROCESSKEY: u32 = 0xE5;
    /// Carries a character injected with `SendInput`.
    pub const PACKET: u32 = 0xE7;
    /// 英数 on a Japanese keyboard.
    pub const DBE_ALPHANUMERIC: u32 = 0xF0;
    /// カタカナ on a Japanese keyboard.
    pub const DBE_KATAKANA: u32 = 0xF1;
    /// ひらがな on a Japanese keyboard.
    pub const DBE_HIRAGANA: u32 = 0xF2;
    /// 半角/全角 on a Japanese keyboard, in one of its two states.
    pub const DBE_SBCSCHAR: u32 = 0xF3;
    /// 半角/全角 on a Japanese keyboard, in the other state.
    pub const DBE_DBCSCHAR: u32 = 0xF4;
}

/// The letter keys that, with Ctrl, stand in for keys a keyboard may not
/// have within reach: the customary alternatives of Japanese input methods
/// on Windows. Outside a composition the state machine leaves them, like
/// every Ctrl combination, to the application.
fn with_ctrl(vk: u32) -> Option<Key> {
    Some(match vk {
        0x48 => Key::Backspace,        // H
        0x4D => Key::Enter,            // M
        0x55 => Key::Hiragana,         // U
        0x49 => Key::Katakana,         // I
        0x4F => Key::HalfKatakana,     // O
        0x50 => Key::FullAlphanumeric, // P
        0x54 => Key::HalfAlphanumeric, // T
        _ => return None,
    })
}

/// Turns a Windows key press into what it means to the composition.
pub fn translate(raw: RawKey) -> KeyEvent {
    // Ctrl with Alt is AltGr on many layouts: not a Ctrl combination.
    let stand_in = if raw.ctrl && !raw.alt && !raw.shift {
        with_ctrl(raw.vk)
    } else {
        None
    };
    let key = stand_in.unwrap_or_else(|| match raw.vk {
        vk::SHIFT
        | vk::CONTROL
        | vk::MENU
        | vk::CAPITAL
        | vk::KANA
        | vk::LWIN
        | vk::RWIN
        | vk::NUMLOCK
        | vk::SCROLL
        | vk::PAUSE
        | vk::LSHIFT..=vk::RMENU => Key::Modifier,
        vk::KANJI | vk::DBE_SBCSCHAR | vk::DBE_DBCSCHAR => Key::ToggleMode,
        // On a keyboard without the 半角/全角 key, Alt+` is the customary
        // way to press it. Layouts that know this report it as VK_KANJI;
        // this covers the ones that do not.
        vk::OEM_3 if raw.alt && !raw.ctrl => Key::ToggleMode,
        vk::IME_ON | vk::DBE_HIRAGANA | vk::DBE_KATAKANA => Key::ModeOn,
        vk::IME_OFF | vk::DBE_ALPHANUMERIC => Key::ModeOff,
        vk::CONVERT => Key::Convert,
        vk::NONCONVERT => Key::NonConvert,
        vk::SPACE => Key::Space,
        vk::RETURN => Key::Enter,
        vk::ESCAPE => Key::Escape,
        vk::BACK => Key::Backspace,
        vk::TAB => Key::Tab,
        vk::DELETE => Key::Delete,
        vk::LEFT => Key::Left,
        vk::RIGHT => Key::Right,
        vk::UP => Key::Up,
        vk::DOWN => Key::Down,
        vk::PRIOR => Key::PageUp,
        vk::NEXT => Key::PageDown,
        vk::HOME => Key::Home,
        vk::END => Key::End,
        vk::F6 => Key::Hiragana,
        vk::F7 => Key::Katakana,
        vk::F8 => Key::HalfKatakana,
        vk::F9 => Key::FullAlphanumeric,
        vk::F10 => Key::HalfAlphanumeric,
        vk::PROCESSKEY | vk::PACKET => Key::Other,
        _ => match raw.character {
            Some(c) if is_typed_character(c) => Key::Char(c),
            _ => Key::Other,
        },
    });
    KeyEvent {
        key,
        shift: raw.shift,
        ctrl: raw.ctrl,
        alt: raw.alt,
    }
}

/// Whether `c` is something a key types into a composition: printable ASCII
/// except the space, which is a key of its own. Characters outside ASCII
/// (a kana keyboard layout, dead-key results) are not composed in this
/// version; their keys pass through.
pub fn is_typed_character(c: char) -> bool {
    c.is_ascii_graphic()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(vk: u32, character: Option<char>) -> RawKey {
        RawKey {
            vk,
            shift: false,
            ctrl: false,
            alt: false,
            character,
        }
    }

    #[test]
    fn letters_digits_and_punctuation_are_characters() {
        assert_eq!(translate(raw(0x41, Some('a'))).key, Key::Char('a'));
        assert_eq!(translate(raw(0x31, Some('1'))).key, Key::Char('1'));
        assert_eq!(translate(raw(0xBC, Some(','))).key, Key::Char(','));
        // The keypad's digits type digits too.
        assert_eq!(translate(raw(0x61, Some('1'))).key, Key::Char('1'));
        let shifted = RawKey {
            shift: true,
            ..raw(0x41, Some('A'))
        };
        assert_eq!(translate(shifted), KeyEvent::shifted(Key::Char('A')));
    }

    #[test]
    fn keys_that_type_nothing_usable_are_other() {
        assert_eq!(translate(raw(0x70, None)).key, Key::Other); // F1
        assert_eq!(translate(raw(0x41, Some('\u{1}'))).key, Key::Other);
        assert_eq!(translate(raw(0x41, Some('ｱ'))).key, Key::Other);
        assert_eq!(translate(raw(vk::PROCESSKEY, Some('a'))).key, Key::Other);
        assert_eq!(translate(raw(vk::PACKET, Some('a'))).key, Key::Other);
    }

    #[test]
    fn editing_keys_are_named() {
        for (code, key) in [
            (vk::SPACE, Key::Space),
            (vk::RETURN, Key::Enter),
            (vk::ESCAPE, Key::Escape),
            (vk::BACK, Key::Backspace),
            (vk::TAB, Key::Tab),
            (vk::DELETE, Key::Delete),
            (vk::LEFT, Key::Left),
            (vk::RIGHT, Key::Right),
            (vk::UP, Key::Up),
            (vk::DOWN, Key::Down),
            (vk::PRIOR, Key::PageUp),
            (vk::NEXT, Key::PageDown),
            (vk::HOME, Key::Home),
            (vk::END, Key::End),
            (vk::CONVERT, Key::Convert),
            (vk::NONCONVERT, Key::NonConvert),
            (vk::F6, Key::Hiragana),
            (vk::F7, Key::Katakana),
            (vk::F8, Key::HalfKatakana),
            (vk::F9, Key::FullAlphanumeric),
            (vk::F10, Key::HalfAlphanumeric),
        ] {
            // A space bar reports a space as its character; the name wins.
            assert_eq!(translate(raw(code, Some(' '))).key, key, "{code:#x}");
        }
    }

    #[test]
    fn ctrl_with_a_letter_stands_in_for_keys_out_of_reach() {
        let ctrl = |code: u32, c: char| RawKey {
            ctrl: true,
            ..raw(code, Some(c))
        };
        for (code, c, key) in [
            (0x48, 'h', Key::Backspace),
            (0x4D, 'm', Key::Enter),
            (0x55, 'u', Key::Hiragana),
            (0x49, 'i', Key::Katakana),
            (0x4F, 'o', Key::HalfKatakana),
            (0x50, 'p', Key::FullAlphanumeric),
            (0x54, 't', Key::HalfAlphanumeric),
        ] {
            let event = translate(ctrl(code, c));
            assert_eq!(event.key, key, "{c}");
            // Still marked as a Ctrl combination: outside a composition it
            // is the application's shortcut.
            assert!(event.ctrl);
            // Not with Alt (AltGr) or Shift, and not without Ctrl.
            let alt_gr = RawKey {
                alt: true,
                ..ctrl(code, c)
            };
            assert_eq!(translate(alt_gr).key, Key::Char(c));
            let shifted = RawKey {
                shift: true,
                ..ctrl(code, c)
            };
            assert_eq!(translate(shifted).key, Key::Char(c));
            assert_eq!(translate(raw(code, Some(c))).key, Key::Char(c));
        }
        // Other letters stay letters.
        assert_eq!(translate(ctrl(0x43, 'c')).key, Key::Char('c'));
    }

    #[test]
    fn mode_keys() {
        for code in [vk::KANJI, vk::DBE_SBCSCHAR, vk::DBE_DBCSCHAR] {
            assert_eq!(translate(raw(code, None)).key, Key::ToggleMode);
        }
        assert_eq!(translate(raw(vk::IME_ON, None)).key, Key::ModeOn);
        assert_eq!(translate(raw(vk::DBE_HIRAGANA, None)).key, Key::ModeOn);
        assert_eq!(translate(raw(vk::IME_OFF, None)).key, Key::ModeOff);
        assert_eq!(translate(raw(vk::DBE_ALPHANUMERIC, None)).key, Key::ModeOff);

        // Alt+` toggles; ` alone types, and Ctrl+Alt+` is somebody's
        // shortcut.
        let grave = raw(vk::OEM_3, Some('`'));
        assert_eq!(translate(grave).key, Key::Char('`'));
        assert_eq!(
            translate(RawKey { alt: true, ..grave }).key,
            Key::ToggleMode
        );
        let both = RawKey {
            alt: true,
            ctrl: true,
            ..grave
        };
        assert_eq!(translate(both).key, Key::Char('`'));
    }

    #[test]
    fn modifiers_on_their_own() {
        for code in [
            vk::SHIFT,
            vk::CONTROL,
            vk::MENU,
            vk::CAPITAL,
            vk::LWIN,
            vk::RWIN,
            0xA0,
            0xA1,
            0xA2,
            0xA3,
            0xA4,
            0xA5,
        ] {
            assert_eq!(translate(raw(code, None)).key, Key::Modifier, "{code:#x}");
        }
    }
}
