//! The line at the bottom of the list of suggestions: the key that picks
//! from it, and while an entry is selected the key that takes that entry
//! off it.
//!
//! The keys are those of the key table in use, the user's own lines
//! included, and written as the keyboards of the system have them: `⇧delete`
//! on a Mac, `Shift+Delete` elsewhere. A key table that has no key for one
//! of the two gets no words about it.
//!
//! What the two say is known before the list is shown ([`Hints`]), so that a
//! window can keep the room for the wider of them, and does not change its
//! size when one takes the other's place.

use crate::key::{Key, KeyEvent};
use crate::keymap::{Action, Chord, Keymap, Stage, System};

/// What the line says, in its two states. `None`: no key does it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hints {
    /// While nothing is selected: how to pick (`tab 選択`).
    pub choose: Option<String>,
    /// While an entry is selected that can be taken off the list: how to
    /// (`⇧delete 削除`).
    pub remove: Option<String>,
}

impl Hints {
    /// What the keys of `keymap` are, on a keyboard of `system`.
    pub fn of(keymap: &Keymap, system: System) -> Hints {
        let plain = |key| chord(key, false, false);
        let shift = |key| chord(key, true, false);
        let ctrl = |key| chord(key, false, true);
        let choose = [plain(Key::Tab), plain(Key::Down)];
        // The key named delete on a Mac is Backspace.
        let remove = match system {
            System::MacOs => vec![shift(Key::Backspace), shift(Key::Delete), ctrl(Key::Delete)],
            System::Other => vec![shift(Key::Delete), ctrl(Key::Delete)],
        };
        let hint = |stage, action, first: &[Chord], what: &str| {
            let key = key_for(keymap, stage, action, first, system)?;
            Some(format!("{key} {what}"))
        };
        Hints {
            choose: hint(
                Stage::Suggestion,
                Action::PredictAndConvert,
                &choose,
                "選択",
            )
            .or_else(|| {
                let action = Action::PredictAndConvertPrev;
                hint(Stage::Suggestion, action, &choose, "選択")
            }),
            remove: hint(
                Stage::Prediction,
                Action::DeleteSelectedCandidate,
                &remove,
                "削除",
            ),
        }
    }
}

fn chord(key: Key, shift: bool, ctrl: bool) -> Chord {
    Chord {
        key,
        shift,
        ctrl,
        alt: false,
    }
}

/// The name of the key that does `action` at `stage`: one of `first` if
/// there is one, in their order, else the one with the fewest modifiers.
fn key_for(
    keymap: &Keymap,
    stage: Stage,
    action: Action,
    first: &[Chord],
    system: System,
) -> Option<String> {
    keymap
        .bindings()
        // Some of the stage below are bound to something else at this one.
        .filter(|&(_, chord, found)| {
            let pressed = KeyEvent {
                shift: chord.shift,
                ctrl: chord.ctrl,
                alt: chord.alt,
                ..KeyEvent::plain(chord.key)
            };
            found == action && keymap.action(stage, &pressed) == Some(action)
        })
        .filter_map(|(_, chord, _)| Some((chord, name(chord, system)?)))
        .min_by_key(|(chord, _)| {
            let place = first.iter().position(|preferred| preferred == chord);
            let modifiers = [chord.shift, chord.ctrl, chord.alt];
            let held = modifiers.into_iter().filter(|&held| held).count();
            (place.unwrap_or(first.len()), held)
        })
        .map(|(_, name)| name)
}

