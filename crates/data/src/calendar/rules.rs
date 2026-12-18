//! Holiday rules as written in `markets.toml`.
//!
//! A rule is a base date, an optional day offset and an optional
//! weekend-observance mode, separated by spaces:
//!
//! | Base                 | Meaning                                        |
//! |----------------------|------------------------------------------------|
//! | `12-25`              | fixed month-day every year                      |
//! | `2026-02-17`         | one specific date                               |
//! | `easter-2`           | Western Easter Sunday ± days (Good Friday)      |
//! | `orthodox_easter+1`  | Orthodox Easter Sunday ± days                   |
//! | `3 mon jan`          | nth weekday of a month (`last mon may`)         |
//! | `fri>=06-19`         | first such weekday on or after a month-day      |
//!
//! Offset: `+1` / `-3` after the base (`4 thu nov +1` = day after Thanksgiving).
//!
//! Observance when the date falls on a weekend:
//! * `observed=nearest`: Saturday → Friday, Sunday → Monday (US style)
//! * `observed=sunday`: Sunday → next free weekday; Saturday is not moved
//! * `observed=next`: Saturday/Sunday → next free weekday (UK style)

use std::fmt;
use std::str::FromStr;

use chrono::{Datelike, Days, NaiveDate, Weekday};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observed {
    Nearest,
    Sunday,
    Next,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Base {
    Fixed {
        month: u32,
        day: u32,
    },
    Date(NaiveDate),
    Easter,
    OrthodoxEaster,
    /// `n` = 1..=5, or 0 for "last".
    NthWeekday {
        n: u8,
        weekday: Weekday,
        month: u32,
    },
    WeekdayOnOrAfter {
        weekday: Weekday,
        month: u32,
        day: u32,
    },
}

/// A parsed holiday rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    base: Base,
    offset: i64,
    pub observed: Option<Observed>,
    text: String,
}

impl Rule {
    /// The year of a rule for one dated day (`2027-02-08`), `None` for
    /// rules that recur every year.
    pub fn year(&self) -> Option<i32> {
        match self.base {
            Base::Date(d) => Some(d.year()),
            _ => None,
        }
    }
}

impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

/// Western (Gregorian) Easter Sunday; anonymous Gregorian algorithm.
pub fn easter(year: i32) -> NaiveDate {
    let a = year % 19;
    let b = year / 100;
    let c = year % 100;
    let d = b / 4;
    let e = b % 4;
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let i = c / 4;
    let k = c % 4;
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let month = (h + l - 7 * m + 114) / 31;
    let day = (h + l - 7 * m + 114) % 31 + 1;
    NaiveDate::from_ymd_opt(year, month as u32, day as u32).expect("valid Easter date")
}

/// Orthodox Easter Sunday as a Gregorian date (Julian computus; valid 1900–2099).
pub fn orthodox_easter(year: i32) -> NaiveDate {
    let a = year % 4;
    let b = year % 7;
    let c = year % 19;
    let d = (19 * c + 15) % 30;
    let e = (2 * a + 4 * b - d + 34) % 7;
    let month = (d + e + 114) / 31;
    let day = (d + e + 114) % 31 + 1;
    let julian = NaiveDate::from_ymd_opt(year, month as u32, day as u32).expect("valid date");
    julian + Days::new(13)
}

fn weekday(s: &str) -> Option<Weekday> {
    Some(match s {
        "mon" => Weekday::Mon,
        "tue" => Weekday::Tue,
        "wed" => Weekday::Wed,
        "thu" => Weekday::Thu,
        "fri" => Weekday::Fri,
        "sat" => Weekday::Sat,
        "sun" => Weekday::Sun,
        _ => return None,
    })
}

pub(crate) fn parse_weekday(s: &str) -> Option<Weekday> {
    weekday(&s.to_ascii_lowercase())
}

fn month(s: &str) -> Option<u32> {
    const M: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    M.iter().position(|m| *m == s).map(|i| i as u32 + 1)
}

fn month_day(s: &str) -> Option<(u32, u32)> {
    let (m, d) = s.split_once('-')?;
    if m.len() != 2 || d.len() != 2 {
        return None;
    }
    let (m, d): (u32, u32) = (m.parse().ok()?, d.parse().ok()?);
    // Validate against a leap year so 02-29 is accepted.
    NaiveDate::from_ymd_opt(2024, m, d).map(|_| (m, d))
}

fn easter_like(s: &str, name: &str) -> Option<i64> {
    let rest = s.strip_prefix(name)?;
    if rest.is_empty() { Some(0) } else { rest.parse().ok() }
}

fn parse_base(tokens: &[&str]) -> Option<Base> {
    match tokens {
        [t] => {
            if let Ok(d) = NaiveDate::parse_from_str(t, "%Y-%m-%d") {
                Some(Base::Date(d))
            } else if let Some((month, day)) = month_day(t) {
                Some(Base::Fixed { month, day })
            } else if let Some((wd, md)) = t.split_once(">=") {
                let (month, day) = month_day(md)?;
                Some(Base::WeekdayOnOrAfter {
                    weekday: weekday(wd)?,
                    month,
                    day,
                })
            } else {
                None
            }
        }
        [n, wd, m] => {
            let n = if *n == "last" {
                0
            } else {
                n.parse().ok().filter(|n| (1..=5).contains(n))?
            };
            Some(Base::NthWeekday {
                n,
                weekday: weekday(wd)?,
                month: month(m)?,
            })
        }
        _ => None,
    }
}

