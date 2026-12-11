//! Keys as the state machine sees them, and the translation from Windows
//! virtual-key codes.
//!
//! The translation is plain arithmetic on numbers (a virtual-key code, the
//! modifier state and the character the keyboard layout produces), so it
//! lives here, where it is tested on every platform, and not in the text
//! service.

/// A key, as the state machine and the key tables ([`crate::keymap`]) name
/// it. What it does is the key table's business.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
    /// Insert.
    Insert,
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
    /// F6, which writes the reading in hiragana in the default key table.
    Hiragana,
    /// F7: katakana.
    Katakana,
    /// F8: half-width katakana.
    HalfKatakana,
    /// F9: the typed keys as full-width letters.
    FullAlphanumeric,
    /// F10: the typed keys as they are.
    HalfAlphanumeric,
    /// The other function keys, F1 to F5 and F11 to F24. Without a binding
    /// they are the application's, at every stage.
    Function(u8),
    /// The カタカナ/ひらがな key of a Japanese keyboard, pressed without
    /// Shift (`Hiragana` in a key table).
    HiraganaKey,
    /// The same key with Shift, which Windows reports as a key of its own
    /// (`Katakana` in a key table).
    KatakanaKey,
    /// 英数 of a Japanese keyboard (`Eisu` in a key table). With Shift it
    /// is Caps Lock.
    Eisu,
    /// Caps Lock. Without a binding it is the system's, as it always was.
    CapsLock,
    /// Switch between Japanese and direct input (半角/全角, or Alt+` on a
    /// keyboard without that key).
    ToggleMode,
    /// Switch to Japanese input.
    ModeOn,
    /// Switch to direct input.
    ModeOff,
    /// Shift, Ctrl, Alt, the Windows keys, and Num Lock, Scroll Lock and
    /// the kana lock on their own.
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
    /// What the key types in kana input ([`crate::kana_input`]): a
    /// hiragana, a punctuation mark or a sound mark. `None` for a key that
    /// types no kana, and whenever kana input is not in use. The key is
    /// still named by [`KeyEvent::key`], as the key tables name it.
    pub kana: Option<char>,
}

impl KeyEvent {
    /// A key without modifiers.
    pub const fn plain(key: Key) -> KeyEvent {
        KeyEvent {
            key,
            shift: false,
            ctrl: false,
            alt: false,
            kana: None,
        }
    }

    /// A key with Shift held.
    pub const fn shifted(key: Key) -> KeyEvent {
        KeyEvent {
            key,
            shift: true,
            ctrl: false,
            alt: false,
            kana: None,
        }
    }

