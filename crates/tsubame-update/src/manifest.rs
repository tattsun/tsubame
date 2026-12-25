//! The manifest, `tsubame-update-2.json`: what the latest release offers.
//! (Updaters up to v0.4.0 read `tsubame-update.json`, in the same form.)
//!
//! Made by the release workflow (scripts/release-manifest.py), signed by
//! the CI key there or by hand with the main or the spare key
//! (docs/release.md), read here only after that signature has been
//! checked. Its form (format 1):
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
//! "tsubame-trial"` ([`TRIAL_PRODUCT`]). Every updater requires `tsubame`
//! and refuses that, so a trial's manifest, though the CI key signed it,
//! is useless in a release. Only `verify-release --trial` reads one
//! ([`parse_on`]), to check the trial's signatures as the updaters
//! would.
//!
//! **The macOS manifest**, `tsubame-update-macos.json` ([`Platform::Macos`]),
//! has the same form, for the Mac's installer package: each entry of
//! `installers` names `tsubame-<version>-macos-<arch>.pkg` at that
//! release's address, `authenticode` is `false` and `publisher` empty (a
//! package's signature is checked by `pkgutil` and Gatekeeper,
//! docs/updater.md, "macOS"). It is a file of its own, signed in a
//! namespace of its own ([`Platform::namespace`]), because the Windows
//! updaters already installed refuse a manifest that names anything but
//! their MSI: an entry for the package in `tsubame-update-2.json` would
//! stop every Windows update. Neither updater reads the other's manifest:
//! the names of the installers differ, and so does the namespace its
//! signature must have.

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
    Platform::Windows.installer_name(version, arch)
}

pub fn installer_url(version: &Version, arch: &str) -> String {
    Platform::Windows.installer_url(version, arch)
}

/// Which updater a manifest is for: each has a file of its own in the
/// release, signed in a namespace of its own, and names its own kind of
/// installer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    /// `tsubame-update.exe`: `tsubame-update-2.json`, MSI installers.
    Windows,
    /// The Mac's updater: `tsubame-update-macos.json`, installer packages.
    Macos,
}

impl Platform {
    /// The manifest's name in a release (its signature adds `.sig`).
    pub fn manifest_name(self) -> &'static str {
        match self {
            Platform::Windows => crate::MANIFEST_NAME,
            Platform::Macos => crate::MACOS_MANIFEST_NAME,
        }
    }

    /// The namespace the manifest's signature is made in
    /// (`ssh-keygen -Y sign -n`): a signature made for one platform's
    /// manifest is never taken for the other's.
    pub fn namespace(self) -> &'static str {
        match self {
            Platform::Windows => crate::sshsig::NAMESPACE,
            Platform::Macos => crate::sshsig::MACOS_NAMESPACE,
        }
    }

    /// The installer's name for a version and architecture: the only one
    /// a manifest may name.
    pub fn installer_name(self, version: &Version, arch: &str) -> String {
        match self {
            Platform::Windows => format!("tsubame-{version}-{arch}.msi"),
            Platform::Macos => format!("tsubame-{version}-macos-{arch}.pkg"),
        }
    }

    /// The installer's address: that version's release, on GitHub.
    pub fn installer_url(self, version: &Version, arch: &str) -> String {
        format!(
            "https://github.com/{}/releases/download/v{version}/{}",
            crate::REPOSITORY,
            self.installer_name(version, arch)
        )
    }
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
    parse_as(bytes, PRODUCT, Platform::Windows)
}

/// Reads a trial's manifest ([`TRIAL_PRODUCT`]) for Windows; a release's is
/// refused here. `verify-release --trial` uses [`parse_on`].
pub fn parse_trial(bytes: &[u8]) -> Result<Manifest, Invalid> {
    parse_as(bytes, TRIAL_PRODUCT, Platform::Windows)
}

/// Reads a manifest for `platform`, a release's or a trial's.
pub fn parse_on(platform: Platform, bytes: &[u8], trial: bool) -> Result<Manifest, Invalid> {
    let product = if trial { TRIAL_PRODUCT } else { PRODUCT };
    parse_as(bytes, product, platform)
}

