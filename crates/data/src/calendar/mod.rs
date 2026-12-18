//! Exchange calendars from `markets.toml`.
//!
//! The bundled file (`config/markets.toml`) covers every exchange in
//! [`crate::exchanges`] plus two pseudo-markets: `XCME` (CME Globex equity
//! index futures) and `FX` (24-hour weekday currency trading). A user file
//! can replace or add markets.
//!
//! Holidays are rules (see [`rules`]), so most markets work for any year.
//! Markets on lunar or Islamic calendars use explicit dates up to their
//! `holidays_through` year ([`TomlCalendar::holidays_known`]). A year past
//! that has no holidays, so they count as trading days: a test fails once
//! the bundled dates no longer reach the current year, as a reminder to add
//! the next year's.

pub mod rules;

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Datelike, Days, NaiveDate, NaiveTime, TimeZone, Utc, Weekday};
use chrono_tz::Tz;
use serde::Deserialize;

use crate::error::{DataError, Result};
use crate::exchanges::by_mic;
use crate::traits::MarketCalendar;
use crate::types::Session;
use rules::{Observed, Rule};

/// The bundled calendar file.
pub const BUNDLED: &str = include_str!("../../../../config/markets.toml");

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMarket {
    name: Option<String>,
    tz: Option<String>,
    sessions: Option<Vec<String>>,
    weekend: Option<Vec<String>>,
    holidays: Option<Vec<String>>,
    early_close: Option<HashMap<String, String>>,
    holidays_through: Option<i32>,
    holidays_complete: Option<bool>,
    same_as: Option<String>,
}

impl RawMarket {
    /// Fields set here win over `base`.
    fn over(self, base: &RawMarket) -> RawMarket {
        RawMarket {
            name: self.name.or_else(|| base.name.clone()),
            tz: self.tz.or_else(|| base.tz.clone()),
            sessions: self.sessions.or_else(|| base.sessions.clone()),
            weekend: self.weekend.or_else(|| base.weekend.clone()),
            holidays: self.holidays.or_else(|| base.holidays.clone()),
            early_close: self.early_close.or_else(|| base.early_close.clone()),
            holidays_through: self.holidays_through.or(base.holidays_through),
            holidays_complete: self.holidays_complete.or(base.holidays_complete),
            same_as: None,
        }
    }
}

/// One trading session in local time. `open >= close` means the session
/// opens on the previous calendar day (overnight futures and FX).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LocalSession {
    open: NaiveTime,
    close: NaiveTime,
}

/// A market's parsed calendar.
#[derive(Debug, Clone)]
pub struct Market {
    pub mic: String,
    pub name: Option<String>,
    pub tz: Tz,
    sessions: Vec<LocalSession>,
    weekend: Vec<Weekday>,
    holidays: Vec<Rule>,
    early_close: Vec<(Rule, NaiveTime)>,
    pub holidays_through: Option<i32>,
    pub holidays_complete: bool,
}

fn time(s: &str, ctx: &str) -> Result<NaiveTime> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M").map_err(|_| DataError::Config(format!("{ctx}: bad time `{s}`")))
}

