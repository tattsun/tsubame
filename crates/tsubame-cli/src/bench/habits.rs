//! EXPERIMENT ONLY (not for main): which failures repeat a spelling the
//! same author wrote before.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

use tsubame_core::{Dictionary, Request, Segment, Session};

use super::Item;
use super::accuracy::{chunks, surface};

fn path(session: &mut Session, text: &str) -> Option<Vec<Segment>> {
    session
        .candidates_with_prefix(text, 10)
        .into_iter()
        .find(|candidate| candidate.text == text)
        .map(|candidate| candidate.segments)
}

/// For a kana/kanji pair of one reading: (stem reading, kanji stem, the
/// expected side is kana).
fn family(reading: &str, out: &str, exp: &str) -> Option<(String, String, bool)> {
    let kana = |s: &str| s == reading;
    let (kanji, exp_kana) = if kana(exp) && !kana(out) {
        (out, true)
    } else if kana(out) && !kana(exp) {
        (exp, false)
    } else {
        return None;
    };
    let r: Vec<char> = reading.chars().collect();
    let k: Vec<char> = kanji.chars().collect();
    let mut tail = 0;
    while tail < r.len() && tail < k.len() && r[r.len() - 1 - tail] == k[k.len() - 1 - tail] {
        tail += 1;
    }
    let stem_r: String = r[..r.len() - tail].iter().collect();
    let stem_k: String = k[..k.len() - tail].iter().collect();
    (!stem_k.is_empty() && stem_k.chars().any(super::accuracy::is_kanji))
        .then_some((stem_r, stem_k, exp_kana))
}

fn spans(segments: &[Segment]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for start in 0..segments.len() {
        for end in start + 1..=(start + 3).min(segments.len()) {
            let words = &segments[start..end];
            out.push((
                words.iter().map(|w| w.reading.as_str()).collect(),
                surface(words),
            ));
        }
    }
    out
}

