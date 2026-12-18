//! tsubame's icon (`tsubame.ico` beside this file, drawn from the site's
//! mark by `scripts/make-icon.py`) as a compiled resource file, for the
//! Windows programs and the text service's DLL. Their build scripts include
//! this file with `#[path]`; it is not a crate of its own.
//!
//! A compiled resource file (`.res`) is what a resource compiler (`rc.exe`)
//! makes from a script, and what Microsoft's linker, and LLVM's, take as an
//! input and put into the program's resource section. For one icon it is a
//! short list of headers and the images themselves, so it is written here
//! instead: no resource compiler has to be found on the build machine, and
//! no crate is needed. The format is Microsoft's "Resource File Formats"
//! (RESOURCEHEADER, and for icons GRPICONDIR and GRPICONDIRENTRY).
//!
//! What is in it: one icon group, [`ICON_ID`], and each image of the icon
//! file as an icon of its own, numbered from 1, in language-neutral
//! resources. Windows picks the image of the size it needs from the group.
//!
//! And the program's version information (VS_VERSIONINFO, Microsoft's
//! "VERSIONINFO resource"): the product's name and version, the same in
//! every program of a build, and what the file is. Explorer shows it in a
//! file's details, Task Manager shows the description as the process's
//! name, and SignPath Foundation signs only files that have it
//! (docs/release-ci.md, "Authenticode through SignPath"). The installer's
//! custom actions DLL has it without the icon ([`embed_version`]).

use std::path::PathBuf;

/// The icon group's resource identifier. The text service registers its
/// profile with this icon (`register.rs`) and the settings program loads it
/// for its windows (`win/mod.rs`); Explorer shows the first group of a
/// program, which this is. Not 1: the profile names its icon by minus this
/// number, and on CI's Windows neither the list of Win+Space nor
/// `ExtractIconEx` showed an icon for -1 (-1 is also how that function is
/// asked for the number of icons in a file).
/// 101 is where Visual Studio starts numbering resources.
#[allow(dead_code)]
pub const ICON_ID: u16 = 101;

/// The icon file, read when the build script was compiled (so a changed
/// icon recompiles and reruns the script).
const ICON: &[u8] = include_bytes!("tsubame.ico");

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;
/// The version resource's name, as rc.exe numbers it.
const VS_VERSION_INFO: u16 = 1;
/// Japanese, the language of the descriptions and of tsubame's pages.
const LANG_JAPANESE: u16 = 0x0411;
/// UTF-16, the code page a version resource's strings are written in.
const CODE_PAGE_UNICODE: u16 = 1200;
const MOVEABLE_PURE: u16 = 0x0030;
/// The product, in every program's version resource.
pub const PRODUCT: &str = "tsubame";
/// As in LICENSE-MIT.
pub const COPYRIGHT: &str = "Copyright (c) 2026 The tsubame contributors";
// What rc.exe writes; Windows has ignored these since 32-bit Windows.
const MOVEABLE_DISCARDABLE: u16 = 0x1010;
const MOVEABLE_PURE_DISCARDABLE: u16 = 0x1030;
const LANG_NEUTRAL: u16 = 0;

/// What a program says of itself in its version resource.
#[allow(dead_code)]
pub struct Program {
    /// Its file's name, as installed: `tsubame-host.exe`.
    pub file: &'static str,
    /// What it is, in Japanese, as Task Manager and Explorer show it.
    pub description: &'static str,
    /// A DLL rather than a program.
    pub dll: bool,
}

/// When building for Windows with Microsoft's linker (or LLVM's), writes
/// `tsubame-icon.res`, with the icon and the program's version resource,
/// into the build script's output directory and tells Cargo to give it to
/// the linker with `link_key`, for example `rustc-link-arg-cdylib` or
/// `rustc-link-arg-bin=tsubame-settings`. Elsewhere it does nothing. The
/// version is the crate's (the workspace's).
#[allow(dead_code)]
pub fn embed(link_key: &str, program: &Program) {
    write_and_link(link_key, program, true);
}

