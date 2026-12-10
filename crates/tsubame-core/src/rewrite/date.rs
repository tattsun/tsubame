//! Dates and times: the clock, calendar arithmetic, Japanese eras, and the
//! readings that stand for a date (`きょう`, `あした`, `いま`, `らいねん`,
//! `げつようび`, ...).
//!
//! The engine never asks the operating system for the time. Whoever runs it
//! hands it a [`Clock`]; without one, nothing here produces a candidate, and
//! with a [`FixedClock`] every result is reproducible.

use std::fmt;

/// Something that knows the local date and time.
pub trait Clock: Send + Sync + fmt::Debug {
    /// The local date and time now, as a wall clock shows it, or `None` if
    /// it cannot be told.
    fn now(&self) -> Option<DateTime>;
}

/// A clock that always shows the same moment (tests, benchmarks).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixedClock(pub DateTime);

impl Clock for FixedClock {
    fn now(&self) -> Option<DateTime> {
        Some(self.0)
    }
}

/// A day of the proleptic Gregorian calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub year: i32,
    /// 1 to 12.
    pub month: u8,
    /// 1 to 31.
    pub day: u8,
}

/// A local date and time of day, without a time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateTime {
    pub date: Date,
    /// 0 to 23.
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

/// Years the calendar arithmetic is used for. Wide enough for any date a
/// person types, narrow enough that nothing overflows.
const YEARS: std::ops::RangeInclusive<i32> = 1..=9999;

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 31,
    }
}

impl DateTime {
    /// The moment, if the date exists and the time of day is one.
    pub fn new(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> Option<Self> {
        let date = Date::new(year, month, day)?;
        (hour < 24 && minute < 60 && second < 60).then_some(DateTime {
            date,
            hour,
            minute,
            second,
        })
    }

    /// The moment written as `2026-12-10` (midnight) or
    /// `2026-12-10T09:30[:00]`: how the programs that run the engine take a
    /// fixed time on their command lines.
    pub fn parse(text: &str) -> Option<Self> {
        let (date, time) = text.split_once('T').unwrap_or((text, "00:00:00"));
        let mut date = date.split('-');
        let (year, month, day) = (date.next()?, date.next()?, date.next()?);
        let mut time = time.split(':');
        let (hour, minute, second) = (time.next()?, time.next()?, time.next().unwrap_or("0"));
        if date.next().is_some() || time.next().is_some() {
            return None;
        }
        DateTime::new(
            year.parse().ok()?,
            month.parse().ok()?,
            day.parse().ok()?,
            hour.parse().ok()?,
            minute.parse().ok()?,
            second.parse().ok()?,
        )
    }
}

impl Date {
    /// The date, if it exists.
    pub fn new(year: i32, month: u8, day: u8) -> Option<Date> {
        let valid = YEARS.contains(&year)
            && (1..=12).contains(&month)
            && (1..=days_in_month(year, month)).contains(&day);
        valid.then_some(Date { year, month, day })
    }

    /// Days since 1970-01-01.
    ///
    /// The usual closed form: years are counted from March so that the leap
    /// day is the last of its year, and 400 years are always 146,097 days.
    pub fn to_days(self) -> i64 {
        let year = i64::from(self.year) - i64::from(self.month <= 2);
        let cycle = year.div_euclid(400);
        let year_of_cycle = year.rem_euclid(400);
        let month_from_march = (i64::from(self.month) + 9) % 12;
        let day_of_year = (153 * month_from_march + 2) / 5 + i64::from(self.day) - 1;
        let day_of_cycle =
            year_of_cycle * 365 + year_of_cycle / 4 - year_of_cycle / 100 + day_of_year;
        cycle * 146_097 + day_of_cycle - 719_468
    }

    /// The date that is `days` days after 1970-01-01, if it is within the
    /// years this module handles.
    pub fn from_days(days: i64) -> Option<Date> {
        let days = days.checked_add(719_468)?;
        let cycle = days.div_euclid(146_097);
        let day_of_cycle = days.rem_euclid(146_097);
        let year_of_cycle = (day_of_cycle - day_of_cycle / 1460 + day_of_cycle / 36_524
            - day_of_cycle / 146_096)
            / 365;
        let day_of_year =
            day_of_cycle - (365 * year_of_cycle + year_of_cycle / 4 - year_of_cycle / 100);
        let month_from_march = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
        let month = if month_from_march < 10 {
            month_from_march + 3
        } else {
            month_from_march - 9
        };
        let year = year_of_cycle + cycle * 400 + i64::from(month <= 2);
        Date::new(i32::try_from(year).ok()?, month as u8, day as u8)
    }

