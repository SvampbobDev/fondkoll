//! The update loop.
//!
//! Each step:
//! 1. makes sure every fund has holdings (store first, then the source chain,
//!    re-checked daily), looking through holdings that are funds themselves,
//! 2. resolves the next chunk of holdings to symbols (largest weight first),
//! 3. fetches official NAVs and fits the whole-fund proxy regression,
//! 4. fetches reference prices for the fund's last valuation point,
//! 5. polls latest prices for listings whose market is open (or has closed
//!    since the last poll) and FX,
//! 6. once per valuation period, fills the gap in the intraday series since
//!    the last stored point from historical bars (flagged as backfilled),
//! 7. records the final estimate of each past valuation day (the last
//!    intraday point at the valuation instant, or replayed from 15-minute
//!    bars when Fondkoll was not running), matches it with the published NAV
//!    return and re-tunes the fund from that history,
//! 8. computes estimates, stores an intraday point and publishes a snapshot.
//!
//! Between steps it sleeps `refresh_seconds` while a relevant market is open,
//! otherwise until the next market open or valuation point (at most 15 min).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use chrono::{DateTime, NaiveDate, TimeDelta, Timelike, Utc};
use fondkoll_core::{
    Currency, FundSpec, FxSnapshot, HoldingsSnapshot, Isin, LinearModel, NavPoint, RegressionOptions, SecurityId,
    SignalStatus, Symbol,
};
use fondkoll_data::exchanges::by_yahoo_symbol;
use fondkoll_data::holdings::{
    AvanzaHoldingsSource, FiSwedenConfig, FiSwedenSource, ISharesSource, ManualHoldingsSource, SecNportSource,
};
use fondkoll_data::http::{BROWSER_USER_AGENT, client};
use fondkoll_data::nav::{AvanzaNavSource, EodhdNavSource, ManualNavSource, YahooNavSource};
use fondkoll_data::resolve::{OpenFigiResolver, ResolutionCache, YahooSearchResolver};
use fondkoll_data::yahoo::fx_symbol;
use fondkoll_data::{
    AttemptOutcome, Config, FinalEstimate, FundQuery, FxSource, HoldingsChain, Interval, MarketCalendar, NavChain,
    PriceHistory, QuoteSource, Store, SymbolResolver, TimeRange, TomlCalendar, YahooSource,
};
use fondkoll_data::{Quote, avanza::AvanzaClient};

use crate::accuracy::{self, Tuning};
use crate::fund::{FundState, ProxyModel, RESOLVE_CHUNK, Tables};
use crate::model::{self, MIN_MODEL_R2, ModelContext};
use crate::pricing::{self, HistoricalPrices, LivePrices, PriceView as _, ReferenceData};
use crate::view::{
    AccuracyView, EngineStatus, EstimateView, FundView, HoldingsInfo, ModelInfo, NavInfo, Snapshot, ValuationWindow,
};

/// How often holdings sources are asked for a newer snapshot.
const HOLDINGS_RECHECK: TimeDelta = TimeDelta::hours(24);
/// Retry delay after a failed holdings fetch.
const HOLDINGS_RETRY: TimeDelta = TimeDelta::hours(1);
/// How deep funds held by funds are looked through.
const LOOK_THROUGH_DEPTH: usize = 3;
/// NAVs are fetched this often once the latest one is in…
const NAV_RECHECK: TimeDelta = TimeDelta::hours(24);
/// …and this often while waiting for it.
const NAV_RETRY: TimeDelta = TimeDelta::hours(1);
/// NAV history kept for the proxy regression.
const NAV_HISTORY_DAYS: i64 = 400;
/// Daily NAV returns needed to fit a proxy regression.
const MIN_MODEL_OBS: usize = 30;
/// Returns beyond this are left out of the regression (splits, data errors).
const MAX_DAILY_RETURN: f64 = 0.25;
/// A closed market is polled once more this long after its close, to catch
/// closing auctions.
const AFTER_CLOSE_GRACE: TimeDelta = TimeDelta::minutes(20);
/// Saved reference prices are kept this long.
const REFERENCE_RETENTION: TimeDelta = TimeDelta::days(14);
/// Longest sleep while nothing is open.
const MAX_IDLE: TimeDelta = TimeDelta::minutes(15);
const MAX_ERRORS: usize = 8;

/// Holdings source ids the engine handles itself rather than the chain.
const ENGINE_HOLDINGS: &[&str] = &["proxy"];
/// Past valuation days given a final estimate (replayed if not recorded).
const REPLAY_DAYS: i64 = 28;
/// A stored intraday point this close before the valuation instant is that
/// day's final estimate.
const FINAL_TOLERANCE: TimeDelta = TimeDelta::minutes(15);
/// Accuracy history used for tuning and shown in the UI.
const ACCURACY_DAYS: i64 = 180;
/// NAV history fetched once per fund for the history view.
const HISTORY_YEARS: i64 = 10;
/// A replayed day with fewer stored intraday points gets its curve replayed.
const MIN_CURVE_POINTS: usize = 4;

/// Concrete data sources built from the config.
pub struct Sources {
    pub store: Arc<Store>,
    pub holdings: HoldingsChain,
    pub navs: NavChain,
    pub resolvers: Vec<Arc<dyn SymbolResolver>>,
    pub quotes: Arc<dyn QuoteSource>,
    pub fx: Arc<dyn FxSource>,
    pub calendar: Arc<TomlCalendar>,
}

impl std::fmt::Debug for Sources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sources")
            .field("holdings", &self.holdings.source_ids())
            .field("navs", &self.navs.source_ids())
            .finish_non_exhaustive()
    }
}

impl Sources {
    pub fn from_config(cfg: &Config) -> fondkoll_data::Result<Self> {
        let http = client(BROWSER_USER_AGENT)?;
        let data_dir = cfg.data_dir();
        let store = Arc::new(Store::open(cfg.database_path())?);
        let calendar = match cfg.markets_file() {
            Some(p) => {
                let text = std::fs::read_to_string(&p)?;
                TomlCalendar::bundled_with(&text)?
            }
            None => TomlCalendar::bundled(),
        };
        let creds = cfg.credentials();
        let yahoo = Arc::new(YahooSource::new(http.clone()));
        let avanza = Arc::new(AvanzaClient::new(http.clone()));
        let mut navs = NavChain::new()
            .with(Arc::new(AvanzaNavSource::new(avanza.clone())))
            .with(Arc::new(YahooNavSource::new(yahoo.clone())))
            .with(Arc::new(ManualNavSource::new(cfg.navs_dir())));
        if let Some(key) = creds.eodhd_key {
            navs = navs.with(Arc::new(EodhdNavSource::new(http.clone(), key)));
        }
        Ok(Sources {
            holdings: HoldingsChain::new()
                .with(Arc::new(FiSwedenSource::new(
                    http.clone(),
                    FiSwedenConfig::new(data_dir.join("cache")),
                )))
                .with(Arc::new(SecNportSource::new(
                    http.clone(),
                    creds.sec_user_agent.map(|s| s.expose().to_owned()),
                    data_dir.join("cache"),
                )))
                .with(Arc::new(ISharesSource::new(http.clone())))
                .with(Arc::new(ManualHoldingsSource::new(cfg.holdings_dir())))
                .with(Arc::new(AvanzaHoldingsSource::new(avanza))),
            navs,
            resolvers: vec![
                Arc::new(YahooSearchResolver::new(http.clone())),
                Arc::new(OpenFigiResolver::new(
                    http,
                    creds.openfigi_key.map(|k| k.expose().to_owned()),
                )),
            ],
            quotes: yahoo.clone(),
            fx: yahoo,
            calendar: Arc::new(calendar),
            store,
        })
    }
}

