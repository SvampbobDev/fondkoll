//! The update loop.
//!
//! Each step:
//! 1. makes sure every fund has holdings (store first, then the source chain,
//!    re-checked daily),
//! 2. resolves the next chunk of holdings to symbols (largest weight first),
//! 3. fetches reference prices for the fund's last valuation point,
//! 4. polls latest prices for listings whose market is open (or has closed
//!    since the last poll) and FX,
//! 5. computes estimates, stores an intraday point and publishes a snapshot.
//!
//! Between steps it sleeps `refresh_seconds` while a relevant market is open,
//! otherwise until the next market open or valuation point (at most 15 min).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use chrono::{DateTime, TimeDelta, Timelike, Utc};
use fondkoll_core::{
    Confidence, ConfidenceInputs, Currency, Estimate, EstimateInput, FxSnapshot, PriceSignal, SignalStatus, Symbol,
};
use fondkoll_data::holdings::{FiSwedenConfig, FiSwedenSource, ManualHoldingsSource};
use fondkoll_data::http::{BROWSER_USER_AGENT, client};
use fondkoll_data::resolve::{OpenFigiResolver, ResolutionCache, YahooSearchResolver};
use fondkoll_data::yahoo::fx_symbol;
use fondkoll_data::{
    AttemptOutcome, Config, FxSource, HoldingsChain, Interval, IntradayPoint, MarketCalendar, QuoteSource, Store,
    SymbolResolver, TimeRange, TomlCalendar, YahooSource,
};
use fondkoll_data::{PriceHistory, Quote};

use crate::fund::{FundState, RESOLVE_CHUNK};
use crate::pricing::{self, SignalInput};
use crate::view::{ContributorView, EngineStatus, EstimateView, FundView, HoldingsInfo, Region, Snapshot};

/// How often holdings sources are asked for a newer snapshot.
const HOLDINGS_RECHECK: TimeDelta = TimeDelta::hours(24);
/// Retry delay after a failed holdings fetch.
const HOLDINGS_RETRY: TimeDelta = TimeDelta::hours(1);
/// A closed market is polled once more this long after its close, to catch
/// closing auctions.
const AFTER_CLOSE_GRACE: TimeDelta = TimeDelta::minutes(20);
/// Saved reference prices are kept this long.
const REFERENCE_RETENTION: TimeDelta = TimeDelta::days(14);
/// Longest sleep while nothing is open.
const MAX_IDLE: TimeDelta = TimeDelta::minutes(15);
const MAX_ERRORS: usize = 8;
const TOP_CONTRIBUTORS: usize = 15;

/// Concrete data sources built from the config.
pub struct Sources {
    pub store: Arc<Store>,
    pub holdings: HoldingsChain,
    pub resolvers: Vec<Arc<dyn SymbolResolver>>,
    pub quotes: Arc<dyn QuoteSource>,
    pub fx: Arc<dyn FxSource>,
    pub calendar: Arc<TomlCalendar>,
}