    /// A key that types `kana` in kana input; `key` is the character the
    /// key types otherwise.
    pub const fn kana(key: char, kana: char, shift: bool) -> KeyEvent {
        KeyEvent {
            key: Key::Char(key),
            shift,
            ctrl: false,
            alt: false,
            kana: Some(kana),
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
    /// What the key types in kana input ([`crate::kana_input::typed`]),
    /// if the text service asked: it does when the state machine uses kana
    /// input ([`crate::Machine::wants_kana`]).
    pub kana: Option<char>,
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
    pub const INSERT: u32 = 0x2D;
    pub const DELETE: u32 = 0x2E;
    pub const LWIN: u32 = 0x5B;
    pub const RWIN: u32 = 0x5C;
    pub const F1: u32 = 0x70;
    pub const F6: u32 = 0x75;
    pub const F7: u32 = 0x76;
    pub const F8: u32 = 0x77;
    pub const F9: u32 = 0x78;
    pub const F10: u32 = 0x79;
    pub const F24: u32 = 0x87;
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

/// Turns a Windows key press into a key of the state machine.
///
/// With Ctrl (and not Alt, which together with Ctrl is AltGr on many
/// layouts) a letter key is named by its letter whatever the layout
/// types, so that Ctrl+U is Ctrl+U on a Russian or a Greek layout too:
/// that is how the key tables name such keys.
pub fn translate(raw: RawKey) -> KeyEvent {
    let key = match raw.vk {
        vk::SHIFT
        | vk::CONTROL
        | vk::MENU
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
        vk::IME_ON => Key::ModeOn,
        vk::IME_OFF => Key::ModeOff,
        vk::DBE_HIRAGANA => Key::HiraganaKey,
        vk::DBE_KATAKANA => Key::KatakanaKey,
        vk::DBE_ALPHANUMERIC => Key::Eisu,
        vk::CAPITAL => Key::CapsLock,
        vk::CONVERT => Key::Convert,
        vk::NONCONVERT => Key::NonConvert,
        vk::SPACE => Key::Space,
        vk::RETURN => Key::Enter,
        vk::ESCAPE => Key::Escape,
        vk::BACK => Key::Backspace,
        vk::TAB => Key::Tab,
        vk::DELETE => Key::Delete,
        vk::INSERT => Key::Insert,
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
        vk::F1..=vk::F24 => Key::Function((raw.vk - vk::F1 + 1) as u8),
        vk::PROCESSKEY | vk::PACKET => Key::Other,
        letter @ 0x41..=0x5A if raw.ctrl && !raw.alt => {
            Key::Char(char::from(letter as u8).to_ascii_lowercase())
        }
        _ => match (raw.character, raw.kana) {
            (Some(c), _) if is_typed_character(c) => Key::Char(c),
            // A key that has a kana and no character of its own (a
            // Japanese keyboard's ろ key with a layout that does not know
            // it) is named by its kana.
            (_, Some(kana)) => Key::Char(kana),
            _ => Key::Other,
        },
    };
    // With Ctrl or Alt a key is a shortcut, never a kana.
    let kana = match key {
        Key::Char(_) if !raw.ctrl && !raw.alt => raw.kana,
        _ => None,
    };
    KeyEvent {
        key,
        shift: raw.shift,
        ctrl: raw.ctrl,
        alt: raw.alt,
        kana,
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
            kana: None,
        }
    }

    #[test]
    fn a_kana_goes_with_the_key_that_types_it() {
        let ka = RawKey {
            kana: Some('か'),
            ..raw(0x54, Some('t'))
        };
        assert_eq!(translate(ka), KeyEvent::kana('t', 'か', false));
        // The ろ and ¥ keys of a Japanese keyboard type the same character
        // without kana input and different kana with it.
        let ro = translate(RawKey {
            kana: Some('ろ'),
            ..raw(0xE2, Some('\\'))
        });
        let long = translate(RawKey {
            kana: Some('ー'),
            ..raw(0xDC, Some('\\'))
        });
        assert_eq!((ro.key, ro.kana), (Key::Char('\\'), Some('ろ')));
        assert_eq!((long.key, long.kana), (Key::Char('\\'), Some('ー')));
        // A key with only a kana is named by it.
        let only = translate(RawKey {
            kana: Some('ろ'),
            ..raw(0xC1, None)
        });
        assert_eq!((only.key, only.kana), (Key::Char('ろ'), Some('ろ')));
        // With Ctrl, or Alt, it is a shortcut: Ctrl+T, not か.
        let ctrl = translate(RawKey { ctrl: true, ..ka });
        assert_eq!((ctrl.key, ctrl.kana), (Key::Char('t'), None));
        let alt = translate(RawKey { alt: true, ..ka });
        assert_eq!(alt.kana, None);
        // Keys that type nothing have no kana.
        let space = translate(RawKey {
            kana: Some('x'),
            ..raw(vk::SPACE, Some(' '))
        });
        assert_eq!((space.key, space.kana), (Key::Space, None));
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
        assert_eq!(translate(raw(0x88, None)).key, Key::Other);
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
    fn ctrl_with_a_letter_is_named_by_the_letter() {
        let ctrl = |code: u32, c: char| RawKey {
            ctrl: true,
            ..raw(code, Some(c))
        };
        for (code, c) in [(0x48, 'h'), (0x55, 'u'), (0x54, 't'), (0x5A, 'z')] {
            // Whatever the layout makes of the key.
            for typed in [c, c.to_ascii_uppercase(), 'г'] {
                let event = translate(ctrl(code, typed));
                assert_eq!(event.key, Key::Char(c), "{c}");
                assert!(event.ctrl);
                // With Shift the letter is the same and Shift is held.
                let shifted = translate(RawKey {
                    shift: true,
                    ..ctrl(code, typed)
                });
                assert_eq!(shifted.key, Key::Char(c));
                assert!(shifted.shift);
            }
            // Not with Alt (AltGr): then the layout's character counts.
            let alt_gr = RawKey {
                alt: true,
                ..ctrl(code, '€')
            };
            assert_eq!(translate(alt_gr).key, Key::Other);
            assert_eq!(translate(raw(code, Some('г'))).key, Key::Other);
        }
    }

    #[test]
    fn the_other_function_keys_and_insert() {
        assert_eq!(translate(raw(0x70, None)).key, Key::Function(1));
        assert_eq!(translate(raw(0x74, None)).key, Key::Function(5));
        assert_eq!(translate(raw(0x7A, None)).key, Key::Function(11));
        assert_eq!(translate(raw(0x87, None)).key, Key::Function(24));
        assert_eq!(translate(raw(0x2D, None)).key, Key::Insert);
    }

    #[test]
    fn mode_keys() {
        for code in [vk::KANJI, vk::DBE_SBCSCHAR, vk::DBE_DBCSCHAR] {
            assert_eq!(translate(raw(code, None)).key, Key::ToggleMode);
        }
        assert_eq!(translate(raw(vk::IME_ON, None)).key, Key::ModeOn);
        assert_eq!(translate(raw(vk::IME_OFF, None)).key, Key::ModeOff);
        // The mode keys of a Japanese keyboard are named, not interpreted:
        // what they do is the key table's business.
        assert_eq!(translate(raw(vk::DBE_HIRAGANA, None)).key, Key::HiraganaKey);
        assert_eq!(translate(raw(vk::DBE_KATAKANA, None)).key, Key::KatakanaKey);
        assert_eq!(translate(raw(vk::DBE_ALPHANUMERIC, None)).key, Key::Eisu);
        assert_eq!(translate(raw(vk::CAPITAL, None)).key, Key::CapsLock);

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