/// `outputs`: index → output text, for the items to look at.
pub fn analyse(
    dict: &Arc<Dictionary>,
    items: &[Item],
    outputs: &HashMap<String, String>,
) -> String {
    let users = super::learning::users(items, false);
    let mut session = Session::new(Arc::clone(dict));
    let mut out = String::new();
    let mut totals: HashMap<&'static str, usize> = HashMap::new();
    for user in &users {
        let mut seen: HashSet<(String, String)> = HashSet::new();
        let mut corrected: HashSet<(String, String)> = HashSet::new();
        let mut families: HashSet<(String, String, bool)> = HashSet::new();
        // Kana and kanji preferred in this author's earlier corrections.
        let (mut kana_votes, mut kanji_votes) = (0usize, 0usize);
        for &index in user {
            let mut newly: Vec<(String, String)> = Vec::new();
            let mut new_families: Vec<(String, String, bool)> = Vec::new();
            let item = &items[index];
            let Some(output) = outputs.get(&item.index) else {
                continue;
            };
            let expected = &item.expected[item.expected.len() - 1];
            session.clear();
            session.convert(&Request::new(&item.reading).n_best(1));
            let exp_path = path(&mut session, expected);
            if item.expected.contains(output) {
                *totals.entry("right").or_default() += 1;
            } else {
                let out_path = path(&mut session, output);
                let class = match (&out_path, &exp_path) {
                    (Some(a), Some(b)) => {
                        let mut marks = Vec::new();
                        let (mut repeat, mut fresh, mut learnable) = (0, 0, 0);
                        for (x, y) in chunks(a, b) {
                            let (sx, sy) = (surface(x), surface(y));
                            if sx == sy {
                                continue;
                            }
                            let reading: String = y.iter().map(|w| w.reading.as_str()).collect();
                            let r = seen.contains(&(reading.clone(), sy.clone()));
                            let c = seen.contains(&(reading.clone(), sx.clone()));
                            // Learnable: every word of the expected side
                            // that differs was the expected side of an
                            // earlier correction, or the whole chunk was.
                            let k = corrected.contains(&(reading.clone(), sy.clone()))
                                || y.iter().all(|w| {
                                    x.iter()
                                        .any(|v| v.surface == w.surface && v.reading == w.reading)
                                        || corrected
                                            .contains(&(w.reading.clone(), w.surface.clone()))
                                });
                            let fam = family(&reading, &sx, &sy);
                            let f = !k && fam.as_ref().is_some_and(|f| families.contains(f));
                            if let Some(fam) = &fam {
                                if !k && !f {
                                    let lean = kana_votes as i64 - kanji_votes as i64;
                                    let key = if lean.abs() < 2 {
                                        "lean-none"
                                    } else if (lean > 0) == fam.2 {
                                        "lean-agrees"
                                    } else {
                                        "lean-disagrees"
                                    };
                                    *totals.entry(key).or_default() += 1;
                                }
                                new_families.push(fam.clone());
                            }
                            let k = k || f;
                            learnable += usize::from(k);
                            newly.push((reading.clone(), sy.clone()));
                            for w in y {
                                newly.push((w.reading.clone(), w.surface.clone()));
                            }
                            if r {
                                repeat += 1;
                            } else {
                                fresh += 1;
                            }
                            marks.push(format!(
                                "{sx}→{sy}[{}{}{}{}]",
                                if r { "R" } else { "" },
                                if c { "C" } else { "" },
                                if k { "K" } else { "" },
                                if f { "F" } else { "" }
                            ));
                        }
                        let chunks_n = repeat + fresh;
                        let class = if chunks_n > 0 && learnable == chunks_n {
                            "all-corrected-before"
                        } else {
                            match (repeat, fresh) {
                                (r, 0) if r > 0 => "all-repeat",
                                (r, _) if r > 0 => "some-repeat",
                                _ => "new",
                            }
                        };
                        let _ = writeln!(out, "{}\t{class}\t{}", item.index, marks.join(" "));
                        class
                    }
                    _ => {
                        let _ = writeln!(out, "{}\tnopath\t{output}→{expected}", item.index);
                        "nopath"
                    }
                };
                *totals.entry(class).or_default() += 1;
            }
            if let Some(p) = &exp_path {
                seen.extend(spans(p));
            }
            corrected.extend(newly);
            for fam in &new_families {
                if fam.2 {
                    kana_votes += 1;
                } else {
                    kanji_votes += 1;
                }
            }
            families.extend(new_families);
        }
    }
    let mut keys: Vec<_> = totals.into_iter().collect();
    keys.sort();
    let _ = writeln!(out, "#totals {keys:?}");
    out
}

/// Plays one author (dictionary lane, learning on) and prints every change
/// of the lessons whose reading or spelling contains `search`.
pub fn trace(dict: &Arc<Dictionary>, items: &[Item], author: &str, search: &str) -> String {
    use tsubame_core::UserData;
    use tsubame_core::user::listing::LessonKind;
    let mut out = String::new();
    let data = UserData::with_params(Arc::clone(dict), tsubame_core::LearningParams::default());
    let mut session = Session::with_user_data(Arc::clone(&data));
    let mut before: Vec<(String, String, i32)> = Vec::new();
    for item in items.iter().filter(|item| item.cluster == author) {
        session.set_left_context(&item.context);
        session.set_reading(&item.reading);
        let output = session.best().map(|c| c.text).unwrap_or_default();
        let correct = item.expected.contains(&output);
        let committed = if correct {
            output.clone()
        } else {
            item.expected[item.expected.len() - 1].clone()
        };
        if correct {
            session.commit(&committed);
        } else {
            session.commit_chosen(&committed, None);
        }
        let now: Vec<(String, String, i32)> = data
            .lessons(LessonKind::Spellings, search, 0, 1000)
            .items
            .into_iter()
            .map(|l| (l.reading, l.surface, l.weight))
            .collect();
        let mut now_sorted = now.clone();
        now_sorted.sort();
        if now_sorted != before {
            let _ = writeln!(
                out,
                "{} {} out={output} committed={committed}\n   lessons: {:?}",
                item.index,
                if correct { "right" } else { "WRONG" },
                now_sorted
            );
        }
        before = now_sorted;
    }
    out
}