impl std::fmt::Debug for Sources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sources")
            .field("holdings", &self.holdings.source_ids())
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
        Ok(Sources {
            holdings: HoldingsChain::new()
                .with(Arc::new(FiSwedenSource::new(
                    http.clone(),
                    FiSwedenConfig::new(data_dir.join("cache")),
                )))
                .with(Arc::new(ManualHoldingsSource::new(cfg.holdings_dir()))),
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

/// Listings (with exchange) and currencies needed at one reference instant.
type Needs = (HashMap<Symbol, Option<String>>, HashSet<Currency>);

/// Reference data for one valuation instant, shared by funds that use it.
#[derive(Debug)]
struct ReferenceData {
    prices: HashMap<Symbol, Option<f64>>,
    fx: FxSnapshot,
    fx_tried: HashSet<Currency>,
}

impl ReferenceData {
    fn new() -> Self {
        ReferenceData {
            prices: HashMap::new(),
            fx: FxSnapshot::new(Currency::USD),
            fx_tried: HashSet::new(),
        }
    }
}

/// Result of one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepOutcome {
    /// More work is queued (symbol lookups); run the next step right away.
    pub more_work: bool,
}

pub struct Engine {
    cfg: Config,
    sources: Sources,
    funds: Vec<FundState>,
    /// Latest quote per symbol and when it was fetched.
    quotes: HashMap<Symbol, (Quote, DateTime<Utc>)>,
    fx_now: FxSnapshot,
    references: HashMap<DateTime<Utc>, ReferenceData>,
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
        Engine {
            cfg,
            sources,
            funds,
            quotes: HashMap::new(),
            fx_now: FxSnapshot::new(Currency::USD),
            references: HashMap::new(),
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
        self.update_references(now, publish).await;
        self.poll_prices(now, publish).await;
        self.compute_estimates(now);
        self.status.activity = None;
        self.status.last_update = Some(now);
        self.status.open_markets = self.open_markets(now);
        StepOutcome { more_work }
    }

    // ---------------------------------------------------------------- holdings

    async fn ensure_holdings(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) {
        for i in 0..self.funds.len() {
            let isin = self.funds[i].spec.isin;
            if self.funds[i].snapshot.is_none() {
                match self.sources.store.latest_holdings(&isin, None) {
                    Ok(Some((snap, fetched))) => {
                        self.funds[i].set_snapshot(snap);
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
            let order = self.cfg.holdings_order(&self.funds[i].cfg).to_vec();
            let query = self.funds[i].cfg.query();
            let result = self.sources.holdings.fetch(&query, &order).await;
            let fund = &mut self.funds[i];
            match result.snapshot {
                Some(snap) => {
                    fund.holdings_checked = Some(now);
                    fund.problem = None;
                    let changed = fund
                        .snapshot
                        .as_ref()
                        .is_none_or(|s| s.as_of != snap.as_of || s.source_id != snap.source_id);
                    if let Err(e) = self.sources.store.put_holdings(&snap) {
                        tracing::warn!("database: {e}");
                    }
                    if changed {
                        tracing::info!(fund = %isin, source = %snap.source_id, as_of = %snap.as_of, n = snap.holdings.len(), "new holdings");
                        fund.set_snapshot(snap);
                    }
                }
                None => {
                    fund.holdings_checked = Some(now - HOLDINGS_RECHECK + HOLDINGS_RETRY);
                    let tried: Vec<String> = result
                        .attempts
                        .iter()
                        .map(|a| match &a.outcome {
                            AttemptOutcome::Failed(e) => format!("{}: {e}", a.source_id),
                            AttemptOutcome::NotCovered => format!("{}: not covered", a.source_id),
                            AttemptOutcome::UnknownSource => format!("{}: not available yet", a.source_id),
                            AttemptOutcome::Found { .. } => a.source_id.clone(),
                        })
                        .collect();
                    if fund.snapshot.is_none() {
                        fund.problem = Some(format!("No holdings found ({})", tried.join("; ")));
                    }
                    let msg = format!("holdings for {name}: {}", tried.join("; "));
                    self.error(msg);
                }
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

    // ---------------------------------------------------------------- reference prices

    async fn update_references(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) {
        // Reference instant per fund, and which symbols/currencies each needs.
        let mut wanted: BTreeMap<DateTime<Utc>, Needs> = BTreeMap::new();
        for f in &self.funds {
            let (Some(r), _) = f.valuation_window(&self.sources.calendar, now) else {
                continue;
            };
            let entry = wanted.entry(r).or_default();
            entry.0.extend(f.symbols());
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
        for l in f.listings.iter().flatten() {
            out.extend(l.currency);
            if let Some((q, _)) = self.quotes.get(&l.symbol) {
                out.extend(q.currency);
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
            symbols.extend(f.symbols());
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

    fn compute_estimates(&mut self, now: DateTime<Utc>) {
        for i in 0..self.funds.len() {
            let result = self.estimate_fund(i, now);
            let f = &mut self.funds[i];
            match result {
                Ok(Some(view)) => {
                    let point = IntradayPoint {
                        ts: now.with_second(0).and_then(|t| t.with_nanosecond(0)).unwrap_or(now),
                        nav_return: view.nav_return,
                        base_return: view.base_return,
                        fx_return: view.fx_contribution,
                        coverage: view.coverage,
                        confidence: view.confidence.score,
                        backfilled: false,
                    };
                    // Partial estimates (symbols still being looked up) are shown
                    // but not kept in the series.
                    if f.pending.is_empty()
                        && let Err(e) = self.sources.store.put_intraday(&f.spec.isin, &[point])
                    {
                        tracing::warn!("database: {e}");
                    }
                    f.estimate = Some(view);
                    if f.snapshot.is_some() {
                        f.problem = None;
                    }
                }
                Ok(None) => {}
                Err(e) => f.problem = Some(e),
            }
        }
    }

    fn estimate_fund(&self, i: usize, now: DateTime<Utc>) -> Result<Option<EstimateView>, String> {
        let f = &self.funds[i];
        let Some(snap) = &f.snapshot else { return Ok(None) };
        let (Some(r), _) = f.valuation_window(&self.sources.calendar, now) else {
            return Err("no valuation point in the last 30 days".into());
        };
        let Some(reference) = self.references.get(&r) else {
            return Ok(None);
        };

        let mut dropped: Vec<(f64, String, pricing::NoSignal)> = Vec::new();
        let signals: Vec<Option<PriceSignal>> = f
            .listings
            .iter()
            .zip(&snap.holdings)
            .map(|(l, h)| {
                let l = l.as_ref()?;
                let quote = self.quotes.get(&l.symbol).map(|(q, _)| q);
                pricing::signal(SignalInput {
                    quote,
                    reference_price: reference.prices.get(&l.symbol).copied().flatten(),
                    reference_time: r,
                    listing_currency: l.currency,
                })
                .inspect_err(|why| dropped.push((h.weight, l.symbol.to_string(), *why)))
                .ok()
            })
            .collect();
        if tracing::enabled!(tracing::Level::DEBUG) && !dropped.is_empty() {
            dropped.sort_by(|a, b| b.0.abs().total_cmp(&a.0.abs()));
            let total: f64 = dropped.iter().map(|d| d.0).sum();
            let top: Vec<String> = dropped
                .iter()
                .take(12)
                .map(|(w, s, why)| format!("{s} {:.2}% {why:?}", w * 100.0))
                .collect();
            tracing::debug!(fund = %f.spec.isin, n = dropped.len(), weight = total, "mapped but no signal: {}", top.join(", "));
        }

        let input = EstimateInput {
            nav_currency: f.spec.nav_currency,
            base_currency: self.cfg.base_currency,
            hedged: f.spec.hedged,
            holdings: &snap.holdings,
            signals: &signals,
            weights: None,
            fx_reference: &reference.fx,
            fx_now: &self.fx_now,
            residual: None,
        };
        let est = Estimate::compute(&input).map_err(|e| e.to_string())?;
        let confidence = Confidence::score(&ConfidenceInputs {
            coverage: est.coverage,
            residual_weight: est.residual_weight,
            residual_quality: 0.0,
            live_share: est.live_share(),
            holdings_age_days: Some(snap.age_days(now.date_naive())),
            tracking_error: None,
            missing_fx: !est.missing_fx.is_empty(),
        });

        let contributors = est
            .top_contributors(TOP_CONTRIBUTORS)
            .into_iter()
            .map(|c| {
                let h = &snap.holdings[c.index];
                ContributorView {
                    name: h.name.clone(),
                    symbol: f.listings[c.index].as_ref().map(|l| l.symbol.to_string()),
                    weight: c.weight,
                    status: c.status,
                    price_return: c.price_return,
                    fx_return: c.fx_return,
                    contribution: c.contribution,
                }
            })
            .collect();

        let mut by_region: BTreeMap<Region, fondkoll_core::Bucket> = BTreeMap::new();
        let mut by_currency: BTreeMap<Option<Currency>, fondkoll_core::Bucket> = BTreeMap::new();
        for c in &est.contributions {
            let ccy = signals[c.index].map(|s| s.currency).or(snap.holdings[c.index].currency);
            for b in [
                by_region.entry(Region::of(c.country)).or_default(),
                by_currency.entry(ccy).or_default(),
            ] {
                b.weight += c.weight;
                b.contribution += c.contribution;
            }
        }

        Ok(Some(EstimateView {
            at: now,
            nav_return: est.nav_return,
            base_return: est.base_return,
            local_return: est.local_return,
            fx_contribution: est.fx_contribution,
            nav_to_base_fx: est.nav_to_base_fx,
            coverage: est.coverage,
            confidence,
            contributors,
            by_status: est.by_status().into_iter().collect(),
            by_region: by_weight(by_region),
            by_currency: by_weight(by_currency),
            missing_fx: est.missing_fx.clone(),
        }))
    }

    // ---------------------------------------------------------------- scheduling

    fn relevant_mics(&self) -> HashSet<String> {
        self.funds
            .iter()
            .flat_map(|f| f.listings.iter().flatten().filter_map(|l| l.mic.clone()))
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

/// The quote currency of a `USD{CCY}=X` FX symbol.
fn fx_currency(s: &Symbol) -> Option<Currency> {
    s.as_str().strip_prefix("USD")?.strip_suffix("=X")?.parse().ok()
}

/// Buckets, largest weight first.
fn by_weight<K>(m: BTreeMap<K, fondkoll_core::Bucket>) -> Vec<(K, fondkoll_core::Bucket)> {
    let mut v: Vec<_> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.weight.total_cmp(&a.1.weight));
    v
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