    /// This date `days` days later (earlier if negative).
    pub fn plus_days(self, days: i64) -> Option<Date> {
        Date::from_days(self.to_days().checked_add(days)?)
    }

    /// The first day of the month `months` months later.
    pub fn month_start_plus(self, months: i32) -> Option<Date> {
        let index = i64::from(self.year) * 12 + i64::from(self.month) - 1 + i64::from(months);
        let year = i32::try_from(index.div_euclid(12)).ok()?;
        Date::new(year, index.rem_euclid(12) as u8 + 1, 1)
    }

    /// 0 for Sunday to 6 for Saturday.
    pub fn weekday(self) -> u8 {
        // 1970-01-01 was a Thursday.
        (self.to_days() + 4).rem_euclid(7) as u8
    }

    /// The one-character name of the weekday: `木`.
    pub fn weekday_name(self) -> char {
        WEEKDAYS[usize::from(self.weekday())]
    }
}

const WEEKDAYS: [char; 7] = ['日', '月', '火', '水', '木', '金', '土'];

// --- Eras -------------------------------------------------------------------------

/// A Japanese era (元号).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Era {
    pub name: &'static str,
    pub reading: &'static str,
    /// The first day of the era.
    pub start: Date,
}

const fn era(name: &'static str, reading: &'static str, year: i32, month: u8, day: u8) -> Era {
    Era {
        name,
        reading,
        start: Date { year, month, day },
    }
}

/// The eras since the Gregorian calendar has been in use, newest first.
///
/// 明治 is given the start it was assigned in retrospect (the first day of
/// its first year by the old calendar); Japan adopted the Gregorian calendar
/// in 1873, so only its years, not its days, convert before that.
pub const ERAS: [Era; 5] = [
    era("令和", "れいわ", 2019, 5, 1),
    era("平成", "へいせい", 1989, 1, 8),
    era("昭和", "しょうわ", 1926, 12, 25),
    era("大正", "たいしょう", 1912, 7, 30),
    era("明治", "めいじ", 1868, 1, 25),
];

/// The era `date` falls in and the year within it (1 is 元年).
pub fn era_of(date: Date) -> Option<(Era, i32)> {
    ERAS.iter()
        .find(|era| era.start <= date)
        .map(|era| (*era, date.year - era.start.year + 1))
}

/// The ways to name the Western year `year` by era: two in a year in which
/// the era changed (1989 is 昭和64年 and 平成元年), oldest first.
pub fn era_years(year: i32) -> Vec<(Era, i32)> {
    let mut out = Vec::new();
    for (index, era) in ERAS.iter().enumerate() {
        // An era ends in the year the next one starts.
        let last = match index.checked_sub(1) {
            Some(newer) => ERAS[newer].start.year,
            None => i32::MAX,
        };
        if (era.start.year..=last).contains(&year) {
            out.push((*era, year - era.start.year + 1));
        }
    }
    out.reverse();
    out
}

/// The Western year of year `year` of the era read `reading`, if that era
/// had such a year.
pub fn western_year(reading: &str, year: i32) -> Option<(Era, i32)> {
    let index = ERAS.iter().position(|era| era.reading == reading)?;
    let era = ERAS[index];
    let western = era.start.year.checked_add(year.checked_sub(1)?)?;
    let last = match index.checked_sub(1) {
        Some(newer) => ERAS[newer].start.year,
        None => *YEARS.end(),
    };
    (year >= 1 && western <= last).then_some((era, western))
}

/// `8年`, or `元年` for the first year.
fn era_year_text(year: i32) -> String {
    if year == 1 {
        "元年".to_string()
    } else {
        format!("{year}年")
    }
}

/// `令和8年`.
pub fn era_text(era: Era, year: i32) -> String {
    format!("{}{}", era.name, era_year_text(year))
}

// --- Readings that stand for a date -------------------------------------------------

