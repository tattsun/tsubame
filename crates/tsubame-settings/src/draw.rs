//! What the windows' own drawing needs that is plain arithmetic: the
//! colours, palettes and shapes shared with the text service's candidate
//! window (`tsubame-look`), and labels without their access keys. Nothing
//! here calls the operating system, so it is tested on every platform;
//! `src/win` puts it on the screen.

// Only the Windows program draws; elsewhere only the tests use this.
#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

pub use tsubame_look::{Canvas, Palette, Rect, Rgb, SystemColors, outset};

/// What a label shows while the access keys are hidden (until Alt is
/// pressed): without the access key in brackets as Japanese labels write
/// it (`(&M)`), without a lone `&` (`&&` is one `&`), and without a
/// trailing colon or ellipsis, as Windows 11's Settings shows its labels.
/// The window text keeps all of it: it is the accessible name, and its
/// access key works whether it is shown or not.
pub fn shown_label(label: &str) -> String {
    let mut out = String::new();
    let mut chars = label.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '(' if chars.peek() == Some(&'&') => {
                let rest: Vec<char> = chars.clone().take(3).collect();
                if rest.len() == 3 && rest[2] == ')' {
                    for _ in 0..3 {
                        chars.next();
                    }
                } else {
                    out.push(c);
                }
            }
            '&' => {
                if chars.peek() == Some(&'&') {
                    out.push('&');
                    chars.next();
                }
            }
            _ => out.push(c),
        }
    }
    out.trim_end()
        .trim_end_matches("...")
        .trim_end_matches('…')
        .trim_end_matches(':')
        .trim_end_matches('：')
        .trim_end()
        .to_string()
}

/// What a label shows while the access keys are shown (Alt has been
/// pressed): the access key too, underlined (`&` stays for that), but
/// still without the trailing colon or ellipsis.
pub fn cue_label(label: &str) -> String {
    label
        .trim_end()
        .trim_end_matches("...")
        .trim_end_matches('…')
        .trim_end_matches(':')
        .trim_end_matches('：')
        .trim_end()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_lose_their_access_keys_and_colons() {
        assert_eq!(
            shown_label("ローマ字入力・かな入力(&M):"),
            "ローマ字入力・かな入力"
        );
        assert_eq!(shown_label("ローマ字テーブル(&R)..."), "ローマ字テーブル");
        assert_eq!(shown_label("&Save && quit"), "Save & quit");
        assert_eq!(shown_label("(a) b"), "(a) b");
        assert_eq!(shown_label("("), "(");
        assert_eq!(shown_label("(&"), "(");
        assert_eq!(cue_label("ローマ字テーブル(&R)..."), "ローマ字テーブル(&R)");
        assert_eq!(cue_label("検索(&S):"), "検索(&S)");
    }
}
