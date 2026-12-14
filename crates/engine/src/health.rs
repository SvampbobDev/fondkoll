//! Source health: when each data source last answered and last failed.
//!
//! Every source the engine uses is wrapped in [`Watched`], which records the
//! outcome of each call in a shared [`HealthLog`]. "Not covered" and "not
//! found" are answers, so they count as successes; rate limits are flagged.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use fondkoll_core::{Currency, HoldingsSnapshot, NavPoint, SourceKind, Symbol};
use fondkoll_data::{
    DataError, FundQuery, FxQuote, FxSource, HoldingsSource, Interval, NavSource, PriceHistory, Quote, QuoteSource,
    Resolution, ResolveRequest, Result, SymbolResolver, TimeRange,
};

/// What a source is used for. One source can serve several roles (Yahoo
/// gives prices and FX); each gets its own row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SourceRole {
    Holdings,
    Navs,
    Symbols,
    Prices,
    Fx,
}

impl SourceRole {
    pub fn label(self) -> &'static str {
        match self {
            SourceRole::Holdings => "Holdings",
            SourceRole::Navs => "NAVs",
            SourceRole::Symbols => "Symbols",
            SourceRole::Prices => "Prices",
            SourceRole::Fx => "FX",
        }
    }
}

/// One source in one role.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceHealth {
    pub role: SourceRole,
    pub id: String,
    pub calls: u32,
    pub failures: u32,
    pub last_ok: Option<DateTime<Utc>>,
    /// When and why the latest failure happened (API keys redacted).
    pub last_failure: Option<(DateTime<Utc>, String)>,
    /// The latest failure was a rate limit.
    pub rate_limited: bool,
}

impl SourceHealth {
    /// The latest call succeeded (or there was none yet).
    pub fn is_healthy(&self) -> bool {
        match (&self.last_ok, &self.last_failure) {
            (_, None) => true,
            (Some(ok), Some((failed, _))) => ok > failed,
            (None, Some(_)) => false,
        }
    }
}

/// Outcomes per source, shared by the [`Watched`] wrappers and the engine.
#[derive(Debug, Default)]
pub struct HealthLog {
    sources: BTreeMap<(SourceRole, String), SourceHealth>,
}

impl HealthLog {
    pub fn record(
        &mut self,
        role: SourceRole,
        id: &str,
        at: DateTime<Utc>,
        outcome: std::result::Result<(), &DataError>,
    ) {
        let h = self
            .sources
            .entry((role, id.to_owned()))
            .or_insert_with(|| SourceHealth {
                role,
                id: id.to_owned(),
                calls: 0,
                failures: 0,
                last_ok: None,
                last_failure: None,
                rate_limited: false,
            });
        h.calls += 1;
        match outcome {
            Ok(()) | Err(DataError::NotFound(_)) => h.last_ok = Some(at),
            Err(e) => {
                h.failures += 1;
                h.last_failure = Some((at, e.to_string()));
                h.rate_limited = matches!(e, DataError::RateLimited(_));
            }
        }
    }

    /// Every source seen so far, by role and id.
    pub fn list(&self) -> Vec<SourceHealth> {
        self.sources.values().cloned().collect()
    }
}

pub type SharedHealth = Arc<Mutex<HealthLog>>;

/// A source that reports the outcome of each call to a [`HealthLog`].
pub struct Watched<S: ?Sized> {
    inner: Arc<S>,
    role: SourceRole,
    log: SharedHealth,
}

impl<S: ?Sized> std::fmt::Debug for Watched<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watched")
            .field("role", &self.role)
            .finish_non_exhaustive()
    }
}

impl<S: ?Sized> Watched<S> {
    pub fn new(inner: Arc<S>, role: SourceRole, log: SharedHealth) -> Arc<Self> {
        Arc::new(Watched { inner, role, log })
    }

    fn note<T>(&self, id: &str, r: Result<T>) -> Result<T> {
        if let Ok(mut log) = self.log.lock() {
            log.record(self.role, id, Utc::now(), r.as_ref().map(|_| ()));
        }
        r
    }
}

