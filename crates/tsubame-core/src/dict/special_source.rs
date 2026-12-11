//! Sources of what a dictionary holds besides its words (see
//! [`special`](super::special)): Mozc's symbol, 顔文字, emoji and single-kanji
//! tables, and Japan Post's postal code file.
//!
//! All of them are optional. A dictionary built without them converts as
//! before and offers only the symbols and 顔文字 that are built into
//! [`crate::rewrite`].

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use super::builder::BuildError;
use super::source::MozcSource;
use super::special::{Extras, PostalEntry, SpecialEntry};
use crate::kana::is_hiragana;
use crate::rewrite::Kind;

/// File names in a [`MozcSource`] directory, as `scripts/fetch-data.sh`
/// stores them. In the Mozc repository they are `src/data/symbol/symbol.tsv`,
/// `src/data/emoticon/emoticon.tsv`, `src/data/emoji/emoji_data.tsv` and
/// `src/data/single_kanji/single_kanji.tsv`.
pub const MOZC_SYMBOL_FILE: &str = "symbol.tsv";
pub const MOZC_EMOTICON_FILE: &str = "emoticon.tsv";
pub const MOZC_EMOJI_FILE: &str = "emoji_data.tsv";
pub const MOZC_SINGLE_KANJI_FILE: &str = "single_kanji.tsv";

/// The reading under which every 顔文字 of the data is listed.
pub const ALL_EMOTICONS_READING: &str = "かおもじ";

/// The newest emoji version that is stored. Newer emoji are left out: a
/// system that cannot draw one shows an empty box, and the converter cannot
/// ask the system which it can draw.
pub const MAX_EMOJI_VERSION: (u32, u32) = (16, 0);

/// Longest reading stored, in characters.
const MAX_READING_CHARS: usize = 24;

/// Kinds of symbols that few people can read or display (old kana forms,
/// kana with marks that are not written, hieroglyphs). They are listed under
/// the name of their kind (`へんたいがな`) and not under the kana or word
/// they stand for, where they would crowd out everyday candidates.
const RARE_SYMBOLS: [&str; 5] = [
    "変体仮名",
    "濁点付き仮名",
    "鼻濁音",
    "アイヌ語カナ",
    "ヒエログリフ",
];
/// A rare symbol is listed under readings at least this long.
const RARE_READING_CHARS: usize = 3;

/// Whether `reading` is one a person can type as kana.
fn is_kana_reading(reading: &str) -> bool {
    !reading.is_empty() && reading.chars().all(|c| is_hiragana(c) || c == 'ー')
}

/// Whether `reading` can be a key of the table at all.
fn is_storable(reading: &str, text: &str) -> bool {
    !reading.is_empty()
        && reading != text
        && reading.chars().count() <= MAX_READING_CHARS
        && !reading.chars().any(|c| c.is_control() || c.is_whitespace())
        && !text.is_empty()
        && !text.chars().any(char::is_control)
}

