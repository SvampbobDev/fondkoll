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
//!    or hourly bars when Fondkoll was not running), matches it with the published NAV
//!    return and re-tunes the fund from that history,
//! 8. computes estimates, stores an intraday point and publishes a snapshot.
//!
//! Phases live in submodules: `holdings` (1–2), `navs` (3 and the long NAV
//! history), `prices` (4–5), `estimates` (6 and 8), `finals` (7) and
//! `alerts` (desktop notifications after 8).
//!
//! Between steps it sleeps `refresh_seconds` while a relevant market is open,
//! otherwise until the next market open or valuation point (at most 15 min).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, NaiveDate, TimeDelta, Timelike, Utc};
use fondkoll_core::{
    Candidate, Currency, FundSpec, FxFixing, FxSnapshot, HoldingsSnapshot, Isin, LinearModel, NavPoint,
    RegressionOptions, SecurityId, SignalStatus, Symbol, ValuationFit,
};
use fondkoll_data::exchanges::by_yahoo_symbol;
use fondkoll_data::holdings::{
    AvanzaHoldingsSource, FiSwedenConfig, FiSwedenSource, ManualHoldingsSource, SecNportSource,
};
use fondkoll_data::http::{BROWSER_USER_AGENT, client};
use fondkoll_data::nav::{AvanzaNavSource, ManualNavSource, YahooNavSource};
use fondkoll_data::resolve::{OpenFigiResolver, ResolutionCache, YahooSearchResolver};
use fondkoll_data::yahoo::{INTRADAY_RANGE_DAYS, fx_symbol};
use fondkoll_data::{
    AttemptOutcome, Config, FinalEstimate, FundQuery, FxSource, HoldingsChain, HoldingsSource, Interval, IntradayPoint,
    MarketCalendar, NavChain, NavSource, PriceHistory, QuoteSource, Store, SymbolResolver, TimeRange, TomlCalendar,
    YahooSource,
};
use fondkoll_data::{Quote, avanza::AvanzaClient};

use crate::accuracy::{self, Tuning};
use crate::fund::{FundState, ProxyModel, RESOLVE_CHUNK, Tables};
use crate::health::{SharedHealth, SourceRole, Watched};
use crate::model::{self, FxFix, MIN_MODEL_R2, ModelContext};
use crate::pricing::{self, HistoricalPrices, LivePrices, PriceView as _, ReferenceData};
use crate::view::{
    AccuracyView, EngineStatus, EstimateView, FundView, HoldingsInfo, ModelInfo, NavInfo, Snapshot, ValuationFitView,
    ValuationWindow, owned_view, portfolio_view,
};
use crate::{Alert, AlertSink};

mod alerts;
mod estimates;
mod finals;
mod holdings;
mod navs;
mod prices;
mod valuation;
mod weights;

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
/// How long after an FX fixing its 5-minute bar is asked for.
const FX_FIX_DELAY: TimeDelta = TimeDelta::minutes(6);
/// Wait between attempts to fetch FX at fixings.
const FX_FIX_RETRY: TimeDelta = TimeDelta::minutes(5);
/// Wait before fetching a symbol's daily closes again after a failure.
const DAILY_RETRY: TimeDelta = TimeDelta::minutes(30);
const MAX_IDLE: TimeDelta = TimeDelta::minutes(15);
const MAX_ERRORS: usize = 8;

/// Holdings source ids the engine handles itself rather than the chain.
const ENGINE_HOLDINGS: &[&str] = &["proxy"];
/// Past valuation days given a final estimate (replayed if not recorded).
const REPLAY_DAYS: i64 = 90;
/// A stored intraday point this close before the valuation instant is that
/// day's final estimate.
const FINAL_TOLERANCE: TimeDelta = TimeDelta::minutes(15);
/// Accuracy history used for tuning and shown in the UI.
const ACCURACY_DAYS: i64 = 180;
/// NAV history fetched once per fund for the history view.
const HISTORY_YEARS: i64 = 10;
/// Intraday estimates are kept at full resolution this long, then thinned
/// to one point per `INTRADAY_THIN_SLOT`.
const INTRADAY_FULL_DAYS: i64 = 30;
const INTRADAY_THIN_SLOT: TimeDelta = TimeDelta::minutes(15);
/// A replayed day with fewer stored intraday points gets its curve replayed.
const MIN_CURVE_POINTS: usize = 4;