impl Market {
    fn from_raw(mic: &str, raw: RawMarket) -> Result<Market> {
        let ctx = |what: &str| format!("markets.toml [{mic}] {what}");
        let tz_name = raw
            .tz
            .or_else(|| by_mic(mic).map(|e| e.tz.to_owned()))
            .ok_or_else(|| DataError::Config(ctx("needs `tz`")))?;
        let tz: Tz = tz_name
            .parse()
            .map_err(|_| DataError::Config(ctx(&format!("unknown time zone `{tz_name}`"))))?;
        let sessions = raw
            .sessions
            .ok_or_else(|| DataError::Config(ctx("needs `sessions`")))?
            .iter()
            .map(|s| {
                let (o, c) = s
                    .split_once('-')
                    .ok_or_else(|| DataError::Config(ctx(&format!("bad session `{s}`"))))?;
                Ok(LocalSession {
                    open: time(o, &ctx("sessions"))?,
                    close: time(c, &ctx("sessions"))?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let weekend = match raw.weekend {
            Some(w) => w
                .iter()
                .map(|d| rules::parse_weekday(d).ok_or_else(|| DataError::Config(ctx(&format!("bad weekday `{d}`")))))
                .collect::<Result<Vec<_>>>()?,
            None => vec![Weekday::Sat, Weekday::Sun],
        };
        let rule = |s: &str| s.parse::<Rule>().map_err(|e| DataError::Config(ctx(&e)));
        let holidays = raw
            .holidays
            .unwrap_or_default()
            .iter()
            .map(|s| rule(s))
            .collect::<Result<Vec<_>>>()?;
        let mut early_close = raw
            .early_close
            .unwrap_or_default()
            .iter()
            .map(|(r, t)| Ok((rule(r)?, time(t, &ctx("early_close"))?)))
            .collect::<Result<Vec<_>>>()?;
        early_close.sort_by_key(|a| a.0.to_string());
        Ok(Market {
            mic: mic.to_owned(),
            name: raw.name,
            tz,
            sessions,
            weekend,
            holidays,
            early_close,
            holidays_through: raw.holidays_through,
            holidays_complete: raw.holidays_complete.unwrap_or(true),
        })
    }

    fn is_weekend(&self, d: NaiveDate) -> bool {
        self.weekend.contains(&d.weekday())
    }

    /// Non-trading weekdays in `year`, after weekend observance.
    fn holiday_set(&self, year: i32) -> BTreeSet<NaiveDate> {
        // Raw dates of every rule (neighbouring years too, for shifts across
        // New Year); observed rules are then moved off weekends.
        let raw: Vec<(NaiveDate, Option<Observed>)> = (year - 1..=year + 1)
            .flat_map(|y| {
                self.holidays
                    .iter()
                    .filter_map(move |r| Some((r.date_in(y)?, r.observed)))
            })
            .collect();
        let mut set: BTreeSet<NaiveDate> = raw.iter().map(|(d, _)| *d).collect();
        for (d, mode) in &raw {
            let Some(mode) = mode else { continue };
            if !self.is_weekend(*d) {
                continue;
            }
            let shifted = match (mode, d.weekday()) {
                (Observed::Nearest, Weekday::Sat) => d.pred_opt(),
                (Observed::Nearest, _) => d.succ_opt(),
                (Observed::Sunday, Weekday::Sun) | (Observed::Next, _) => {
                    let mut n = d.succ_opt();
                    while let Some(x) = n {
                        if !self.is_weekend(x) && !set.contains(&x) {
                            break;
                        }
                        n = x.succ_opt();
                    }
                    n
                }
                (Observed::Sunday, _) => None,
            };
            if let Some(s) = shifted {
                set.insert(s);
            }
        }
        set.into_iter().filter(|d| d.year() == year).collect()
    }

    fn early_close_on(&self, d: NaiveDate) -> Option<NaiveTime> {
        self.early_close
            .iter()
            .filter(|(r, _)| r.date_in(d.year()) == Some(d))
            .map(|(_, t)| *t)
            .min()
    }

    fn local_instant(&self, date: NaiveDate, t: NaiveTime) -> Option<DateTime<Utc>> {
        // Exchanges don't open inside a DST gap; take the earliest valid mapping.
        self.tz
            .from_local_datetime(&date.and_time(t))
            .earliest()
            .map(|dt| dt.with_timezone(&Utc))
    }
}

/// Holidays per (MIC, year).
type HolidayCache = HashMap<(String, i32), Arc<BTreeSet<NaiveDate>>>;

/// Market calendars loaded from TOML, with per-year holiday caching.
#[derive(Debug)]
pub struct TomlCalendar {
    markets: HashMap<String, Market>,
    holiday_cache: Mutex<HolidayCache>,
}

fn parse_raw(text: &str) -> Result<HashMap<String, RawMarket>> {
    toml::from_str(text).map_err(|e| DataError::Config(format!("markets.toml: {e}")))
}

fn build(raw: HashMap<String, RawMarket>) -> Result<HashMap<String, Market>> {
    let mut out = HashMap::new();
    for (mic, m) in &raw {
        let resolved = match &m.same_as {
            Some(base) => {
                let b = raw
                    .get(base)
                    .ok_or_else(|| DataError::Config(format!("markets.toml [{mic}]: unknown same_as `{base}`")))?;
                if b.same_as.is_some() {
                    return Err(DataError::Config(format!(
                        "markets.toml [{mic}]: same_as chains are not allowed"
                    )));
                }
                m.clone().over(b)
            }
            None => m.clone(),
        };
        out.insert(mic.clone(), Market::from_raw(mic, resolved)?);
    }
    Ok(out)
}

impl TomlCalendar {
    pub fn from_toml(text: &str) -> Result<Self> {
        Ok(TomlCalendar {
            markets: build(parse_raw(text)?)?,
            holiday_cache: Mutex::default(),
        })
    }

    /// The bundled calendars.
    pub fn bundled() -> Self {
        Self::from_toml(BUNDLED).expect("bundled markets.toml is valid")
    }

    /// The bundled calendars with markets from a user file added or replaced.
    /// A user market may use `same_as` to refer to a bundled one.
    pub fn bundled_with(user: &str) -> Result<Self> {
        let mut raw = parse_raw(BUNDLED)?;
        raw.extend(parse_raw(user)?);
        Ok(TomlCalendar {
            markets: build(raw)?,
            holiday_cache: Mutex::default(),
        })
    }

    pub fn market(&self, mic: &str) -> Option<&Market> {
        self.markets.get(mic)
    }

    pub fn mics(&self) -> impl Iterator<Item = &str> {
        self.markets.keys().map(String::as_str)
    }

    fn holidays(&self, m: &Market, year: i32) -> Arc<BTreeSet<NaiveDate>> {
        let key = (m.mic.clone(), year);
        let mut cache = self.holiday_cache.lock().expect("holiday cache poisoned");
        cache
            .entry(key)
            .or_insert_with(|| Arc::new(m.holiday_set(year)))
            .clone()
    }

    pub fn is_holiday(&self, mic: &str, date: NaiveDate) -> Option<bool> {
        let m = self.market(mic)?;
        Some(self.holidays(m, date.year()).contains(&date))
    }

    pub fn is_trading_day(&self, mic: &str, date: NaiveDate) -> bool {
        self.market(mic)
            .is_some_and(|m| !m.is_weekend(date) && !self.holidays(m, date.year()).contains(&date))
    }

    /// Whether the holiday data for `mic` can be trusted for `year`.
    pub fn holidays_known(&self, mic: &str, year: i32) -> bool {
        self.market(mic)
            .is_some_and(|m| m.holidays_complete && m.holidays_through.is_none_or(|y| year <= y))
    }
}

impl MarketCalendar for TomlCalendar {
    fn sessions(&self, mic: &str, date: NaiveDate) -> Vec<Session> {
        let Some(m) = self.market(mic) else {
            return Vec::new();
        };
        if !self.is_trading_day(mic, date) {
            return Vec::new();
        }
        let early = m.early_close_on(date);
        m.sessions
            .iter()
            .filter_map(|s| {
                let open_date = if s.open >= s.close {
                    date.checked_sub_days(Days::new(1))?
                } else {
                    date
                };
                let close = early.map_or(s.close, |e| e.min(s.close));
                if open_date == date && s.open >= close {
                    return None; // session entirely after an early close
                }
                Some(Session {
                    open: m.local_instant(open_date, s.open)?,
                    close: m.local_instant(date, close)?,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