/// Parses Mozc's `symbol.tsv`: tab-separated part of speech, symbol,
/// readings separated by spaces, description, and more columns that are not
/// used. The first line names the columns; lines starting with `#` are
/// comments.
///
/// A reading is either kana (`やじるし`) or what is typed to get the symbol
/// by converting another (`->` for `→`); both are kept, as they are.
pub fn parse_mozc_symbols(text: &str, entries: &mut Vec<SpecialEntry>) {
    for line in text.lines().skip(1) {
        let mut fields = line.split('\t');
        let (Some(pos), Some(symbol), Some(readings)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if pos.is_empty() || pos.starts_with('#') || symbol.is_empty() {
            continue;
        }
        let description = fields.next().unwrap_or("");
        let rare = RARE_SYMBOLS.iter().any(|kind| description.contains(kind));
        for reading in readings.split(' ') {
            if !is_storable(reading, symbol)
                || (rare
                    && !(is_kana_reading(reading) && reading.chars().count() >= RARE_READING_CHARS))
            {
                continue;
            }
            entries.push(SpecialEntry {
                reading: reading.to_string(),
                kind: Kind::Symbol,
                text: symbol.to_string(),
            });
        }
    }
}

/// Parses Mozc's `emoticon.tsv`: tab-separated 顔文字, readings separated by
/// spaces, and categories that are not used. The first line names the
/// columns. The file's order is the order of preference.
///
/// Every 顔文字 is also listed under [`ALL_EMOTICONS_READING`].
pub fn parse_mozc_emoticons(text: &str, entries: &mut Vec<SpecialEntry>) {
    let mut all: Vec<&str> = Vec::new();
    for line in text.lines().skip(1) {
        let mut fields = line.split('\t');
        let (Some(emoticon), Some(readings)) = (fields.next(), fields.next()) else {
            continue;
        };
        if emoticon.is_empty() {
            continue;
        }
        let mut used = false;
        for reading in readings.split(' ') {
            if is_kana_reading(reading) && is_storable(reading, emoticon) {
                used = true;
                entries.push(SpecialEntry {
                    reading: reading.to_string(),
                    kind: Kind::Emoticon,
                    text: emoticon.to_string(),
                });
            }
        }
        if used {
            all.push(emoticon);
        }
    }
    entries.extend(all.into_iter().map(|emoticon| SpecialEntry {
        reading: ALL_EMOTICONS_READING.to_string(),
        kind: Kind::Emoticon,
        text: emoticon.to_string(),
    }));
}

/// `E15.1` as (15, 1).
fn emoji_version(field: &str) -> Option<(u32, u32)> {
    let (major, minor) = field.strip_prefix('E')?.split_once('.')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// Parses Mozc's `emoji_data.tsv`: tab-separated code points, the emoji,
/// readings separated by spaces, two names, descriptions, and the emoji
/// version it appeared in (`E15.1`). Lines starting with `#` are comments.
///
/// Only kana readings are kept, and only emoji up to
/// [`MAX_EMOJI_VERSION`].
pub fn parse_mozc_emoji(text: &str, entries: &mut Vec<SpecialEntry>) {
    for line in text.lines() {
        if line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let (Some(emoji), Some(readings), Some(version)) =
            (fields.get(1), fields.get(2), fields.get(6))
        else {
            continue;
        };
        if !emoji_version(version).is_some_and(|version| version <= MAX_EMOJI_VERSION) {
            continue;
        }
        for reading in readings.split(' ') {
            if is_kana_reading(reading) && is_storable(reading, emoji) {
                entries.push(SpecialEntry {
                    reading: reading.to_string(),
                    kind: Kind::Emoji,
                    text: emoji.to_string(),
                });
            }
        }
    }
}

/// Parses Mozc's `single_kanji.tsv`: a reading, a tab, and the kanji read
/// that way, one after the other without separators, the common ones first
/// (`かん` then `干刊甘…`).
///
/// A few lines give a kanji with its kana ending (`恵み恩慈潤` for `めぐみ`):
/// kana belong to the kanji before them, so `恵み` is one entry. Lines whose
/// reading is not kana (the file has two, `はｎ` and `びん(表外)`) are left
/// out.
pub fn parse_mozc_single_kanji(text: &str, entries: &mut Vec<SpecialEntry>) {
    for line in text.lines() {
        let Some((reading, kanji)) = line.split_once('\t') else {
            continue;
        };
        if line.starts_with('#') || !is_kana_reading(reading) {
            continue;
        }
        let mut units: Vec<String> = Vec::new();
        for c in kanji.trim_end_matches('\r').chars() {
            match units.last_mut() {
                Some(unit) if is_hiragana(c) => unit.push(c),
                _ if is_hiragana(c) => {}
                _ => units.push(c.to_string()),
            }
        }
        for unit in units {
            if is_storable(reading, &unit) {
                entries.push(SpecialEntry {
                    reading: reading.to_string(),
                    kind: Kind::Kanji,
                    text: unit,
                });
            }
        }
    }
}

/// Splits one line of a CSV file whose fields may be in double quotes.
fn csv_fields(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                fields.last_mut().expect("never empty").push('"');
            }
            '"' => quoted = !quoted,
            ',' if !quoted => fields.push(String::new()),
            _ => fields.last_mut().expect("never empty").push(c),
        }
    }
    fields
}

/// The part of a town name that an address is written with.
///
/// Japan Post's file describes what a code covers, which is not always a
/// name: `以下に掲載がない場合` ("if not listed below"), `…の次に番地がくる
/// 場合` ("if a lot number follows the municipality") and `○○村一円` ("all
/// of the village") stand for no town at all, and a description in
/// parentheses (`（１〜１９丁目）`, `（次のビルを除く）`, `（３階）`) or a range
/// of 地割 says which part of a town is meant. What is left is the town.
fn town_name(town: &str) -> &str {
    if town == "以下に掲載がない場合" || town.contains("がくる場合") {
        return "";
    }
    // `一円` alone is a town (in 滋賀県犬上郡多賀町).
    if town != "一円" && town.ends_with("一円") {
        return "";
    }
    let mut name = town;
    if let Some(at) = name.find('（') {
        name = &name[..at];
    }
    if let Some(at) = name.find("地割") {
        // `種市第１５地割〜第２１地割` is in `種市`; `第` belongs to the
        // number of the first 地割.
        let numbered =
            name[..at].trim_end_matches(|c: char| c.is_ascii_digit() || ('０'..='９').contains(&c));
        name = numbered.strip_suffix('第').unwrap_or(numbered);
    }
    name
}

