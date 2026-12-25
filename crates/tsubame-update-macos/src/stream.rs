//! A release's macOS files handed to `verify-release -` on its standard
//! input: the updater runs in App Sandbox, which lets it read no folder
//! of the caller's, so the release workflow (`macos-try`) sends the files
//! themselves. Each file is its name on a line, its size on a line, then
//! its bytes:
//!
//! ```text
//! tsubame-update-macos.json
//! 712
//! <712 bytes>
//! ```
//!
//! Only the names `verify-release` reads, each at most once and no longer
//! than the updater would fetch. [`read`] writes them into a new folder
//! (in the program's container), which it checks as it does any.

use std::fs;
use std::io::{BufRead, Read};
use std::path::Path;

/// The most a name's or a size's line may hold.
const LINE: u64 = 256;

/// The most each file may have, by its name; `None`: not a name it takes.
fn limit(name: &str) -> Option<u64> {
    let manifest = tsubame_update::MACOS_MANIFEST_NAME;
    let statement = tsubame_update::STATEMENT_NAME;
    if name == manifest {
        Some(tsubame_update::MANIFEST_LIMIT)
    } else if name == statement {
        Some(tsubame_update::STATEMENT_LIMIT)
    } else if name == format!("{manifest}.sig") || name == format!("{statement}.sig") {
        Some(tsubame_update::SIGNATURE_LIMIT)
    } else if is_package(name) {
        Some(tsubame_update::INSTALLER_LIMIT)
    } else {
        None
    }
}

/// `tsubame-<version>-macos-<arm64|x64>.pkg`.
fn is_package(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("tsubame-") else {
        return false;
    };
    let Some((version, arch)) = rest.split_once("-macos-") else {
        return false;
    };
    tsubame_update::version::Version::parse(version).is_some()
        && (arch == "arm64.pkg" || arch == "x64.pkg")
}

/// One line, without its end, at most [`LINE`] bytes; `None` at the end.
fn line(input: &mut dyn BufRead) -> Result<Option<String>, String> {
    let mut bytes = Vec::new();
    input
        .take(LINE + 1)
        .read_until(b'\n', &mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.is_empty() {
        return Ok(None);
    }
    if bytes.pop() != Some(b'\n') {
        return Err("a line too long, or not ended".into());
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| "a line that is not text".into())
}

/// Reads the files from `input` into the folder `into` (made new).
pub fn read(input: &mut dyn BufRead, into: &Path) -> Result<Vec<String>, String> {
    fs::create_dir(into).map_err(|error| format!("{}: {error}", into.display()))?;
    let mut names: Vec<String> = Vec::new();
    while let Some(name) = line(input)? {
        let limit = limit(&name).ok_or(format!("not a file verify-release reads: {name:?}"))?;
        if names.contains(&name) {
            return Err(format!("{name} twice"));
        }
        let size: u64 = line(input)?
            .ok_or(format!("{name}: no size"))?
            .parse()
            .map_err(|_| format!("{name}: not a size"))?;
        if size > limit {
            return Err(format!("{name}: {size} bytes, more than {limit}"));
        }
        let path = into.join(&name);
        let mut file = fs::File::create(&path).map_err(|error| format!("{name}: {error}"))?;
        let copied = std::io::copy(&mut input.take(size), &mut file)
            .map_err(|error| format!("{name}: {error}"))?;
        if copied != size {
            return Err(format!("{name}: {copied} bytes of {size}"));
        }
        names.push(name);
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, bytes) in files {
            out.extend_from_slice(format!("{name}\n{}\n", bytes.len()).as_bytes());
            out.extend_from_slice(bytes);
        }
        out
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tsubame-stream-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn reads_the_files_it_names_and_nothing_else() {
        let into = folder("good");
        let files: [(&str, &[u8]); 3] = [
            ("tsubame-update-macos.json", b"{}\n"),
            ("tsubame-update-macos.json.sig", b"sig"),
            ("tsubame-0.6.0-macos-arm64.pkg", b"\x00\x01package\n\n"),
        ];
        let names = read(&mut &stream(&files)[..], &into).unwrap();
        assert_eq!(names.len(), 3);
        for (name, bytes) in files {
            assert_eq!(fs::read(into.join(name)).unwrap(), bytes);
        }
        let _ = fs::remove_dir_all(&into);

        for (what, input) in [
            ("another name", stream(&[("../x", b"1")])),
            (
                "a path",
                stream(&[("tsubame-0.6.0-macos-arm64.pkg/x", b"1")]),
            ),
            (
                "twice",
                stream(&[
                    ("tsubame-update-key.json", b"1"),
                    ("tsubame-update-key.json", b"1"),
                ]),
            ),
            (
                "too long",
                stream(&[("tsubame-update-key.json", &[b'x'; 5000])]),
            ),
            ("cut short", b"tsubame-update-key.json\n10\nshort".to_vec()),
            ("no size", b"tsubame-update-key.json\n".to_vec()),
            (
                "a size that is not one",
                b"tsubame-update-key.json\nten\n".to_vec(),
            ),
        ] {
            let into = folder("bad");
            assert!(read(&mut &input[..], &into).is_err(), "{what}");
            let _ = fs::remove_dir_all(&into);
        }
    }
}
