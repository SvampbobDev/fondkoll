//! Official NAVs, the whole-fund proxy regression and the long NAV history.

use super::*;
use crate::view::daily_currency_key;

impl Engine {
    pub(super) async fn update_navs(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) {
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
    pub(super) fn stored_nav(&self, isin: &Isin, today: NaiveDate, source_id: Option<String>) -> Option<NavInfo> {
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
    pub(super) async fn fit_models(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) {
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

    /// Fetch long NAV history once per fund (one fund per step), for the
    /// history view. Returns whether more funds are waiting.
    pub(super) async fn load_history(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) -> bool {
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

    /// Symbols whose daily closes the history view needs: benchmarks (each
    /// fund's proxies and the configured ones) and, when any NAV or
    /// benchmark currency differs from the base currency, the US dollar
    /// rates of those currencies and of the base currency. A benchmark's
    /// currency is known once its closes are stored.
    pub(super) fn daily_symbols(&self) -> BTreeSet<Symbol> {
        let base = self.cfg.base_currency;
        let benchmarks: BTreeSet<Symbol> = self
            .funds
            .iter()
            .flat_map(|f| f.model.iter().flat_map(|m| m.symbols.clone()))
            .chain(self.cfg.benchmarks.iter().cloned())
            .collect();
        let mut currencies: BTreeSet<Currency> = self.funds.iter().map(|f| f.spec.nav_currency).collect();
        currencies.extend(
            benchmarks
                .iter()
                .filter_map(|s| self.sources.store.meta(&daily_currency_key(s)).ok().flatten())
                .filter_map(|c| c.parse::<Currency>().ok()),
        );
        let mut out = benchmarks;
        if currencies.iter().any(|c| *c != base) {
            out.extend(
                currencies
                    .into_iter()
                    .chain([base])
                    .filter(|x| *x != Currency::USD)
                    .map(|x| fx_symbol(Currency::USD, x)),
            );
        }
        out
    }

    /// Bring one symbol's stored daily closes up to date (`HISTORY_YEARS` on
    /// the first fetch, then the days since the last stored bar), each symbol
    /// once a day, or again after `DAILY_RETRY` when the fetch failed.
    /// Returns whether more symbols are due now.
    pub(super) async fn load_daily_bars(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) -> bool {
        let today = now.date_naive();
        let tomorrow = (today + TimeDelta::days(1)).and_time(chrono::NaiveTime::MIN).and_utc();
        let due: Vec<Symbol> = self
            .daily_symbols()
            .into_iter()
            .filter(|s| self.daily_due.get(s).is_none_or(|t| now >= *t))
            .collect();
        let Some(symbol) = due.first().cloned() else {
            return false;
        };
        self.daily_due.insert(symbol.clone(), tomorrow);
        let key = format!("daily:{symbol}");
        if self.sources.store.meta(&key).ok().flatten() == Some(today.to_string()) {
            return due.len() > 1;
        }
        let last = self.sources.store.last_bar_time(&symbol, Interval::D1).ok().flatten();
        let start = last.map_or(now - TimeDelta::days(365 * HISTORY_YEARS), |t| t - TimeDelta::days(7));
        self.set_activity(Some(format!("Fetching daily prices for {symbol}")), publish);
        match self
            .sources
            .quotes
            .history(&symbol, TimeRange { start, end: now }, Interval::D1)
            .await
        {
            Ok(mut h) if h.interval == Interval::D1 => {
                if let Some(c) = h.currency
                    && let Err(e) = self
                        .sources
                        .store
                        .set_meta(&daily_currency_key(&symbol), &c.to_string())
                {
                    tracing::warn!("database: {e}");
                }
                // Today's bar is still moving; it is stored once the day is
                // over where the symbol trades.
                let today_there = h.local_date(now).unwrap_or(today);
                let bars = std::mem::take(&mut h.bars);
                h.bars = bars
                    .into_iter()
                    .filter(|b| h.trading_date(b.ts) < today_there)
                    .collect();
                let stored = self.sources.store.put_bars(&h);
                match stored.and_then(|n| {
                    tracing::debug!(%symbol, n, "stored daily closes");
                    self.sources.store.set_meta(&key, &today.to_string())
                }) {
                    Ok(()) => {}
                    Err(e) => tracing::warn!("database: {e}"),
                }
            }
            Ok(h) => tracing::warn!(%symbol, interval = ?h.interval, "daily closes came at another interval"),
            Err(e) => {
                tracing::warn!(%symbol, "daily closes: {e}");
                self.daily_due.insert(symbol, now + DAILY_RETRY);
            }
        }
        due.len() > 1
    }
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use fondkoll_data::{Bar, DataError, QuoteSource, TimeRange};

    use super::*;

    /// Daily closes that fail on the first call.
    struct Flaky {
        calls: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl QuoteSource for Flaky {
        fn id(&self) -> &str {
            "flaky"
        }

        async fn latest(&self, _: &[Symbol]) -> fondkoll_data::Result<Vec<Quote>> {
            Ok(Vec::new())
        }

        async fn history(&self, symbol: &Symbol, range: TimeRange, _: Interval) -> fondkoll_data::Result<PriceHistory> {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                return Err(DataError::RateLimited("test".into()));
            }
            Ok(PriceHistory {
                symbol: symbol.clone(),
                // No currency, so no FX closes join the daily symbols.
                currency: None,
                interval: Interval::D1,
                bars: vec![Bar {
                    ts: range.end - TimeDelta::days(2),
                    close: 100.0,
                }],
            })
        }
    }

    #[tokio::test]
    async fn failed_daily_closes_are_retried_the_same_day() {
        let dir = tempfile::tempdir().unwrap();
        let toml = format!(
            "data_dir = \"{}\"\nbase_currency = \"SEK\"\nbenchmarks = [\"SPY\"]\n[[fund]]\nisin = \"SE0000538944\"\nname = \"Tech\"\nnav_currency = \"SEK\"\n",
            dir.path().display().to_string().replace('\\', "/")
        );
        let cfg = Config::from_toml(&toml).unwrap();
        let mut engine = Engine::new(cfg.clone(), Sources::from_config(&cfg).unwrap());
        let calls = Arc::new(AtomicUsize::new(0));
        engine.sources.quotes = Arc::new(Flaky { calls: calls.clone() });
        let spy = Symbol::new("SPY");
        let stored = |e: &Engine| e.sources.store.last_bar_time(&spy, Interval::D1).unwrap();
        let now: DateTime<Utc> = "2026-12-16T10:00:00Z".parse().unwrap();

        engine.load_daily_bars(now, &|_| {}).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(stored(&engine).is_none());
        // Not again at once, but well before tomorrow.
        engine.load_daily_bars(now + TimeDelta::minutes(1), &|_| {}).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        engine.load_daily_bars(now + TimeDelta::hours(1), &|_| {}).await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(stored(&engine).is_some());
        // Done for the day once it worked.
        engine.load_daily_bars(now + TimeDelta::hours(3), &|_| {}).await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}