/// A valuation day to replay.
#[derive(Debug, Clone, Copy)]
struct ReplayDay {
    day: NaiveDate,
    /// The previous valuation instant.
    prev: DateTime<Utc>,
    /// The day's own valuation instant.
    at: DateTime<Utc>,
    /// No final estimate is stored yet (otherwise only the curve is missing).
    needs_final: bool,
}

/// Listings (with exchange) and currencies needed at one reference instant.
type Needs = (HashMap<Symbol, Option<String>>, HashSet<Currency>);

/// Result of one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepOutcome {
    /// More work is queued (symbol lookups); run the next step right away.
    pub more_work: bool,
}

pub struct Engine {
    cfg: Config,
    sources: Sources,
    tables: Tables,
    funds: Vec<FundState>,
    /// Latest quote per symbol and when it was fetched.
    quotes: HashMap<Symbol, (Quote, DateTime<Utc>)>,
    fx_now: FxSnapshot,
    references: HashMap<DateTime<Utc>, ReferenceData>,
    /// Fund ISINs no holdings source covered, and when that was found.
    no_underlying: HashMap<Isin, DateTime<Utc>>,
    status: EngineStatus,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("funds", &self.funds)
            .finish_non_exhaustive()
    }
}

impl Engine {
    pub fn new(cfg: Config, sources: Sources) -> Self {
        let cache: Arc<dyn ResolutionCache> = sources.store.clone();
        let funds = cfg
            .funds
            .iter()
            .map(|f| FundState::new(&cfg, f, cache.clone(), sources.resolvers.clone()))
            .collect();
        let tables = Tables {
            alt_listings: cfg.alt_listings(),
            proxies: cfg.country_proxies(),
        };
        Engine {
            cfg,
            sources,
            tables,
            funds,
            quotes: HashMap::new(),
            fx_now: FxSnapshot::new(Currency::USD),
            references: HashMap::new(),
            no_underlying: HashMap::new(),
            status: EngineStatus::default(),
        }
    }

    pub fn status_mut(&mut self) -> &mut EngineStatus {
        &mut self.status
    }

    fn error(&mut self, msg: String) {
        tracing::warn!("{msg}");
        self.status.errors.push(format!("{} {msg}", Utc::now().format("%H:%M")));
        let n = self.status.errors.len();
        if n > MAX_ERRORS {
            self.status.errors.drain(..n - MAX_ERRORS);
        }
    }

    fn set_activity(&mut self, a: Option<String>, publish: &dyn Fn(Arc<Snapshot>)) {
        self.status.activity = a;
        publish(Arc::new(self.snapshot(Utc::now())));
    }

    /// Run one update. `publish` is called with progress snapshots.
    pub async fn step(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) -> StepOutcome {
        self.ensure_holdings(now, publish).await;
        let more_work = self.resolve_some(publish).await;
        self.update_navs(now, publish).await;
        self.fit_models(now, publish).await;
        self.update_references(now, publish).await;
        self.poll_prices(now, publish).await;
        self.backfill(now, publish).await;
        self.record_finals(now, publish).await;
        self.update_accuracy(now);
        self.compute_estimates(now);
        let more_history = self.load_history(now, publish).await;
        self.status.activity = None;
        self.status.last_update = Some(now);
        self.status.open_markets = self.open_markets(now);
        StepOutcome {
            more_work: more_work || more_history,
        }
    }

    // ---------------------------------------------------------------- holdings

    async fn ensure_holdings(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) {
        for i in 0..self.funds.len() {
            let isin = self.funds[i].spec.isin;
            if self.funds[i].snapshot.is_none() {
                match self.sources.store.latest_holdings(&isin, None) {
                    Ok(Some((snap, fetched))) => {
                        let snap = self.look_through(snap, now, publish).await;
                        self.funds[i].set_snapshot(snap, &self.tables);
                        self.funds[i].holdings_checked = Some(fetched);
                    }
                    Ok(None) => {}
                    Err(e) => self.error(format!("database: {e}")),
                }
            }
            if self.funds[i]
                .holdings_checked
                .is_some_and(|t| now - t < HOLDINGS_RECHECK)
            {
                continue;
            }
            let name = self.funds[i].spec.name.clone();
            self.set_activity(Some(format!("Fetching holdings for {name}")), publish);
            let order: Vec<String> = self
                .cfg
                .holdings_order(&self.funds[i].cfg)
                .iter()
                .filter(|s| !ENGINE_HOLDINGS.contains(&s.as_str()))
                .cloned()
                .collect();
            let query = self.funds[i].cfg.query();
            let result = self.sources.holdings.fetch(&query, &order).await;
            match result.snapshot {
                Some(snap) => {
                    if let Err(e) = self.sources.store.put_holdings(&snap) {
                        tracing::warn!("database: {e}");
                    }
                    let fund = &mut self.funds[i];
                    fund.holdings_checked = Some(now);
                    fund.problem = None;
                    let changed = fund
                        .snapshot
                        .as_ref()
                        .is_none_or(|s| s.as_of != snap.as_of || s.source_id != snap.source_id);
                    if changed {
                        tracing::info!(fund = %isin, source = %snap.source_id, as_of = %snap.as_of, n = snap.holdings.len(), "new holdings");
                        let snap = self.look_through(snap, now, publish).await;
                        self.funds[i].set_snapshot(snap, &self.tables);
                    }
                }
                None => {
                    let fund = &mut self.funds[i];
                    fund.holdings_checked = Some(now - HOLDINGS_RECHECK + HOLDINGS_RETRY);
                    let tried: Vec<String> = result
                        .attempts
                        .iter()
                        .map(|a| match &a.outcome {
                            AttemptOutcome::Failed(e) => format!("{}: {e}", a.source_id),
                            AttemptOutcome::NotCovered => format!("{}: not covered", a.source_id),
                            AttemptOutcome::UnknownSource => format!("{}: unknown source", a.source_id),
                            AttemptOutcome::Found { .. } => a.source_id.clone(),
                        })
                        .collect();
                    if fund.snapshot.is_none() {
                        fund.problem = Some(format!("No holdings found ({})", tried.join("; ")));
                    }
                    // Funds estimated from proxies alone need no holdings.
                    let proxy_only = self.cfg.holdings_order(&fund.cfg).iter().any(|s| s == "proxy");
                    let msg = format!("holdings for {name}: {}", tried.join("; "));
                    if proxy_only {
                        tracing::info!("{msg}");
                    } else {
                        self.error(msg);
                    }
                }
            }
        }
    }

