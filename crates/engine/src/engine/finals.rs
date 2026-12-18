//! Final estimates per valuation day (recorded or replayed from bars) and accuracy tuning.

use super::*;

impl Engine {
    /// Once a day, thin intraday estimates older than `INTRADAY_FULL_DAYS` to
    /// one point per `INTRADAY_THIN_SLOT`, so the database stops growing with
    /// every update. Curves and finals need no more than that.
    pub(super) fn thin_intraday(&mut self, now: DateTime<Utc>) {
        let today = now.date_naive();
        if self.thinned_on == Some(today) {
            return;
        }
        self.thinned_on = Some(today);
        let before = now - TimeDelta::days(INTRADAY_FULL_DAYS);
        match self.sources.store.thin_intraday(before, INTRADAY_THIN_SLOT) {
            Ok(0) => {}
            Ok(n) => tracing::info!(
                deleted = n,
                "thinned intraday estimates older than {INTRADAY_FULL_DAYS} days"
            ),
            Err(e) => tracing::warn!("database: {e}"),
        }
    }

    /// Record the final estimate of each past valuation day that has none:
    /// the last intraday point just before the valuation instant, or, when
    /// Fondkoll was not running then, an estimate replayed from bars with
    /// today's holdings: 15-minute bars where Yahoo has them (about 12
    /// weeks), hourly bars before that.
    pub(super) async fn record_finals(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) {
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
        let fine = match self.fetch_bars(&list, INTRADAY_RANGE_DAYS, Interval::M15).await {
            Ok(b) => b,
            Err(e) => {
                self.error(format!("replaying past estimates: {e}"));
                return;
            }
        };
        // Days before the 15-minute bars start are replayed from hourly bars.
        let fine_from: HashMap<usize, Option<DateTime<Utc>>> = jobs
            .iter()
            .map(|(i, _)| (*i, fine_start(&fine, &Self::own_symbols(&self.funds[*i]))))
            .collect();
        let needs_coarse = jobs
            .iter()
            .any(|(i, days)| days.iter().any(|d| fine_from[i].is_none_or(|s| d.prev < s)));
        let coarse = if needs_coarse {
            self.fetch_bars(&list, REPLAY_DAYS as u32 + 3, Interval::H1)
                .await
                .unwrap_or_else(|e| {
                    tracing::warn!("hourly bars for replay: {e}");
                    HashMap::new()
                })
        } else {
            HashMap::new()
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
                let (bars, interval) = if fine_from[&i].is_some_and(|s| prev >= s) {
                    (&fine, Interval::M15)
                } else {
                    (&coarse, Interval::H1)
                };
                let Some(start) = ReplayStart::new(bars, prev, &currencies, &wanted, f.cfg.fx_fixing) else {
                    continue;
                };
                let ctx = start.context(self, f, at);
                // The day's curve: an estimate at each bar end of the fund's
                // own listings.
                let mut times: BTreeSet<DateTime<Utc>> = bar_ends(bars, &own, interval)
                    .filter(|t| *t > prev && *t < at)
                    .collect();
                times.insert(at);
                for t in times {
                    if let Ok(Some(view)) = ctx.estimate(&HistoricalPrices::new(bars, t, &currencies), t) {
                        curve.push(model::point(&view, t, true));
                    }
                }
                if !needs_final {
                    continue;
                }
                match ctx.estimate(&HistoricalPrices::new(bars, at, &currencies), at) {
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
    pub(super) fn own_symbols(f: &FundState) -> Vec<Symbol> {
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

    /// Fill in published returns for final estimates and re-tune each fund
    /// from its accuracy history.
    pub(super) fn update_accuracy(&mut self, now: DateTime<Utc>) {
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
}

/// What replaying a past day starts from: prices and FX at the previous
/// valuation instant `R`, and FX at the fixings around it, all from bars.
pub(super) struct ReplayStart {
    r: DateTime<Utc>,
    reference: ReferenceData,
    /// FX at the last fixing at or before `R`, and the next fixing with its FX.
    fixes: Option<(FxSnapshot, DateTime<Utc>, FxSnapshot)>,
}

impl ReplayStart {
    /// `None` when the bars do not reach back to `r`.
    pub(super) fn new(
        bars: &HashMap<Symbol, PriceHistory>,
        r: DateTime<Utc>,
        currencies: &HashSet<Currency>,
        wanted: &[Symbol],
        fx_fixing: Option<FxFixing>,
    ) -> Option<Self> {
        let before = HistoricalPrices::new(bars, r, currencies);
        let reference = ReferenceData {
            prices: wanted
                .iter()
                .map(|s| (s.clone(), before.observe(s).map(|o| o.price)))
                .collect(),
            fx: before.fx.clone(),
            fx_tried: currencies.clone(),
        };
        if reference.prices.values().all(Option::is_none) {
            return None;
        }
        let fixes = fx_fixing.and_then(|fix| {
            let start = fix.at_or_before(r)?;
            let end = fix.after(r)?;
            Some((
                HistoricalPrices::new(bars, start, currencies).fx,
                end,
                HistoricalPrices::new(bars, end, currencies).fx,
            ))
        });
        Some(ReplayStart { r, reference, fixes })
    }

    /// The model context for fund `f` replayed from this start to the
    /// valuation instant `next`.
    pub(super) fn context<'a>(&'a self, engine: &'a Engine, f: &'a FundState, next: DateTime<Utc>) -> ModelContext<'a> {
        ModelContext {
            fund: f,
            reference: &self.reference,
            r: self.r,
            next: Some(next),
            base_currency: engine.cfg.base_currency,
            proxies: &engine.tables.proxies,
            calendar: &*engine.sources.calendar,
            fx_fix: self.fixes.as_ref().map(|(start, end, end_fx)| FxFix {
                start,
                end: Some((*end, end_fx)),
            }),
        }
    }
}

/// When the 15-minute bars of a fund's own listings start: the median of
/// their first bars, so one recent listing does not push it later. `None`
/// when none of them has 15-minute bars.
pub(super) fn fine_start(bars: &HashMap<Symbol, PriceHistory>, own: &[Symbol]) -> Option<DateTime<Utc>> {
    let mut firsts: Vec<DateTime<Utc>> = own
        .iter()
        .filter_map(|s| bars.get(s))
        .filter(|h| h.interval == Interval::M15)
        .filter_map(|h| h.bars.first().map(|b| b.ts))
        .collect();
    firsts.sort_unstable();
    firsts.get(firsts.len() / 2).copied()
}
