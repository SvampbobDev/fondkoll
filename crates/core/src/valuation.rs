//! NAV valuation points: when a fund strikes its NAV, and how to find the
//! reference instant that today's estimate is measured from.

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Days, NaiveDate, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// When a fund values its holdings.
///
/// Config syntax (see [`FromStr`]):
/// * `"16:00 Europe/Stockholm"`: every holding is priced at that instant
///   ([`ValuationPoint::Snapshot`]).
/// * `"close 17:30 Europe/Stockholm"`: every holding is priced at its own
///   market's last close at or before the cutoff
///   ([`ValuationPoint::MarketCloses`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum ValuationPoint {
    Snapshot { time: NaiveTime, tz: Tz },
    MarketCloses { cutoff: NaiveTime, tz: Tz },
}

impl ValuationPoint {
    /// US mutual funds: 16:00 New York.
    pub fn us_close() -> Self {
        ValuationPoint::Snapshot {
            time: NaiveTime::from_hms_opt(16, 0, 0).expect("valid time"),
            tz: chrono_tz::America::New_York,
        }
    }

    /// The time zone the valuation time is given in.
    pub fn tz(&self) -> Tz {
        self.time_and_tz().1
    }

    fn time_and_tz(&self) -> (NaiveTime, Tz) {
        match *self {
            ValuationPoint::Snapshot { time, tz } => (time, tz),
            ValuationPoint::MarketCloses { cutoff, tz } => (cutoff, tz),
        }
    }

    /// The valuation (or cutoff) instant on a given local date.
    ///
    /// If the local time does not exist on that date (DST gap), the first
    /// valid instant after the gap is used.
    pub fn instant_on(&self, date: NaiveDate) -> DateTime<Utc> {
        let (time, tz) = self.time_and_tz();
        let naive = date.and_time(time);
        match tz.from_local_datetime(&naive).earliest() {
            Some(dt) => dt.with_timezone(&Utc),
            None => {
                // Skipped by a DST transition: step forward until valid.
                let mut probe = naive;
                loop {
                    probe += chrono::Duration::minutes(15);
                    if let Some(dt) = tz.from_local_datetime(&probe).earliest() {
                        return dt.with_timezone(&Utc);
                    }
                }
            }
        }
    }

    fn local_date(&self, t: DateTime<Utc>) -> NaiveDate {
        let (_, tz) = self.time_and_tz();
        t.with_timezone(&tz).date_naive()
    }

    /// The latest valuation date whose instant is at or before `now`.
    /// `is_valuation_day` says whether the fund values on a given local date
    /// (weekends, holidays). Searches at most 30 days back.
    pub fn last_valuation_at_or_before<F>(&self, now: DateTime<Utc>, is_valuation_day: F) -> Option<NaiveDate>
    where
        F: Fn(NaiveDate) -> bool,
    {
        let mut d = self.local_date(now);
        for _ in 0..=30 {
            if is_valuation_day(d) && self.instant_on(d) <= now {
                return Some(d);
            }
            d = d.checked_sub_days(Days::new(1))?;
        }
        None
    }

    /// The next valuation date whose instant is strictly after `now`. This is
    /// the NAV date that an estimate made at `now` will be compared with.
    /// Searches at most 30 days ahead.
    pub fn next_valuation_after<F>(&self, now: DateTime<Utc>, is_valuation_day: F) -> Option<NaiveDate>
    where
        F: Fn(NaiveDate) -> bool,
    {
        let mut d = self.local_date(now);
        for _ in 0..=30 {
            if is_valuation_day(d) && self.instant_on(d) > now {
                return Some(d);
            }
            d = d.checked_add_days(Days::new(1))?;
        }
        None
    }
}

