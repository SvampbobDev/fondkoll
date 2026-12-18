//! Types shared by the data-source traits.

use std::collections::HashMap;
use std::time::Duration;

use chrono::{DateTime, Utc};
use fondkoll_core::{CountryCode, Currency, Isin, SecurityId, Symbol};
use serde::{Deserialize, Serialize};

/// What a source needs to find a fund.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FundQuery {
    pub isin: Option<Isin>,
    /// Display name or share-class name, used by sources that can match on it.
    pub name: Option<String>,
    /// Per-source keys from config, e.g. `fi_se = "SE0005993078"` when FI lists
    /// the fund under another share class's ISIN.
    pub source_keys: HashMap<String, String>,
    /// The share class's NAV currency, when configured. NAV sources that
    /// do not report a currency use it.
    pub nav_currency: Option<Currency>,
}

impl FundQuery {
    pub fn isin(isin: Isin) -> Self {
        FundQuery {
            isin: Some(isin),
            ..Default::default()
        }
    }

    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn key_for(&self, source_id: &str) -> Option<&str> {
        self.source_keys.get(source_id).map(String::as_str)
    }
}

/// A request to map a security identifier to tradable listings.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ResolveRequest {
    pub id: SecurityId,
    /// Hints from the holdings data that help pick the right listing.
    pub currency: Option<Currency>,
    pub country: Option<CountryCode>,
    pub name: Option<String>,
}

impl ResolveRequest {
    pub fn new(id: SecurityId) -> Self {
        ResolveRequest {
            id,
            currency: None,
            country: None,
            name: None,
        }
    }
}

/// How a listing relates to the security that was looked up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListingKind {
    /// The home/primary listing.
    Primary,
    /// Another exchange listing of the same share.
    Secondary,
    /// A depositary receipt (ADR/GDR) on the share.
    DepositaryReceipt,
}

/// One tradable listing in the quote provider's symbol namespace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Listing {
    pub symbol: Symbol,
    /// MIC of the exchange, when known.
    pub mic: Option<String>,
    pub currency: Option<Currency>,
    pub kind: ListingKind,
}

/// The result of resolving one identifier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Resolution {
    pub id: SecurityId,
    /// Best listing first.
    pub listings: Vec<Listing>,
    pub name: Option<String>,
    /// Provider security type, e.g. "Common Stock", "ETF", "MUTUALFUND".
    pub security_type: Option<String>,
    /// Resolver that produced this, e.g. `"yahoo_search"`, `"override"`.
    pub source: String,
}

impl Resolution {
    pub fn primary(&self) -> Option<&Listing> {
        self.listings.first()
    }
}

/// Bar resolution for price history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Interval {
    M1,
    M5,
    M15,
    H1,
    D1,
}

impl Interval {
    pub fn duration(self) -> Duration {
        Duration::from_secs(match self {
            Interval::M1 => 60,
            Interval::M5 => 300,
            Interval::M15 => 900,
            Interval::H1 => 3600,
            Interval::D1 => 86_400,
        })
    }

    /// Short name as used by Yahoo and in the database: `1m`, `5m`, `15m`, `1h`, `1d`.
    pub fn as_str(self) -> &'static str {
        match self {
            Interval::M1 => "1m",
            Interval::M5 => "5m",
            Interval::M15 => "15m",
            Interval::H1 => "1h",
            Interval::D1 => "1d",
        }
    }

    pub fn parse(s: &str) -> Option<Interval> {
        Interval::LADDER.into_iter().find(|i| i.as_str() == s)
    }

    /// Finest to coarsest, for backfill fallbacks.
    pub const LADDER: [Interval; 5] = [Interval::M1, Interval::M5, Interval::M15, Interval::H1, Interval::D1];
}

/// A closed time range `[start, end]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeRange {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

/// A price bar. Only the close is needed for return calculations.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bar {
    /// Start of the bar.
    pub ts: DateTime<Utc>,
    pub close: f64,
}

/// Price history for one symbol.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PriceHistory {
    pub symbol: Symbol,
    pub currency: Option<Currency>,
    pub interval: Interval,
    pub bars: Vec<Bar>,
}

