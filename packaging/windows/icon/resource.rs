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
// What rc.exe writes; Windows has ignored these since 32-bit Windows.
const MOVEABLE_DISCARDABLE: u16 = 0x1010;
const MOVEABLE_PURE_DISCARDABLE: u16 = 0x1030;
const LANG_NEUTRAL: u16 = 0;

/// When building for Windows with Microsoft's linker (or LLVM's), writes
/// `tsubame-icon.res` into the build script's output directory and tells
/// Cargo to give it to the linker with `link_key`, for example
/// `rustc-link-arg-cdylib` or `rustc-link-arg-bin=tsubame-settings`.
/// Elsewhere it does nothing.
#[allow(dead_code)]
pub fn embed(link_key: &str) {
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os != "windows" || env != "msvc" {
        return;
    }
    let file = resource_file(ICON)
        .unwrap_or_else(|error| panic!("packaging/windows/icon/tsubame.ico: {error}"));
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR is set for build scripts"))
        .join("tsubame-icon.res");
    std::fs::write(&out, file).unwrap_or_else(|error| panic!("writing {}: {error}", out.display()));
    println!("cargo:{link_key}={}", out.display());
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