#[async_trait]
impl HoldingsSource for Watched<dyn HoldingsSource> {
    fn id(&self) -> &str {
        self.inner.id()
    }

    fn kind(&self) -> SourceKind {
        self.inner.kind()
    }

    async fn holdings(&self, fund: &FundQuery) -> Result<Option<HoldingsSnapshot>> {
        let r = self.inner.holdings(fund).await;
        self.note(self.inner.id(), r)
    }
}

#[async_trait]
impl NavSource for Watched<dyn NavSource> {
    fn id(&self) -> &str {
        self.inner.id()
    }

    async fn navs(&self, fund: &FundQuery, since: NaiveDate) -> Result<Vec<NavPoint>> {
        let r = self.inner.navs(fund, since).await;
        self.note(self.inner.id(), r)
    }
}

#[async_trait]
impl SymbolResolver for Watched<dyn SymbolResolver> {
    fn id(&self) -> &str {
        self.inner.id()
    }

    async fn resolve(&self, requests: &[ResolveRequest]) -> Result<Vec<Option<Resolution>>> {
        let r = self.inner.resolve(requests).await;
        self.note(self.inner.id(), r)
    }
}

#[async_trait]
impl QuoteSource for Watched<dyn QuoteSource> {
    fn id(&self) -> &str {
        self.inner.id()
    }

    async fn latest(&self, symbols: &[Symbol]) -> Result<Vec<Quote>> {
        let r = self.inner.latest(symbols).await;
        self.note(self.inner.id(), r)
    }

    async fn history(&self, symbol: &Symbol, range: TimeRange, interval: Interval) -> Result<PriceHistory> {
        let r = self.inner.history(symbol, range, interval).await;
        self.note(self.inner.id(), r)
    }

    async fn recent(&self, symbols: &[Symbol], days: u32, interval: Interval) -> Result<Vec<PriceHistory>> {
        let r = self.inner.recent(symbols, days, interval).await;
        self.note(self.inner.id(), r)
    }
}

#[async_trait]
impl FxSource for Watched<dyn FxSource> {
    fn id(&self) -> &str {
        self.inner.id()
    }

    async fn latest(&self, pairs: &[(Currency, Currency)]) -> Result<Vec<FxQuote>> {
        let r = self.inner.latest(pairs).await;
        self.note(self.inner.id(), r)
    }

    async fn history(
        &self,
        base: Currency,
        quote: Currency,
        range: TimeRange,
        interval: Interval,
    ) -> Result<PriceHistory> {
        let r = self.inner.history(base, quote, range, interval).await;
        self.note(self.inner.id(), r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    #[test]
    fn tracks_the_latest_outcome() {
        let mut log = HealthLog::default();
        log.record(SourceRole::Navs, "avanza", t("2026-12-14T10:00:00Z"), Ok(()));
        let limited = DataError::RateLimited("https://api.openfigi.com/v3/mapping".into());
        log.record(
            SourceRole::Symbols,
            "openfigi",
            t("2026-12-14T10:01:00Z"),
            Err(&limited),
        );
        let missing = DataError::NotFound("XYZ".into());
        log.record(SourceRole::Prices, "yahoo", t("2026-12-14T10:02:00Z"), Err(&missing));

        let list = log.list();
        assert_eq!(list.len(), 3);
        let figi = list.iter().find(|h| h.id == "openfigi").unwrap();
        assert!(!figi.is_healthy() && figi.rate_limited && figi.failures == 1);
        // Not found is an answer.
        assert!(list.iter().find(|h| h.id == "yahoo").unwrap().is_healthy());

        log.record(SourceRole::Symbols, "openfigi", t("2026-12-14T10:05:00Z"), Ok(()));
        let figi = log.list().into_iter().find(|h| h.id == "openfigi").unwrap();
        assert!(figi.is_healthy());
        assert_eq!((figi.calls, figi.failures), (2, 1));
    }
}
