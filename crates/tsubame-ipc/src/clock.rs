//! The local date and time, as the wall clock of this machine shows it.
//!
//! The engine core never asks the operating system for the time: it is
//! handed a clock by the program that runs it, so that its results can be
//! reproduced. This is the clock the engine host and the command-line tool
//! hand it, for conversions such as `きょう` to today's date.
//!
//! The standard library can tell the time but not the time zone, so this is
//! one call into the operating system: `localtime_r` on Unix (which reads
//! the `TZ` variable and the system's zone file) and `GetLocalTime` on
//! Windows. Neither uses the network. The module lives in this crate because
//! the engine host and the command-line tool allow no `unsafe` code of their
//! own.

/// A local date and time of day, without a time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    /// 1 to 12.
    pub month: u8,
    /// 1 to 31.
    pub day: u8,
    /// 0 to 23.
    pub hour: u8,
    /// 0 to 59.
    pub minute: u8,
    /// 0 to 59 (a leap second is shown as 59).
    pub second: u8,
}

impl LocalTime {
    /// The fields, if each is in its range.
    fn checked(
        year: i64,
        month: i64,
        day: i64,
        hour: i64,
        minute: i64,
        second: i64,
    ) -> Option<Self> {
        let in_range = |value: i64, low: i64, high: i64| -> Option<u8> {
            if (low..=high).contains(&value) {
                u8::try_from(value).ok()
            } else {
                None
            }
        };
        Some(LocalTime {
            year: i32::try_from(year)
                .ok()
                .filter(|year| (1..=9999).contains(year))?,
            month: in_range(month, 1, 12)?,
            day: in_range(day, 1, 31)?,
            hour: in_range(hour, 0, 23)?,
            minute: in_range(minute, 0, 59)?,
            second: in_range(second.min(59), 0, 59)?,
        })
    }
}

/// The local date and time now, or `None` if the operating system cannot
/// tell it.
#[cfg(unix)]
pub fn local_now() -> Option<LocalTime> {
    use std::time::{SystemTime, UNIX_EPOCH};

    local_at(SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs())
}

/// The local date and time `seconds` after 1970 began (UTC), for the
/// Mac's settings app, or `None` if the operating system cannot tell it.
#[cfg(unix)]
#[allow(unsafe_code)]
pub fn local_at(seconds: u64) -> Option<LocalTime> {
    use std::mem::MaybeUninit;

    let seconds = libc::time_t::try_from(seconds).ok()?;
    let mut parts = MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: both pointers are valid for the duration of the call, and
    // `localtime_r` keeps neither. It fills `parts` or returns null.
    let filled = unsafe { libc::localtime_r(&seconds, parts.as_mut_ptr()) };
    if filled.is_null() {
        return None;
    }
    // SAFETY: `localtime_r` succeeded, so every field is written; the
    // structure was zeroed before, which is a valid value for all of them.
    let parts = unsafe { parts.assume_init() };
    LocalTime::checked(
        i64::from(parts.tm_year) + 1900,
        i64::from(parts.tm_mon) + 1,
        i64::from(parts.tm_mday),
        i64::from(parts.tm_hour),
        i64::from(parts.tm_min),
        i64::from(parts.tm_sec),
    )
}

/// The local date and time now, or `None` if the operating system cannot
/// tell it.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn local_now() -> Option<LocalTime> {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;

    let mut parts = SYSTEMTIME {
        wYear: 0,
        wMonth: 0,
        wDayOfWeek: 0,
        wDay: 0,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };
    // SAFETY: the pointer is valid for the duration of the call, which
    // writes the structure and cannot fail.
    unsafe { GetLocalTime(&mut parts) };
    LocalTime::checked(
        i64::from(parts.wYear),
        i64::from(parts.wMonth),
        i64::from(parts.wDay),
        i64::from(parts.wHour),
        i64::from(parts.wMinute),
        i64::from(parts.wSecond),
    )
}

/// On other systems the time zone is not known.
#[cfg(not(any(unix, windows)))]
pub fn local_now() -> Option<LocalTime> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_out_of_range_are_refused() {
        assert!(LocalTime::checked(2026, 12, 10, 9, 30, 0).is_some());
        assert!(LocalTime::checked(2026, 13, 10, 9, 30, 0).is_none());
        assert!(LocalTime::checked(2026, 0, 10, 9, 30, 0).is_none());
        assert!(LocalTime::checked(2026, 12, 32, 9, 30, 0).is_none());
        assert!(LocalTime::checked(2026, 12, 10, 24, 30, 0).is_none());
        assert!(LocalTime::checked(0, 12, 10, 9, 30, 0).is_none());
        assert!(LocalTime::checked(10_000, 12, 10, 9, 30, 0).is_none());
        // A leap second is shown as the last second of the minute.
        assert_eq!(
            LocalTime::checked(2026, 12, 31, 23, 59, 60).map(|time| time.second),
            Some(59)
        );
    }

    /// By the zone of the process: this test runs itself again in one
    /// nine hours ahead, written out so that no zone file is needed.
    #[cfg(unix)]
    #[test]
    fn a_moment_is_told_in_the_time_zone() {
        const INSIDE: &str = "TSUBAME_TEST_IN_A_ZONE";
        // 2026-12-25T20:05:00Z.
        let there = local_at(1_798_229_100).expect("this system knows its time zone");
        if std::env::var_os(INSIDE).is_some() {
            let expected = LocalTime::checked(2026, 12, 26, 5, 5, 0);
            assert_eq!(Some(there), expected);
            return;
        }
        let ran = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "clock::tests::a_moment_is_told_in_the_time_zone"])
            .env("TZ", "JST-9")
            .env(INSIDE, "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&ran.stdout);
        assert!(ran.status.success() && said.contains("1 passed"), "{said}");
    }

    #[test]
    fn the_operating_system_tells_a_plausible_time() {
        let now = local_now().expect("this system has a clock");
        assert!(now.year >= 2025, "{now:?}");
    }
}