/// What a reading asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// The day that many days from today.
    Day(i32),
    /// The month that many months from this one.
    Month(i32),
    /// The year that many years from this one.
    Year(i32),
    /// The time now.
    Time,
    /// The date and the time now.
    DateAndTime,
    /// The next day that is this weekday (0 for Sunday), today included.
    Weekday(u8),
    /// Today's weekday.
    WeekdayToday,
}

/// The readings, with what each stands for.
pub const TRIGGERS: &[(&str, Trigger)] = &[
    ("きょう", Trigger::Day(0)),
    ("ほんじつ", Trigger::Day(0)),
    ("ひづけ", Trigger::Day(0)),
    ("あした", Trigger::Day(1)),
    ("あす", Trigger::Day(1)),
    ("みょうにち", Trigger::Day(1)),
    ("あさって", Trigger::Day(2)),
    ("みょうごにち", Trigger::Day(2)),
    ("しあさって", Trigger::Day(3)),
    ("きのう", Trigger::Day(-1)),
    ("さくじつ", Trigger::Day(-1)),
    ("おととい", Trigger::Day(-2)),
    ("おとつい", Trigger::Day(-2)),
    ("いっさくじつ", Trigger::Day(-2)),
    ("さきおととい", Trigger::Day(-3)),
    ("こんげつ", Trigger::Month(0)),
    ("らいげつ", Trigger::Month(1)),
    ("さらいげつ", Trigger::Month(2)),
    ("せんげつ", Trigger::Month(-1)),
    ("せんせんげつ", Trigger::Month(-2)),
    ("ことし", Trigger::Year(0)),
    ("こんねん", Trigger::Year(0)),
    ("ほんねん", Trigger::Year(0)),
    ("らいねん", Trigger::Year(1)),
    ("みょうねん", Trigger::Year(1)),
    ("さらいねん", Trigger::Year(2)),
    ("きょねん", Trigger::Year(-1)),
    ("さくねん", Trigger::Year(-1)),
    ("おととし", Trigger::Year(-2)),
    ("いっさくねん", Trigger::Year(-2)),
    ("いま", Trigger::Time),
    ("じこく", Trigger::Time),
    ("げんざいじこく", Trigger::Time),
    ("にちじ", Trigger::DateAndTime),
    ("にちよう", Trigger::Weekday(0)),
    ("にちようび", Trigger::Weekday(0)),
    ("げつよう", Trigger::Weekday(1)),
    ("げつようび", Trigger::Weekday(1)),
    ("かよう", Trigger::Weekday(2)),
    ("かようび", Trigger::Weekday(2)),
    ("すいよう", Trigger::Weekday(3)),
    ("すいようび", Trigger::Weekday(3)),
    ("もくよう", Trigger::Weekday(4)),
    ("もくようび", Trigger::Weekday(4)),
    ("きんよう", Trigger::Weekday(5)),
    ("きんようび", Trigger::Weekday(5)),
    ("どよう", Trigger::Weekday(6)),
    ("どようび", Trigger::Weekday(6)),
    ("ようび", Trigger::WeekdayToday),
];

/// Longest reading in [`TRIGGERS`], in characters.
pub(crate) const MAX_TRIGGER_CHARS: usize = 7;

/// What `reading` stands for, if it is one of [`TRIGGERS`].
pub fn trigger(reading: &str) -> Option<Trigger> {
    TRIGGERS
        .iter()
        .find(|(key, _)| *key == reading)
        .map(|&(_, trigger)| trigger)
}

/// A day named relative to today (`きょう`): `2026/12/10`, `2026-12-10`,
/// `2026年12月10日`, `令和8年12月10日`, `12月10日(木)`, `木曜日`.
///
/// Six forms and no more: they stand between the user and the ordinary
/// candidates further down (`強` and `京` for `きょう`).
fn day_texts(date: Date) -> Vec<String> {
    let Date { year, month, day } = date;
    let name = date.weekday_name();
    let mut out = vec![
        format!("{year}/{month:02}/{day:02}"),
        format!("{year}-{month:02}-{day:02}"),
        format!("{year}年{month}月{day}日"),
    ];
    if let Some((era, era_year)) = era_of(date) {
        out.push(format!("{}{month}月{day}日", era_text(era, era_year)));
    }
    out.push(format!("{month}月{day}日({name})"));
    out.push(format!("{name}曜日"));
    out
}

