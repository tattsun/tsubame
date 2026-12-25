//! A timer on the application's thread.
//!
//! The engine host may push a better conversion a moment after it answered
//! (`UPDATE`), and the text service has no thread of its own to wait for
//! it. This is a window that is never shown (a message-only window) with a
//! system timer: while the timer runs, the application's message loop
//! delivers a tick to it every few milliseconds, on the thread the text
//! service belongs to, and the tick calls back into the service, which
//! looks for an update without waiting.
//!
//! The same timer looks for a host that is on its way while a composition
//! holds keys typed without one, so that they become kana as soon as it is
//! there, without waiting for the next key.
//!
//! The timer runs only while there is something to look for (see
//! `Core::apply`), and it stops by itself after a bounded time: an
//! application that is idle is not woken up by tsubame.
//!
//! The same window has a second timer, [`Alarm::List`], which draws the
//! list of suggestions after a key instead of during it (`Core::draw_list`).
//! It is started by a key and stopped by the first tick: Windows delivers a
//! timer message only when the thread has no input, no posted message and
//! nothing to paint left, so the application has shown the composition by
//! then, and a burst of keys is drawn once.

use std::rc::Rc;
use std::sync::Once;

use windows_sys::Win32::Foundation::LRESULT;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW, HWND_MESSAGE,
    KillTimer, RegisterClassExW, SetTimer, SetWindowLongPtrW, WM_NCDESTROY, WM_TIMER, WNDCLASSEXW,
};

use crate::com::{HWND, LPARAM, WPARAM, wide};
use crate::guids::TICKER_WINDOW_CLASS;
use crate::{dll, guard};

/// The timers of a ticker. The number is the timer's identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum Alarm {
    /// Looks for pushed updates, or for a host on its way; prepares the
    /// candidate window once.
    Poll = 1,
    /// Draws the list of suggestions.
    List = 2,
}

impl Alarm {
    fn from_id(id: usize) -> Option<Alarm> {
        match id {
            1 => Some(Alarm::Poll),
            2 => Some(Alarm::List),
            _ => None,
        }
    }
}

/// What the window keeps: the function to call for a tick.
struct Tick {
    callback: Rc<dyn Fn(Alarm)>,
}

/// Stopped timers that call a function on this thread when they run.
#[derive(Debug)]
pub struct Ticker {
    window: HWND,
}

fn register_class() {
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| {
        let name = wide(TICKER_WINDOW_CLASS);
        // SAFETY: the structure is fully initialized and the class name
        // outlives the call (the system copies it). The window procedure
        // is a function of this DLL, which stays loaded (`dll::pin`).
        unsafe {
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(window_procedure),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: dll::instance(),
                hIcon: core::ptr::null_mut(),
                hCursor: core::ptr::null_mut(),
                hbrBackground: core::ptr::null_mut(),
                lpszMenuName: core::ptr::null(),
                lpszClassName: name.as_ptr(),
                hIconSm: core::ptr::null_mut(),
            };
            RegisterClassExW(&class);
        }
    });
}

impl Ticker {
    /// A ticker that calls `callback` for every tick of a timer once it is
    /// started, with the timer that ticked.
    pub fn create(callback: Rc<dyn Fn(Alarm)>) -> Option<Ticker> {
        register_class();
        let name = wide(TICKER_WINDOW_CLASS);
        // SAFETY: the class is registered; all pointers are valid or null
        // where null is allowed. A window whose parent is HWND_MESSAGE is
        // never shown and receives no broadcast messages.
        let window = unsafe {
            CreateWindowExW(
                0,
                name.as_ptr(),
                core::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                core::ptr::null_mut(),
                dll::instance(),
                core::ptr::null(),
            )
        };
        if window.is_null() {
            return None;
        }
        let tick = Box::new(Tick { callback });
        // SAFETY: the window was just created on this thread. The box is
        // owned by the window from here on and freed in WM_NCDESTROY.
        unsafe {
            SetWindowLongPtrW(window, GWLP_USERDATA, Box::into_raw(tick) as _);
        }
        Some(Ticker { window })
    }

    /// Starts `alarm` ticking every `interval_ms` milliseconds, or starts
    /// the interval again from now if it runs.
    pub fn start(&self, alarm: Alarm, interval_ms: u32) {
        // SAFETY: the handle is ours. A timer without a procedure is
        // delivered as WM_TIMER to the window.
        unsafe {
            SetTimer(self.window, alarm as usize, interval_ms, None);
        }
    }

    /// Stops `alarm`.
    pub fn stop(&self, alarm: Alarm) {
        // SAFETY: the handle is ours; stopping a timer that does not run
        // fails harmlessly.
        unsafe {
            KillTimer(self.window, alarm as usize);
        }
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and this is the thread that created
        // the window (the service is bound to its thread). Destroying the
        // window stops its timer.
        unsafe {
            DestroyWindow(self.window);
        }
    }
}

unsafe extern "system" fn window_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let handled: Option<LRESULT> = guard::run(None, || {
        // SAFETY: the user data is null or the box stored by `create`,
        // which lives until WM_NCDESTROY takes it back here.
        unsafe {
            let data = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut Tick;
            match message {
                WM_TIMER => {
                    let alarm = Alarm::from_id(wparam)?;
                    // A reference of our own: the callback may end with
                    // this window destroyed, and the box with it.
                    let callback = Rc::clone(&data.as_ref()?.callback);
                    callback(alarm);
                    Some(0)
                }
                WM_NCDESTROY => {
                    if !data.is_null() {
                        SetWindowLongPtrW(window, GWLP_USERDATA, 0);
                        drop(Box::from_raw(data));
                    }
                    None
                }
                _ => None,
            }
        }
    });
    match handled {
        Some(result) => result,
        // SAFETY: forwarding the message we were given.
        None => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}
