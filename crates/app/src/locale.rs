//! Numbers, times and dates in the window's language: `+0.69%` and
//! `1,280.04` in English, `+0,69 %` and `1 280,04` in Swedish, and day and
//! month names from the translation files. Each function has an `_in`
//! variant that takes the language, for tests.

use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone, Utc, Weekday};

use crate::i18n::{Language, language};

/// No-break space: keeps "%" and thousands with their number.
const NBSP: char = '\u{a0}';

/// `x` with `digits` decimals and thousands grouped.
pub(crate) fn num_in(lang: Language, x: f64, digits: usize) -> String {
    let (group, decimal) = match lang {
        Language::En => (',', '.'),
        Language::Sv => (NBSP, ','),
    };
    let s = format!("{:.*}", digits, x.abs());
    let (int, frac) = s.split_once('.').map_or((s.as_str(), None), |(i, f)| (i, Some(f)));
    let mut out = String::new();
    // Only a number that is still negative after rounding gets its sign.
    if x < 0.0 && s.chars().any(|c| c.is_ascii_digit() && c != '0') {
        out.push('-');
    }
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(group);
        }
        out.push(c);
    }
    if let Some(f) = frac {
        out.push(decimal);
        out.push_str(f);
    }
    out
}

pub(crate) fn num(x: f64, digits: usize) -> String {
    num_in(language(), x, digits)
}

/// A fraction as a signed percentage: `0.0069` → `+0.69%`.
pub(crate) fn pct_in(lang: Language, x: f64, digits: usize) -> String {
    let n = num_in(lang, x * 100.0, digits);
    let n = if n.starts_with('-') { n } else { format!("+{n}") };
    match lang {
        Language::En => format!("{n}%"),
        Language::Sv => format!("{n}{NBSP}%"),
    }
}

pub(crate) fn pct(x: f64, digits: usize) -> String {
    pct_in(language(), x, digits)
}

/// The word written after an amount: `kr` for Swedish kronor, else the code.
pub(crate) fn currency_word(ccy: fondkoll_core::Currency) -> String {
    if ccy == fondkoll_core::Currency::SEK {
        "kr".to_owned()
    } else {
        ccy.to_string()
    }
}

/// An amount in whole units of `ccy`: `+1 108 kr`. `signed` adds `+` to
/// amounts above zero (after rounding).
pub(crate) fn money_in(lang: Language, x: f64, ccy: fondkoll_core::Currency, signed: bool) -> String {
    let rounded = x.round();
    let n = num_in(lang, rounded, 0);
    let plus = if signed && rounded > 0.0 { "+" } else { "" };
    format!("{plus}{n}{NBSP}{}", currency_word(ccy))
}

pub(crate) fn money(x: f64, ccy: fondkoll_core::Currency, signed: bool) -> String {
    money_in(language(), x, ccy, signed)
}

/// A fraction as an unsigned percentage: `0.934` → `93.4%`.
pub(crate) fn share_in(lang: Language, x: f64, digits: usize) -> String {
    let n = num_in(lang, x * 100.0, digits);
    match lang {
        Language::En => format!("{n}%"),
        Language::Sv => format!("{n}{NBSP}%"),
    }
}

pub(crate) fn share(x: f64, digits: usize) -> String {
    share_in(language(), x, digits)
}

pub(crate) fn day_name_in(lang: Language, d: Weekday) -> String {
    match d {
        Weekday::Mon => t_in!(lang, "locale-day-mon"),
        Weekday::Tue => t_in!(lang, "locale-day-tue"),
        Weekday::Wed => t_in!(lang, "locale-day-wed"),
        Weekday::Thu => t_in!(lang, "locale-day-thu"),
        Weekday::Fri => t_in!(lang, "locale-day-fri"),
        Weekday::Sat => t_in!(lang, "locale-day-sat"),
        Weekday::Sun => t_in!(lang, "locale-day-sun"),
    }
}

pub(crate) fn month_name_in(lang: Language, m: u32) -> String {
    match m {
        1 => t_in!(lang, "locale-month-1"),
        2 => t_in!(lang, "locale-month-2"),
        3 => t_in!(lang, "locale-month-3"),
        4 => t_in!(lang, "locale-month-4"),
        5 => t_in!(lang, "locale-month-5"),
        6 => t_in!(lang, "locale-month-6"),
        7 => t_in!(lang, "locale-month-7"),
        8 => t_in!(lang, "locale-month-8"),
        9 => t_in!(lang, "locale-month-9"),
        10 => t_in!(lang, "locale-month-10"),
        11 => t_in!(lang, "locale-month-11"),
        _ => t_in!(lang, "locale-month-12"),
    }
}

fn to_local(t: DateTime<Utc>) -> DateTime<Local> {
    t.with_timezone(&Local)
}

/// `16:00`.
pub(crate) fn time(t: DateTime<Utc>) -> String {
    to_local(t).format("%H:%M").to_string()
}

/// `16:00:05`.
pub(crate) fn time_secs(t: DateTime<Utc>) -> String {
    to_local(t).format("%H:%M:%S").to_string()
}

/// `Mon 16:00` / `mån 16:00`.
pub(crate) fn day_time_in(lang: Language, t: DateTime<Utc>) -> String {
    let l = to_local(t);
    format!("{} {}", day_name_in(lang, l.weekday()), l.format("%H:%M"))
}

