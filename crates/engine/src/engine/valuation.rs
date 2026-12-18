//! Testing candidate valuation points against the published NAVs, and
//! starting over when a fund's valuation point changes.

use fondkoll_core::valuation_fit::MIN_FIT_DAYS;

use super::finals::{ReplayStart, fine_start};
use super::*;

/// How often a fund's valuation points are tested again.
const FIT_INTERVAL: TimeDelta = TimeDelta::days(7);

fn fit_key(isin: &Isin) -> String {
    format!("valuation_fit:{isin}")
}

impl Engine {
    /// A fund's stored estimates are measured from its valuation instants.
    /// When its valuation point or FX fixing has changed since the last run,
    /// they no longer match: delete them, so its past days are replayed with
    /// the new setting.
    pub(super) fn forget_changed_valuations(&self) {
        let store = &self.sources.store;
        for f in &self.funds {
            let isin = f.spec.isin;
            let key = format!("valuation:{isin}");
            let setting = f.setting().key();
            match store.meta(&key) {
                Ok(Some(was)) if was == setting => continue,
                Ok(Some(was)) => match store.delete_estimates(&isin) {
                    Ok(n) => {
                        tracing::info!(fund = %isin, from = %was, to = %setting, deleted = n,
                            "valuation point changed; past days will be replayed");
                        let _ = store.set_meta(&format!("curve_checked:{isin}"), "");
                    }
                    Err(e) => {
                        tracing::warn!("database: {e}");
                        continue;
                    }
                },
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!("database: {e}");
                    continue;
                }
            }
            if let Err(e) = store.set_meta(&key, &setting) {
                tracing::warn!("database: {e}");
            }
        }
    }

    /// Each fund's stored test result, read once.
    pub(super) fn load_valuation_fits(&mut self) {
        for f in &mut self.funds {
            if !f.fit_loaded {
                f.fit_loaded = true;
                f.fit = self
                    .sources
                    .store
                    .meta(&fit_key(&f.spec.isin))
                    .ok()
                    .flatten()
                    .and_then(|s| ValuationFit::decode(&s));
            }
        }
    }

    /// Test candidate valuation points for one fund whose last test is
    /// missing, a week old, or did not include its current setting. Its
    /// past days (as far as 15-minute bars reach) are replayed at each
    /// candidate without tuning, and each candidate is scored against the
    /// published NAV returns.
    pub(super) async fn fit_valuation_points(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) {
        let today = now.date_naive();
        self.load_valuation_fits();
        let due = |f: &FundState| match &f.fit {
            None => true,
            Some(fit) => fit.get(&f.setting()).is_none() || today - fit.scored_on >= FIT_INTERVAL,
        };
        let Some(i) = self
            .funds
            .iter()
            .position(|f| Self::ready(f) && f.last_nav.is_some() && f.fit_tried != Some(today) && due(f))
        else {
            return;
        };
        self.funds[i].fit_tried = Some(today);
        let f = &self.funds[i];
        let isin = f.spec.isin;
        let navs = match self
            .sources
            .store
            .navs(&isin, today - TimeDelta::days(i64::from(INTRADAY_RANGE_DAYS) + 7))
        {
            Ok(n) if n.len() > MIN_FIT_DAYS => n,
            Ok(_) => return,
            Err(e) => {
                tracing::warn!("database: {e}");
                return;
            }
        };
        let currencies = self.fund_currencies(f);
        let wanted: Vec<Symbol> = f.symbols(&self.tables).into_keys().collect();
        let own = Self::own_symbols(f);
        let list = with_fx(wanted.iter().cloned().collect(), &currencies);
        let name = f.spec.name.clone();
        self.set_activity(Some(format!("Testing valuation points for {name}")), publish);
        let bars = match self.fetch_bars(&list, INTRADAY_RANGE_DAYS, Interval::M15).await {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!(fund = %isin, "bars for testing valuation points: {e}");
                return;
            }
        };
        let Some(start) = fine_start(&bars, &own) else {
            return;
        };
        let until = now - AFTER_CLOSE_GRACE;
        // Consecutive NAVs on days the bars cover, with the published return.
        let days: Vec<(NaiveDate, NaiveDate, f64)> = navs
            .windows(2)
            .filter_map(|w| {
                let r = w[1].value / w[0].value - 1.0;
                (w[0].date > start.date_naive() && r.is_finite() && r.abs() <= MAX_DAILY_RETURN)
                    .then_some((w[0].date, w[1].date, r))
            })
            .collect();

        // Untuned: the tuning was learned at the current setting.
        let tuning = std::mem::take(&mut self.funds[i].tuning);
        let f = &self.funds[i];
        let candidates = Candidate::candidates(f.setting(), f.spec.hedged);
        let estimates: Vec<Vec<Option<f64>>> = candidates
            .iter()
            .map(|c| {
                days.iter()
                    .map(|&(prev_day, day, _)| {
                        let (prev, at) = (c.valuation.instant_on(prev_day), c.valuation.instant_on(day));
                        if at > until {
                            return None;
                        }
                        let s = ReplayStart::new(&bars, prev, &currencies, &wanted, c.fx_fixing)?;
                        s.context(self, f, at)
                            .estimate(&HistoricalPrices::new(&bars, at, &currencies), at)
                            .ok()
                            .flatten()
                            .map(|v| v.nav_return)
                    })
                    .collect()
            })
            .collect();
        self.funds[i].tuning = tuning;

        let actuals: Vec<f64> = days.iter().map(|d| d.2).collect();
        let fit = ValuationFit::score(today, &candidates, &estimates, &actuals, accuracy::OUTLIER);
        let current = self.funds[i].setting();
        tracing::info!(
            fund = %isin,
            days = fit.scores.first().map_or(0, |s| s.days),
            best = %fit.scores.first().map(|s| format!("{} (R² {:.2})", s.candidate, s.r_squared)).unwrap_or_default(),
            current = %fit.get(&current).map(|s| format!("{} (R² {:.2})", s.candidate, s.r_squared)).unwrap_or_default(),
            "tested valuation points"
        );
        if let Err(e) = self.sources.store.set_meta(&fit_key(&isin), &fit.encode()) {
            tracing::warn!("database: {e}");
        }
        self.funds[i].fit = Some(fit);
    }
}