    /// Replace holdings that are funds with their own holdings, where a
    /// source covers them.
    async fn look_through(
        &mut self,
        snap: HoldingsSnapshot,
        now: DateTime<Utc>,
        publish: &dyn Fn(Arc<Snapshot>),
    ) -> HoldingsSnapshot {
        let mut frontier = FundState::fund_holdings(&snap);
        if frontier.is_empty() {
            return snap;
        }
        let mut known: HashMap<SecurityId, HoldingsSnapshot> = HashMap::new();
        for _ in 0..LOOK_THROUGH_DEPTH {
            let mut next = Vec::new();
            for isin in frontier {
                let id = SecurityId::Isin(isin);
                if isin == snap.fund || known.contains_key(&id) {
                    continue;
                }
                self.set_activity(Some(format!("Looking through fund holding {isin}")), publish);
                if let Some(u) = self.underlying(isin, now).await {
                    next.extend(FundState::fund_holdings(&u));
                    known.insert(id, u);
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        if known.is_empty() {
            return snap;
        }
        let flat = fondkoll_core::holding::look_through(&snap, |id| known.get(id).cloned(), LOOK_THROUGH_DEPTH);
        tracing::info!(fund = %snap.fund, funds = known.len(), before = snap.holdings.len(), after = flat.len(), "looked through fund holdings");
        HoldingsSnapshot {
            holdings: flat.into_iter().map(|l| l.holding).collect(),
            ..snap
        }
    }

    /// Holdings of a fund held by a fund: stored if recent, else from the
    /// default source chain.
    async fn underlying(&mut self, isin: Isin, now: DateTime<Utc>) -> Option<HoldingsSnapshot> {
        if self
            .no_underlying
            .get(&isin)
            .is_some_and(|t| now - *t < HOLDINGS_RECHECK)
        {
            return None;
        }
        let stored = self.sources.store.latest_holdings(&isin, None).ok().flatten();
        if let Some((s, fetched)) = &stored
            && now - *fetched < HOLDINGS_RECHECK
        {
            return Some(s.clone());
        }
        let order: Vec<String> = self
            .cfg
            .defaults
            .holdings
            .iter()
            .filter(|s| !ENGINE_HOLDINGS.contains(&s.as_str()))
            .cloned()
            .collect();
        match self
            .sources
            .holdings
            .fetch(&FundQuery::isin(isin), &order)
            .await
            .snapshot
        {
            Some(s) => {
                if let Err(e) = self.sources.store.put_holdings(&s) {
                    tracing::warn!("database: {e}");
                }
                Some(s)
            }
            None => {
                if stored.is_none() {
                    self.no_underlying.insert(isin, now);
                }
                stored.map(|(s, _)| s)
            }
        }
    }

    // ---------------------------------------------------------------- symbols

    /// Resolve one chunk for the first fund with pending holdings.
    /// Cached lookups take milliseconds, so keep resolving chunks until this
    /// much time is spent; uncached ones then show progress chunk by chunk.
    const RESOLVE_BUDGET: std::time::Duration = std::time::Duration::from_secs(2);

    async fn resolve_some(&mut self, publish: &dyn Fn(Arc<Snapshot>)) -> bool {
        let started = std::time::Instant::now();
        while let Some(i) = self.funds.iter().position(|f| !f.pending.is_empty()) {
            if started.elapsed() >= Self::RESOLVE_BUDGET {
                break;
            }
            let (name, total, left) = {
                let f = &self.funds[i];
                let total = f.snapshot.as_ref().map_or(0, |s| s.holdings.len());
                (f.spec.name.clone(), total, f.pending.len())
            };
            self.set_activity(
                Some(format!(
                    "Looking up symbols for {name}: {left} of {total} holdings left"
                )),
                publish,
            );
            if let Err(e) = self.funds[i].resolve_next(RESOLVE_CHUNK).await {
                self.error(format!("symbol lookup for {name}: {e}"));
                return false;
            }
        }
        self.funds.iter().any(|f| !f.pending.is_empty())
    }

    // ---------------------------------------------------------------- NAVs and models

    async fn update_navs(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) {
        let today = now.date_naive();
        for i in 0..self.funds.len() {
            let isin = self.funds[i].spec.isin;
            if self.funds[i].last_nav.is_none() {
                self.funds[i].last_nav = self.stored_nav(&isin, today, None);
            }
            let f = &self.funds[i];
            let (r, _) = f.valuation_window(&self.sources.calendar, now);
            let latest = f.last_nav.as_ref().map(|n| n.date);
            let up_to_date = match (latest, r) {
                (Some(d), Some(r)) => f.spec.valuation.instant_on(d) >= r,
                _ => false,
            };
            let wait = if up_to_date { NAV_RECHECK } else { NAV_RETRY };
            if f.nav_checked.is_some_and(|t| now - t < wait) {
                continue;
            }
            let since = latest.map_or(today - TimeDelta::days(NAV_HISTORY_DAYS), |d| d - TimeDelta::days(10));
            let order = self.cfg.nav_order(&f.cfg).to_vec();
            let query = f.cfg.query();
            let name = f.spec.name.clone();
            let first = f.nav_checked.is_none();
            self.set_activity(Some(format!("Fetching NAVs for {name}")), publish);
            let result = self.sources.navs.fetch(&query, &order, since).await;
            self.funds[i].nav_checked = Some(now);
            match result.source_id {
                Some(source) => {
                    if let Err(e) = self.sources.store.put_navs(&isin, &source, &result.navs) {
                        tracing::warn!("database: {e}");
                    }
                    let nav = self.stored_nav(&isin, today, Some(source));
                    if let Some(n) = &nav
                        && latest != Some(n.date)
                    {
                        tracing::info!(fund = %isin, date = %n.date, value = n.value, "new NAV");
                    }
                    self.funds[i].last_nav = nav;
                }
                None if first => {
                    let tried: Vec<String> = result
                        .attempts
                        .iter()
                        .map(|a| match &a.outcome {
                            AttemptOutcome::Failed(e) => format!("{}: {e}", a.source_id),
                            AttemptOutcome::NotCovered => format!("{}: not covered", a.source_id),
                            AttemptOutcome::UnknownSource => format!("{}: not configured", a.source_id),
                            AttemptOutcome::Found { .. } => a.source_id.clone(),
                        })
                        .collect();
                    tracing::info!(fund = %isin, "no NAV source: {}", tried.join("; "));
                }
                None => {}
            }
        }
    }

    /// The latest stored NAV and its change against the one before.
    fn stored_nav(&self, isin: &Isin, today: NaiveDate, source_id: Option<String>) -> Option<NavInfo> {
        let navs = self
            .sources
            .store
            .navs(isin, today - TimeDelta::days(30))
            .inspect_err(|e| tracing::warn!("database: {e}"))
            .ok()?;
        let last = navs.last()?;
        let prev = navs.len().checked_sub(2).map(|k| &navs[k]);
        Some(NavInfo {
            date: last.date,
            value: last.value,
            currency: last.currency,
            source_id,
            change: prev.filter(|p| p.value > 0.0).map(|p| last.value / p.value - 1.0),
        })
    }

    /// Fit the whole-fund regression on proxies for funds with NAV history,
    /// daily and whenever a new NAV arrives.
    async fn fit_models(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) {
        let today = now.date_naive();
        for i in 0..self.funds.len() {
            let f = &self.funds[i];
            let Some(last_nav) = f.last_nav.as_ref().map(|n| n.date) else {
                continue;
            };
            let stale_model = f.model.as_ref().is_none_or(|m| m.last_nav < last_nav);
            let due = match f.model_checked {
                None => true,
                Some(t) => now - t >= NAV_RECHECK || (stale_model && now - t >= NAV_RETRY),
            };
            if !due {
                continue;
            }
            let isin = f.spec.isin;
            let symbols = f.regression_symbols(&self.tables);
            let spec = f.spec.clone();
            self.funds[i].model_checked = Some(now);
            // Only NAVs dated on valuation days: drops weekly or otherwise
            // resampled points a source may have served.
            let navs = self
                .sources
                .store
                .navs(&isin, today - TimeDelta::days(NAV_HISTORY_DAYS))
                .map(|n| -> Vec<NavPoint> {
                    let f = &self.funds[i];
                    n.into_iter()
                        .filter(|p| f.is_valuation_day(&self.sources.calendar, p.date))
                        .collect()
                });
            let navs = match navs {
                Ok(n) if n.len() > MIN_MODEL_OBS && !symbols.is_empty() => n,
                Ok(_) => continue,
                Err(e) => {
                    tracing::warn!("database: {e}");
                    continue;
                }
            };
            self.set_activity(Some(format!("Fitting proxy model for {}", spec.name)), publish);
            match fit_model(&self.sources, &spec, &symbols, &navs, now).await {
                Ok(Some(model)) => {
                    tracing::info!(fund = %isin, r2 = model.r_squared, n = model.n_obs, betas = ?model.betas, "fitted proxy model");
                    self.funds[i].model = Some(ProxyModel {
                        symbols,
                        model,
                        last_nav,
                    });
                }
                Ok(None) => tracing::info!(fund = %isin, "too little overlapping history for a proxy model"),
                Err(e) => self.error(format!("proxy model for {}: {e}", spec.name)),
            }
        }
    }

    // ---------------------------------------------------------------- reference prices

    async fn update_references(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) {
        // Reference instant per fund, and which symbols/currencies each needs.
        let mut wanted: BTreeMap<DateTime<Utc>, Needs> = BTreeMap::new();
        for f in &self.funds {
            let (Some(r), _) = f.valuation_window(&self.sources.calendar, now) else {
                continue;
            };
            let entry = wanted.entry(r).or_default();
            entry.0.extend(f.symbols(&self.tables));
            entry.1.extend(self.fund_currencies(f));
        }
        self.references.retain(|r, _| wanted.contains_key(r));

        for (r, (symbols, currencies)) in wanted {
            if !self.references.contains_key(&r) {
                let data = self.load_reference(r, now);
                self.references.insert(r, data);
            }
            let data = self.references.get_mut(&r).expect("inserted above");
            let missing: Vec<(Symbol, Option<String>)> = symbols
                .into_iter()
                .filter(|(s, _)| !data.prices.contains_key(s))
                .collect();
            let missing_fx: Vec<Currency> = currencies
                .into_iter()
                .filter(|c| *c != Currency::USD && !data.fx_tried.contains(c))
                .collect();
            if missing.is_empty() && missing_fx.is_empty() {
                continue;
            }
            self.status.activity = Some(format!(
                "Fetching reference prices for {} ({} symbols)",
                r.format("%Y-%m-%d %H:%M UTC"),
                missing.len()
            ));
            publish(Arc::new(self.snapshot(now)));
            match fetch_reference(&self.sources, r, now, &missing, &missing_fx).await {
                Ok((prices, fx)) => {
                    let data = self.references.get_mut(&r).expect("inserted above");
                    let mut rows: Vec<(Symbol, Option<f64>)> = Vec::with_capacity(missing.len() + missing_fx.len());
                    for (s, _) in &missing {
                        let p = prices.get(s).copied();
                        data.prices.insert(s.clone(), p);
                        rows.push((s.clone(), p));
                    }
                    for c in missing_fx {
                        data.fx_tried.insert(c);
                        let rate = fx.get(&c).copied();
                        if let Some(rate) = rate {
                            data.fx.set_pair(Currency::USD, c, rate);
                        }
                        rows.push((fx_symbol(Currency::USD, c), rate));
                    }
                    if let Err(e) = self.sources.store.put_reference_prices(r, &rows) {
                        tracing::warn!("database: {e}");
                    }
                }
                Err(e) => self.error(format!("reference prices: {e}")),
            }
        }
    }

    /// Reference data saved by an earlier run, if any.
    fn load_reference(&self, r: DateTime<Utc>, now: DateTime<Utc>) -> ReferenceData {
        let mut data = ReferenceData::new();
        let store = &self.sources.store;
        if let Err(e) = store.prune_reference_prices(now - REFERENCE_RETENTION) {
            tracing::warn!("database: {e}");
        }
        match store.reference_prices(r) {
            Ok(rows) => {
                for (symbol, price) in rows {
                    match fx_currency(&symbol) {
                        Some(c) => {
                            data.fx_tried.insert(c);
                            if let Some(rate) = price {
                                data.fx.set_pair(Currency::USD, c, rate);
                            }
                        }
                        None => {
                            data.prices.insert(symbol, price);
                        }
                    }
                }
                tracing::debug!(at = %r, n = data.prices.len(), fx = data.fx_tried.len(), "loaded reference prices");
            }
            Err(e) => tracing::warn!("database: {e}"),
        }
        data
    }

    /// Currencies whose FX moves matter for a fund.
    fn fund_currencies(&self, f: &FundState) -> HashSet<Currency> {
        let mut out: HashSet<Currency> = [f.spec.nav_currency, self.cfg.base_currency].into();
        if let Some(s) = &f.snapshot {
            out.extend(s.holdings.iter().filter_map(|h| h.currency));
        }
        out.extend(f.listings.iter().flatten().filter_map(|l| l.currency));
        for s in f.symbols(&self.tables).keys() {
            if let Some((q, _)) = self.quotes.get(s) {
                out.extend(q.currency);
            } else if let Some(e) = by_yahoo_symbol(s.as_str()) {
                out.insert(e.currency());
            }
        }
        out
    }

    // ---------------------------------------------------------------- live prices

    fn should_poll(&self, symbol: &Symbol, mic: Option<&str>, now: DateTime<Utc>) -> bool {
        let Some((_, fetched)) = self.quotes.get(symbol) else {
            return true;
        };
        // Steps run back to back while symbols are looked up; keep to the
        // configured refresh rate (with some slack for timing jitter).
        let min_age = TimeDelta::seconds(self.cfg.refresh_seconds as i64 - 5);
        if now - *fetched < min_age {
            return false;
        }
        let cal = &self.sources.calendar;
        match mic.filter(|m| cal.market(m).is_some()) {
            None => true,
            Some(m) if cal.is_open(m, now) => true,
            Some(m) => cal.last_close(m, now).is_some_and(|c| *fetched < c + AFTER_CLOSE_GRACE),
        }
    }

    async fn poll_prices(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) {
        let mut symbols: HashMap<Symbol, Option<String>> = HashMap::new();
        let mut currencies: HashSet<Currency> = HashSet::new();
        for f in &self.funds {
            symbols.extend(f.symbols(&self.tables));
            currencies.extend(self.fund_currencies(f));
        }
        let due: Vec<Symbol> = symbols
            .iter()
            .filter(|(s, m)| self.should_poll(s, m.as_deref(), now))
            .map(|(s, _)| s.clone())
            .collect();
        if !due.is_empty() {
            if due.len() > 100 {
                self.set_activity(Some(format!("Fetching latest prices ({} symbols)", due.len())), publish);
            }
            match self.sources.quotes.latest(&due).await {
                Ok(quotes) => {
                    for q in quotes {
                        self.quotes.insert(q.symbol.clone(), (q, now));
                    }
                }
                Err(e) => self.error(format!("prices: {e}")),
            }
        }
        let pairs: Vec<(Currency, Currency)> = currencies
            .into_iter()
            .filter(|c| *c != Currency::USD)
            .map(|c| (Currency::USD, c))
            .collect();
        match self.sources.fx.latest(&pairs).await {
            Ok(fx) => {
                for q in fx {
                    self.fx_now.set_pair(q.base, q.quote, q.rate);
                }
            }
            Err(e) => self.error(format!("FX rates: {e}")),
        }
    }

    // ---------------------------------------------------------------- estimates

    /// Whether a fund has what an estimate needs: holdings fully looked up,
    /// or a proxy model.
    fn ready(f: &FundState) -> bool {
        f.pending.is_empty() && (f.snapshot.is_some() || f.model.is_some())
    }

    fn context(&self, i: usize, now: DateTime<Utc>) -> Result<Option<ModelContext<'_>>, String> {
        let f = &self.funds[i];
        let (Some(r), _) = f.valuation_window(&self.sources.calendar, now) else {
            return Err("no valuation point in the last 30 days".into());
        };
        let Some(reference) = self.references.get(&r) else {
            return Ok(None);
        };
        Ok(Some(ModelContext {
            fund: f,
            reference,
            r,
            base_currency: self.cfg.base_currency,
            proxies: &self.tables.proxies,
            calendar: &*self.sources.calendar,
        }))
    }

    fn compute_estimates(&mut self, now: DateTime<Utc>) {
        for i in 0..self.funds.len() {
            let f = &self.funds[i];
            if f.snapshot.is_none() && f.model.is_none() {
                continue;
            }
            let result = self.context(i, now).and_then(|ctx| match ctx {
                Some(ctx) => ctx.estimate(
                    &LivePrices {
                        quotes: &self.quotes,
                        fx: &self.fx_now,
                    },
                    now,
                ),
                None => Ok(None),
            });
            let ready = Self::ready(&self.funds[i]);
            let f = &mut self.funds[i];
            match result {
                Ok(Some(view)) => {
                    let ts = now.with_second(0).and_then(|t| t.with_nanosecond(0)).unwrap_or(now);
                    // Partial estimates (symbols still being looked up) are shown
                    // but not kept in the series.
                    if ready
                        && let Err(e) = self
                            .sources
                            .store
                            .put_intraday(&f.spec.isin, &[model::point(&view, ts, false)])
                    {
                        tracing::warn!("database: {e}");
                    }
                    f.estimate = Some(view);
                    f.problem = None;
                }
                Ok(None) => {}
                Err(e) => f.problem = Some(e),
            }
        }
    }

    // ---------------------------------------------------------------- backfill

    /// Fill the gaps in each fund's intraday series since the valuation point
    /// (before the first stored point, between points, after the last one)
    /// from 5-minute bars, falling back
    /// to hourly bars for symbols without intraday data. Runs once per
    /// valuation period, after symbols and reference prices are complete.
    async fn backfill(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) {
        let min_gap = TimeDelta::seconds(3 * self.cfg.refresh_seconds as i64).max(TimeDelta::minutes(10));
        let mut jobs: Vec<(usize, Vec<Gap>)> = Vec::new();
        for i in 0..self.funds.len() {
            let f = &self.funds[i];
            if !Self::ready(f) {
                continue;
            }
            let (Some(r), _) = f.valuation_window(&self.sources.calendar, now) else {
                continue;
            };
            if f.backfilled_for == Some(r) {
                continue;
            }
            let Some(reference) = self.references.get(&r) else {
                continue;
            };
            if f.symbols(&self.tables)
                .keys()
                .any(|s| !reference.prices.contains_key(s))
            {
                continue; // reference prices still coming
            }
            let stored: Vec<DateTime<Utc>> = self
                .sources
                .store
                .intraday(&f.spec.isin, TimeRange { start: r, end: now })
                .unwrap_or_default()
                .into_iter()
                .map(|p| p.ts)
                .collect();
            // Only gaps during which one of the fund's markets traded.
            let cal = &self.sources.calendar;
            let mics: Vec<String> = f
                .symbols(&self.tables)
                .into_values()
                .flatten()
                .filter(|m| cal.market(m).is_some())
                .collect();
            let traded = |(a, b): &Gap| {
                mics.is_empty()
                    || mics
                        .iter()
                        .any(|m| cal.is_open(m, *a) || cal.next_open(m, *a).is_some_and(|o| o < *b))
            };
            let gaps: Vec<Gap> = gaps(r, &stored, now, min_gap).into_iter().filter(traded).collect();
            self.funds[i].backfilled_for = Some(r);
            if !gaps.is_empty() {
                jobs.push((i, gaps));
            }
        }
        let Some(earliest) = jobs.iter().filter_map(|(_, g)| g.first().map(|g| g.0)).min() else {
            return;
        };

        let mut symbols: HashSet<Symbol> = HashSet::new();
        let mut currencies: HashSet<Currency> = HashSet::new();
        for &(i, _) in &jobs {
            symbols.extend(self.funds[i].symbols(&self.tables).into_keys());
            currencies.extend(self.fund_currencies(&self.funds[i]));
        }
        let list = with_fx(symbols, &currencies);
        let days = u32::try_from((now - earliest).num_days() + 2).unwrap_or(7);
        self.set_activity(
            Some(format!(
                "Backfilling estimates since {} ({} symbols)",
                earliest.format("%Y-%m-%d %H:%M UTC"),
                list.len()
            )),
            publish,
        );
        let bars = match self.fetch_bars(&list, days, Interval::M5).await {
            Ok(b) => b,
            Err(e) => {
                self.error(format!("backfill: {e}"));
                return;
            }
        };

        for (i, gaps) in jobs {
            let f = &self.funds[i];
            // Estimate at each bar end of the fund's own listings (or its
            // proxies, for a fund without holdings).
            let own = Self::own_symbols(f);
            let times: BTreeSet<DateTime<Utc>> = bar_ends(&bars, &own, Interval::M5)
                .filter(|t| gaps.iter().any(|(a, b)| t > a && t < b))
                .collect();
            let currencies = self.fund_currencies(f);
            let mut points = Vec::new();
            if let Ok(Some(ctx)) = self.context(i, now) {
                for t in times {
                    let prices = HistoricalPrices::new(&bars, t, &currencies);
                    if let Ok(Some(view)) = ctx.estimate(&prices, t) {
                        points.push(model::point(&view, t, true));
                    }
                }
            }
            let isin = f.spec.isin;
            tracing::info!(fund = %isin, gaps = gaps.len(), n = points.len(), "backfilled intraday estimates");
            if let Err(e) = self.sources.store.put_intraday(&isin, &points) {
                tracing::warn!("database: {e}");
            }
        }
    }

    /// Bars for `list` over the last `days` at `interval`, with hourly bars
    /// for symbols that have none at that interval.
    async fn fetch_bars(
        &self,
        list: &[Symbol],
        days: u32,
        interval: Interval,
    ) -> fondkoll_data::Result<HashMap<Symbol, PriceHistory>> {
        let mut bars: HashMap<Symbol, PriceHistory> = self
            .sources
            .quotes
            .recent(list, days, interval)
            .await?
            .into_iter()
            .filter(|h| !h.bars.is_empty())
            .map(|h| (h.symbol.clone(), h))
            .collect();
        let missing: Vec<Symbol> = list.iter().filter(|s| !bars.contains_key(*s)).cloned().collect();
        if !missing.is_empty() && interval < Interval::H1 {
            match self.sources.quotes.recent(&missing, days, Interval::H1).await {
                Ok(hs) => bars.extend(
                    hs.into_iter()
                        .filter(|h| !h.bars.is_empty())
                        .map(|h| (h.symbol.clone(), h)),
                ),
                Err(e) => tracing::warn!("hourly bars: {e}"),
            }
        }
        Ok(bars)
    }

    // ---------------------------------------------------------------- accuracy

    /// Record the final estimate of each past valuation day that has none:
    /// the last intraday point just before the valuation instant, or, when
    /// Fondkoll was not running then, an estimate replayed from 15-minute
    /// bars with today's holdings.
    async fn record_finals(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) {
        let today = now.date_naive();
        let since = today - TimeDelta::days(REPLAY_DAYS);
        let mut jobs: Vec<(usize, Vec<ReplayDay>)> = Vec::new();
        for i in 0..self.funds.len() {
            let f = &self.funds[i];
            if !Self::ready(f) {
                continue;
            }
            // A day is final once its prices have settled.
            let until = now - AFTER_CLOSE_GRACE;
            let days = f.valuations_between(&self.sources.calendar, since, until);
            let Some(&(latest, _)) = days.last() else {
                continue;
            };
            if f.finals_checked.is_some_and(|d| d >= latest) {
                continue;
            }
            let isin = f.spec.isin;
            let known: HashSet<NaiveDate> = match self.sources.store.finals(&isin, since) {
                Ok(v) => v.into_iter().map(|f| f.nav_date).collect(),
                Err(e) => {
                    tracing::warn!("database: {e}");
                    continue;
                }
            };
            // Days whose curve was already attempted are not replayed again.
            let curve_key = format!("curve_checked:{isin}");
            let curves_checked: Option<NaiveDate> = self
                .sources
                .store
                .meta(&curve_key)
                .ok()
                .flatten()
                .and_then(|s| s.parse().ok());
            let mut todo = Vec::new();
            for w in days.windows(2) {
                let ((_, prev), (d, at)) = (w[0], w[1]);
                if f.finals_checked.is_some_and(|c| d <= c) {
                    continue;
                }
                if known.contains(&d) {
                    let window = TimeRange {
                        start: prev + TimeDelta::seconds(1),
                        end: at,
                    };
                    let has_curve = self.sources.store.intraday_count(&isin, window).unwrap_or(0) >= MIN_CURVE_POINTS;
                    if !has_curve && curves_checked.is_none_or(|c| d > c) {
                        todo.push(ReplayDay {
                            day: d,
                            prev,
                            at,
                            needs_final: false,
                        });
                    }
                    continue;
                }
                let recorded = self
                    .sources
                    .store
                    .intraday(
                        &isin,
                        TimeRange {
                            start: (at - FINAL_TOLERANCE).max(prev + TimeDelta::seconds(1)),
                            end: at,
                        },
                    )
                    .unwrap_or_default()
                    .pop();
                match recorded {
                    Some(p) => {
                        let fin = FinalEstimate {
                            nav_date: d,
                            estimated: p.nav_return,
                            actual: None,
                            confidence: p.confidence,
                            coverage: p.coverage,
                            residual: p.residual,
                            replayed: p.backfilled,
                            scale: p.scale,
                            no_nav: false,
                        };
                        if let Err(e) = self.sources.store.put_final(&isin, &fin) {
                            tracing::warn!("database: {e}");
                        }
                    }
                    None => todo.push(ReplayDay {
                        day: d,
                        prev,
                        at,
                        needs_final: true,
                    }),
                }
            }
            self.funds[i].finals_checked = Some(latest);
            if !todo.is_empty() {
                jobs.push((i, todo));
            }
        }
        if jobs.is_empty() {
            return;
        }

        let mut symbols: HashSet<Symbol> = HashSet::new();
        let mut currencies: HashSet<Currency> = HashSet::new();
        for &(i, _) in &jobs {
            symbols.extend(self.funds[i].symbols(&self.tables).into_keys());
            currencies.extend(self.fund_currencies(&self.funds[i]));
        }
        let list = with_fx(symbols, &currencies);
        let n_days: usize = jobs.iter().map(|(_, d)| d.len()).sum();
        let latest_day = jobs.iter().flat_map(|(_, d)| d.iter().map(|r| r.day)).max();
        self.set_activity(
            Some(format!(
                "Replaying {n_days} past valuation days ({} symbols)",
                list.len()
            )),
            publish,
        );
        let bars = match self.fetch_bars(&list, REPLAY_DAYS as u32 + 3, Interval::M15).await {
            Ok(b) => b,
            Err(e) => {
                self.error(format!("replaying past estimates: {e}"));
                return;
            }
        };
        for (i, days) in jobs {
            let f = &self.funds[i];
            let currencies = self.fund_currencies(f);
            let wanted: Vec<Symbol> = f.symbols(&self.tables).into_keys().collect();
            let own = Self::own_symbols(f);
            let mut finals = Vec::new();
            let mut curve = Vec::new();
            for ReplayDay {
                day: d,
                prev,
                at,
                needs_final,
            } in days
            {
                let before = HistoricalPrices::new(&bars, prev, &currencies);
                let reference = ReferenceData {
                    prices: wanted
                        .iter()
                        .map(|s| (s.clone(), before.observe(s).map(|o| o.price)))
                        .collect(),
                    fx: before.fx.clone(),
                    fx_tried: currencies.clone(),
                };
                // Without reference prices the bars do not reach back far enough.
                if reference.prices.values().all(Option::is_none) {
                    continue;
                }
                let ctx = ModelContext {
                    fund: f,
                    reference: &reference,
                    r: prev,
                    base_currency: self.cfg.base_currency,
                    proxies: &self.tables.proxies,
                    calendar: &*self.sources.calendar,
                };
                // The day's curve: an estimate at each 15-minute bar end of
                // the fund's own listings.
                let mut times: BTreeSet<DateTime<Utc>> = bar_ends(&bars, &own, Interval::M15)
                    .filter(|t| *t > prev && *t < at)
                    .collect();
                times.insert(at);
                for t in times {
                    if let Ok(Some(view)) = ctx.estimate(&HistoricalPrices::new(&bars, t, &currencies), t) {
                        curve.push(model::point(&view, t, true));
                    }
                }
                if !needs_final {
                    continue;
                }
                match ctx.estimate(&HistoricalPrices::new(&bars, at, &currencies), at) {
                    Ok(Some(view)) => {
                        let p = model::point(&view, at, true);
                        finals.push(FinalEstimate {
                            nav_date: d,
                            estimated: p.nav_return,
                            actual: None,
                            confidence: p.confidence,
                            coverage: p.coverage,
                            residual: p.residual,
                            replayed: true,
                            scale: p.scale,
                            no_nav: false,
                        });
                    }
                    Ok(None) => {}
                    Err(e) => tracing::debug!(fund = %f.spec.isin, %d, "replay: {e}"),
                }
            }
            let isin = f.spec.isin;
            tracing::info!(fund = %isin, n = finals.len(), points = curve.len(), "replayed past final estimates");
            for fin in &finals {
                if let Err(e) = self.sources.store.put_final(&isin, fin) {
                    tracing::warn!("database: {e}");
                }
            }
            if let Err(e) = self.sources.store.put_intraday(&isin, &curve) {
                tracing::warn!("database: {e}");
            }
            if let Some(d) = latest_day
                && let Err(e) = self
                    .sources
                    .store
                    .set_meta(&format!("curve_checked:{isin}"), &d.to_string())
            {
                tracing::warn!("database: {e}");
            }
        }
    }

    /// Listings whose bars mark the times worth estimating at: the fund's own
    /// holdings and alternative listings, or its proxies without holdings.
    fn own_symbols(f: &FundState) -> Vec<Symbol> {
        match &f.snapshot {
            Some(_) => f
                .listings
                .iter()
                .flatten()
                .map(|l| l.symbol.clone())
                .chain(f.alts.iter().flatten().cloned())
                .collect(),
            None => f.model.iter().flat_map(|m| m.symbols.clone()).collect(),
        }
    }

    /// Fetch long NAV history once per fund (one fund per step), for the
    /// history view. Returns whether more funds are waiting.
    async fn load_history(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) -> bool {
        // Only funds whose regular NAV fetch found a source.
        let eligible = |f: &FundState| !f.history_checked && f.last_nav.is_some();
        let Some(i) = self.funds.iter().position(eligible) else {
            return false;
        };
        let isin = self.funds[i].spec.isin;
        let key = format!("nav_history:{isin}");
        if matches!(self.sources.store.meta(&key), Ok(Some(_))) {
            self.funds[i].history_checked = true;
            return self.funds.iter().any(eligible);
        }
        let f = &self.funds[i];
        let order = self.cfg.nav_order(&f.cfg).to_vec();
        let query = f.cfg.query();
        let name = f.spec.name.clone();
        let today = now.date_naive();
        self.set_activity(Some(format!("Fetching NAV history for {name}")), publish);
        let result = self
            .sources
            .navs
            .fetch(&query, &order, today - TimeDelta::days(365 * HISTORY_YEARS))
            .await;
        // Tried once per run; remembered only when a source answered.
        self.funds[i].history_checked = true;
        if let Some(source) = result.source_id {
            tracing::info!(fund = %isin, n = result.navs.len(), %source, "fetched NAV history");
            let stored = self.sources.store.put_navs(&isin, &source, &result.navs);
            if let Err(e) = stored.and_then(|_| self.sources.store.set_meta(&key, &today.to_string())) {
                tracing::warn!("database: {e}");
            }
        }
        self.funds.iter().any(eligible)
    }

    /// Fill in published returns for final estimates and re-tune each fund
    /// from its accuracy history.
    fn update_accuracy(&mut self, now: DateTime<Utc>) {
        let since = now.date_naive() - TimeDelta::days(ACCURACY_DAYS);
        let cal = &self.sources.calendar;
        for f in &mut self.funds {
            let isin = f.spec.isin;
            let Ok(mut finals) = self
                .sources
                .store
                .finals(&isin, since)
                .inspect_err(|e| tracing::warn!("database: {e}"))
            else {
                continue;
            };
            let first = finals
                .iter()
                .find(|x| x.actual.is_none() && !x.no_nav)
                .map(|x| x.nav_date);
            if let Some(first) = first
                && f.last_nav.as_ref().is_some_and(|n| n.date >= first)
            {
                let navs: BTreeMap<NaiveDate, f64> = self
                    .sources
                    .store
                    .navs(&isin, first - TimeDelta::days(20))
                    .unwrap_or_default()
                    .into_iter()
                    .map(|n| (n.date, n.value))
                    .collect();
                let settled = accuracy::settle(&finals, &navs, |d| f.previous_valuation_day(cal, d));
                for s in settled {
                    if s.no_nav {
                        tracing::info!(fund = %isin, day = %s.nav_date, "no NAV published; folded into the next day");
                    }
                    if let Err(e) = self.sources.store.put_final(&isin, &s) {
                        tracing::warn!("database: {e}");
                    }
                    if let Some(x) = finals.iter_mut().find(|x| x.nav_date == s.nav_date) {
                        *x = s;
                    }
                }
            }
            let tuning = Tuning::from_finals(&finals);
            if tuning.scale != f.tuning.scale
                || tuning.residual_beta != f.tuning.residual_beta
                || tuning.tracking_error != f.tuning.tracking_error
            {
                tracing::info!(
                    fund = %isin,
                    days = tuning.stats.map_or(0, |s| s.n),
                    tracking_error = ?tuning.tracking_error,
                    scale = tuning.scale,
                    residual_beta = tuning.residual_beta,
                    "tuned from accuracy history"
                );
            }
            f.tuning = tuning;
            f.windows = finals
                .iter()
                .map(|x| {
                    let v = &f.spec.valuation;
                    let end = v.instant_on(x.nav_date);
                    let start = f
                        .previous_valuation_day(cal, x.nav_date)
                        .map_or(end - TimeDelta::days(1), |p| v.instant_on(p));
                    ValuationWindow {
                        nav_date: x.nav_date,
                        start,
                        end,
                    }
                })
                .collect();
            f.finals = finals;
        }
    }

    // ---------------------------------------------------------------- scheduling

    fn relevant_mics(&self) -> HashSet<String> {
        self.funds
            .iter()
            .flat_map(|f| f.symbols(&self.tables).into_values().flatten())
            .filter(|m| self.sources.calendar.market(m).is_some())
            .collect()
    }

    fn open_markets(&self, now: DateTime<Utc>) -> Vec<String> {
        let mut v: Vec<String> = self
            .relevant_mics()
            .into_iter()
            .filter(|m| self.sources.calendar.is_open(m, now))
            .collect();
        v.sort();
        v
    }

    /// When the next step should run.
    pub fn next_run(&self, now: DateTime<Utc>, outcome: StepOutcome) -> DateTime<Utc> {
        if outcome.more_work {
            return now;
        }
        if !self.open_markets(now).is_empty() {
            return now + TimeDelta::seconds(self.cfg.refresh_seconds as i64);
        }
        let cal = &self.sources.calendar;
        let opens = self.relevant_mics().into_iter().filter_map(|m| cal.next_open(&m, now));
        let valuations = self
            .funds
            .iter()
            .filter_map(|f| f.valuation_window(cal, now).1)
            .map(|t| t + TimeDelta::minutes(1));
        opens
            .chain(valuations)
            .chain(std::iter::once(now + MAX_IDLE))
            .min()
            .expect("non-empty")
            .max(now + TimeDelta::seconds(10))
    }

    // ---------------------------------------------------------------- views

    pub fn snapshot(&self, now: DateTime<Utc>) -> Snapshot {
        let funds = self
            .funds
            .iter()
            .map(|f| {
                let (reference, next) = f.valuation_window(&self.sources.calendar, now);
                let series = match reference {
                    Some(r) => self
                        .sources
                        .store
                        .intraday(&f.spec.isin, TimeRange { start: r, end: now })
                        .unwrap_or_default(),
                    None => Vec::new(),
                };
                let model_used = f
                    .model
                    .as_ref()
                    .is_some_and(|m| f.snapshot.is_none() || m.model.r_squared >= MIN_MODEL_R2);
                FundView {
                    isin: f.spec.isin,
                    name: f.spec.name.clone(),
                    nav_currency: f.spec.nav_currency,
                    base_currency: self.cfg.base_currency,
                    hedged: f.spec.hedged,
                    holdings: f.snapshot.as_ref().map(|s| HoldingsInfo {
                        source_id: s.source_id.clone(),
                        source_kind: s.source,
                        as_of: s.as_of,
                        count: s.holdings.len(),
                        disclosed_weight: s.disclosed_weight(),
                        resolved_weight: f.resolved_weight(),
                        unresolved_pending: f.pending.len(),
                    }),
                    reference,
                    next_valuation: next,
                    estimate: f.estimate.clone(),
                    series,
                    problem: f.problem.clone(),
                    last_nav: f.last_nav.clone(),
                    accuracy: (!f.finals.is_empty()).then(|| AccuracyView {
                        tuning: f.tuning.clone(),
                        days: f.finals.clone(),
                        windows: f.windows.clone(),
                    }),
                    model: f.model.as_ref().map(|m| ModelInfo {
                        symbols: m.symbols.iter().map(Symbol::to_string).collect(),
                        betas: m.model.betas.clone(),
                        r_squared: m.model.r_squared,
                        n_obs: m.model.n_obs,
                        used: model_used,
                    }),
                }
            })
            .collect();
        Snapshot {
            funds,
            status: self.status.clone(),
        }
    }
}

/// Reference prices at `r` for `symbols`, and USD→currency rates at `r`.
async fn fetch_reference(
    sources: &Sources,
    r: DateTime<Utc>,
    now: DateTime<Utc>,
    symbols: &[(Symbol, Option<String>)],
    currencies: &[Currency],
) -> fondkoll_data::Result<(HashMap<Symbol, f64>, HashMap<Currency, f64>)> {
    let cal = &sources.calendar;
    let age_days = u32::try_from((now - r).num_days().max(0)).unwrap_or(u32::MAX);

    // Listings whose market was closed at `r` use that session's official
    // close; the rest use the intraday price at `r`.
    let mut closes: HashMap<Symbol, DateTime<Utc>> = HashMap::new();
    let mut intraday: Vec<Symbol> = Vec::new();
    for (s, mic) in symbols {
        match mic.as_deref().filter(|m| cal.market(m).is_some()) {
            Some(m) if !cal.is_open(m, r) => match cal.last_close(m, r) {
                Some(c) => {
                    closes.insert(s.clone(), c);
                }
                None => intraday.push(s.clone()),
            },
            _ => intraday.push(s.clone()),
        }
    }

    let mut prices = HashMap::new();
    if !closes.is_empty() {
        let list: Vec<Symbol> = closes.keys().cloned().collect();
        let daily = sources.quotes.recent(&list, age_days + 10, Interval::D1).await?;
        for h in &daily {
            if let Some(p) = closes.get(&h.symbol).and_then(|c| pricing::session_close(h, *c)) {
                prices.insert(h.symbol.clone(), p);
            }
        }
    }
    if !intraday.is_empty() {
        let bars = sources.quotes.recent(&intraday, age_days + 2, Interval::M5).await?;
        let mut found: HashSet<Symbol> = HashSet::new();
        for h in &bars {
            if let Some(p) = pricing::price_at(h, r) {
                prices.insert(h.symbol.clone(), p);
                found.insert(h.symbol.clone());
            }
        }
        // Listings without intraday data: fall back to the last daily close.
        let rest: Vec<Symbol> = intraday.into_iter().filter(|s| !found.contains(s)).collect();
        if !rest.is_empty() {
            for h in sources.quotes.recent(&rest, age_days + 10, Interval::D1).await? {
                if let Some(p) = pricing::session_close(&h, r) {
                    prices.insert(h.symbol.clone(), p);
                }
            }
        }
    }

    let mut fx = HashMap::new();
    if !currencies.is_empty() {
        let fx_symbols: Vec<Symbol> = currencies.iter().map(|c| fx_symbol(Currency::USD, *c)).collect();
        let bars: Vec<PriceHistory> = sources.quotes.recent(&fx_symbols, age_days + 2, Interval::M5).await?;
        for (c, s) in currencies.iter().zip(&fx_symbols) {
            if let Some(p) = bars
                .iter()
                .find(|h| h.symbol == *s)
                .and_then(|h| pricing::price_at(h, r))
            {
                fx.insert(*c, p);
            }
        }
    }
    Ok((prices, fx))
}

/// Fit daily NAV returns on proxy returns, both measured between the fund's
/// valuation instants and in the NAV currency. `None` if there are too few
/// usable days.
async fn fit_model(
    sources: &Sources,
    spec: &FundSpec,
    symbols: &[Symbol],
    navs: &[NavPoint],
    now: DateTime<Utc>,
) -> fondkoll_data::Result<Option<LinearModel>> {
    let Some(first) = navs.first() else { return Ok(None) };
    // Yahoo serves hourly bars for about two years.
    let days = u32::try_from((now.date_naive() - first.date).num_days() + 5)
        .unwrap_or(400)
        .min(720);
    let proxies: HashMap<Symbol, PriceHistory> = sources
        .quotes
        .recent(symbols, days, Interval::H1)
        .await?
        .into_iter()
        .map(|h| (h.symbol.clone(), h))
        .collect();
    let nav_ccy = spec.nav_currency;
    let mut ccys: HashSet<Currency> = proxies.values().filter_map(|h| h.currency).collect();
    ccys.insert(nav_ccy);
    ccys.remove(&Currency::USD);
    let fx_list: Vec<Symbol> = ccys.iter().map(|c| fx_symbol(Currency::USD, *c)).collect();
    let fx: HashMap<Symbol, PriceHistory> = if fx_list.is_empty() || spec.hedged {
        HashMap::new()
    } else {
        sources
            .quotes
            .recent(&fx_list, days, Interval::H1)
            .await?
            .into_iter()
            .map(|h| (h.symbol.clone(), h))
            .collect()
    };
    let usd_to = |c: Currency, t: DateTime<Utc>| -> Option<f64> {
        if c == Currency::USD {
            return Some(1.0);
        }
        pricing::price_at(fx.get(&fx_symbol(Currency::USD, c))?, t)
    };
    // Value of one unit of `c` in the NAV currency at `t`.
    let to_nav = |c: Currency, t: DateTime<Utc>| -> Option<f64> {
        if spec.hedged || c == nav_ccy {
            return Some(1.0);
        }
        Some(usd_to(nav_ccy, t)? / usd_to(c, t)?)
    };

    let mut y = Vec::new();
    let mut rows = Vec::new();
    for pair in navs.windows(2) {
        let (n0, n1) = (&pair[0], &pair[1]);
        if (n1.date - n0.date).num_days() > 7 || n0.value <= 0.0 {
            continue;
        }
        let (t0, t1) = (spec.valuation.instant_on(n0.date), spec.valuation.instant_on(n1.date));
        let ret = n1.value / n0.value - 1.0;
        let row: Option<Vec<f64>> = symbols
            .iter()
            .map(|s| {
                let h = proxies.get(s)?;
                let (p0, p1) = (pricing::price_at(h, t0)?, pricing::price_at(h, t1)?);
                let c = h.currency.unwrap_or(Currency::USD);
                let x = (p1 / p0) * (to_nav(c, t1)? / to_nav(c, t0)?) - 1.0;
                (x.is_finite() && x.abs() < MAX_DAILY_RETURN).then_some(x)
            })
            .collect();
        if let Some(row) = row
            && ret.abs() < MAX_DAILY_RETURN
        {
            y.push(ret);
            rows.push(row);
        }
    }
    if y.len() < MIN_MODEL_OBS {
        return Ok(None);
    }
    LinearModel::fit(&y, &rows, RegressionOptions::default())
        .map(Some)
        .map_err(|e| fondkoll_data::DataError::parse("proxy regression", e.to_string()))
}

/// A stretch of time without stored estimates: (after, before).
type Gap = (DateTime<Utc>, DateTime<Utc>);

/// Stretches of at least `min_gap` between `r`, the stored points (sorted)
/// and `now`.
fn gaps(r: DateTime<Utc>, stored: &[DateTime<Utc>], now: DateTime<Utc>, min_gap: TimeDelta) -> Vec<Gap> {
    // A gap after the last point ends at `now`, inclusive of bars ending now.
    let edges: Vec<DateTime<Utc>> = std::iter::once(r)
        .chain(stored.iter().copied())
        .chain(std::iter::once(now + TimeDelta::seconds(1)))
        .collect();
    edges
        .windows(2)
        .filter(|w| w[1] - w[0] >= min_gap)
        .map(|w| (w[0], w[1]))
        .collect()
}

/// The quote currency of a `USD{CCY}=X` FX symbol.
/// `symbols` plus the USD→currency FX symbols for `currencies`.
/// End times of the bars at `interval` of `symbols`.
fn bar_ends<'a>(
    bars: &'a HashMap<Symbol, PriceHistory>,
    symbols: &'a [Symbol],
    interval: Interval,
) -> impl Iterator<Item = DateTime<Utc>> + 'a {
    let step = TimeDelta::from_std(interval.duration()).unwrap_or_default();
    symbols
        .iter()
        .filter_map(move |s| bars.get(s).filter(|h| h.interval == interval))
        .flat_map(move |h| h.bars.iter().map(move |b| b.ts + step))
}