impl FromStr for ValuationPoint {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = |reason: &str| CoreError::InvalidValuationPoint {
            value: s.to_owned(),
            reason: reason.to_owned(),
        };
        let parts: Vec<&str> = s.split_whitespace().collect();
        let (is_close, time_s, tz_s) = match parts.as_slice() {
            [t, z] => (false, *t, *z),
            [kw, t, z] if kw.eq_ignore_ascii_case("close") => (true, *t, *z),
            _ => return Err(err("expected '<HH:MM> <Time/Zone>' or 'close <HH:MM> <Time/Zone>'")),
        };
        let time = NaiveTime::parse_from_str(time_s, "%H:%M").map_err(|_| err("time must be HH:MM"))?;
        let tz: Tz = tz_s.parse().map_err(|_| err("unknown IANA time zone"))?;
        Ok(if is_close {
            ValuationPoint::MarketCloses { cutoff: time, tz }
        } else {
            ValuationPoint::Snapshot { time, tz }
        })
    }
}

impl TryFrom<String> for ValuationPoint {
    type Error = CoreError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl From<ValuationPoint> for String {
    fn from(v: ValuationPoint) -> Self {
        v.to_string()
    }
}

impl fmt::Display for ValuationPoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ValuationPoint::Snapshot { time, tz } => write!(f, "{} {}", time.format("%H:%M"), tz.name()),
            ValuationPoint::MarketCloses { cutoff, tz } => {
                write!(f, "close {} {}", cutoff.format("%H:%M"), tz.name())
            }
        }
    }
}

/// When a fund converts foreign holdings to its NAV currency, if not at the
/// valuation instant: a daily FX fixing such as the WM/Reuters 16:00 London
/// rate (`"16:00 Europe/London"`), published on weekdays. The fund's FX
/// return is then the change between two fixings, not between two
/// valuation instants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct FxFixing(ValuationPoint);

impl FxFixing {
    /// The WM/Reuters closing spot rate, 16:00 London.
    pub fn london_close() -> Self {
        FxFixing(ValuationPoint::Snapshot {
            time: NaiveTime::from_hms_opt(16, 0, 0).expect("valid time"),
            tz: chrono_tz::Europe::London,
        })
    }

    /// Fixings are published on weekdays except 25 December and 1 January.
    fn weekday(d: NaiveDate) -> bool {
        use chrono::Datelike;
        d.weekday().num_days_from_monday() < 5 && !matches!((d.month(), d.day()), (12, 25) | (1, 1))
    }

    /// The last fixing at or before `t`.
    pub fn at_or_before(&self, t: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.0
            .last_valuation_at_or_before(t, Self::weekday)
            .map(|d| self.0.instant_on(d))
    }

    /// The first fixing after `t`.
    pub fn after(&self, t: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.0
            .next_valuation_after(t, Self::weekday)
            .map(|d| self.0.instant_on(d))
    }
}

impl FromStr for FxFixing {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.parse::<ValuationPoint>()? {
            v @ ValuationPoint::Snapshot { .. } => Ok(FxFixing(v)),
            ValuationPoint::MarketCloses { .. } => Err(CoreError::InvalidValuationPoint {
                value: s.to_owned(),
                reason: "an FX fixing is a time of day, e.g. '16:00 Europe/London'".to_owned(),
            }),
        }
    }
}

