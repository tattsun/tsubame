//! tsubame's updater: `tsubame-update.exe`, the one program of tsubame
//! that uses the network ([docs/updater.md](../../../docs/updater.md)).
//!
//! What it does, once a day as the local system account (the scheduled
//! task `tsubame-update`) and when a user presses *Check now*:
//!
//! 1. nothing at all unless the machine's answer (or a policy) says yes;
//! 2. fetches `tsubame-update-2.json` and its signature
//!    `tsubame-update-2.json.sig` from the latest release of the project
//!    on GitHub, at most a few kilobytes each, following redirects by hand
//!    to `https` on GitHub's two hosts only ([`url`]);
//! 3. checks the signature over the manifest's exact bytes before reading
//!    a byte of it as JSON: OpenSSH's file signature ([`sshsig`]), RSA 4096
//!    with SHA-512, by one of the two keys compiled in ([`keys`]), or by
//!    the CI key that a statement signed by one of them names
//!    ([`statement`], fetched whoever signed the manifest);
//! 4. reads the manifest ([`manifest`]) and decides ([`decide`]): a newer
//!    version, a sequence number not older than the last one seen, and the
//!    rules for a change of keys;
//! 5. downloads the installer into a directory only the system account and
//!    administrators can write, checks its size and SHA-256 (and its
//!    Authenticode signature once releases are signed), and runs it
//!    silently while holding it open against changes.
//!
//! The library is everything that can be tested on any platform; the
//! Windows calls are in `win`, those of macOS in `mac`. The Mac's updater
//! is `macos`.

#![cfg_attr(not(any(windows, target_os = "macos")), forbid(unsafe_code))]

pub mod base64;
pub mod decide;
pub mod json;
pub mod keys;
#[cfg(target_os = "macos")]
pub mod mac;
#[cfg(unix)]
pub mod macos;
pub mod manifest;
#[cfg(unix)]
pub mod package;
pub mod progress;
pub mod release;
pub mod sshsig;
pub mod state;
pub mod statement;
pub mod trouble;
pub mod url;
pub mod version;
#[cfg(windows)]
pub mod win;

/// Where updates come from: this repository's releases on GitHub.
pub const REPOSITORY: &str = "tattsun/tsubame";

/// The names of the files this updater reads in a release: the manifest
/// and its signature, and the statement naming the CI key and its
/// signature.
pub const MANIFEST_NAME: &str = "tsubame-update-2.json";
pub const STATEMENT_NAME: &str = "tsubame-update-key.json";

/// The macOS manifest ([`manifest::Platform::Macos`]): the Mac's updater
/// reads it, and no Windows updater does (docs/updater.md, "macOS"). It
/// has the statement beside it, as the Windows manifest has.
pub const MACOS_MANIFEST_NAME: &str = "tsubame-update-macos.json";

/// The macOS manifest of the latest release, and its signature.
pub const MACOS_MANIFEST_URL: &str =
    "https://github.com/tattsun/tsubame/releases/latest/download/tsubame-update-macos.json";
pub const MACOS_SIGNATURE_URL: &str =
    "https://github.com/tattsun/tsubame/releases/latest/download/tsubame-update-macos.json.sig";

/// The manifest of the latest release, and its signature.
pub const MANIFEST_URL: &str =
    "https://github.com/tattsun/tsubame/releases/latest/download/tsubame-update-2.json";
pub const SIGNATURE_URL: &str =
    "https://github.com/tattsun/tsubame/releases/latest/download/tsubame-update-2.json.sig";
/// The statement naming the CI key, and its signature: fetched whoever
/// signed the manifest.
pub const STATEMENT_URL: &str =
    "https://github.com/tattsun/tsubame/releases/latest/download/tsubame-update-key.json";
pub const STATEMENT_SIGNATURE_URL: &str =
    "https://github.com/tattsun/tsubame/releases/latest/download/tsubame-update-key.json.sig";

/// The most a manifest, a statement or a signature may have, before
/// anything reads them.
pub const MANIFEST_LIMIT: u64 = 16 * 1024;
pub const STATEMENT_LIMIT: u64 = 4 * 1024;
pub const SIGNATURE_LIMIT: u64 = 8 * 1024;
/// The most an installer may have (a release's is about 120 MB).
pub const INSTALLER_LIMIT: u64 = 1024 * 1024 * 1024;

/// The longest the Windows updater asks for the manifest, the statement
/// and their signatures, all together: a few kilobytes. The installer's
/// download has no such limit, only one on the wait for its next bytes.
pub const CHECK_TIME: std::time::Duration = std::time::Duration::from_secs(120);

/// Whether every installer must carry a valid Authenticode signature by
/// the publisher ([`PUBLISHER`], which says when the manifest's name
/// counts), whatever the manifest says. Off while releases are not
/// signed (docs/release.md, "Signing"). It goes on in the same change that
/// turns `SIGNING` on in `.github/workflows/release.yml`: the release
/// workflow fails when the two disagree. A manifest can also ask for it
/// (`"authenticode": true`, covered by its signature); nothing can switch
/// it off for a version built with it on.
pub const REQUIRE_AUTHENTICODE: bool = false;

/// The publisher an Authenticode signature must name, if the build was
/// given one (`TSUBAME_PUBLISHER`): release builds are once releases are
/// signed (`release.yml` passes the repository variable `PUBLISHER_NAME`
/// to `windows.yml`).
/// So the Authenticode check does not depend on the manifest key. The
/// manifest's `publisher` (covered by its signature) counts only for an
/// updater built without a name, the unsigned versions, and when the spare
/// key signed the manifest ([`decide`]). A manifest that asks for
/// Authenticode with no name either way is refused before anything is
/// downloaded.
pub const PUBLISHER: &str = match option_env!("TSUBAME_PUBLISHER") {
    Some(name) => name,
    None => "",
};

/// The version of tsubame this updater was installed with: the version it
/// updates from.
pub const INSTALLED_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The architecture of the installer this updater installs.
#[cfg(target_arch = "aarch64")]
pub const ARCH: &str = "arm64";
#[cfg(not(target_arch = "aarch64"))]
pub const ARCH: &str = "x64";

#[cfg(test)]
mod tests {
    #[test]
    fn the_addresses_are_the_latest_releases_files() {
        let latest = "https://github.com/tattsun/tsubame/releases/latest/download/";
        for (address, name) in [
            (super::MANIFEST_URL, super::MANIFEST_NAME.to_string()),
            (
                super::MACOS_MANIFEST_URL,
                super::MACOS_MANIFEST_NAME.to_string(),
            ),
            (
                super::MACOS_SIGNATURE_URL,
                format!("{}.sig", super::MACOS_MANIFEST_NAME),
            ),
            (
                super::SIGNATURE_URL,
                format!("{}.sig", super::MANIFEST_NAME),
            ),
            (super::STATEMENT_URL, super::STATEMENT_NAME.to_string()),
            (
                super::STATEMENT_SIGNATURE_URL,
                format!("{}.sig", super::STATEMENT_NAME),
            ),
        ] {
            assert_eq!(address, format!("{latest}{name}"));
        }
    }
}