/// A key with its modifiers, as the keyboards of `system` name it. `None`
/// for one that no such keyboard has, or that has no short name.
fn name(chord: Chord, system: System) -> Option<String> {
    let mac = system == System::MacOs;
    let key = match chord.key {
        // Named in lower case in a chord; keyboards have capitals.
        Key::Char(c) => c.to_ascii_uppercase().to_string(),
        Key::Function(n) => format!("F{n}"),
        key => match (key, mac) {
            (Key::Left, _) => "←",
            (Key::Right, _) => "→",
            (Key::Up, _) => "↑",
            (Key::Down, _) => "↓",
            (Key::Hiragana, _) => "F6",
            (Key::Katakana, _) => "F7",
            (Key::HalfKatakana, _) => "F8",
            (Key::FullAlphanumeric, _) => "F9",
            (Key::HalfAlphanumeric, _) => "F10",
            (Key::Space, true) => "space",
            (Key::Enter, true) => "return",
            (Key::Escape, true) => "esc",
            (Key::Backspace, true) => "delete",
            (Key::Tab, true) => "tab",
            // Held with fn, below, on the keyboards that have no key for it.
            (Key::Delete, true) => "delete",
            (Key::PageUp, true) => "page up",
            (Key::PageDown, true) => "page down",
            (Key::Home, true) => "home",
            (Key::End, true) => "end",
            (Key::ModeOn, true) => "かな",
            (Key::ModeOff, true) => "英数",
            (Key::Space, false) => "Space",
            (Key::Enter, false) => "Enter",
            (Key::Escape, false) => "Esc",
            (Key::Backspace, false) => "Backspace",
            (Key::Tab, false) => "Tab",
            (Key::Delete, false) => "Delete",
            (Key::Insert, false) => "Insert",
            (Key::PageUp, false) => "PageUp",
            (Key::PageDown, false) => "PageDown",
            (Key::Home, false) => "Home",
            (Key::End, false) => "End",
            (Key::Convert, false) => "変換",
            (Key::NonConvert, false) => "無変換",
            _ => return None,
        }
        .to_string(),
    };
    let mut name = String::new();
    if mac {
        // As the menus of macOS have them, but for fn, which has a sign on
        // new keyboards only.
        for (held, sign) in [
            (chord.key == Key::Delete, "fn+"),
            (chord.ctrl, "⌃"),
            (chord.alt, "⌥"),
            (chord.shift, "⇧"),
        ] {
            if held {
                name.push_str(sign);
            }
        }
    } else {
        for (held, word) in [
            (chord.ctrl, "Ctrl+"),
            (chord.shift, "Shift+"),
            (chord.alt, "Alt+"),
        ] {
            if held {
                name.push_str(word);
            }
        }
    }
    name.push_str(&key);
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::Preset;

    fn hints(preset: Preset, system: System, table: &str) -> (Option<String>, Option<String>) {
        let (keymap, problems) = preset.keymap_on(system).overlaid(table);
        assert_eq!(problems, []);
        let hints = Hints::of(&keymap, system);
        (hints.choose, hints.remove)
    }

    fn said(choose: &str, remove: &str) -> (Option<String>, Option<String>) {
        let words = |said: &str| (!said.is_empty()).then(|| said.to_string());
        (words(choose), words(remove))
    }

    #[test]
    fn the_presets_keys_are_named_as_on_the_systems_keyboard() {
        for preset in [Preset::MsIme, Preset::Atok, Preset::Kotoeri] {
            assert_eq!(
                hints(preset, System::MacOs, ""),
                said("tab 選択", "⇧delete 削除"),
                "{}",
                preset.name()
            );
            assert_eq!(
                hints(preset, System::Other, ""),
                said("Tab 選択", "Shift+Delete 削除"),
                "{}",
                preset.name()
            );
        }
    }

    #[test]
    fn a_users_keys_are_said_and_a_missing_one_is_not() {
        for system in [System::MacOs, System::Other] {
            assert_eq!(hints(Preset::None, system, ""), said("", ""));
        }
        // As Google Japanese Input's own tables have it: no Shift+Delete.
        let complete = "Composition\tTab\tPredictAndConvert\n\
                        Suggestion\tDown\tPredictAndConvert\n\
                        Prediction\tCtrl Delete\tDeleteSelectedCandidate\n";
        assert_eq!(
            hints(Preset::None, System::MacOs, complete),
            said("tab 選択", "fn+⌃delete 削除")
        );
        assert_eq!(
            hints(Preset::None, System::Other, complete),
            said("Tab 選択", "Ctrl+Delete 削除")
        );
        // Tab does something else while suggestions are shown.
        assert_eq!(
            hints(
                Preset::Kotoeri,
                System::MacOs,
                "Suggestion\tTab\tConvert\n\
                 Suggestion\tDown\tNone\n\
                 Prediction\tShift Backspace\tNone\n"
            ),
            said("⌃N 選択", "fn+⇧delete 削除")
        );
        assert_eq!(
            hints(
                Preset::MsIme,
                System::Other,
                "Composition\tTab\tNone\n\
                 Composition\tShift Tab\tNone\n\
                 Suggestion\tDown\tNone\n\
                 Prediction\tShift Delete\tNone\n\
                 Prediction\tCtrl Delete\tNone\n\
                 Prediction\tF8\tDeleteSelectedCandidate\n\
                 Prediction\tCtrl Shift d\tDeleteSelectedCandidate\n"
            ),
            said("↑ 選択", "F8 削除")
        );
    }
}