impl TryFrom<String> for FxFixing {
    type Error = CoreError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl From<FxFixing> for String {
    fn from(f: FxFixing) -> Self {
        f.0.to_string()
    }
}

impl fmt::Display for FxFixing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Datelike, Weekday};

    fn weekday(d: NaiveDate) -> bool {
        !matches!(d.weekday(), Weekday::Sat | Weekday::Sun)
    }

    #[test]
    fn fx_fixings_on_weekdays() {
        let f: FxFixing = "16:00 Europe/London".parse().unwrap();
        // Friday 11 Dec 2026, 23:00 Stockholm: the day's fixing was at 16:00 GMT.
        let r = utc("2026-12-11T22:00:00Z");
        assert_eq!(f.at_or_before(r), Some(utc("2026-12-11T16:00:00Z")));
        // The next one is on Monday, not over the weekend.
        assert_eq!(f.after(r), Some(utc("2026-12-14T16:00:00Z")));
        // Summer time: 16:00 BST is 15:00 UTC.
        assert_eq!(f.after(utc("2026-06-01T00:00:00Z")), Some(utc("2026-06-01T15:00:00Z")));
        assert!("close 16:00 Europe/London".parse::<FxFixing>().is_err());
    }

    #[test]
    fn no_fx_fixings_on_christmas_day_or_new_years_day() {
        let f: FxFixing = "16:00 Europe/London".parse().unwrap();
        // Friday 25 Dec 2026: the last fixing is Thursday's, the next Monday's.
        assert_eq!(
            f.at_or_before(utc("2026-12-25T20:00:00Z")),
            Some(utc("2026-12-24T16:00:00Z"))
        );
        assert_eq!(f.after(utc("2026-12-24T17:00:00Z")), Some(utc("2026-12-28T16:00:00Z")));
        // Friday 1 Jan 2027.
        assert_eq!(f.after(utc("2026-12-31T17:00:00Z")), Some(utc("2027-01-04T16:00:00Z")));
    }

    fn utc(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn parse_and_display() {
        let v: ValuationPoint = "16:00 Europe/Stockholm".parse().unwrap();
        assert!(matches!(v, ValuationPoint::Snapshot { .. }));
        assert_eq!(v.to_string(), "16:00 Europe/Stockholm");
        let c: ValuationPoint = "close 17:30 Europe/Stockholm".parse().unwrap();
        assert!(matches!(c, ValuationPoint::MarketCloses { .. }));
        assert_eq!(c.to_string(), "close 17:30 Europe/Stockholm");
        assert!("16:00".parse::<ValuationPoint>().is_err());
        assert!("25:00 Europe/Stockholm".parse::<ValuationPoint>().is_err());
        assert!("16:00 Mars/Olympus".parse::<ValuationPoint>().is_err());
    }

    #[test]
    fn instant_respects_dst() {
        let v: ValuationPoint = "16:00 Europe/Stockholm".parse().unwrap();
        // Winter: CET = UTC+1, summer: CEST = UTC+2.
        assert_eq!(v.instant_on(date(2026, 12, 11)), utc("2026-12-11T15:00:00Z"));
        assert_eq!(v.instant_on(date(2026, 6, 11)), utc("2026-06-11T14:00:00Z"));
    }

    #[test]
    fn instant_in_dst_gap_moves_forward() {
        // 2026-03-29 02:30 does not exist in Stockholm.
        let v: ValuationPoint = "02:30 Europe/Stockholm".parse().unwrap();
        assert_eq!(v.instant_on(date(2026, 3, 29)), utc("2026-03-29T01:00:00Z"));
    }

    #[test]
    fn last_and_next_valuation() {
        let v: ValuationPoint = "16:00 Europe/Stockholm".parse().unwrap();
        // Friday 2026-12-11 at 10:00 CET: last valuation Thursday, next Friday.
        let now = utc("2026-12-11T09:00:00Z");
        assert_eq!(v.last_valuation_at_or_before(now, weekday), Some(date(2026, 12, 10)));
        assert_eq!(v.next_valuation_after(now, weekday), Some(date(2026, 12, 11)));
        // Friday 17:00: last is Friday, next is Monday.
        let now = utc("2026-12-11T16:00:00Z");
        assert_eq!(v.last_valuation_at_or_before(now, weekday), Some(date(2026, 12, 11)));
        assert_eq!(v.next_valuation_after(now, weekday), Some(date(2026, 12, 14)));
        // Sunday: last is Friday.
        let now = utc("2026-12-13T12:00:00Z");
        assert_eq!(v.last_valuation_at_or_before(now, weekday), Some(date(2026, 12, 11)));
    }

    #[test]
    fn local_date_differs_from_utc_date() {
        // 03:00 UTC Monday is still Sunday evening in New York.
        let v = ValuationPoint::us_close();
        let now = utc("2026-12-14T03:00:00Z");
        assert_eq!(v.last_valuation_at_or_before(now, weekday), Some(date(2026, 12, 11)));
        assert_eq!(v.next_valuation_after(now, weekday), Some(date(2026, 12, 14)));
    }
}