/// A day named by its weekday (`げつようび`, the next one from today on):
/// `12月14日(月)`, `2026/12/14`, `2026年12月14日`.
fn weekday_texts(date: Date) -> Vec<String> {
    let Date { year, month, day } = date;
    let name = date.weekday_name();
    vec![
        format!("{month}月{day}日({name})"),
        format!("{year}/{month:02}/{day:02}"),
        format!("{year}年{month}月{day}日"),
    ]
}

/// The candidates for `trigger` at the moment `now`, best known first.
pub fn texts(trigger: Trigger, now: DateTime) -> Vec<String> {
    let today = now.date;
    match trigger {
        Trigger::Day(offset) => today
            .plus_days(i64::from(offset))
            .map_or_else(Vec::new, day_texts),
        Trigger::Weekday(weekday) => {
            let ahead = (i64::from(weekday) - i64::from(today.weekday())).rem_euclid(7);
            today.plus_days(ahead).map_or_else(Vec::new, weekday_texts)
        }
        Trigger::WeekdayToday => {
            let name = today.weekday_name();
            vec![
                format!("{name}曜日"),
                format!("{name}曜"),
                format!("({name})"),
            ]
        }
        Trigger::Month(offset) => {
            let Some(Date { year, month, .. }) = today.month_start_plus(offset) else {
                return Vec::new();
            };
            let mut out = vec![
                format!("{month}月"),
                format!("{year}年{month}月"),
                format!("{year}/{month:02}"),
            ];
            // The era of the month is that of its last day: 2019年5月 is 令和.
            let last = Date::new(year, month, days_in_month(year, month));
            if let Some((era, era_year)) = last.and_then(era_of) {
                out.push(format!("{}{month}月", era_text(era, era_year)));
            }
            out
        }
        Trigger::Year(offset) => {
            let Some(year) = today.year.checked_add(offset).filter(|y| YEARS.contains(y)) else {
                return Vec::new();
            };
            let mut out = vec![format!("{year}年")];
            // For this year, the era it is today; for another, every era
            // that year had.
            if offset == 0 {
                out.extend(era_of(today).map(|(era, n)| era_text(era, n)));
            } else {
                let eras = era_years(year);
                out.extend(eras.into_iter().rev().map(|(era, n)| era_text(era, n)));
            }
            out
        }
        Trigger::Time => time_texts(now),
        Trigger::DateAndTime => {
            let Date { year, month, day } = today;
            let (hour, minute) = (now.hour, now.minute);
            vec![
                format!("{year}/{month:02}/{day:02} {hour:02}:{minute:02}"),
                format!("{year}年{month}月{day}日{hour}時{minute:02}分"),
            ]
        }
    }
}

