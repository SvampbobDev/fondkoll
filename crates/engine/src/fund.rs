//! Per-fund state: holdings, their resolved listings and the last estimate.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::{DateTime, Datelike, NaiveDate, Utc, Weekday};
use fondkoll_core::{AssetClass, FundSpec, HoldingsSnapshot, ValuationPoint};
use fondkoll_data::exchanges::EXCHANGES;
use fondkoll_data::resolve::{CompositeResolver, ResolutionCache};
use fondkoll_data::{Config, FundConfig, Listing, ResolveRequest, SymbolResolver, TomlCalendar};

use crate::view::EstimateView;

/// Resolve this many holdings per step, so the first estimate appears
/// before a large fund is fully mapped.
pub const RESOLVE_CHUNK: usize = 40;

pub struct FundState {
    pub cfg: FundConfig,
    pub spec: FundSpec,
    /// Exchange whose trading days are the fund's valuation days.
    pub calendar_mic: Option<String>,
    pub resolver: CompositeResolver,
    pub snapshot: Option<HoldingsSnapshot>,
    /// Primary listing per holding (same order as `snapshot.holdings`).
    pub listings: Vec<Option<Listing>>,
    /// Holdings still to resolve, largest weight first.
    pub pending: Vec<usize>,
    pub holdings_checked: Option<DateTime<Utc>>,
    pub estimate: Option<EstimateView>,
    pub problem: Option<String>,
}

impl std::fmt::Debug for FundState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FundState")
            .field("isin", &self.spec.isin)
            .field("holdings", &self.snapshot.as_ref().map(|s| s.holdings.len()))
            .field("pending", &self.pending.len())
            .finish()
    }
}

/// The exchange in the valuation point's time zone (XSTO for Stockholm).
fn default_calendar(v: &ValuationPoint) -> Option<String> {
    let tz = match v {
        ValuationPoint::Snapshot { tz, .. } | ValuationPoint::MarketCloses { tz, .. } => tz.name(),
    };
    EXCHANGES.iter().find(|e| e.tz == tz).map(|e| e.mic.to_owned())
}

/// Holdings worth looking up on a quote provider.
fn resolvable(class: AssetClass) -> bool {
    matches!(class, AssetClass::Equity | AssetClass::Fund | AssetClass::Other)
}

impl FundState {
    pub fn new(
        cfg: &Config,
        fund: &FundConfig,
        cache: Arc<dyn ResolutionCache>,
        resolvers: Vec<Arc<dyn SymbolResolver>>,
    ) -> Self {
        let spec = fund.spec(cfg.base_currency);
        let calendar_mic = fund.calendar.clone().or_else(|| default_calendar(&spec.valuation));
        FundState {
            cfg: fund.clone(),
            calendar_mic,
            resolver: CompositeResolver::new(cache, resolvers).with_overrides(cfg.overrides(Some(fund))),
            spec,
            snapshot: None,
            listings: Vec::new(),
            pending: Vec::new(),
            holdings_checked: None,
            estimate: None,
            problem: None,
        }
    }

    /// Whether the fund values on a local date.
    pub fn is_valuation_day(&self, cal: &TomlCalendar, d: NaiveDate) -> bool {
        match &self.calendar_mic {
            Some(mic) if cal.market(mic).is_some() => cal.is_trading_day(mic, d),
            _ => !matches!(d.weekday(), Weekday::Sat | Weekday::Sun),
        }
    }

    /// The last valuation instant at or before `now` (the reference) and the
    /// next one after it.
    pub fn valuation_window(
        &self,
        cal: &TomlCalendar,
        now: DateTime<Utc>,
    ) -> (Option<DateTime<Utc>>, Option<DateTime<Utc>>) {
        let v = &self.spec.valuation;
        let day = |d| self.is_valuation_day(cal, d);
        let last = v.last_valuation_at_or_before(now, day).map(|d| v.instant_on(d));
        let next = v.next_valuation_after(now, day).map(|d| v.instant_on(d));
        (last, next)
    }

    /// Replace the holdings; listings are looked up again.
    pub fn set_snapshot(&mut self, snap: HoldingsSnapshot) {
        let mut pending: Vec<usize> = snap
            .holdings
            .iter()
            .enumerate()
            .filter(|(_, h)| h.id.is_some() && resolvable(h.asset_class))
            .map(|(i, _)| i)
            .collect();
        pending.sort_by(|&a, &b| snap.holdings[b].weight.abs().total_cmp(&snap.holdings[a].weight.abs()));
        self.listings = vec![None; snap.holdings.len()];
        self.pending = pending;
        self.snapshot = Some(snap);
        self.estimate = None;
    }

