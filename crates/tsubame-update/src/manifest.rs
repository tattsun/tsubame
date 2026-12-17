//! The manifest, `tsubame-update-2.json` (and for the updaters before the
//! bridge release `tsubame-update.json`, in the same form): what the
//! latest release offers.
//!
//! Made by the release workflow (scripts/release-manifest.py), signed by
//! the owner by hand or by the CI key (docs/release.md), read here only
//! after that signature has been checked. Its form (format 1):
//!
//! ```json
//! {
//!   "format": 1,
//!   "product": "tsubame",
//!   "sequence": 3,
//!   "version": "0.2.0",
//!   "minimum_version": "0.1.0",
//!   "installers": [
//!     {
//!       "arch": "x64",
//!       "name": "tsubame-0.2.0-x64.msi",
//!       "url": "https://github.com/tattsun/tsubame/releases/download/v0.2.0/tsubame-0.2.0-x64.msi",
//!       "size": 123456789,
//!       "sha256": "<64 hexadecimal digits>"
//!     }
//!   ],
//!   "authenticode": false,
//!   "publisher": "",
//!   "keys": { "signing": "SHA256:...", "spare": "SHA256:..." }
//! }
//! ```
//!
//! `sequence` is when the release workflow wrote the manifest (seconds
//! since 1970, UTC), so it grows with every release; `keys` are the
//! fingerprints of the keys the offered version trusts; `authenticode`
//! asks the updater to require the installer's Authenticode signature,
//! and `publisher` is the name that signature must have when the updater
//! was built without one (empty while releases are unsigned). Members not
//! named here are ignored (a later format may add some).
//!
//! A trial or a rehearsal of the release workflow writes `"product":
//! "tsubame-trial"` ([`TRIAL_PRODUCT`]). Every updater refuses that (each
//! version since the first requires `tsubame`), so a trial's manifest,
//! even signed by the CI key, can never be put in a release for updaters
//! to install from. Only `verify-release --trial` reads one
//! ([`parse_trial`]), to check the trial's signatures as the updaters
//! would.

#![forbid(unsafe_code)]

use crate::json::{self, Value};
use crate::version::Version;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub sequence: u64,
    pub version: Version,
    pub minimum_version: Version,
    pub installers: Vec<Installer>,
    pub authenticode: bool,
    /// The publisher's name in the installers' Authenticode signature
    /// (empty: none named).
    pub publisher: String,
    pub keys: Keys,
}

/// The most a publisher's name may have, in bytes.
pub const PUBLISHER_LIMIT: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installer {
    pub arch: String,
    pub name: String,
    pub url: String,
    pub size: u64,
    pub sha256: [u8; 32],
}

/// The fingerprints of the keys a version trusts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keys {
    pub signing: String,
    pub spare: String,
}

/// Why a manifest cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invalid {
    Json(json::Error),
    Field(&'static str),
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Invalid::Json(error) => write!(f, "the manifest is not JSON ({error})"),
            Invalid::Field(name) => write!(f, "the manifest's {name} is missing or wrong"),
        }
    }
}

/// The installer's name and address for a version and architecture: the
/// only ones a manifest may name.
pub fn installer_name(version: &Version, arch: &str) -> String {
    format!("tsubame-{version}-{arch}.msi")
}

pub fn installer_url(version: &Version, arch: &str) -> String {
    format!(
        "https://github.com/{}/releases/download/v{version}/{}",
        crate::REPOSITORY,
        installer_name(version, arch)
    )
}

fn string<'a>(value: &'a Value, name: &'static str) -> Result<&'a str, Invalid> {
    match value.get(name) {
        Some(Value::String(text)) => Ok(text),
        _ => Err(Invalid::Field(name)),
    }
}

fn integer(value: &Value, name: &'static str) -> Result<u64, Invalid> {
    match value.get(name) {
        Some(Value::Integer(number)) => Ok(*number),
        _ => Err(Invalid::Field(name)),
    }
}

fn version(value: &Value, name: &'static str) -> Result<Version, Invalid> {
    Version::parse(string(value, name)?).ok_or(Invalid::Field(name))
}

