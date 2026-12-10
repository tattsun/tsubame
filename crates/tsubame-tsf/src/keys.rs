//! Turns the key messages the framework hands over into the key events of
//! the state machine.

use tsubame_frontend::{KeyEvent, RawKey, translate};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardState, ToUnicode, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_MENU, VK_RCONTROL, VK_RMENU,
    VK_SHIFT,
};

use crate::com::{LPARAM, WPARAM};

/// `ToUnicode` flag: leave the keyboard state in the kernel alone (dead
/// keys, for example). Windows 10 version 1607 and later.
const DO_NOT_CHANGE_STATE: u32 = 1 << 2;

/// The key event for a `WM_KEYDOWN`-style message.
pub fn event(wparam: WPARAM, lparam: LPARAM) -> KeyEvent {
    let vk = (wparam & 0xFFFF) as u32;
    let scan_code = ((lparam >> 16) & 0xFF) as u32;
    let mut state = [0u8; 256];
    // SAFETY: the buffer has the 256 entries the function fills.
    if unsafe { GetKeyboardState(state.as_mut_ptr()) } == 0 {
        state = [0; 256];
    }
    let down = |key: u16| state[usize::from(key)] & 0x80 != 0;
    let (shift, ctrl, alt) = (down(VK_SHIFT), down(VK_CONTROL), down(VK_MENU));

    // The character is asked for as if Ctrl and Alt were up: with them the
    // layout would report control characters, and whether they are held is
    // passed on separately.
    for key in [
        VK_CONTROL,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_MENU,
        VK_LMENU,
        VK_RMENU,
    ] {
        state[usize::from(key)] = 0;
    }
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
    let character = if count == 1 {
        char::from_u32(u32::from(units[0]))
    } else {
        None
    };
    translate(RawKey {
        vk,
        shift,
        ctrl,
        alt,
        character,
    })
}