/// As [`embed`], without the icon: for the installer's custom actions DLL,
/// which nobody sees.
#[allow(dead_code)]
pub fn embed_version(link_key: &str, program: &Program) {
    write_and_link(link_key, program, false);
}

fn write_and_link(link_key: &str, program: &Program, icon: bool) {
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os != "windows" || env != "msvc" {
        return;
    }
    let version =
        std::env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION is set for build scripts");
    let info =
        version_info(program, &version).unwrap_or_else(|error| panic!("{}: {error}", program.file));
    let mut file = if icon {
        resource_file(ICON)
            .unwrap_or_else(|error| panic!("packaging/windows/icon/tsubame.ico: {error}"))
    } else {
        empty_resource_file()
    };
    add_version(&mut file, &info);
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR is set for build scripts"))
        .join("tsubame-icon.res");
    std::fs::write(&out, file).unwrap_or_else(|error| panic!("writing {}: {error}", out.display()));
    println!("cargo:{link_key}={}", out.display());
}

/// A resource file with nothing in it yet.
pub fn empty_resource_file() -> Vec<u8> {
    let mut out = Vec::new();
    // An empty resource first: it marks the file as a 32-bit resource file.
    resource(&mut out, 0, 0, 0, 0, &[]);
    out
}

/// Adds a version resource (from [`version_info`]) to a resource file.
pub fn add_version(file: &mut Vec<u8>, info: &[u8]) {
    resource(
        file,
        RT_VERSION,
        VS_VERSION_INFO,
        MOVEABLE_PURE,
        LANG_JAPANESE,
        info,
    );
}

/// The version resource of a program of version `version` (`a.b.c`, as in
/// Cargo.toml): VS_VERSIONINFO with its fixed part (the version as four
/// numbers, the last 0), and the strings of one table, Japanese in UTF-16.
pub fn version_info(program: &Program, version: &str) -> Result<Vec<u8>, String> {
    let numbers: Vec<u16> = version
        .split('.')
        .map(|part| {
            part.parse::<u16>()
                .map_err(|_| format!("the version {version} is not a.b.c"))
        })
        .collect::<Result<_, _>>()?;
    let [major, minor, patch] = numbers[..] else {
        return Err(format!("the version {version} is not a.b.c"));
    };
    // VS_FIXEDFILEINFO: signature, structure version, file and product
    // version (high and low words of each), the flags' mask and the flags
    // (none: not a debug, patched or pre-release build), the OS
    // (VOS_NT_WINDOWS32), the file type (VFT_APP or VFT_DLL), subtype and
    // date (none).
    let high = (u32::from(major) << 16) | u32::from(minor);
    let low = u32::from(patch) << 16;
    let mut fixed = Vec::new();
    for value in [
        0xFEEF_04BD,
        0x0001_0000,
        high,
        low,
        high,
        low,
        0x3F,
        0,
        0x0004_0004,
        if program.dll { 2 } else { 1 },
        0,
        0,
        0,
    ] {
        fixed.extend_from_slice(&u32::to_le_bytes(value));
    }
    let strings: Vec<Vec<u8>> = [
        ("CompanyName", "The tsubame contributors"),
        ("FileDescription", program.description),
        ("FileVersion", version),
        (
            "InternalName",
            program
                .file
                .rsplit_once('.')
                .map_or(program.file, |(stem, _)| stem),
        ),
        ("LegalCopyright", COPYRIGHT),
        ("OriginalFilename", program.file),
        ("ProductName", PRODUCT),
        ("ProductVersion", version),
    ]
    .into_iter()
    .map(|(key, value)| node(key, Value::Text(value), &[]))
    .collect();
    let table_key = format!("{LANG_JAPANESE:04x}{CODE_PAGE_UNICODE:04x}");
    let table = node(&table_key, Value::None, &strings);
    let string_file_info = node("StringFileInfo", Value::None, &[table]);
    let mut translation = Vec::new();
    translation.extend_from_slice(&LANG_JAPANESE.to_le_bytes());
    translation.extend_from_slice(&CODE_PAGE_UNICODE.to_le_bytes());
    let var = node("Translation", Value::Binary(&translation), &[]);
    let var_file_info = node("VarFileInfo", Value::None, &[var]);
    Ok(node(
        "VS_VERSION_INFO",
        Value::Binary(&fixed),
        &[string_file_info, var_file_info],
    ))
}