/// `13:05`, `13時05分`, `午後1時5分`.
fn time_texts(now: DateTime) -> Vec<String> {
    let (hour, minute) = (now.hour, now.minute);
    let half = if hour < 12 { "午前" } else { "午後" };
    vec![
        format!("{hour:02}:{minute:02}"),
        format!("{hour}時{minute:02}分"),
        format!("{half}{}時{minute}分", hour % 12),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u8, day: u8) -> Date {
        Date::new(year, month, day).expect("a real date")
    }

    fn at(year: i32, month: u8, day: u8, hour: u8, minute: u8) -> DateTime {
        DateTime {
            date: date(year, month, day),
            hour,
            minute,
            second: 0,
        }
    }

    #[test]
    fn a_moment_is_parsed_as_command_lines_write_it() {
        let moment = |text| DateTime::parse(text).map(|m| (m.date, m.hour, m.minute, m.second));
        assert_eq!(moment("2026-12-10"), Some((date(2026, 12, 10), 0, 0, 0)));
        assert_eq!(
            moment("2026-12-10T13:05"),
            Some((date(2026, 12, 10), 13, 5, 0))
        );
        assert_eq!(
            moment("2026-12-10T13:05:59"),
            Some((date(2026, 12, 10), 13, 5, 59))
        );
        for bad in [
            "",
            "2026-12",
            "2026-02-30",
            "2026-12-10T24:00",
            "2026-12-10T13",
            "2026-12-10T13:05:00:00",
            "2026-12-10-1",
            "yesterday",
        ] {
            assert_eq!(DateTime::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn days_and_back() {
        assert_eq!(date(1970, 1, 1).to_days(), 0);
        assert_eq!(date(2000, 3, 1).to_days(), 11_017);
        assert_eq!(date(2026, 12, 10).to_days(), 20_797);
        // Every day of four centuries and a bit converts back to itself and
        // follows the day before.
        let start = date(1899, 12, 31).to_days();
        let mut previous = date(1899, 12, 31);
        for days in start + 1..start + 150_000 {
            let day = Date::from_days(days).expect("in range");
            assert_eq!(day.to_days(), days);
            assert!(day > previous);
            let rolled = day.day == 1;
            assert_eq!(rolled, day.month != previous.month, "{day:?}");
            previous = day;
        }
    }

    #[test]
    fn rejects_dates_that_do_not_exist() {
        assert!(Date::new(2026, 2, 29).is_none());
        assert!(Date::new(2024, 2, 29).is_some());
        assert!(Date::new(1900, 2, 29).is_none());
        assert!(Date::new(2000, 2, 29).is_some());
        assert!(Date::new(2026, 13, 1).is_none());
        assert!(Date::new(2026, 4, 31).is_none());
        assert!(Date::new(0, 1, 1).is_none());
        assert!(Date::from_days(i64::MAX).is_none());
        assert!(date(9999, 12, 31).plus_days(1).is_none());
    }

    #[test]
    fn weekdays() {
        assert_eq!(date(1970, 1, 1).weekday_name(), '木');
        assert_eq!(date(2026, 12, 10).weekday_name(), '木');
        assert_eq!(date(2019, 5, 1).weekday_name(), '水');
        assert_eq!(date(2000, 1, 1).weekday_name(), '土');
        assert_eq!(date(1989, 1, 8).weekday_name(), '日');
    }

    #[test]
    fn eras() {
        let named = |d: Date| era_of(d).map(|(era, year)| (era.name, year));
        assert_eq!(named(date(2026, 12, 10)), Some(("令和", 8)));
        assert_eq!(named(date(2019, 5, 1)), Some(("令和", 1)));
        assert_eq!(named(date(2019, 4, 30)), Some(("平成", 31)));
        assert_eq!(named(date(1989, 1, 8)), Some(("平成", 1)));
        assert_eq!(named(date(1989, 1, 7)), Some(("昭和", 64)));
        assert_eq!(named(date(1926, 12, 25)), Some(("昭和", 1)));
        assert_eq!(named(date(1912, 7, 29)), Some(("明治", 45)));
        assert_eq!(named(date(1868, 1, 24)), None);

        let years = |year: i32| -> Vec<String> {
            era_years(year)
                .into_iter()
                .map(|(era, n)| era_text(era, n))
                .collect()
        };
        assert_eq!(years(2026), ["令和8年"]);
        assert_eq!(years(2019), ["平成31年", "令和元年"]);
        assert_eq!(years(1989), ["昭和64年", "平成元年"]);
        assert_eq!(years(1926), ["大正15年", "昭和元年"]);
        assert_eq!(years(1912), ["明治45年", "大正元年"]);
        assert_eq!(years(1868), ["明治元年"]);
        assert!(years(1867).is_empty());

        let western = |reading: &str, year: i32| western_year(reading, year).map(|(_, y)| y);
        assert_eq!(western("へいせい", 20), Some(2008));
        assert_eq!(western("へいせい", 1), Some(1989));
        assert_eq!(western("へいせい", 31), Some(2019));
        assert_eq!(western("へいせい", 32), None);
        assert_eq!(western("しょうわ", 64), Some(1989));
        assert_eq!(western("しょうわ", 65), None);
        assert_eq!(western("れいわ", 8), Some(2026));
        assert_eq!(western("れいわ", 0), None);
        assert_eq!(western("けいおう", 1), None);
    }

    #[test]
    fn today_and_the_days_around_it() {
        let now = at(2026, 12, 10, 13, 5);
        assert_eq!(
            texts(Trigger::Day(0), now),
            [
                "2026/12/10",
                "2026-12-10",
                "2026年12月10日",
                "令和8年12月10日",
                "12月10日(木)",
                "木曜日",
            ]
        );
        assert_eq!(texts(Trigger::Day(1), now)[0], "2026/12/11");
        assert_eq!(texts(Trigger::Day(-1), now)[0], "2026/12/09");
        // Across the end of a month and of a year.
        assert_eq!(texts(Trigger::Day(22), now)[2], "2027年1月1日");
        let new_year = at(2027, 1, 1, 0, 0);
        assert_eq!(texts(Trigger::Day(-1), new_year)[0], "2026/12/31");
        assert_eq!(texts(Trigger::Day(-2), new_year)[5], "水曜日");
    }

    #[test]
    fn months_and_years() {
        let now = at(2026, 12, 10, 13, 5);
        assert_eq!(
            texts(Trigger::Month(0), now),
            ["12月", "2026年12月", "2026/12", "令和8年12月"]
        );
        assert_eq!(texts(Trigger::Month(1), now)[1], "2027年1月");
        assert_eq!(texts(Trigger::Month(-12), now)[1], "2025年12月");
        assert_eq!(texts(Trigger::Year(0), now), ["2026年", "令和8年"]);
        assert_eq!(texts(Trigger::Year(1), now), ["2027年", "令和9年"]);
        assert_eq!(texts(Trigger::Year(-1), now), ["2025年", "令和7年"]);
        // The year the era changed: the newer name first.
        let then = at(2020, 6, 1, 0, 0);
        assert_eq!(
            texts(Trigger::Year(-1), then),
            ["2019年", "令和元年", "平成31年"]
        );
        // The month the era changed is named by the era it ended in.
        let may = at(2019, 5, 20, 0, 0);
        assert_eq!(texts(Trigger::Month(0), may)[3], "令和元年5月");
        assert_eq!(texts(Trigger::Month(-1), may)[3], "平成31年4月");
    }

    #[test]
    fn times() {
        assert_eq!(
            texts(Trigger::Time, at(2026, 12, 10, 13, 5)),
            ["13:05", "13時05分", "午後1時5分"]
        );
        assert_eq!(
            texts(Trigger::Time, at(2026, 12, 10, 0, 0)),
            ["00:00", "0時00分", "午前0時0分"]
        );
        assert_eq!(
            texts(Trigger::Time, at(2026, 12, 10, 12, 30))[2],
            "午後0時30分"
        );
        assert_eq!(
            texts(Trigger::DateAndTime, at(2026, 12, 10, 9, 5)),
            ["2026/12/10 09:05", "2026年12月10日9時05分"]
        );
    }

    #[test]
    fn weekdays_ahead() {
        // A Thursday.
        let now = at(2026, 12, 10, 13, 5);
        assert_eq!(
            texts(Trigger::Weekday(4), now),
            ["12月10日(木)", "2026/12/10", "2026年12月10日"]
        );
        assert_eq!(texts(Trigger::Weekday(5), now)[1], "2026/12/11");
        assert_eq!(texts(Trigger::Weekday(0), now)[1], "2026/12/13");
        assert_eq!(texts(Trigger::Weekday(3), now)[1], "2026/12/16");
        assert!(!texts(Trigger::Weekday(3), now).contains(&"水曜日".to_string()));
        assert_eq!(
            texts(Trigger::WeekdayToday, now),
            ["木曜日", "木曜", "(木)"]
        );
    }

    #[test]
    fn triggers_are_listed_once_and_fit() {
        for (index, (reading, _)) in TRIGGERS.iter().enumerate() {
            assert!(reading.chars().count() <= MAX_TRIGGER_CHARS, "{reading}");
            assert!(
                TRIGGERS[..index].iter().all(|(other, _)| other != reading),
                "{reading}"
            );
        }
        assert_eq!(trigger("きょう"), Some(Trigger::Day(0)));
        assert_eq!(trigger("きょうと"), None);
    }

    #[test]
    fn the_edge_of_the_calendar_gives_nothing() {
        let last = at(9999, 12, 31, 23, 59);
        assert!(texts(Trigger::Day(1), last).is_empty());
        assert!(texts(Trigger::Year(1), last).is_empty());
        assert!(texts(Trigger::Month(1), last).is_empty());
        assert!(!texts(Trigger::Day(0), last).is_empty());
    }
}