/// Parses Japan Post's postal code file in its UTF-8 edition
/// (`utf_ken_all.csv`): one row per code and town, fifteen comma-separated
/// columns, of which the third is the seven-digit code and the seventh to
/// ninth are prefecture, municipality and town in kanji.
///
/// The edition in Shift_JIS (`KEN_ALL.CSV`) is not read: it splits long town
/// names over several rows, and this crate has no decoder for it.
pub fn parse_japan_post(
    text: &str,
    path: &Path,
    entries: &mut Vec<PostalEntry>,
) -> Result<(), BuildError> {
    let error = |line: usize, message: &str| {
        BuildError::Parse(format!("{}:{}: {message}", path.display(), line + 1))
    };
    let mut seen: HashSet<(u32, String, String)> = HashSet::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let fields = csv_fields(line);
        if fields.len() < 9 {
            return Err(error(n, "expected at least 9 comma-separated fields"));
        }
        let code = &fields[2];
        if code.len() != 7 || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err(error(n, "the third field must be a seven-digit code"));
        }
        let code: u32 = code.parse().map_err(|_| error(n, "not a code"))?;
        let municipality = format!("{}{}", fields[6], fields[7]);
        if municipality.is_empty() {
            return Err(error(n, "a row without prefecture and municipality"));
        }
        let town = town_name(&fields[8]).to_string();
        if seen.insert((code, municipality.clone(), town.clone())) {
            entries.push(PostalEntry {
                code,
                municipality,
                town,
            });
        }
    }
    Ok(())
}

fn read(path: &Path) -> Result<Option<String>, BuildError> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(BuildError::Io(format!("reading {}", path.display()), e)),
    }
}

impl MozcSource {
    /// The symbols, 顔文字, emoji and single kanji next to the dictionary
    /// files, from whichever of [`MOZC_SYMBOL_FILE`], [`MOZC_EMOTICON_FILE`],
    /// [`MOZC_EMOJI_FILE`] and [`MOZC_SINGLE_KANJI_FILE`] the directory has.
    /// None of them is required.
    pub fn extras(&self) -> Result<Extras, BuildError> {
        let mut extras = Extras::default();
        type Parser = fn(&str, &mut Vec<SpecialEntry>);
        let files: [(&str, &str, Parser); 4] = [
            (MOZC_SYMBOL_FILE, "symbols", parse_mozc_symbols),
            (MOZC_EMOTICON_FILE, "emoticons", parse_mozc_emoticons),
            (MOZC_EMOJI_FILE, "emoji", parse_mozc_emoji),
            (MOZC_SINGLE_KANJI_FILE, "kanji", parse_mozc_single_kanji),
        ];
        for (file, key, parse) in files {
            let Some(text) = read(&self.dir().join(file))? else {
                continue;
            };
            let before = extras.special.len();
            parse(&text, &mut extras.special);
            extras.description.push_str(&format!(
                "special.{key}={}\n",
                extras.special.len() - before
            ));
        }
        Ok(extras)
    }
}

