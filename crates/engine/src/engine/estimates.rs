//! Live estimates, and backfilling the intraday series from historical bars.

use super::*;

impl Engine {
    /// Whether a fund has what an estimate needs: holdings fully looked up,
    /// or a proxy model.
    pub(super) fn ready(f: &FundState) -> bool {
        f.pending.is_empty() && (f.snapshot.is_some() || f.model.is_some())
    }

    pub(super) fn context(&self, i: usize, now: DateTime<Utc>) -> Result<Option<ModelContext<'_>>, String> {
        let f = &self.funds[i];
        let (Some(r), next) = f.valuation_window(&self.sources.calendar, now) else {
            return Err("no valuation point in the last 30 days".into());
        };
        let Some(reference) = self.references.get(&r) else {
            return Ok(None);
        };
        // Without FX at the last fixing the estimate falls back to FX at R.
        let fx_fix = f.cfg.fx_fixing.and_then(|fix| {
            let start = self.fx_fixes.get(&fix.at_or_before(r)?)?;
            let end = fix.after(r).and_then(|e| self.fx_fixes.get(&e).map(|fx| (e, fx)));
            Some(FxFix { start, end })
        });
        Ok(Some(ModelContext {
            fund: f,
            reference,
            r,
            next,
            base_currency: self.cfg.base_currency,
            proxies: &self.tables.proxies,
            calendar: &*self.sources.calendar,
            fx_fix,
        }))
    }

    pub(super) fn compute_estimates(&mut self, now: DateTime<Utc>) {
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
    pub(super) async fn backfill(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) {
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
                .intraday(&f.spec.isin, since_valuation(r, now))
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
    pub(super) async fn fetch_bars(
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
}