fn with_fx(symbols: HashSet<Symbol>, currencies: &HashSet<Currency>) -> Vec<Symbol> {
    let fx = currencies
        .iter()
        .filter(|c| **c != Currency::USD)
        .map(|c| fx_symbol(Currency::USD, *c));
    symbols.into_iter().chain(fx).collect()
}

fn fx_currency(s: &Symbol) -> Option<Currency> {
    s.as_str().strip_prefix("USD")?.strip_suffix("=X")?.parse().ok()
}

/// Count of statuses, for logging.
pub fn status_summary(view: &EstimateView) -> String {
    view.by_status
        .iter()
        .filter(|(_, b)| b.weight.abs() > 1e-9)
        .map(|(s, b)| format!("{} {:.1}%", status_label(*s), b.weight * 100.0))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn status_label(s: SignalStatus) -> &'static str {
    s.label()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    #[test]
    fn gaps_before_between_and_after_stored_points() {
        let r = t("2026-12-11T15:00:00Z");
        let now = t("2026-12-11T20:00:00Z");
        let stored = [
            t("2026-12-11T17:00:00Z"),
            t("2026-12-11T17:01:00Z"),
            t("2026-12-11T19:55:00Z"),
        ];
        let g = gaps(r, &stored, now, TimeDelta::minutes(10));
        assert_eq!(
            g,
            vec![(r, stored[0]), (stored[1], stored[2])],
            "the 5 minutes after the last point are too short to fill"
        );
        assert_eq!(
            gaps(r, &[], now, TimeDelta::minutes(10)),
            vec![(r, now + TimeDelta::seconds(1))]
        );
    }
}
