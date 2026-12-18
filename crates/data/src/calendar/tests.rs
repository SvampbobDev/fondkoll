use super::*;
use crate::exchanges::EXCHANGES;

fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).unwrap()
}

fn utc(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

fn cal() -> TomlCalendar {
    TomlCalendar::bundled()
}

#[test]
fn bundled_covers_every_exchange() {
    let c = cal();
    for ex in EXCHANGES {
        let m = c
            .market(ex.mic)
            .unwrap_or_else(|| panic!("{} missing from markets.toml", ex.mic));
        assert_eq!(m.tz.name(), ex.tz, "{} time zone", ex.mic);
        // Every market trades on an ordinary Wednesday in March.
        let open = (0..7)
            .map(|i| d(2026, 3, 11) + Days::new(i))
            .any(|day| !c.sessions(ex.mic, day).is_empty());
        assert!(open, "{} never opens", ex.mic);
    }
    assert!(c.market("XCME").is_some() && c.market("FX").is_some());
}

#[test]
fn nyse_2026_and_2027() {
    let c = cal();
    let holidays_2026: Vec<NaiveDate> = c.holidays(c.market("XNYS").unwrap(), 2026).iter().copied().collect();
    assert_eq!(
        holidays_2026,
        vec![
            d(2026, 1, 1),
            d(2026, 1, 19),
            d(2026, 2, 16),
            d(2026, 4, 3),
            d(2026, 5, 25),
            d(2026, 6, 19),
            d(2026, 7, 3), // July 4 is a Saturday
            d(2026, 7, 4),
            d(2026, 9, 7),
            d(2026, 11, 26),
            d(2026, 12, 25),
        ]
    );
    // Christmas 2027 is a Saturday: observed Friday the 24th.
    assert!(!c.is_trading_day("XNYS", d(2027, 12, 24)));
    // New Year 2028 is a Saturday: NYSE stays open on Friday 31 December.
    assert!(c.is_trading_day("XNYS", d(2027, 12, 31)));
    // Aliases share the calendar.
    assert!(!c.is_trading_day("XNAS", d(2026, 11, 26)));
}

#[test]
fn nyse_sessions_and_early_close() {
    let c = cal();
    let s = c.sessions("XNYS", d(2026, 11, 27)); // day after Thanksgiving
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].open, utc("2026-11-27T14:30:00Z"));
    assert_eq!(s[0].close, utc("2026-11-27T18:00:00Z"));
    // Summer time: 09:30 New York = 13:30 UTC.
    let s = c.sessions("XNYS", d(2026, 7, 1));
    assert_eq!(s[0].open, utc("2026-07-01T13:30:00Z"));
    assert!(c.sessions("XNYS", d(2026, 7, 3)).is_empty());
}

#[test]
fn stockholm() {
    let c = cal();
    for day in [
        d(2026, 1, 6),
        d(2026, 4, 3),
        d(2026, 4, 6),
        d(2026, 5, 14),
        d(2026, 6, 19),
        d(2026, 12, 24),
    ] {
        assert!(!c.is_trading_day("XSTO", day), "{day}");
    }
    assert!(!c.is_trading_day("XSTO", d(2027, 6, 25))); // Midsummer Eve 2027
    // Half days close at 13:00 Stockholm time.
    for day in [d(2026, 4, 2), d(2026, 4, 30), d(2026, 5, 13), d(2026, 10, 30)] {
        let s = c.sessions("XSTO", day);
        assert_eq!(s.len(), 1, "{day}");
        assert_eq!(
            s[0].close.with_timezone(&chrono_tz::Europe::Stockholm).time(),
            NaiveTime::from_hms_opt(13, 0, 0).unwrap(),
            "{day}"
        );
    }
    let s = c.sessions("XSTO", d(2026, 12, 14));
    assert_eq!(s[0].open, utc("2026-12-14T08:00:00Z"));
    assert_eq!(s[0].close, utc("2026-12-14T16:30:00Z"));
}

#[test]
fn london_substitute_days() {
    let c = cal();
    // 2026: Boxing Day is a Saturday → Monday 28th.
    assert!(!c.is_trading_day("XLON", d(2026, 12, 28)));
    // 2027: Christmas Saturday → Monday 27th, Boxing Day Sunday → Tuesday 28th.
    assert!(!c.is_trading_day("XLON", d(2027, 12, 27)));
    assert!(!c.is_trading_day("XLON", d(2027, 12, 28)));
    assert!(c.is_trading_day("XLON", d(2027, 12, 29)));
    assert!(!c.is_trading_day("XLON", d(2026, 5, 4))); // Early May bank holiday
}

#[test]
fn tokyo_lunch_break_and_golden_week() {
    let c = cal();
    let s = c.sessions("XTKS", d(2026, 12, 14));
    assert_eq!(s.len(), 2);
    assert_eq!(s[0].open, utc("2026-12-14T00:00:00Z"));
    assert_eq!(s[0].close, utc("2026-12-14T02:30:00Z"));
    assert_eq!(s[1].open, utc("2026-12-14T03:30:00Z"));
    assert_eq!(s[1].close, utc("2026-12-14T06:30:00Z"));
    assert!(!c.is_open("XTKS", utc("2026-12-14T03:00:00Z")));
    assert!(c.is_open("XTKS", utc("2026-12-14T04:00:00Z")));
    // Constitution Day 2026 is a Sunday; May 4 and 5 are holidays, so the
    // substitute is Wednesday May 6.
    assert!(!c.is_trading_day("XTKS", d(2026, 5, 6)));
    assert!(!c.is_trading_day("XTKS", d(2026, 9, 22)));
    assert!(!c.is_trading_day("XTKS", d(2027, 3, 22))); // equinox substitute
    assert!(c.holidays_known("XTKS", 2027));
    assert!(!c.holidays_known("XTKS", 2028));
}

