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

/// One node of a version resource, read back: (key, type, value, children).
#[derive(Debug)]
struct Node {
    key: String,
    kind: u16,
    value: Vec<u8>,
    children: Vec<Node>,
}

/// Reads the node at `at`, with Microsoft's layout: length, value length
/// (characters for text), type, the key with its zero, the value and the
/// children on four bytes. Checks that the length covers exactly that.
fn read_node(data: &[u8], at: usize) -> (Node, usize) {
    let length = usize::from(word(data, at));
    let value_length = usize::from(word(data, at + 2));
    let kind = word(data, at + 4);
    let mut position = at + 6;
    let mut key = Vec::new();
    loop {
        let unit = word(data, position);
        position += 2;
        if unit == 0 {
            break;
        }
        key.push(unit);
    }
    let end = at + length;
    let value_bytes = if kind == 1 {
        value_length * 2
    } else {
        value_length
    };
    let mut value = Vec::new();
    if value_bytes > 0 {
        position = position.div_ceil(4) * 4;
        value = data[position..position + value_bytes].to_vec();
        position += value_bytes;
    }
    let mut children = Vec::new();
    while position.div_ceil(4) * 4 < end {
        position = position.div_ceil(4) * 4;
        let (child, child_end) = read_node(data, position);
        children.push(child);
        position = child_end;
    }
    assert_eq!(
        position,
        end,
        "the length of {:?} covers its value and its children",
        String::from_utf16(&key)
    );
    (
        Node {
            key: String::from_utf16(&key).unwrap(),
            kind,
            value,
            children,
        },
        end,
    )
}

fn text(value: &[u8]) -> String {
    let units: Vec<u16> = value
        .chunks(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    assert_eq!(units.last(), Some(&0), "a string ends with a zero");
    String::from_utf16(&units[..units.len() - 1]).unwrap()
}

#[test]
fn the_version_resource_names_the_product_and_the_file() {
    let program = resource::Program {
        file: "tsubame-host.exe",
        description: "tsubame の変換エンジン",
        dll: false,
    };
    let info = resource::version_info(&program, "0.12.3").unwrap();
    let (root, end) = read_node(&info, 0);
    assert_eq!(end, info.len());
    assert_eq!(root.key, "VS_VERSION_INFO");
    assert_eq!(root.kind, 0);
    // VS_FIXEDFILEINFO: the signature, 0.12.3.0 as file and product version,
    // no flags, Windows NT, an application.
    let fixed: Vec<u32> = root
        .value
        .chunks(4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    assert_eq!(
        fixed,
        [
            0xFEEF_04BD,
            0x0001_0000,
            12,
            3 << 16,
            12,
            3 << 16,
            0x3F,
            0,
            0x0004_0004,
            1,
            0,
            0,
            0
        ]
    );
    let [string_file_info, var_file_info] = &root.children[..] else {
        panic!("{root:?}")
    };
    assert_eq!(string_file_info.key, "StringFileInfo");
    let [table] = &string_file_info.children[..] else {
        panic!("{string_file_info:?}")
    };
    assert_eq!(table.key, "041104b0", "Japanese, in UTF-16");
    let strings: Vec<(String, String)> = table
        .children
        .iter()
        .map(|node| (node.key.clone(), text(&node.value)))
        .collect();
    let get = |key: &str| {
        strings
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(get("ProductName"), Some("tsubame"));
    assert_eq!(get("ProductVersion"), Some("0.12.3"));
    assert_eq!(get("FileVersion"), Some("0.12.3"));
    assert_eq!(get("FileDescription"), Some("tsubame の変換エンジン"));
    assert_eq!(get("OriginalFilename"), Some("tsubame-host.exe"));
    assert_eq!(get("InternalName"), Some("tsubame-host"));
    assert_eq!(get("LegalCopyright"), Some(resource::COPYRIGHT));
    assert!(table.children.iter().all(|node| node.kind == 1));
    assert_eq!(var_file_info.key, "VarFileInfo");
    let [translation] = &var_file_info.children[..] else {
        panic!("{var_file_info:?}")
    };
    assert_eq!(translation.key, "Translation");
    assert_eq!(translation.value, [0x11, 0x04, 0xB0, 0x04]);
    // A DLL says so.
    let dll = resource::Program {
        file: "tsubame_tsf.dll",
        description: "tsubame 日本語入力",
        dll: true,
    };
    let (root, _) = read_node(&resource::version_info(&dll, "1.0.0").unwrap(), 0);
    assert_eq!(root.value[36..40], 2u32.to_le_bytes(), "VFT_DLL");
}

#[test]
fn the_resource_file_holds_the_version_after_the_icon() {
    let program = resource::Program {
        file: "tsubame-settings.exe",
        description: "tsubame の設定",
        dll: false,
    };
    let info = resource::version_info(&program, "0.4.0").unwrap();
    let mut file = resource::resource_file(ICON).unwrap();
    let icons = entries(&file).len();
    resource::add_version(&mut file, &info);
    let entries = entries(&file);
    assert_eq!(entries.len(), icons + 1);
    assert_eq!(
        entries[icons],
        (16, 1, 0x0030, 0x0411, info.clone()),
        "RT_VERSION, VS_VERSION_INFO, Japanese"
    );
    // Without the icon: the empty resource, then the version.
    let mut file = resource::empty_resource_file();
    resource::add_version(&mut file, &info);
    let entries = self::entries(&file);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0], (0, 0, 0, 0, Vec::new()));
}

#[test]
fn a_version_that_is_not_three_numbers_is_refused() {
    let program = resource::Program {
        file: "tsubame.exe",
        description: "x",
        dll: false,
    };
    for version in ["", "1.2", "1.2.3.4", "1.2.x", "1.2.3-beta", "70000.0.0"] {
        assert!(
            resource::version_info(&program, version).is_err(),
            "{version}"
        );
    }
}