/// Replays the host's commits from a `--through-host --dump` file and
/// reports, for each sentence the product arm got wrong, what was learned
/// about the words in which the output and the expected text differ.
pub fn replay(
    dict: &Arc<Dictionary>,
    items: &[Item],
    rows: &HashMap<String, (String, String)>,
) -> String {
    use tsubame_core::UserData;
    use tsubame_core::user::listing::LessonKind;
    let users = super::learning::users(items, false);
    let mut plain = Session::new(Arc::clone(dict));
    let mut out = String::new();
    let (mut same_draft, mut other_draft) = (0, 0);
    for user in &users {
        let data = UserData::new(Arc::clone(dict));
        let mut session = Session::with_user_data(Arc::clone(&data));
        for &index in user {
            let item = &items[index];
            let Some((draft, output)) = rows.get(&item.index) else {
                continue;
            };
            session.set_left_context(&item.context);
            session.set_reading(&item.reading);
            let mine = session.best().map(|c| c.text).unwrap_or_default();
            if &mine == draft {
                same_draft += 1;
            } else {
                other_draft += 1;
                let _ = writeln!(out, "{}\tREPLAY-DRAFT-DIFFERS\t{mine}\t{draft}", item.index);
            }
            let expected = &item.expected[item.expected.len() - 1];
            let correct = item.expected.contains(output);
            {
                // Refused words (taught > 0) in the output.
                plain.clear();
                plain.convert(&Request::new(&item.reading).n_best(1));
                if let Some(words) = path(&mut plain, output) {
                    let refused: Vec<String> = words
                        .iter()
                        .filter(|w| data.taught(&w.reading, &w.surface) > 0)
                        .map(|w| w.surface.clone())
                        .collect();
                    if !refused.is_empty() {
                        let _ = writeln!(
                            out,
                            "{}	REFUSED-IN-OUTPUT	{}	{}",
                            item.index,
                            if correct { "right" } else { "wrong" },
                            refused.join(",")
                        );
                    }
                }
            }
            if !correct {
                plain.clear();
                plain.convert(&Request::new(&item.reading).n_best(1));
                let weight = |r: &str, s: &str| {
                    let found = data
                        .lessons(LessonKind::Spellings, s, 0, 1000)
                        .items
                        .into_iter()
                        .find(|l| l.reading == r && l.surface == s)
                        .map_or(0, |l| l.weight);
                    (found, data.taught(r, s))
                };
                let mut marks = Vec::new();
                match (path(&mut plain, output), path(&mut plain, expected)) {
                    (Some(a), Some(b)) => {
                        for (x, y) in chunks(&a, &b) {
                            let (sx, sy) = (surface(x), surface(y));
                            if sx == sy {
                                continue;
                            }
                            let side = |words: &[Segment]| {
                                words
                                    .iter()
                                    .map(|w| {
                                        let (wt, t) = weight(&w.reading, &w.surface);
                                        if wt == 0 && t == 0 {
                                            w.surface.clone()
                                        } else {
                                            format!("{}({wt},{t})", w.surface)
                                        }
                                    })
                                    .collect::<Vec<_>>()
                                    .join("+")
                            };
                            marks.push(format!("{} => {}", side(x), side(y)));
                        }
                    }
                    _ => marks.push("nopath".to_string()),
                }
                let _ = writeln!(
                    out,
                    "{}\t{}\t{}",
                    item.index,
                    if draft == expected || item.expected.contains(draft) {
                        "DRAFT-RIGHT"
                    } else {
                        "draft-wrong"
                    },
                    marks.join(" | ")
                );
                session.commit_chosen(expected, Some(output));
            } else {
                let all = item.reading.chars().count();
                session.commit_verified(output, &[(0, all)]);
            }
        }
    }
    let _ = writeln!(
        out,
        "#replay drafts: {same_draft} same, {other_draft} differ"
    );
    out
}

/// Items right up to spelling among `outputs`.
pub fn spelling(dict: &Arc<Dictionary>, items: &[Item], outputs: &HashMap<String, String>) -> String {
    let mut session = Session::new(Arc::clone(dict));
    let (mut right, mut n) = (0, 0);
    for item in items {
        let Some(output) = outputs.get(&item.index) else { continue };
        n += 1;
        right += usize::from(super::spelling::right_up_to_spelling(&mut session, item, output));
    }
    format!("right up to spelling {right} of {n}\n")
}
