//! tsubame's versions: three numbers, as Windows Installer compares them.

#![forbid(unsafe_code)]

use std::fmt;

/// `major.minor.patch`, each within what Windows Installer compares
/// (255.255.65535).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl Version {
    /// Reads `1.2.3`: digits only, no leading zeros, nothing else.
    pub fn parse(text: &str) -> Option<Version> {
        let mut parts = text.split('.');
        let mut number = |limit: u32| -> Option<u32> {
            let part = parts.next()?;
            if part.is_empty() || part.len() > 5 || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            if part.len() > 1 && part.starts_with('0') {
                return None;
            }
            let value: u32 = part.parse().ok()?;
            (value <= limit).then_some(value)
        };
        let version = Version {
            major: number(255)?,
            minor: number(255)?,
            patch: number(65535)?,
        };
        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_orders_versions() {
        let v = |s| Version::parse(s).unwrap();
        assert!(v("0.1.0") < v("0.1.1"));
        assert!(v("0.9.9") < v("0.10.0"));
        assert!(v("1.0.0") > v("0.255.65535"));
        assert_eq!(v("255.255.65535").to_string(), "255.255.65535");
        assert_eq!(
            Version::parse(crate::INSTALLED_VERSION).map(|v| v.to_string()),
            Some(crate::INSTALLED_VERSION.to_string())
        );
        for bad in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "01.2.3",
            "1.2.x",
            "256.0.0",
            "0.0.65536",
            "1.2.3-beta",
            " 1.2.3",
            "+1.2.3",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }
}