    /// Resolve the next chunk of holdings. Returns how many were attempted.
    pub async fn resolve_next(&mut self, chunk: usize) -> fondkoll_data::Result<usize> {
        let Some(snap) = &self.snapshot else {
            return Ok(0);
        };
        let take: Vec<usize> = self.pending.iter().take(chunk).copied().collect();
        if take.is_empty() {
            return Ok(0);
        }
        let requests: Vec<ResolveRequest> = take
            .iter()
            .filter_map(|&i| {
                let h = &snap.holdings[i];
                Some(ResolveRequest {
                    id: h.id.clone()?,
                    currency: h.currency,
                    country: h.country,
                    name: Some(h.name.clone()),
                })
            })
            .collect();
        let results = self.resolver.resolve(&requests).await?;
        for (&i, r) in take.iter().zip(results) {
            self.listings[i] = r.and_then(|r| r.primary().cloned());
        }
        self.pending.drain(..take.len());
        Ok(take.len())
    }

    /// Weight of holdings with a listing.
    pub fn resolved_weight(&self) -> f64 {
        let Some(snap) = &self.snapshot else { return 0.0 };
        snap.holdings
            .iter()
            .zip(&self.listings)
            .filter(|(_, l)| l.is_some())
            .map(|(h, _)| h.weight)
            .sum()
    }

    /// Resolved listings with their exchange, deduplicated by symbol.
    pub fn symbols(&self) -> HashMap<fondkoll_core::Symbol, Option<String>> {
        self.listings
            .iter()
            .flatten()
            .map(|l| (l.symbol.clone(), l.mic.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fondkoll_core::{Currency, Holding, Isin, SecurityId, SourceKind};
    use fondkoll_data::resolve::MemoryCache;

    fn config() -> Config {
        Config::from_toml(
            r#"
            [[fund]]
            isin = "SE0003299999"
            name = "AP7 Aktiefond"
            "#,
        )
        .unwrap()
    }

    fn state() -> FundState {
        let cfg = config();
        FundState::new(&cfg, &cfg.funds[0], Arc::new(MemoryCache::default()), Vec::new())
    }

    fn holding(id: Option<&str>, w: f64, class: AssetClass) -> Holding {
        Holding {
            id: id.map(|s| SecurityId::detect(s).unwrap()),
            name: id.unwrap_or("cash").into(),
            weight: w,
            currency: Some(Currency::SEK),
            country: None,
            asset_class: class,
        }
    }

    #[test]
    fn calendar_and_valuation_window() {
        let f = state();
        assert_eq!(f.calendar_mic.as_deref(), Some("XSTO"));
        let cal = TomlCalendar::bundled();
        // Saturday 26 Dec 2026: last valuation Wed 23 Dec 16:00, next Mon 28 Dec.
        let now: DateTime<Utc> = "2026-12-26T12:00:00Z".parse().unwrap();
        let (last, next) = f.valuation_window(&cal, now);
        assert_eq!(last, Some("2026-12-23T15:00:00Z".parse().unwrap()));
        assert_eq!(next, Some("2026-12-28T15:00:00Z".parse().unwrap()));
    }

    #[tokio::test]
    async fn resolves_largest_first_and_skips_cash() {
        let mut f = state();
        let isin: Isin = "SE0003299999".parse().unwrap();
        f.set_snapshot(HoldingsSnapshot {
            fund: isin,
            as_of: "2026-09-30".parse().unwrap(),
            source: SourceKind::Regulatory,
            source_id: "fi_se".into(),
            holdings: vec![
                holding(Some("SE0000115446"), 0.1, AssetClass::Equity),
                holding(Some("US0378331005"), 0.3, AssetClass::Equity),
                holding(None, 0.05, AssetClass::Cash),
                holding(Some("SE0000242455"), 0.2, AssetClass::Bond),
            ],
        });
        assert_eq!(f.pending, vec![1, 0]);
        // No resolvers configured: everything comes back unresolved.
        assert_eq!(f.resolve_next(1).await.unwrap(), 1);
        assert_eq!(f.pending, vec![0]);
        assert_eq!(f.resolved_weight(), 0.0);
    }
}
