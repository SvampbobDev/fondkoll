//! Per-fund state: holdings, their resolved listings and the last estimate.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::{DateTime, Datelike, NaiveDate, TimeDelta, Utc, Weekday};
use fondkoll_core::{
    AssetClass, Candidate, CountryCode, Currency, FundSpec, HoldingsSnapshot, Isin, LinearModel, SecurityId, Symbol,
    ValuationFit, ValuationPoint,
};
use fondkoll_data::exchanges::{EXCHANGES, by_yahoo_symbol};
use fondkoll_data::resolve::{CompositeResolver, ResolutionCache};
use fondkoll_data::{
    Config, CountryProxies, FinalEstimate, FundConfig, Listing, ResolveRequest, SymbolResolver, TomlCalendar,
};

use crate::accuracy::Tuning;
use crate::view::{EstimateView, NavInfo, ValuationWindow};

/// Lookup tables shared by all funds.
#[derive(Debug, Default)]
pub struct Tables {
    /// Share ISIN → alternative listing (ADR/GDR).
    pub alt_listings: HashMap<Isin, Symbol>,
    pub proxies: CountryProxies,
}

/// A regression of the fund's daily NAV returns on proxy returns.
#[derive(Debug, Clone)]
pub struct ProxyModel {
    pub symbols: Vec<Symbol>,
    pub model: LinearModel,
    /// Date of the last NAV used in the fit.
    pub last_nav: NaiveDate,
}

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
    /// Alternative listing per holding, used while the primary market is
    /// closed (same order as `snapshot.holdings`).
    pub alts: Vec<Option<Symbol>>,
    /// Country proxies for the countries this fund invests in.
    pub proxy_symbols: Vec<Symbol>,
    /// Holdings still to resolve, largest weight first.
    pub pending: Vec<usize>,
    pub holdings_checked: Option<DateTime<Utc>>,
    pub nav_checked: Option<DateTime<Utc>>,
    pub last_nav: Option<NavInfo>,
    pub model: Option<ProxyModel>,
    pub model_checked: Option<DateTime<Utc>>,
    /// Valuation instant whose gap in the intraday series has been filled.
    pub backfilled_for: Option<DateTime<Utc>>,
    /// Learned from past estimates against published NAVs.
    pub tuning: Tuning,
    /// Final estimates, oldest first, with published returns where known.
    pub finals: Vec<FinalEstimate>,
    /// Valuation window of each entry in `finals`.
    pub windows: Vec<ValuationWindow>,
    /// Latest valuation day whose final estimate has been recorded or replayed.
    pub finals_checked: Option<NaiveDate>,
    /// Long NAV history has been fetched (or found already stored).
    pub history_checked: bool,
    pub estimate: Option<EstimateView>,
    pub problem: Option<String>,
    /// Candidate valuation points tested against the published NAVs.
    pub fit: Option<ValuationFit>,
    /// `fit` has been read from the store.
    pub fit_loaded: bool,
    /// Day valuation points were last tested (or tried to be).
    pub fit_tried: Option<NaiveDate>,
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
            alts: Vec::new(),
            proxy_symbols: Vec::new(),
            pending: Vec::new(),
            holdings_checked: None,
            nav_checked: None,
            last_nav: None,
            model: None,
            model_checked: None,
            backfilled_for: None,
            tuning: Tuning::default(),
            finals: Vec::new(),
            windows: Vec::new(),
            finals_checked: None,
            history_checked: false,
            estimate: None,
            problem: None,
            fit: None,
            fit_loaded: false,
            fit_tried: None,
        }
    }

    /// Symbols a whole-fund regression is fitted on: the configured proxies,
    /// else the first world proxy.
    pub fn regression_symbols(&self, tables: &Tables) -> Vec<Symbol> {
        if !self.cfg.proxies.is_empty() {
            return self.cfg.proxies.clone();
        }
        tables.proxies.for_country(None).iter().take(1).cloned().collect()
    }

    /// The valuation point and FX fixing in use.
    pub fn setting(&self) -> Candidate {
        Candidate {
            valuation: self.spec.valuation,
            fx_fixing: self.cfg.fx_fixing,
        }
    }

    /// Whether the fund values on a local date.
    pub fn is_valuation_day(&self, cal: &TomlCalendar, d: NaiveDate) -> bool {
        match &self.calendar_mic {
            Some(mic) if cal.market(mic).is_some() => cal.is_trading_day(mic, d),
            _ => !matches!(d.weekday(), Weekday::Sat | Weekday::Sun),
        }
    }

    /// The valuation day before `d`.
    pub fn previous_valuation_day(&self, cal: &TomlCalendar, d: NaiveDate) -> Option<NaiveDate> {
        let v = &self.spec.valuation;
        v.last_valuation_at_or_before(v.instant_on(d) - TimeDelta::seconds(1), |x| {
            self.is_valuation_day(cal, x)
        })
    }

    /// Valuation days from `since` whose instant is at or before `until`,
    /// oldest first, with their instants.
    pub fn valuations_between(
        &self,
        cal: &TomlCalendar,
        since: NaiveDate,
        until: DateTime<Utc>,
    ) -> Vec<(NaiveDate, DateTime<Utc>)> {
        let v = &self.spec.valuation;
        since
            .iter_days()
            .take_while(|d| *d <= until.date_naive() + TimeDelta::days(1))
            .filter(|d| self.is_valuation_day(cal, *d))
            .map(|d| (d, v.instant_on(d)))
            .filter(|(_, at)| *at <= until)
            .collect()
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
    pub fn set_snapshot(&mut self, snap: HoldingsSnapshot, tables: &Tables) {
        self.alts = snap
            .holdings
            .iter()
            .map(|h| match &h.id {
                Some(SecurityId::Isin(i)) => tables.alt_listings.get(i).cloned(),
                _ => None,
            })
            .collect();
        let mut countries: Vec<Option<CountryCode>> = snap
            .holdings
            .iter()
            .filter(|h| h.asset_class != AssetClass::Cash)
            .map(|h| h.country)
            .chain(snap.country_weights.iter().map(|(c, _)| Some(*c)))
            .chain([None])
            .collect();
        countries.sort();
        countries.dedup();
        let mut seen = HashSet::new();
        self.proxy_symbols = countries
            .into_iter()
            .flat_map(|c| tables.proxies.for_country(c).iter().cloned())
            .filter(|s| seen.insert(s.clone()))
            .collect();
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

    /// Every symbol the estimate may use, with its exchange when known:
    /// resolved listings, alternative listings, country proxies and the
    /// regression proxies.
    pub fn symbols(&self, tables: &Tables) -> HashMap<Symbol, Option<String>> {
        let mut out: HashMap<Symbol, Option<String>> = HashMap::new();
        let extra = self.alts.iter().flatten().chain(&self.proxy_symbols).cloned();
        let model = self.model.iter().flat_map(|m| m.symbols.iter().cloned());
        for s in extra.chain(model).chain(self.regression_symbols(tables)) {
            let mic = by_yahoo_symbol(s.as_str()).map(|e| e.mic.to_owned());
            out.insert(s, mic);
        }
        for l in self.listings.iter().flatten() {
            out.insert(l.symbol.clone(), l.mic.clone());
        }
        out
    }

    /// Fund-class holdings with an ISIN: candidates for look-through.
    pub fn fund_holdings(snap: &HoldingsSnapshot) -> Vec<Isin> {
        snap.holdings
            .iter()
            .filter(|h| h.asset_class == AssetClass::Fund)
            .filter_map(|h| match &h.id {
                Some(SecurityId::Isin(i)) => Some(*i),
                _ => None,
            })
            .collect()
    }

    pub fn nav_currency(&self) -> Currency {
        self.spec.nav_currency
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

    #[test]
    fn past_valuation_days_skip_holidays() {
        let f = state();
        let cal = TomlCalendar::bundled();
        let d = |s: &str| s.parse::<NaiveDate>().unwrap();
        // Stockholm is closed 24–25 Dec 2026; 23 Dec is the day before 28 Dec.
        assert_eq!(f.previous_valuation_day(&cal, d("2026-12-28")), Some(d("2026-12-23")));
        assert_eq!(f.previous_valuation_day(&cal, d("2026-12-22")), Some(d("2026-12-21")));
        // Up to 28 Dec 15:30 UTC: 28 Dec's 16:00 CET (15:00 UTC) instant is included.
        let until: DateTime<Utc> = "2026-12-28T15:30:00Z".parse().unwrap();
        let days: Vec<NaiveDate> = f
            .valuations_between(&cal, d("2026-12-21"), until)
            .into_iter()
            .map(|(d, _)| d)
            .collect();
        assert_eq!(
            days,
            [d("2026-12-21"), d("2026-12-22"), d("2026-12-23"), d("2026-12-28")]
        );
        // Before the instant the day is not included yet.
        let early: DateTime<Utc> = "2026-12-28T14:00:00Z".parse().unwrap();
        assert_eq!(f.valuations_between(&cal, d("2026-12-21"), early).len(), 3);
    }

    #[tokio::test]
    async fn resolves_largest_first_and_skips_cash() {
        let mut f = state();
        let isin: Isin = "SE0003299999".parse().unwrap();
        let tables = Tables {
            alt_listings: [("US0378331005".parse().unwrap(), Symbol::new("AAPL.MX"))].into(),
            proxies: config().country_proxies(),
        };
        f.set_snapshot(
            HoldingsSnapshot {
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
                country_weights: Vec::new(),
                refresh: Default::default(),
            },
            &tables,
        );
        assert_eq!(f.pending, vec![1, 0]);
        assert_eq!(f.alts[1], Some(Symbol::new("AAPL.MX")));
        // Holdings without a country use the world proxies.
        assert_eq!(f.proxy_symbols, tables.proxies.for_country(None));
        assert!(f.symbols(&tables).contains_key(&Symbol::new("AAPL.MX")));
        // No resolvers configured: everything comes back unresolved.
        assert_eq!(f.resolve_next(1).await.unwrap(), 1);
        assert_eq!(f.pending, vec![0]);
        assert_eq!(f.resolved_weight(), 0.0);
    }
}