#[test]
fn hong_kong_half_day_keeps_morning_only() {
    let c = cal();
    let s = c.sessions("XHKG", d(2026, 12, 24));
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].close, utc("2026-12-24T04:00:00Z"));
    assert!(!c.is_trading_day("XHKG", d(2027, 2, 9)));
}

#[test]
fn overnight_markets() {
    let c = cal();
    // Monday's CME session opens Sunday 17:00 Chicago.
    let s = c.sessions("XCME", d(2026, 12, 14));
    assert_eq!(s[0].open, utc("2026-12-13T23:00:00Z"));
    assert_eq!(s[0].close, utc("2026-12-14T22:00:00Z"));
    assert!(c.is_open("XCME", utc("2026-12-14T02:00:00Z")));
    assert!(!c.is_open("XCME", utc("2026-12-14T22:30:00Z"))); // daily break
    assert!(!c.is_open("XCME", utc("2026-12-12T12:00:00Z"))); // Saturday
    // FX: open around the clock on weekdays.
    assert!(c.is_open("FX", utc("2026-12-15T03:00:00Z")));
    assert!(!c.is_open("FX", utc("2026-12-13T12:00:00Z"))); // Sunday midday
}

#[test]
fn next_open_and_last_close() {
    let c = cal();
    // Sunday 13 December 2026, noon UTC.
    let t = utc("2026-12-13T12:00:00Z");
    assert_eq!(c.next_open("XSTO", t), Some(utc("2026-12-14T08:00:00Z")));
    assert_eq!(c.last_close("XSTO", t), Some(utc("2026-12-11T16:30:00Z")));
    // Over Christmas: Thu 24 – Sat 26 closed, Mon 28 open.
    let t = utc("2026-12-23T18:00:00Z");
    assert_eq!(c.next_open("XSTO", t), Some(utc("2026-12-28T08:00:00Z")));
    // During the Tokyo lunch break the next open is the afternoon session.
    assert_eq!(
        c.next_open("XTKS", utc("2026-12-14T03:00:00Z")),
        Some(utc("2026-12-14T03:30:00Z"))
    );
    assert_eq!(
        c.last_close("XTKS", utc("2026-12-14T03:00:00Z")),
        Some(utc("2026-12-14T02:30:00Z"))
    );
    assert_eq!(c.next_open("NOPE", t), None);
}

#[test]
fn holiday_knowledge() {
    let c = cal();
    assert!(c.holidays_known("XNYS", 2040));
    assert!(c.holidays_known("XHKG", 2027));
    assert!(c.holidays_known("XTAI", 2027));
    assert!(!c.holidays_known("XTAI", 2028));
    assert!(!c.holidays_known("XNSE", 2026));
    assert!(!c.holidays_known("NOPE", 2026));
}

#[test]
fn user_file_overrides_and_validation() {
    let c = TomlCalendar::bundled_with(
        r#"
        [XSTO]
        sessions = ["10:00-16:00"]
        [XNGM]
        same_as = "XSTO"
        tz = "Europe/Stockholm"
        "#,
    )
    .unwrap();
    // The user table replaces the bundled one completely.
    assert!(c.is_trading_day("XSTO", d(2026, 6, 19)));
    let s = c.sessions("XNGM", d(2026, 12, 14));
    assert_eq!(s[0].open, utc("2026-12-14T09:00:00Z"));

    for bad in [
        "[XSTO]\nsessions = [\"9-17\"]",
        "[XSTO]\nsessions = [\"09:00-17:00\"]\nholidays = [\"13-40\"]",
        "[XYZW]\nsessions = [\"09:00-17:00\"]", // unknown MIC without tz
        "[XSTO]\nsessions = [\"09:00-17:00\"]\ntz = \"Mars/Base\"",
        "[XSTO]\nsame_as = \"NOPE\"",
        "[XSTO]\nsessions = [\"09:00-17:00\"]\ntypo = 1",
    ] {
        assert!(TomlCalendar::bundled_with(bad).is_err(), "{bad}");
    }
}

/// Markets whose holidays are listed year by year say how far the list
/// goes. That must be where the dates end, and not before this year, or
/// their holidays would count as trading days.
#[test]
fn dated_holidays_reach_holidays_through_and_this_year() {
    let c = cal();
    let this_year = Utc::now().year();
    for ex in EXCHANGES {
        let m = c.market(ex.mic).unwrap();
        let Some(through) = m.holidays_through else {
            continue;
        };
        let last = m.holidays.iter().filter_map(Rule::year).max();
        assert_eq!(
            last,
            Some(through),
            "{}: holidays_through = {through}, but its dated holidays end in {last:?}",
            ex.mic
        );
        assert!(
            through >= this_year,
            "{}: holiday dates end in {through}; add {this_year} to config/markets.toml",
            ex.mic
        );
    }
}
