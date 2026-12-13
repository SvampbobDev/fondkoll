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
