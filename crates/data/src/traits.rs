//! The data-source traits. Each source is swappable without touching `core`.

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use fondkoll_core::{Currency, HoldingsSnapshot, NavPoint, SourceKind, Symbol};

use crate::error::Result;
use crate::types::{FundQuery, FxQuote, Interval, PriceHistory, Quote, Resolution, ResolveRequest, Session, TimeRange};

/// Provides a fund's holdings.
#[async_trait]
pub trait HoldingsSource: Send + Sync {
    /// Stable identifier used in config, e.g. `"fi_se"`.
    fn id(&self) -> &str;

    fn kind(&self) -> SourceKind;

    /// The latest holdings this source has for the fund, or `None` if the
    /// source does not cover it.
    async fn holdings(&self, fund: &FundQuery) -> Result<Option<HoldingsSnapshot>>;
}

/// Maps security identifiers to tradable listings.
#[async_trait]
pub trait SymbolResolver: Send + Sync {
    fn id(&self) -> &str;

    /// Resolve a batch. The result has one entry per request, in order;
    /// `None` means not found.
    async fn resolve(&self, requests: &[ResolveRequest]) -> Result<Vec<Option<Resolution>>>;
}

/// Security prices (stocks, ETFs, futures, indices).
#[async_trait]
pub trait QuoteSource: Send + Sync {
    fn id(&self) -> &str;

    /// Latest prices. Symbols the source does not know are left out.
    async fn latest(&self, symbols: &[Symbol]) -> Result<Vec<Quote>>;

    /// Price history at the requested resolution. The source may return a
    /// coarser interval when the fine one is not available for the range.
    async fn history(&self, symbol: &Symbol, range: TimeRange, interval: Interval) -> Result<PriceHistory>;
}

/// FX rates.
#[async_trait]
pub trait FxSource: Send + Sync {
    fn id(&self) -> &str;

    async fn latest(&self, pairs: &[(Currency, Currency)]) -> Result<Vec<FxQuote>>;

    async fn history(
        &self,
        base: Currency,
        quote: Currency,
        range: TimeRange,
        interval: Interval,
    ) -> Result<PriceHistory>;
}

/// Official fund NAVs.
#[async_trait]
pub trait NavSource: Send + Sync {
    fn id(&self) -> &str;

    /// NAVs on or after `since`, oldest first. Empty if the fund is not covered.
    async fn navs(&self, fund: &FundQuery, since: NaiveDate) -> Result<Vec<NavPoint>>;
}

/// Trading hours and holidays per exchange (identified by MIC).
pub trait MarketCalendar: Send + Sync {
    /// Regular sessions on a local exchange date (empty on holidays and
    /// weekends; two sessions for markets with a lunch break).
    fn sessions(&self, mic: &str, date: NaiveDate) -> Vec<Session>;

    fn is_open(&self, mic: &str, t: DateTime<Utc>) -> bool;

    /// The next session open strictly after `t`.
    fn next_open(&self, mic: &str, t: DateTime<Utc>) -> Option<DateTime<Utc>>;
}