impl FromStr for Rule {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let lower = s.trim().to_ascii_lowercase();
        let mut tokens: Vec<&str> = lower.split_whitespace().collect();
        let mut observed = None;
        let mut offset = 0;
        while let Some(last) = tokens.last() {
            if let Some(mode) = last.strip_prefix("observed=") {
                observed = Some(match mode {
                    "nearest" => Observed::Nearest,
                    "sunday" => Observed::Sunday,
                    "next" => Observed::Next,
                    _ => return Err(format!("unknown observance `{mode}` in `{s}`")),
                });
            } else if (last.starts_with('+') || last.starts_with('-')) && last.len() > 1 {
                offset += last.parse::<i64>().map_err(|_| format!("bad offset in `{s}`"))?;
            } else {
                break;
            }
            tokens.pop();
        }
        let base = match tokens.as_slice() {
            [t] if t.starts_with("orthodox_easter") => {
                offset += easter_like(t, "orthodox_easter").ok_or_else(|| format!("bad rule `{s}`"))?;
                Base::OrthodoxEaster
            }
            [t] if t.starts_with("easter") => {
                offset += easter_like(t, "easter").ok_or_else(|| format!("bad rule `{s}`"))?;
                Base::Easter
            }
            other => parse_base(other).ok_or_else(|| format!("bad rule `{s}`"))?,
        };
        Ok(Rule {
            base,
            offset,
            observed,
            text: s.trim().to_owned(),
        })
    }
}

impl Rule {
    /// The unadjusted date in `year` (before weekend observance), if any.
    pub fn date_in(&self, year: i32) -> Option<NaiveDate> {
        let base = match self.base {
            Base::Fixed { month, day } => NaiveDate::from_ymd_opt(year, month, day)?,
            Base::Date(d) => (d.year() == year).then_some(d)?,
            Base::Easter => easter(year),
            Base::OrthodoxEaster => orthodox_easter(year),
            Base::NthWeekday { n: 0, weekday, month } => {
                let next_month = if month == 12 {
                    NaiveDate::from_ymd_opt(year + 1, 1, 1)?
                } else {
                    NaiveDate::from_ymd_opt(year, month + 1, 1)?
                };
                let last = next_month.pred_opt()?;
                let back = (last.weekday().num_days_from_monday() + 7 - weekday.num_days_from_monday()) % 7;
                last - Days::new(back.into())
            }
            Base::NthWeekday { n, weekday, month } => NaiveDate::from_weekday_of_month_opt(year, month, weekday, n)?,
            Base::WeekdayOnOrAfter { weekday, month, day } => {
                let start = NaiveDate::from_ymd_opt(year, month, day)?;
                let fwd = (weekday.num_days_from_monday() + 7 - start.weekday().num_days_from_monday()) % 7;
                start + Days::new(fwd.into())
            }
        };
        base.checked_add_signed(chrono::TimeDelta::days(self.offset))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn r(s: &str) -> Rule {
        s.parse().unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn easter_dates() {
        assert_eq!(easter(2024), d(2024, 3, 31));
        assert_eq!(easter(2025), d(2025, 4, 20));
        assert_eq!(easter(2026), d(2026, 4, 5));
        assert_eq!(easter(2027), d(2027, 3, 28));
        assert_eq!(orthodox_easter(2024), d(2024, 5, 5));
        assert_eq!(orthodox_easter(2026), d(2026, 4, 12));
        assert_eq!(orthodox_easter(2027), d(2027, 5, 2));
    }

    #[test]
    fn rule_kinds() {
        assert_eq!(r("12-25").date_in(2026), Some(d(2026, 12, 25)));
        assert_eq!(r("2026-02-17").date_in(2026), Some(d(2026, 2, 17)));
        assert_eq!(r("2026-02-17").date_in(2027), None);
        assert_eq!(r("easter-2").date_in(2026), Some(d(2026, 4, 3)));
        assert_eq!(r("easter+39").date_in(2026), Some(d(2026, 5, 14))); // Ascension
        assert_eq!(r("3 mon jan").date_in(2026), Some(d(2026, 1, 19))); // MLK
        assert_eq!(r("last mon may").date_in(2026), Some(d(2026, 5, 25))); // Memorial
        assert_eq!(r("4 thu nov +1").date_in(2026), Some(d(2026, 11, 27)));
        assert_eq!(r("fri>=06-19").date_in(2026), Some(d(2026, 6, 19))); // Midsummer Eve
        assert_eq!(r("fri>=06-19").date_in(2027), Some(d(2027, 6, 25)));
        assert_eq!(r("mon>=05-18").date_in(2026), Some(d(2026, 5, 18))); // Victoria Day
        assert_eq!(r("orthodox_easter-48").date_in(2026), Some(d(2026, 2, 23))); // Clean Monday
        assert_eq!(r("07-04 observed=nearest").observed, Some(Observed::Nearest));
        assert_eq!(r("last mon dec").date_in(2026), Some(d(2026, 12, 28)));
    }

    #[test]
    fn rejects_bad_rules() {
        for s in [
            "13-01",
            "easterx",
            "6 mon jan",
            "first mon jan",
            "12-25 observed=later",
            "xyz>=01-01",
            "",
        ] {
            assert!(s.parse::<Rule>().is_err(), "{s}");
        }
    }
}