fn parse_as(bytes: &[u8], product: &str, platform: Platform) -> Result<Manifest, Invalid> {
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
        if name != platform.installer_name(&offered, arch) {
            return Err(Invalid::Field("name"));
        }
        let url = string(item, "url")?;
        if url != platform.installer_url(&offered, arch) {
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
    // A package has no Authenticode signature: a manifest that asks the
    // Mac's updater for one is a mistake.
    if platform == Platform::Macos && authenticode {
        return Err(Invalid::Field("authenticode"));
    }
    if platform == Platform::Macos && !publisher.is_empty() {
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

    /// The macOS manifest of the same release.
    pub fn example_macos() -> Manifest {
        let version = Version::parse("0.2.0").unwrap();
        let mut manifest = example();
        manifest.installers = vec![Installer {
            arch: "arm64".into(),
            name: Platform::Macos.installer_name(&version, "arm64"),
            url: Platform::Macos.installer_url(&version, "arm64"),
            size: 98_765_432,
            sha256: [0xcd; 32],
        }];
        manifest
    }

    #[test]
    fn reads_the_macos_manifest_it_writes() {
        let manifest = example_macos();
        let text = render(&manifest);
        assert!(text.contains(
            "https://github.com/tattsun/tsubame/releases/download/v0.2.0/tsubame-0.2.0-macos-arm64.pkg"
        ));
        assert_eq!(
            parse_on(Platform::Macos, text.as_bytes(), false),
            Ok(manifest)
        );
        // Intel Macs, should a release have their package.
        let intel = text
            .replace("macos-arm64.pkg", "macos-x64.pkg")
            .replace("\"arm64\"", "\"x64\"");
        assert!(parse_on(Platform::Macos, intel.as_bytes(), false).is_ok());
        let trial = text.replacen(
            "\"product\": \"tsubame\"",
            "\"product\": \"tsubame-trial\"",
            1,
        );
        assert_eq!(
            parse_on(Platform::Macos, trial.as_bytes(), true),
            Ok(example_macos())
        );
        assert_eq!(
            parse_on(Platform::Macos, trial.as_bytes(), false),
            Err(Invalid::Field("product"))
        );
        assert_eq!(
            parse_on(Platform::Macos, text.as_bytes(), true),
            Err(Invalid::Field("product"))
        );
    }

    #[test]
    fn neither_platform_reads_the_others_manifest() {
        let windows = render(&example());
        let macos = render(&example_macos());
        assert_eq!(parse(macos.as_bytes()), Err(Invalid::Field("name")));
        assert_eq!(
            parse_on(Platform::Windows, macos.as_bytes(), false),
            Err(Invalid::Field("name"))
        );
        assert_eq!(
            parse_on(Platform::Macos, windows.as_bytes(), false),
            Err(Invalid::Field("name"))
        );
        // The MSI's name for arm64 is not the package's either.
        let msi = windows.replace("x64", "arm64");
        assert_eq!(
            parse_on(Platform::Macos, msi.as_bytes(), false),
            Err(Invalid::Field("name"))
        );
        assert_ne!(Platform::Windows.namespace(), Platform::Macos.namespace());
        assert_ne!(
            Platform::Windows.manifest_name(),
            Platform::Macos.manifest_name()
        );
    }

    #[test]
    fn the_macos_manifest_asks_for_no_authenticode() {
        let good = render(&example_macos());
        for (from, to, field) in [
            (
                "\"authenticode\": false",
                "\"authenticode\": true",
                "authenticode",
            ),
            (
                "\"publisher\": \"\"",
                "\"publisher\": \"Example\"",
                "publisher",
            ),
            (
                "\"name\": \"tsubame-0.2.0-macos-arm64.pkg\"",
                "\"name\": \"tsubame-0.2.0-macos-arm64.dmg\"",
                "name",
            ),
            (
                "download/v0.2.0/tsubame-0.2.0-macos-arm64.pkg",
                "download/v0.2.0/tsubame-uninstall.pkg",
                "url",
            ),
        ] {
            let bad = good.replacen(from, to, 1);
            assert_ne!(bad, good, "{from}");
            assert_eq!(
                parse_on(Platform::Macos, bad.as_bytes(), false),
                Err(Invalid::Field(field)),
                "{from} -> {to}"
            );
        }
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
