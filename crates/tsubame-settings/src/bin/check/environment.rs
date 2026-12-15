//! The environment of the settings program the checker drives: a few
//! variables named here, taken from the checker's own, and nothing else.
//!
//! On CI the checker's environment is the workflow step's: the runner's
//! variables (`GITHUB_*`, `RUNNER_*`, the image's own) and whatever a later
//! edit of the workflow puts there, a token among them perhaps. What the
//! checker writes about a program that stopped answering (`check/hang.rs`)
//! goes into the run's evidence, which anyone can download. A program that
//! never had those variables cannot let them out.
//!
//! `setup/environment` (in `check.rs`) starts the checker itself the same
//! way and checks which names it got.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Command;

/// The variables the program gets from the checker's environment, where
/// the checker has them.
pub const PASSED: [&str; 7] = [
    // Where Windows is: its own libraries find themselves with these.
    "SystemRoot",
    "windir",
    "SystemDrive",
    // Where the program finds tsubame's store (tsubame-ipc's
    // `store/windows.rs`). An engine host the program starts needs it too,
    // to start its workers (tsubame-ipc's `worker/windows.rs`).
    "LOCALAPPDATA",
    // Where temporary files go: `GetTempPath2` reads TMP, TEMP, then
    // USERPROFILE, and without them gives the Windows folder, which an
    // ordinary program cannot write to.
    "TMP",
    "TEMP",
    "USERPROFILE",
];

/// The variable the checker sets itself: where the program writes a note
/// of a crash (`src/win/crash.rs`).
pub const CRASH_NOTE: &str = "TSUBAME_SETTINGS_CRASH_NOTE";

/// The variables of `from` that are in [`PASSED`]. Windows does not tell
/// upper from lower case in their names.
pub fn passed(from: impl IntoIterator<Item = (OsString, OsString)>) -> Vec<(OsString, OsString)> {
    from.into_iter()
        .filter(|(name, _)| is_passed(name))
        .collect()
}

fn is_passed(name: &OsStr) -> bool {
    name.to_str().is_some_and(|name| {
        PASSED
            .iter()
            .any(|passed| passed.eq_ignore_ascii_case(name))
    })
}

/// Whether a program started by [`command`] may have a variable of this
/// name: one of [`PASSED`], or [`CRASH_NOTE`].
pub fn expected(name: &str) -> bool {
    is_passed(OsStr::new(name)) || name.eq_ignore_ascii_case(CRASH_NOTE)
}

/// A command for `program` with only the variables of [`PASSED`] of this
/// process's environment.
pub fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.env_clear().envs(passed(std::env::vars_os()));
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Name prefixes of variables that may carry the run's or the
    /// repository's credentials.
    const NEVER: [&str; 5] = ["GITHUB_", "ACTIONS_", "GH_", "RUNNER_", "INPUT_"];

    fn names(variables: &[(OsString, OsString)]) -> Vec<String> {
        variables
            .iter()
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn only_the_named_variables_are_passed() {
        let step = [
            ("GITHUB_TOKEN", "ghs_x"),
            ("GH_TOKEN", "ghs_x"),
            ("ACTIONS_RUNTIME_TOKEN", "x"),
            ("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "x"),
            ("RUNNER_TEMP", r"D:\a\_temp"),
            ("SIGNING_KEY", "x"),
            ("Path", r"C:\Windows\System32"),
            ("SystemRoot", r"C:\Windows"),
            ("LOCALAPPDATA", r"C:\Users\runner\AppData\Local"),
            ("TEMP", r"C:\Users\runner\AppData\Local\Temp"),
        ]
        .map(|(name, value)| (OsString::from(name), OsString::from(value)));
        assert_eq!(names(&passed(step)), ["SystemRoot", "LOCALAPPDATA", "TEMP"]);
    }

    #[test]
    fn names_are_compared_without_case() {
        let step = [("SYSTEMROOT", r"C:\Windows"), ("localappdata", r"C:\x")]
            .map(|(name, value)| (OsString::from(name), OsString::from(value)));
        assert_eq!(names(&passed(step)), ["SYSTEMROOT", "localappdata"]);
        assert!(expected("tsubame_settings_crash_note"));
        assert!(!expected("GITHUB_TOKEN"));
    }

    /// A later edit that adds one of the runner's variables to the list
    /// fails here.
    #[test]
    fn nothing_of_the_runner_is_named() {
        for name in PASSED.iter().chain([&CRASH_NOTE]) {
            let upper = name.to_ascii_uppercase();
            assert!(
                !NEVER.iter().any(|prefix| upper.starts_with(prefix)),
                "{name} must not be passed to the program"
            );
            assert!(
                !["TOKEN", "SECRET", "KEY", "PASSWORD"]
                    .iter()
                    .any(|word| upper.contains(word)),
                "{name} must not be passed to the program"
            );
        }
    }
}