impl PriceHistory {
    /// The date of `t` where the symbol trades, for a listing whose exchange
    /// is known from its suffix; `None` for indices, futures and FX.
    pub fn local_date(&self, t: DateTime<Utc>) -> Option<chrono::NaiveDate> {
        let tz: chrono_tz::Tz = crate::exchanges::by_yahoo_symbol(self.symbol.as_str())?
            .tz
            .parse()
            .ok()?;
        Some(t.with_timezone(&tz).date_naive())
    }

    /// The trading date of a daily bar stamped `ts`. A daily bar is stamped
    /// at the session's open, which in UTC can fall on the previous evening
    /// (NZX, Sydney, FX at London midnight), or for the current day at the
    /// latest trade. For a listing that is the date on its exchange. Without
    /// one, two hours later is within the trading date (FX at London
    /// midnight; the US close at 21:00 UTC).
    pub fn trading_date(&self, ts: DateTime<Utc>) -> chrono::NaiveDate {
        self.local_date(ts)
            .unwrap_or_else(|| (ts + chrono::TimeDelta::hours(2)).date_naive())
    }

    /// Daily closes by trading date ([`Self::trading_date`]).
    pub fn daily_closes(&self) -> Vec<(chrono::NaiveDate, f64)> {
        let mut out: Vec<(chrono::NaiveDate, f64)> =
            self.bars.iter().map(|b| (self.trading_date(b.ts), b.close)).collect();
        // A late bar replaces an earlier one with the same date.
        out.dedup_by(|later, earlier| {
            let same = later.0 == earlier.0;
            if same {
                earlier.1 = later.1;
            }
            same
        });
        out
    }
}

/// The latest price of a symbol.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Quote {
    pub symbol: Symbol,
    pub price: f64,
    pub currency: Option<Currency>,
    /// Time of the last trade/price update.
    pub time: DateTime<Utc>,
}

/// One quoted FX pair: one unit of `base` costs `rate` units of `quote`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FxQuote {
    pub base: Currency,
    pub quote: Currency,
    pub rate: f64,
    pub time: DateTime<Utc>,
}

/// A trading session in UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Session {
    pub open: DateTime<Utc>,
    pub close: DateTime<Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_closes_use_the_trading_date() {
        let t = |s: &str| s.parse::<DateTime<Utc>>().unwrap();
        let h = PriceHistory {
            symbol: Symbol::new("USDSEK=X"),
            currency: None,
            interval: Interval::D1,
            bars: vec![
                // London midnight in summer is 23:00 UTC the evening before.
                Bar {
                    ts: t("2026-06-01T23:00:00Z"),
                    close: 10.0,
                },
                // A US session opening at 13:30 UTC.
                Bar {
                    ts: t("2026-06-03T13:30:00Z"),
                    close: 11.0,
                },
                // The day's live bar, stamped at the latest trade.
                Bar {
                    ts: t("2026-06-03T20:59:00Z"),
                    close: 12.0,
                },
            ],
        };
        let d = |s: &str| s.parse::<chrono::NaiveDate>().unwrap();
        assert_eq!(h.daily_closes(), vec![(d("2026-06-02"), 10.0), (d("2026-06-03"), 12.0)]);
    }

    #[test]
    fn daily_closes_of_a_listing_use_its_exchange_date() {
        let t = |s: &str| s.parse::<DateTime<Utc>>().unwrap();
        // NZX opens at 10:00 NZDT, 21:00 UTC the evening before.
        let h = PriceHistory {
            symbol: Symbol::new("FPH.NZ"),
            currency: None,
            interval: Interval::D1,
            bars: vec![
                Bar {
                    ts: t("2026-12-16T21:00:00Z"),
                    close: 30.0,
                },
                Bar {
                    ts: t("2026-12-17T21:00:00Z"),
                    close: 31.0,
                },
            ],
        };
        let d = |s: &str| s.parse::<chrono::NaiveDate>().unwrap();
        assert_eq!(h.daily_closes(), vec![(d("2026-12-17"), 30.0), (d("2026-12-18"), 31.0)]);
        // At 22:00 UTC on the 17th it is already the 18th in Auckland.
        assert_eq!(h.local_date(t("2026-12-17T22:00:00Z")), Some(d("2026-12-18")));
    }
}