#[cfg(test)]
mod tests {
    use fondkoll_data::{FinalEstimate, ResidualPart};

    use super::*;

    fn engine(dir: &std::path::Path, valuation: &str) -> Engine {
        let toml = format!(
            r#"
            data_dir = "{}"
            [[fund]]
            isin = "SE0000538944"
            name = "Tech"
            valuation_point = "{valuation}"
            "#,
            dir.display().to_string().replace('\\', "/")
        );
        let cfg = Config::from_toml(&toml).unwrap();
        Engine::new(cfg.clone(), Sources::from_config(&cfg).unwrap())
    }

    #[test]
    fn a_changed_valuation_point_deletes_the_old_estimates() {
        let dir = tempfile::tempdir().unwrap();
        let isin: Isin = "SE0000538944".parse().unwrap();
        let day: NaiveDate = "2026-12-11".parse().unwrap();
        let final_estimate = FinalEstimate {
            nav_date: day,
            estimated: 0.01,
            actual: Some(0.012),
            confidence: 0.8,
            coverage: 1.0,
            residual: ResidualPart::default(),
            replayed: true,
            scale: 1.0,
            no_nav: false,
        };
        let since = day - TimeDelta::days(1);

        let e = engine(dir.path(), "16:00 Europe/Stockholm");
        e.sources.store.put_final(&isin, &final_estimate).unwrap();
        drop(e);
        // Same setting: kept.
        let e = engine(dir.path(), "16:00 Europe/Stockholm");
        assert_eq!(e.sources.store.finals(&isin, since).unwrap().len(), 1);
        drop(e);
        // New setting: deleted, to be replayed.
        let e = engine(dir.path(), "close 23:00 Europe/Stockholm");
        assert!(e.sources.store.finals(&isin, since).unwrap().is_empty());
        assert_eq!(
            e.sources.store.meta("valuation:SE0000538944").unwrap().as_deref(),
            Some("close 23:00 Europe/Stockholm|")
        );
    }
}
