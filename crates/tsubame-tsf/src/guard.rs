//! Keeps panics inside the DLL.
//!
//! A panic that unwound out of a function called by Windows would end the
//! application we are a guest in. Every such function therefore runs its
//! body in [`run`], which catches the panic and returns a harmless value
//! instead. After a panic the state of the service is not to be trusted, so
//! the DLL also remembers that one happened ([`poisoned`]) and from then on
//! lets every key through as if tsubame were not there. The user loses
//! Japanese input in that application until it is restarted; the
//! application loses nothing.
//!
//! What this cannot catch: a stack overflow, memory exhaustion, and other
//! conditions that Rust turns into an abort rather than a panic.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::trace::{self, Counter};

static POISONED: AtomicBool = AtomicBool::new(false);
static HOOK: Once = Once::new();

/// Whether a panic has been caught in this process.
pub fn poisoned() -> bool {
    POISONED.load(Ordering::Relaxed)
}

/// Runs `body`; if it panics, returns `fallback` and marks the DLL as
/// poisoned.
pub fn run<R>(fallback: R, body: impl FnOnce() -> R) -> R {
    // The default panic hook prints the panic message to standard error.
    // That is the application's standard error, and although nothing in
    // this DLL puts typed text into a panic message, the surest way never
    // to print any is not to print. The hook belongs to this DLL's own copy
    // of the Rust runtime; the application's is not affected.
    HOOK.call_once(|| std::panic::set_hook(Box::new(|_| {})));
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(payload) => {
            POISONED.store(true, Ordering::Relaxed);
            trace::count(Counter::Panics);
            // Dropping the payload runs foreign `Drop` code that could
            // panic again, outside any guard. It is leaked instead; this
            // happens at most a handful of times per process.
            std::mem::forget(payload);
            fallback
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_becomes_the_fallback_and_poisons() {
        assert_eq!(run(1, || 2), 2);
        let value = run(7, || -> i32 { panic!("boom") });
        assert_eq!(value, 7);
        assert!(poisoned());
    }
}