fn sha256(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// Lower-case hexadecimal, as the manifest writes SHA-256.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The product of a release's manifest.
pub const PRODUCT: &str = "tsubame";
/// The product of a trial's or a rehearsal's manifest, which updaters
/// refuse.
pub const TRIAL_PRODUCT: &str = "tsubame-trial";

/// Reads a manifest whose signature has been checked.
pub fn parse(bytes: &[u8]) -> Result<Manifest, Invalid> {
    parse_as(bytes, PRODUCT)
}

/// Reads a trial's manifest ([`TRIAL_PRODUCT`]), for `verify-release
/// --trial` only; a release's is refused here.
pub fn parse_trial(bytes: &[u8]) -> Result<Manifest, Invalid> {
    parse_as(bytes, TRIAL_PRODUCT)
}

fn parse_as(bytes: &[u8], product: &str) -> Result<Manifest, Invalid> {
    let value = json::parse(bytes).map_err(Invalid::Json)?;
    if !matches!(value, Value::Object(_)) {
        return Err(Invalid::Field("top level"));
    }
    if integer(&value, "format")? != 1 {
        return Err(Invalid::Field("format"));
    }
    if string(&value, "product")? != product {
        return Err(Invalid::Field("product"));
    }
    let sequence = integer(&value, "sequence")?;
    if sequence == 0 {
        return Err(Invalid::Field("sequence"));
    }
    let offered = version(&value, "version")?;
    let minimum_version = version(&value, "minimum_version")?;
    if minimum_version > offered {
        return Err(Invalid::Field("minimum_version"));
    }
    let Some(Value::Array(items)) = value.get("installers") else {
        return Err(Invalid::Field("installers"));
    };
    if items.is_empty() || items.len() > 4 {
        return Err(Invalid::Field("installers"));
    }
    let mut installers: Vec<Installer> = Vec::new();
    for item in items {
        let arch = string(item, "arch")?;
        if !matches!(arch, "x64" | "arm64") || installers.iter().any(|i| i.arch == arch) {
            return Err(Invalid::Field("arch"));
        }
        let name = string(item, "name")?;
        if name != installer_name(&offered, arch) {
            return Err(Invalid::Field("name"));
        }
        let url = string(item, "url")?;
        if url != installer_url(&offered, arch) {
            return Err(Invalid::Field("url"));
        }
        let size = integer(item, "size")?;
        if size == 0 || size > crate::INSTALLER_LIMIT {
            return Err(Invalid::Field("size"));
        }
        let sha256 = sha256(string(item, "sha256")?).ok_or(Invalid::Field("sha256"))?;
        installers.push(Installer {
            arch: arch.to_string(),
            name: name.to_string(),
            url: url.to_string(),
            size,
            sha256,
        });
    }
    let authenticode = match value.get("authenticode") {
        Some(Value::Bool(on)) => *on,
        _ => return Err(Invalid::Field("authenticode")),
    };
    let publisher = string(&value, "publisher")?;
    if publisher.len() > PUBLISHER_LIMIT
        || publisher.chars().any(char::is_control)
        || publisher.trim() != publisher
    {
        return Err(Invalid::Field("publisher"));
    }
    let Some(keys) = value.get("keys") else {
        return Err(Invalid::Field("keys"));
    };
    let keys = Keys {
        signing: string(keys, "signing")?.to_string(),
        spare: string(keys, "spare")?.to_string(),
    };
    if !crate::keys::is_fingerprint(&keys.signing)
        || !crate::keys::is_fingerprint(&keys.spare)
        || keys.signing == keys.spare
    {
        return Err(Invalid::Field("keys"));
    }
    Ok(Manifest {
        sequence,
        version: offered,
        minimum_version,
        installers,
        authenticode,
        publisher: publisher.to_string(),
        keys,
    })
}

/// A JSON string, quoted.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Writes a manifest as the release workflow does (for tests and tools).
pub fn render(manifest: &Manifest) -> String {
    let installers: Vec<String> = manifest
        .installers
        .iter()
        .map(|i| {
            format!(
                "    {{\n      \"arch\": \"{}\",\n      \"name\": \"{}\",\n      \"url\": \"{}\",\n      \"size\": {},\n      \"sha256\": \"{}\"\n    }}",
                i.arch,
                i.name,
                i.url,
                i.size,
                hex(&i.sha256)
            )
        })
        .collect();
    format!(
        "{{\n  \"format\": 1,\n  \"product\": \"tsubame\",\n  \"sequence\": {},\n  \"version\": \"{}\",\n  \"minimum_version\": \"{}\",\n  \"installers\": [\n{}\n  ],\n  \"authenticode\": {},\n  \"publisher\": {},\n  \"keys\": {{\n    \"signing\": \"{}\",\n    \"spare\": \"{}\"\n  }}\n}}\n",
        manifest.sequence,
        manifest.version,
        manifest.minimum_version,
        installers.join(",\n"),
        manifest.authenticode,
        quoted(&manifest.publisher),
        manifest.keys.signing,
        manifest.keys.spare
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn example() -> Manifest {
        let version = Version::parse("0.2.0").unwrap();
        Manifest {
            sequence: 3,
            version,
            minimum_version: Version::parse("0.1.0").unwrap(),
            installers: vec![Installer {
                arch: "x64".into(),
                name: installer_name(&version, "x64"),
                url: installer_url(&version, "x64"),
                size: 123_456_789,
                sha256: [0xab; 32],
            }],
            authenticode: false,
            publisher: String::new(),
            keys: Keys {
                signing: crate::keys::SIGNING_FINGERPRINT.into(),
                spare: crate::keys::SPARE_FINGERPRINT.into(),
            },
        }
    }

    #[test]
    fn reads_what_it_writes() {
        let manifest = example();
        let text = render(&manifest);
        assert_eq!(parse(text.as_bytes()), Ok(manifest));
        assert!(text.contains(
            "https://github.com/tattsun/tsubame/releases/download/v0.2.0/tsubame-0.2.0-x64.msi"
        ));
    }

    #[test]
    fn reads_a_publisher_it_writes() {
        let mut manifest = example();
        manifest.authenticode = true;
        manifest.publisher = "Example \"Ltd\" \\ 株式会社".into();
        let text = render(&manifest);
        assert!(text.contains(r#""publisher": "Example \"Ltd\" \\ 株式会社","#));
        assert_eq!(parse(text.as_bytes()), Ok(manifest));
    }

    #[test]
    fn a_trials_manifest_is_refused_but_by_parse_trial() {
        let real = render(&example());
        let trial = real.replacen(
            "\"product\": \"tsubame\"",
            "\"product\": \"tsubame-trial\"",
            1,
        );
        assert_ne!(real, trial);
        assert_eq!(parse(trial.as_bytes()), Err(Invalid::Field("product")));
        assert_eq!(parse_trial(trial.as_bytes()), Ok(example()));
        assert_eq!(parse_trial(real.as_bytes()), Err(Invalid::Field("product")));
    }

    #[test]
    fn ignores_members_it_does_not_know() {
        let text =
            render(&example()).replacen("\"format\": 1,", "\"format\": 1, \"notes\": \"x\",", 1);
        assert_eq!(parse(text.as_bytes()), Ok(example()));
    }

    #[test]
    fn refuses_a_wrong_field() {
        let good = render(&example());
        for (from, to, field) in [
            ("\"format\": 1", "\"format\": 2", "format"),
            (
                "\"product\": \"tsubame\"",
                "\"product\": \"other\"",
                "product",
            ),
            ("\"sequence\": 3", "\"sequence\": 0", "sequence"),
            ("\"sequence\": 3", "\"sequence\": \"3\"", "sequence"),
            (
                "\"minimum_version\": \"0.1.0\"",
                "\"minimum_version\": \"0.3.0\"",
                "minimum_version",
            ),
            ("\"version\": \"0.2.0\"", "\"version\": \"0.2\"", "version"),
            ("\"arch\": \"x64\"", "\"arch\": \"x86\"", "arch"),
            (
                "\"name\": \"tsubame-0.2.0-x64.msi\"",
                "\"name\": \"other.msi\"",
                "name",
            ),
            (
                "https://github.com/tattsun",
                "https://example.com/tattsun",
                "url",
            ),
            (
                "releases/download/v0.2.0",
                "releases/download/v0.1.0",
                "url",
            ),
            ("\"size\": 123456789", "\"size\": 0", "size"),
            ("\"size\": 123456789", "\"size\": 1073741825", "size"),
            ("\"sha256\": \"abab", "\"sha256\": \"ABAB", "sha256"),
            ("\"sha256\": \"abab", "\"sha256\": \"ab", "sha256"),
            (
                "\"authenticode\": false",
                "\"authenticode\": 0",
                "authenticode",
            ),
            (
                crate::keys::SPARE_FINGERPRINT,
                crate::keys::SIGNING_FINGERPRINT,
                "keys",
            ),
            (crate::keys::SPARE_FINGERPRINT, "SHA256:short", "keys"),
            ("\"publisher\": \"\"", "\"publisher\": null", "publisher"),
            ("\"publisher\": \"\",", "", "publisher"),
            (
                "\"publisher\": \"\"",
                "\"publisher\": \" Example\"",
                "publisher",
            ),
            (
                "\"publisher\": \"\"",
                "\"publisher\": \"Ex\\u0001ample\"",
                "publisher",
            ),
        ] {
            let bad = good.replacen(from, to, 1);
            assert_ne!(bad, good, "{from}");
            assert_eq!(
                parse(bad.as_bytes()),
                Err(Invalid::Field(field)),
                "{from} -> {to}"
            );
        }
        let long = good.replacen(
            "\"publisher\": \"\"",
            &format!("\"publisher\": \"{}\"", "x".repeat(PUBLISHER_LIMIT + 1)),
            1,
        );
        assert_eq!(parse(long.as_bytes()), Err(Invalid::Field("publisher")));
        let two = good.replacen("  ],", "  , {\"arch\": \"x64\"}],", 1);
        assert!(parse(two.as_bytes()).is_err());
        assert!(matches!(parse(b"[]"), Err(Invalid::Field("top level"))));
        assert!(matches!(parse(b"{"), Err(Invalid::Json(_))));
    }
}