/// Today's stored points: after the valuation point `r` up to `now`. The point
/// stored exactly at `r` is the previous day's final estimate, not today's.
fn since_valuation(r: DateTime<Utc>, now: DateTime<Utc>) -> TimeRange {
    TimeRange {
        start: r + TimeDelta::seconds(1),
        end: now,
    }
}

/// Concrete data sources built from the config.
pub struct Sources {
    pub store: Arc<Store>,
    pub holdings: HoldingsChain,
    pub navs: NavChain,
    pub resolvers: Vec<Arc<dyn SymbolResolver>>,
    pub quotes: Arc<dyn QuoteSource>,
    pub fx: Arc<dyn FxSource>,
    pub calendar: Arc<TomlCalendar>,
    /// Outcomes of every call to the sources above (except the store).
    pub health: SharedHealth,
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
        let health = SharedHealth::default();
        let nav = |s: Arc<dyn NavSource>| -> Arc<dyn NavSource> { Watched::new(s, SourceRole::Navs, health.clone()) };
        let held = |s: Arc<dyn HoldingsSource>| -> Arc<dyn HoldingsSource> {
            Watched::new(s, SourceRole::Holdings, health.clone())
        };
        let resolver = |s: Arc<dyn SymbolResolver>| -> Arc<dyn SymbolResolver> {
            Watched::new(s, SourceRole::Symbols, health.clone())
        };
        let yahoo = Arc::new(YahooSource::new(http.clone()));
        let avanza = Arc::new(AvanzaClient::new(http.clone()));
        let navs = NavChain::new()
            .with(nav(Arc::new(AvanzaNavSource::new(avanza.clone()))))
            .with(nav(Arc::new(YahooNavSource::new(yahoo.clone()))))
            .with(nav(Arc::new(ManualNavSource::new(cfg.navs_dir()))));
        let quotes: Arc<dyn QuoteSource> = yahoo.clone();
        let fx: Arc<dyn FxSource> = yahoo;
        Ok(Sources {
            holdings: HoldingsChain::new()
                .with(held(Arc::new(FiSwedenSource::new(
                    http.clone(),
                    FiSwedenConfig::new(data_dir.join("cache")),
                ))))
                .with(held(Arc::new(SecNportSource::new(
                    http.clone(),
                    creds.sec_user_agent.map(|s| s.expose().to_owned()),
                    data_dir.join("cache"),
                ))))
                .with(held(Arc::new(ManualHoldingsSource::new(cfg.holdings_dir()))))
                .with(held(Arc::new(AvanzaHoldingsSource::new(avanza)))),
            navs,
            resolvers: vec![
                resolver(Arc::new(YahooSearchResolver::new(http.clone()))),
                resolver(Arc::new(OpenFigiResolver::new(
                    http,
                    creds.openfigi_key.map(|k| k.expose().to_owned()),
                ))),
            ],
            quotes: Watched::new(quotes, SourceRole::Prices, health.clone()),
            fx: Watched::new(fx, SourceRole::Fx, health.clone()),
            calendar: Arc::new(calendar),
            store,
            health,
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
    /// Where alerts go; none for `--once`.
    alert_sink: Option<AlertSink>,
    /// FX at the fixing instants of funds that convert at one.
    fx_fixes: HashMap<DateTime<Utc>, FxSnapshot>,
    fx_fixes_tried: Option<DateTime<Utc>>,
    /// Day old intraday points were last thinned.
    thinned_on: Option<NaiveDate>,
    /// When each symbol's daily closes are next due: tomorrow once brought up
    /// to date, sooner after a failed fetch.
    daily_due: HashMap<Symbol, DateTime<Utc>>,
    /// Each fund's intraday series since its valuation instant as last read
    /// for a snapshot, with the store's `intraday_version` then: read again
    /// only after a change, not for every snapshot.
    series_cache: Mutex<HashMap<Isin, CachedSeries>>,
    status: EngineStatus,
}

#[derive(Debug)]
struct CachedSeries {
    r: DateTime<Utc>,
    version: u64,
    points: Vec<IntradayPoint>,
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
        let engine = Engine {
            cfg,
            sources,
            tables,
            funds,
            quotes: HashMap::new(),
            fx_now: FxSnapshot::new(Currency::USD),
            references: HashMap::new(),
            no_underlying: HashMap::new(),
            alert_sink: None,
            fx_fixes: HashMap::new(),
            fx_fixes_tried: None,
            thinned_on: None,
            daily_due: HashMap::new(),
            series_cache: Mutex::default(),
            status: EngineStatus::default(),
        };
        engine.forget_changed_valuations();
        engine
    }

    pub fn set_alert_sink(&mut self, sink: AlertSink) {
        self.alert_sink = Some(sink);
    }

    pub fn status_mut(&mut self) -> &mut EngineStatus {
        &mut self.status
    }

    /// The config the engine runs with.
    pub(crate) fn config(&self) -> &Config {
        &self.cfg
    }

    /// Take how many units of each fund you own from `cfg` (by ISIN),
    /// leaving everything else as it is.
    pub fn set_units(&mut self, cfg: &Config) {
        let units = |isin: &Isin| cfg.funds.iter().find(|f| f.isin == *isin).and_then(|f| f.units);
        for f in &mut self.cfg.funds {
            f.units = units(&f.isin);
        }
        for f in &mut self.funds {
            f.cfg.units = units(&f.cfg.isin);
        }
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
        if self.status.last_update.is_none() {
            self.show_stored(now, publish);
        }
        self.ensure_holdings(now, publish).await;
        let more_work = self.resolve_some(publish).await;
        self.update_navs(now, publish).await;
        self.fit_models(now, publish).await;
        self.update_references(now, publish).await;
        self.update_fx_fixes(now).await;
        self.poll_prices(now, publish).await;
        self.backfill(now, publish).await;
        self.record_finals(now, publish).await;
        self.thin_intraday(now);
        self.update_accuracy(now);
        self.compute_estimates(now);
        self.check_alerts(now);
        self.fit_valuation_points(now, publish).await;
        let more_history = self.load_history(now, publish).await;
        let more_daily = self.load_daily_bars(now, publish).await;
        self.status.activity = None;
        self.status.last_update = Some(now);
        self.status.open_markets = self.open_markets(now);
        StepOutcome {
            more_work: more_work || more_history || more_daily,
        }
    }

    /// Before the first network call: publish what the database already has
    /// (each fund's last NAV, its accuracy history and tuning, its tested
    /// valuation points and today's stored curve), so the window is not empty
    /// while the first update
    /// fetches. The UI shows the curve's last point until a live estimate
    /// replaces it (`FundView::stored_estimate`).
    fn show_stored(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) {
        let today = now.date_naive();
        for i in 0..self.funds.len() {
            if self.funds[i].last_nav.is_none() {
                let isin = self.funds[i].spec.isin;
                self.funds[i].last_nav = self.stored_nav(&isin, today, None);
            }
        }
        self.update_accuracy(now);
        self.load_valuation_fits();
        publish(Arc::new(self.snapshot(now)));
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

    /// A fund's intraday series since its valuation instant `r`.
    fn series(&self, isin: &Isin, r: DateTime<Utc>, now: DateTime<Utc>) -> Vec<IntradayPoint> {
        let store = &self.sources.store;
        let version = store.intraday_version();
        let mut cache = self.series_cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = cache.get(isin)
            && c.r == r
            && c.version == version
        {
            return c.points.clone();
        }
        let points = store.intraday(isin, since_valuation(r, now)).unwrap_or_default();
        cache.insert(
            *isin,
            CachedSeries {
                r,
                version,
                points: points.clone(),
            },
        );
        points
    }

    pub fn snapshot(&self, now: DateTime<Utc>) -> Snapshot {
        let funds = self
            .funds
            .iter()
            .map(|f| {
                let (reference, next) = f.valuation_window(&self.sources.calendar, now);
                let series = reference.map(|r| self.series(&f.spec.isin, r, now)).unwrap_or_default();
                let model_used = f
                    .model
                    .as_ref()
                    .is_some_and(|m| f.snapshot.is_none() || m.model.r_squared >= MIN_MODEL_R2);
                let mut view = FundView {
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
                        reweighted: s
                            .refresh
                            .newer
                            .as_ref()
                            .filter(|_| s.refresh.applied)
                            .map(|n| (n.source_id.clone(), n.as_of)),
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
                    valuation_fit: f.fit.as_ref().map(|fit| ValuationFitView {
                        current: f.setting(),
                        fit: fit.clone(),
                    }),
                    owned: None,
                    unit_price: None,
                };
                let rate = self.fx_now.rate(f.spec.nav_currency, self.cfg.base_currency);
                let (returns, stored) = match (&view.estimate, view.stored_estimate()) {
                    (Some(e), _) => (Some((e.nav_return, e.base_return)), false),
                    (None, Some(p)) => (Some((p.nav_return, p.base_return)), true),
                    (None, None) => (None, false),
                };
                view.owned = owned_view(f.cfg.units, view.last_nav.as_ref(), rate, returns, stored);
                view.unit_price = view.last_nav.as_ref().zip(rate).map(|(n, r)| n.value * r);
                view
            })
            .collect::<Vec<_>>();
        Snapshot {
            portfolio: portfolio_view(&funds),
            funds,
            benchmarks: self.cfg.benchmarks.iter().map(ToString::to_string).collect(),
            status: EngineStatus {
                sources: self.sources.health.lock().map(|h| h.list()).unwrap_or_default(),
                ..self.status.clone()
            },
        }
    }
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
    fn snapshots_show_points_stored_since_the_last_one() {
        use fondkoll_data::ResidualPart;

        let dir = tempfile::tempdir().unwrap();
        let toml = format!(
            "data_dir = \"{}\"\n[[fund]]\nisin = \"SE0000538944\"\nname = \"Tech\"\nvaluation_point = \"16:00 Europe/Stockholm\"\n",
            dir.path().display().to_string().replace('\\', "/")
        );
        let cfg = Config::from_toml(&toml).unwrap();
        let e = Engine::new(cfg.clone(), Sources::from_config(&cfg).unwrap());
        let isin: Isin = "SE0000538944".parse().unwrap();
        let point = |ts: &str| IntradayPoint {
            ts: t(ts),
            nav_return: 0.01,
            base_return: 0.01,
            fx_return: 0.0,
            coverage: 1.0,
            confidence: 0.8,
            backfilled: false,
            residual: ResidualPart::default(),
            scale: 1.0,
        };
        let now = t("2026-12-16T12:00:00Z");
        let len = |e: &Engine| e.snapshot(now).funds[0].series.len();
        e.sources
            .store
            .put_intraday(&isin, &[point("2026-12-16T10:00:00Z")])
            .unwrap();
        assert_eq!(len(&e), 1);
        assert_eq!(len(&e), 1);
        e.sources
            .store
            .put_intraday(&isin, &[point("2026-12-16T11:00:00Z")])
            .unwrap();
        assert_eq!(len(&e), 2);
        e.sources.store.delete_estimates(&isin).unwrap();
        assert_eq!(len(&e), 0);
    }

    #[test]
    fn the_first_snapshot_shows_what_is_stored() {
        use fondkoll_core::NavPoint;
        use fondkoll_data::{FinalEstimate, IntradayPoint, ResidualPart};

        let dir = tempfile::tempdir().unwrap();
        let toml = format!(
            r#"
            data_dir = "{}"
            [[fund]]
            isin = "SE0000538944"
            name = "Tech"
            valuation_point = "16:00 Europe/Stockholm"
            "#,
            dir.path().display().to_string().replace('\\', "/")
        );
        let cfg = Config::from_toml(&toml).unwrap();
        let mut e = Engine::new(cfg.clone(), Sources::from_config(&cfg).unwrap());
        let isin: Isin = "SE0000538944".parse().unwrap();
        let store = &e.sources.store;
        let nav = |date: &str, value| NavPoint {
            date: date.parse().unwrap(),
            value,
            currency: Currency::SEK,
        };
        store
            .put_navs(&isin, "test", &[nav("2026-12-11", 100.0), nav("2026-12-14", 101.0)])
            .unwrap();
        store
            .put_final(
                &isin,
                &FinalEstimate {
                    nav_date: "2026-12-14".parse().unwrap(),
                    estimated: 0.009,
                    actual: Some(0.01),
                    confidence: 0.8,
                    coverage: 1.0,
                    residual: ResidualPart::default(),
                    replayed: false,
                    scale: 1.0,
                    no_nav: false,
                },
            )
            .unwrap();
        let point = |ts: &str, r| IntradayPoint {
            ts: t(ts),
            nav_return: r,
            base_return: r,
            fx_return: 0.0,
            coverage: 0.95,
            confidence: 0.7,
            backfilled: false,
            residual: ResidualPart::default(),
            scale: 1.0,
        };
        // Before Monday's 16:00 valuation point, Monday's final exactly at it,
        // then two after it.
        let points = [
            point("2026-12-14T14:00:00Z", 0.03),
            point("2026-12-14T15:00:00Z", 0.042),
            point("2026-12-15T09:00:00Z", 0.01),
            point("2026-12-15T10:00:00Z", 0.02),
        ];
        store.put_intraday(&isin, &points).unwrap();

        let published = std::sync::Mutex::new(Vec::new());
        e.show_stored(t("2026-12-15T11:00:00Z"), &|s| published.lock().unwrap().push(s));

        let published = published.into_inner().unwrap();
        assert_eq!(published.len(), 1, "one snapshot, before any network call");
        let f = &published[0].funds[0];
        assert_eq!(f.last_nav.as_ref().map(|n| n.date), "2026-12-14".parse().ok());
        assert_eq!(f.accuracy.as_ref().map(|a| a.days.len()), Some(1));
        assert!(f.estimate.is_none());
        let stored = f.stored_estimate().expect("the last point since the valuation point");
        assert_eq!(stored.ts, t("2026-12-15T10:00:00Z"));
        assert_eq!(f.series.len(), 2, "the point before the valuation point is not today's");
        assert_eq!(
            f.series[0].ts,
            t("2026-12-15T09:00:00Z"),
            "the point at the valuation point is yesterday's final"
        );
    }

    #[test]
    fn set_units_keeps_the_estimate() {
        use fondkoll_core::NavPoint;
        use fondkoll_data::ResidualPart;

        let dir = tempfile::tempdir().unwrap();
        let toml = format!(
            "data_dir = \"{}\"\n[[fund]]\nisin = \"SE0000538944\"\nname = \"Tech\"\nvaluation_point = \"16:00 Europe/Stockholm\"\n",
            dir.path().display().to_string().replace('\\', "/")
        );
        let cfg = Config::from_toml(&toml).unwrap();
        let mut e = Engine::new(cfg.clone(), Sources::from_config(&cfg).unwrap());
        let isin: Isin = "SE0000538944".parse().unwrap();
        let nav = NavPoint {
            date: "2026-12-14".parse().unwrap(),
            value: 101.0,
            currency: Currency::SEK,
        };
        e.sources.store.put_navs(&isin, "test", &[nav]).unwrap();
        let point = IntradayPoint {
            ts: t("2026-12-15T10:00:00Z"),
            nav_return: 0.02,
            base_return: 0.02,
            fx_return: 0.0,
            coverage: 0.95,
            confidence: 0.7,
            backfilled: false,
            residual: ResidualPart::default(),
            scale: 1.0,
        };
        e.sources.store.put_intraday(&isin, &[point]).unwrap();
        e.show_stored(t("2026-12-15T11:00:00Z"), &|_| {});

        let s = e.snapshot(t("2026-12-15T11:00:00Z"));
        assert!(s.funds[0].owned.is_none());
        assert!(s.portfolio.is_none());

        let with_units = Config::from_toml(&format!("{toml}units = 10\n")).unwrap();
        assert!(e.config().same_except_units(&with_units));
        e.set_units(&with_units);

        let s = e.snapshot(t("2026-12-15T11:00:00Z"));
        let f = &s.funds[0];
        assert!(f.stored_estimate().is_some(), "the stored estimate is kept");
        let o = f.owned.as_ref().expect("units given");
        assert_eq!(o.units, 10.0);
        assert!((o.value_then.unwrap() - 1010.0).abs() < 1e-6);
        assert!((o.gain.unwrap() - 20.2).abs() < 1e-6);
        assert!(o.stored);
        assert!((f.unit_price.unwrap() - 101.0).abs() < 1e-9);
        let p = s.portfolio.as_ref().unwrap();
        assert_eq!((p.covered, p.owned), (1, 1));
        assert!(p.stored);
        assert_eq!(e.config().funds[0].units, Some(10.0));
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