/// The value of a node of a version resource.
enum Value<'a> {
    None,
    Text(&'a str),
    Binary(&'a [u8]),
}

/// One node of a version resource: its length, the length of its value
/// (in characters for text, bytes otherwise), its type (1 text, 0 binary),
/// its key in UTF-16 with a terminating zero, then the value and the
/// children, each starting on four bytes. The length counts the node's own
/// bytes and its children, and no padding after them.
fn node(key: &str, value: Value, children: &[Vec<u8>]) -> Vec<u8> {
    let utf16 = |text: &str| -> Vec<u8> {
        text.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect()
    };
    let (value_length, kind, bytes) = match value {
        Value::None => (0, 1, Vec::new()),
        Value::Text(text) => ((text.encode_utf16().count() + 1) as u16, 1, utf16(text)),
        Value::Binary(data) => (data.len() as u16, 0, data.to_vec()),
    };
    let mut out = vec![0, 0];
    out.extend_from_slice(&value_length.to_le_bytes());
    out.extend_from_slice(&u16::to_le_bytes(kind));
    out.extend_from_slice(&utf16(key));
    if !bytes.is_empty() {
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        out.extend_from_slice(&bytes);
    }
    for child in children {
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        out.extend_from_slice(child);
    }
    let length = out.len() as u16;
    out[..2].copy_from_slice(&length.to_le_bytes());
    out
}

/// The resource file for an icon file's images.
pub fn resource_file(icon: &[u8]) -> Result<Vec<u8>, String> {
    let word = |at: usize| -> Result<u16, String> {
        icon.get(at..at + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .ok_or_else(|| "the icon file is cut short".to_string())
    };
    let dword = |at: usize| -> Result<u32, String> {
        icon.get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or_else(|| "the icon file is cut short".to_string())
    };
    if word(0)? != 0 || word(2)? != 1 {
        return Err("not an icon file".to_string());
    }
    let count = word(4)?;
    if count == 0 {
        return Err("the icon file has no images".to_string());
    }
    let mut out = Vec::new();
    // An empty resource first: it marks the file as a 32-bit resource file.
    resource(&mut out, 0, 0, 0, 0, &[]);
    // GRPICONDIR, then a GRPICONDIRENTRY per image: the icon file's
    // directory entry with the image's identifier instead of its offset.
    let mut group = Vec::new();
    group.extend_from_slice(&0u16.to_le_bytes());
    group.extend_from_slice(&1u16.to_le_bytes());
    group.extend_from_slice(&count.to_le_bytes());
    for index in 0..count {
        let entry = 6 + 16 * usize::from(index);
        let header = icon
            .get(entry..entry + 8)
            .ok_or_else(|| "the icon file's directory is cut short".to_string())?;
        let length = dword(entry + 8)?;
        let offset = dword(entry + 12)? as usize;
        let image = icon
            .get(offset..offset + length as usize)
            .ok_or_else(|| format!("image {} lies outside the icon file", index + 1))?;
        let id = index + 1;
        resource(
            &mut out,
            RT_ICON,
            id,
            MOVEABLE_DISCARDABLE,
            LANG_NEUTRAL,
            image,
        );
        group.extend_from_slice(header);
        group.extend_from_slice(&length.to_le_bytes());
        group.extend_from_slice(&id.to_le_bytes());
    }
    resource(
        &mut out,
        RT_GROUP_ICON,
        ICON_ID,
        MOVEABLE_PURE_DISCARDABLE,
        LANG_NEUTRAL,
        &group,
    );
    Ok(out)
}

/// One RESOURCEHEADER with a numbered type and name (32 bytes), then the
/// data, padded to four bytes.
fn resource(out: &mut Vec<u8>, kind: u16, name: u16, flags: u16, language: u16, data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&32u32.to_le_bytes());
    for value in [0xFFFF, kind, 0xFFFF, name] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    // DataVersion, MemoryFlags, LanguageId, Version, Characteristics.
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&language.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}