pub(crate) fn day_time(t: DateTime<Utc>) -> String {
    day_time_in(language(), t)
}

/// `Mon 15 Dec 16:00` / `mån 15 dec 16:00`.
pub(crate) fn date_time_in(lang: Language, t: DateTime<Utc>) -> String {
    let l = to_local(t);
    format!("{} {}", weekday_date_in(lang, l.date_naive()), l.format("%H:%M"))
}

pub(crate) fn date_time(t: DateTime<Utc>) -> String {
    date_time_in(language(), t)
}

/// `15 Dec` / `15 dec`.
pub(crate) fn day_month_in(lang: Language, d: NaiveDate) -> String {
    format!("{} {}", d.day(), month_name_in(lang, d.month()))
}

pub(crate) fn day_month(d: NaiveDate) -> String {
    day_month_in(language(), d)
}

/// `Mon 15 Dec` / `mån 15 dec`.
pub(crate) fn weekday_date_in(lang: Language, d: NaiveDate) -> String {
    format!("{} {}", day_name_in(lang, d.weekday()), day_month_in(lang, d))
}

pub(crate) fn weekday_date(d: NaiveDate) -> String {
    weekday_date_in(language(), d)
}

/// `Mon 15 Dec 2026` / `mån 15 dec 2026`.
pub(crate) fn long_date(d: NaiveDate) -> String {
    format!("{} {}", weekday_date(d), d.year())
}

/// A chart's x value (Unix seconds) as `Mon 16:00`.
pub(crate) fn day_time_ts(secs: f64) -> String {
    Utc.timestamp_opt(secs as i64, 0)
        .single()
        .map(day_time)
        .unwrap_or_default()
}

/// "30 seconds ago", "12 minutes ago", "at 14:05".
pub(crate) fn ago_in(lang: Language, t: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let s = (now - t).num_seconds().max(0);
    match s {
        0..=59 => t_in!(lang, "locale-ago-seconds", n = s),
        60..=3599 => t_in!(lang, "locale-ago-minutes", n = s / 60),
        _ => t_in!(lang, "locale-ago-at", time = time(t)),
    }
}

pub(crate) fn ago(t: DateTime<Utc>) -> String {
    ago_in(language(), t, Utc::now())
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;

    use super::*;

    #[test]
    fn percent_per_language() {
        assert_eq!(pct_in(Language::En, 0.0069, 2), "+0.69%");
        assert_eq!(pct_in(Language::Sv, -0.012, 2), "-1,20\u{a0}%");
        assert_eq!(pct_in(Language::En, -0.000_001, 2), "+0.00%");
        assert_eq!(share_in(Language::Sv, 0.934, 1), "93,4\u{a0}%");
    }

    #[test]
    fn money_is_whole_units_with_the_currency_word() {
        use fondkoll_core::Currency;
        assert_eq!(
            money_in(Language::Sv, 1108.4, Currency::SEK, true),
            "+1\u{a0}108\u{a0}kr"
        );
        assert_eq!(money_in(Language::En, -233.2, Currency::SEK, true), "-233\u{a0}kr");
        assert_eq!(money_in(Language::En, 15760.0, Currency::USD, false), "15,760\u{a0}USD");
        assert_eq!(money_in(Language::En, 0.3, Currency::SEK, true), "0\u{a0}kr");
        assert_eq!(money_in(Language::En, -0.3, Currency::SEK, true), "0\u{a0}kr");
    }

    #[test]
    fn numbers_group_thousands() {
        assert_eq!(num_in(Language::En, 1280.04, 2), "1,280.04");
        assert_eq!(num_in(Language::Sv, 1280.04, 2), "1\u{a0}280,04");
        assert_eq!(num_in(Language::Sv, 12.5, 1), "12,5");
        assert_eq!(num_in(Language::En, -1_234_567.0, 0), "-1,234,567");
        assert_eq!(num_in(Language::En, 999.0, 0), "999");
    }

    #[test]
    fn dates_use_the_language() {
        // 15 Dec 2025 was a Monday.
        let t = Local
            .with_ymd_and_hms(2025, 12, 15, 16, 0, 0)
            .single()
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(date_time_in(Language::Sv, t), "mån 15 dec 16:00");
        assert_eq!(date_time_in(Language::En, t), "Mon 15 Dec 16:00");
        assert_eq!(day_time_in(Language::Sv, t), "mån 16:00");
        let d = NaiveDate::from_ymd_opt(2026, 5, 3).unwrap();
        assert_eq!(day_month_in(Language::Sv, d), "3 maj");
        assert_eq!(weekday_date_in(Language::En, d), "Sun 3 May");
    }

    #[test]
    fn ago_counts_seconds_and_minutes() {
        let now = Utc::now();
        let ago = |lang, s| ago_in(lang, now - TimeDelta::seconds(s), now);
        assert_eq!(ago(Language::En, 1), "1 second ago");
        assert_eq!(ago(Language::En, 30), "30 seconds ago");
        assert_eq!(ago(Language::En, 60), "1 minute ago");
        assert_eq!(ago(Language::En, 12 * 60 + 5), "12 minutes ago");
        assert_eq!(ago(Language::Sv, 30), "för 30 sekunder sedan");
        assert_eq!(ago(Language::Sv, 60), "för 1 minut sedan");
        let old = now - TimeDelta::hours(2);
        assert_eq!(ago_in(Language::Sv, old, now), format!("kl. {}", time(old)));
    }
}
