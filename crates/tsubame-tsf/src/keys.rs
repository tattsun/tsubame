//! Turns the key messages the framework hands over into the key events of
//! the state machine.

use tsubame_frontend::{KeyEvent, RawKey, kana_input, translate};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardState, ToUnicode, VK_CONTROL, VK_KANA, VK_LCONTROL, VK_LMENU, VK_MENU, VK_RCONTROL,
    VK_RMENU, VK_SHIFT,
};

use crate::com::{LPARAM, WPARAM};

/// `ToUnicode` flag: leave the keyboard state in the kernel alone (dead
/// keys, for example). Windows 10 version 1607 and later.
const DO_NOT_CHANGE_STATE: u32 = 1 << 2;

/// A key's state byte: pressed, and toggled on.
const PRESSED_AND_ON: u8 = 0x81;

/// The key event for a `WM_KEYDOWN`-style message. With `kana` (the state
/// machine uses kana input and the mode types kana) the event says which
/// kana the key types ([`kana_input`]).
pub fn event(wparam: WPARAM, lparam: LPARAM, kana: bool) -> KeyEvent {
    let vk = (wparam & 0xFFFF) as u32;
    let scan_code = ((lparam >> 16) & 0xFF) as u32;
    let extended = (lparam >> 24) & 1 != 0;
    let mut state = [0u8; 256];
    // SAFETY: the buffer has the 256 entries the function fills.
    if unsafe { GetKeyboardState(state.as_mut_ptr()) } == 0 {
        state = [0; 256];
    }
    let down = |key: u16| state[usize::from(key)] & 0x80 != 0;
    let (shift, ctrl, alt) = (down(VK_SHIFT), down(VK_CONTROL), down(VK_MENU));

    // The character is asked for as if Ctrl and Alt were up: with them the
    // layout would report control characters, and whether they are held is
    // passed on separately. The kana lock is taken as off, as Google
    // Japanese Input takes it: whether keys type kana is the input
    // method's to say, not a lock some program may have left on.
    for key in [
        VK_CONTROL,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_MENU,
        VK_LMENU,
        VK_RMENU,
        VK_KANA,
    ] {
        state[usize::from(key)] = 0;
    }
    let character = character(vk, scan_code, &state);
    // With Ctrl or Alt a key is a shortcut, never a kana.
    let kana = if kana && !ctrl && !alt {
        // The same key with the kana lock on: a Japanese layout gives its
        // kana, in half-width katakana.
        state[usize::from(VK_KANA)] = PRESSED_AND_ON;
        let layout = self::character(vk, scan_code, &state);
        kana_input::typed(layout, scan_code, extended, shift)
    } else {
        None
    };
    translate(RawKey {
        vk,
        shift,
        ctrl,
        alt,
        character,
        kana,
    })
}

/// The one character the keyboard layout produces for the key in this
/// keyboard state, if it produces exactly one.
fn character(vk: u32, scan_code: u32, state: &[u8; 256]) -> Option<char> {
    let mut units = [0u16; 8];
    // SAFETY: `state` has 256 entries and `units` the length passed.
    let count = unsafe {
        ToUnicode(
            vk,
            scan_code,
            state.as_ptr(),
            units.as_mut_ptr(),
            units.len() as i32,
            DO_NOT_CHANGE_STATE,
        )
    };
    if count == 1 {
        char::from_u32(u32::from(units[0]))
    } else {
        None
    }
}
