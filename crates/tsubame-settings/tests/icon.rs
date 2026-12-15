//! The resource file the build scripts link into the Windows programs
//! (`packaging/windows/icon/resource.rs`), read back here as a linker reads
//! it: on every platform, so that a mistake shows before the Windows job.
//! CI's Windows job then checks the icons Windows itself takes out of the
//! installed files (`scripts/ci-installer-checks.ps1`).

#[path = "../../../packaging/windows/icon/resource.rs"]
mod resource;

const ICON: &[u8] = include_bytes!("../../../packaging/windows/icon/tsubame.ico");

fn word(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}

fn dword(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

/// One resource of the file: (type, name, memory flags, language, data).
type Entry = (u16, u16, u16, u16, Vec<u8>);

fn entries(file: &[u8]) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < file.len() {
        let size = dword(file, at) as usize;
        let header = dword(file, at + 4) as usize;
        assert_eq!(
            header, 32,
            "a header with numbered type and name is 32 bytes"
        );
        assert_eq!(word(file, at + 8), 0xFFFF, "the type is a number");
        assert_eq!(word(file, at + 12), 0xFFFF, "the name is a number");
        assert_eq!(dword(file, at + 16), 0, "data version");
        assert_eq!(dword(file, at + 24), 0, "version");
        assert_eq!(dword(file, at + 28), 0, "characteristics");
        let data = file[at + header..at + header + size].to_vec();
        out.push((
            word(file, at + 10),
            word(file, at + 14),
            word(file, at + 20),
            word(file, at + 22),
            data,
        ));
        // Padded with zeros to four bytes.
        let end = at + header + size;
        at = end.div_ceil(4) * 4;
        assert!(file[end..at].iter().all(|&b| b == 0));
    }
    assert_eq!(at, file.len());
    out
}

#[test]
fn the_resource_file_holds_the_icon_as_one_group() {
    let file = resource::resource_file(ICON).unwrap();
    let entries = entries(&file);
    let count = usize::from(word(ICON, 4));
    assert_eq!(count, 8, "the icon has eight sizes (scripts/make-icon.py)");
    assert_eq!(entries.len(), count + 2);

    // The empty resource that marks a 32-bit resource file.
    assert_eq!(entries[0], (0, 0, 0, 0, Vec::new()));

    // Each image as it is in the icon file, numbered from 1, neutral.
    for index in 0..count {
        let directory = 6 + 16 * index;
        let length = dword(ICON, directory + 8) as usize;
        let offset = dword(ICON, directory + 12) as usize;
        let (kind, name, flags, language, data) = &entries[index + 1];
        assert_eq!(*kind, 3, "RT_ICON");
        assert_eq!(usize::from(*name), index + 1);
        assert_eq!(*flags, 0x1010);
        assert_eq!(*language, 0);
        assert_eq!(data[..], ICON[offset..offset + length]);
    }

    // The group: the icon file's directory, each entry with its image's
    // number in place of the offset.
    let (kind, name, flags, language, group) = &entries[count + 1];
    assert_eq!(*kind, 14, "RT_GROUP_ICON");
    assert_eq!(*name, resource::ICON_ID);
    assert_eq!(*flags, 0x1030);
    assert_eq!(*language, 0);
    assert_eq!(group[..6], ICON[..6]);
    assert_eq!(group.len(), 6 + 14 * count);
    for index in 0..count {
        let entry = &group[6 + 14 * index..6 + 14 * (index + 1)];
        let directory = &ICON[6 + 16 * index..6 + 16 * (index + 1)];
        assert_eq!(entry[..12], directory[..12]);
        assert_eq!(usize::from(word(entry, 12)), index + 1);
    }
    // The sizes Windows picks from: 16 to 48 for an input method's icon
    // (Microsoft's requirements), 64, and 256 (stored as 0).
    let sizes: Vec<u8> = (0..count).map(|i| group[6 + 14 * i]).collect();
    assert_eq!(sizes, [16, 20, 24, 32, 40, 48, 64, 0]);
}

#[test]
fn a_damaged_icon_file_is_refused() {
    assert!(resource::resource_file(&[]).is_err());
    assert!(resource::resource_file(&ICON[..6]).is_err());
    let mut no_images = ICON[..6].to_vec();
    no_images[4] = 0;
    no_images[5] = 0;
    assert!(resource::resource_file(&no_images).is_err());
    // An image that lies past the end of the file.
    assert!(resource::resource_file(&ICON[..ICON.len() - 1]).is_err());
}