/// Reads Japan Post's postal code file (see [`parse_japan_post`]) into
/// `extras`.
pub fn load_japan_post(path: &Path, extras: &mut Extras) -> Result<(), BuildError> {
    let text = fs::read_to_string(path)
        .map_err(|e| BuildError::Io(format!("reading {}", path.display()), e))?;
    let before = extras.postal.len();
    parse_japan_post(&text, path, &mut extras.postal)?;
    extras
        .description
        .push_str(&format!("postal.rows={}\n", extras.postal.len() - before));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn special(parse: fn(&str, &mut Vec<SpecialEntry>), text: &str) -> Vec<(String, String)> {
        let mut entries = Vec::new();
        parse(text, &mut entries);
        entries
            .into_iter()
            .map(|entry| (entry.reading, entry.text))
            .collect()
    }

    fn pair(reading: &str, text: &str) -> (String, String) {
        (reading.to_string(), text.to_string())
    }

    #[test]
    fn symbols_keep_kana_and_typed_readings() {
        let text = "POS\tCHAR\tReading (space separated)\tdescription\n\
                    記号\t→\tやじるし みぎ -> →\t右矢印\t\tARROW\n\
                    # a comment\n\
                    \n\
                    \t\t\t\t\t\t\t# not a row\n\
                    記号\t※\tこめ\n\
                    記号\t𛀂\tへんたいがな あ\t安の変体仮名\n";
        assert_eq!(
            special(parse_mozc_symbols, text),
            [
                pair("やじるし", "→"),
                pair("みぎ", "→"),
                pair("->", "→"),
                pair("こめ", "※"),
                // Not under `あ`.
                pair("へんたいがな", "𛀂"),
            ]
        );
    }

    #[test]
    fn emoticons_are_also_listed_together() {
        let text = "\tkeys (space separated)\tcategories (space separated)\n\
                    (^o^)\tにこにこ わーい\tSMILE\n\
                    (T_T)\tなみだ\n\
                    :D\tD\n";
        assert_eq!(
            special(parse_mozc_emoticons, text),
            [
                pair("にこにこ", "(^o^)"),
                pair("わーい", "(^o^)"),
                pair("なみだ", "(T_T)"),
                pair(ALL_EMOTICONS_READING, "(^o^)"),
                pair(ALL_EMOTICONS_READING, "(T_T)"),
            ]
        );
    }

    #[test]
    fn emoji_keep_kana_readings_and_known_versions() {
        let text = "# 1) unicode code point\n\
                    1F431\t🐱\t ねこ かお\t\t絵文字\t猫 顔\tE0.6\n\
                    1F55E\t🕞\t3:30 さんじはん\t\t絵文字\t3時半\tE0.7\n\
                    1FAFA\t🫺\tあれ\t\t絵文字\tあれ\tE99.0\n\
                    1F600\t😀\tえがお\n";
        assert_eq!(
            special(parse_mozc_emoji, text),
            [
                pair("ねこ", "🐱"),
                pair("かお", "🐱"),
                pair("さんじはん", "🕞"),
            ]
        );
        assert_eq!(emoji_version("E15.1"), Some((15, 1)));
        assert_eq!(emoji_version("15.1"), None);
    }

    #[test]
    fn single_kanji_one_by_one_with_their_kana_endings() {
        let text = "かん\t干刊甘\n\
                    めぐみ\t恵み恩\n\
                    ねえさん\t姉さん\n\
                    はｎ\t判\n\
                    びん(表外)\t民\n\
                    \n\
                    あ\tぁ亜\r\n\
                    いぶき\t𣷹\n";
        assert_eq!(
            special(parse_mozc_single_kanji, text),
            [
                pair("かん", "干"),
                pair("かん", "刊"),
                pair("かん", "甘"),
                pair("めぐみ", "恵み"),
                pair("めぐみ", "恩"),
                pair("ねえさん", "姉さん"),
                // Kana that follow nothing are not a kanji's ending.
                pair("あ", "亜"),
                pair("いぶき", "𣷹"),
            ]
        );
    }

    #[test]
    fn town_names() {
        for (town, name) in [
            ("千代田", "千代田"),
            ("以下に掲載がない場合", ""),
            ("小菅村の次に１〜６６３番地がくる場合", ""),
            ("琴平町の次に４２７番地以降がくる場合（川西）", ""),
            ("利島村一円", ""),
            ("直島町一円", ""),
            ("一円", "一円"),
            ("大通西（１〜１９丁目）", "大通西"),
            ("霞が関霞が関ビル（３階）", "霞が関霞が関ビル"),
            ("種市第１５地割〜第２１地割（鹿糠、小路合）", "種市"),
            (
                "葛巻（第４０地割「５７番地１２５、１７６を除く」〜第４５地割）",
                "葛巻",
            ),
        ] {
            assert_eq!(town_name(town), name, "{town}");
        }
    }

    #[test]
    fn japan_post_rows() {
        let text = "01101,\"060  \",\"0600000\",\"ホッカイドウ\",\"サッポロシチュウオウク\",\"イカニケイサイガナイバアイ\",\"北海道\",\"札幌市中央区\",\"以下に掲載がない場合\",0,0,0,0,0,0\r\n\
                    01101,\"060  \",\"0600042\",\"ホッカイドウ\",\"サッポロシチュウオウク\",\"オオドオリニシ\",\"北海道\",\"札幌市中央区\",\"大通西（１〜１９丁目）\",1,0,1,0,0,0\r\n\
                    01101,\"060  \",\"0600042\",\"ホッカイドウ\",\"サッポロシチュウオウク\",\"オオドオリニシ\",\"北海道\",\"札幌市中央区\",\"大通西（２０〜２８丁目）\",1,0,1,0,0,0\r\n";
        let mut entries = Vec::new();
        parse_japan_post(text, Path::new("test.csv"), &mut entries).expect("well formed");
        let row = |code: u32, town: &str| PostalEntry {
            code,
            municipality: "北海道札幌市中央区".to_string(),
            town: town.to_string(),
        };
        // The two rows of 060-0042 name the same town.
        assert_eq!(entries, [row(600_000, ""), row(600_042, "大通西")]);

        for bad in [
            "a,b,c",
            "1,\"2\",\"12345\",,,,\"県\",\"市\",\"町\"",
            "1,2,\"abcdefg\",,,,a,b,c",
        ] {
            let mut entries = Vec::new();
            assert!(
                parse_japan_post(bad, Path::new("test.csv"), &mut entries).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn quoted_fields() {
        assert_eq!(
            csv_fields("a,\"b,c\",\"d\"\"e\","),
            ["a", "b,c", "d\"e", ""]
        );
    }
}
