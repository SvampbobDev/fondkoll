//! Desktop alerts: an estimate that moves past a threshold, and a published
//! NAV that differs a lot from the final estimate (`[alerts]` in the config).

use super::*;

/// NAVs older than this are not alerted on (e.g. when alerts are first
/// turned on, or after a long break).
const NAV_ALERT_MAX_AGE: TimeDelta = TimeDelta::days(4);

impl Engine {
    /// Send each alert once: per fund and valuation window for the
    /// estimate, per fund and NAV date for the NAV. What was sent is kept in
    /// `meta`, so a restart does not repeat it.
    pub(super) fn check_alerts(&mut self, now: DateTime<Utc>) {
        let Some(sink) = self.alert_sink.clone() else {
            return;
        };
        let alerts = self.cfg.alerts.clone();
        for f in &self.funds {
            let isin = f.spec.isin;
            if let Some(threshold) = alerts.estimate_move
                && let Some(e) = &f.estimate
                && e.nav_return.abs() * 100.0 >= threshold
                && let (Some(r), _) = f.valuation_window(&self.sources.calendar, now)
            {
                let key = format!("alert_move:{isin}");
                if self.claim(&key, &r.to_rfc3339()) {
                    sink(Alert::EstimateMove {
                        fund: f.spec.name.clone(),
                        nav_return: e.nav_return,
                        coverage: e.coverage,
                    });
                }
            }
            if let Some(threshold) = alerts.nav_difference
                && let Some(last) = f.finals.iter().rev().find(|x| x.actual.is_some())
                && let Some(actual) = last.actual
                && last.nav_date >= (now - NAV_ALERT_MAX_AGE).date_naive()
            {
                let key = format!("alert_nav:{isin}");
                let differs = (actual - last.estimated).abs() * 100.0 >= threshold;
                // Every new NAV is recorded, so an old one is not alerted on later.
                if self.claim(&key, &last.nav_date.to_string()) && differs {
                    sink(Alert::NavDiffers {
                        fund: f.spec.name.clone(),
                        nav_date: last.nav_date,
                        nav_return: actual,
                        estimated: last.estimated,
                    });
                }
            }
        }
    }

    /// Record `value` under `key`; false if it was already recorded (or the
    /// database cannot say), so nothing is sent twice.
    fn claim(&self, key: &str, value: &str) -> bool {
        match self.sources.store.meta(key) {
            Ok(Some(v)) if v.as_str() >= value => false,
            Ok(_) => match self.sources.store.set_meta(key, value) {
                Ok(()) => true,
                Err(e) => {
                    tracing::warn!("database: {e}");
                    false
                }
            },
            Err(e) => {
                tracing::warn!("database: {e}");
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use fondkoll_data::ResidualPart;

    use super::*;

    fn final_on(day: NaiveDate, estimated: f64, actual: f64) -> FinalEstimate {
        FinalEstimate {
            nav_date: day,
            estimated,
            actual: Some(actual),
            confidence: 0.8,
            coverage: 1.0,
            residual: ResidualPart::default(),
            replayed: false,
            scale: 1.0,
            no_nav: false,
        }
    }

    #[test]
    fn nav_alert_is_sent_once_per_nav() {
        let dir = tempfile::tempdir().unwrap();
        let toml = format!(
            r#"
            data_dir = "{}"
            [alerts]
            nav_difference = 1.0
            [[fund]]
            isin = "SE0000538944"
            name = "Tech"
            "#,
            dir.path().display().to_string().replace('\\', "/")
        );
        let cfg = Config::from_toml(&toml).unwrap();
        let mut engine = Engine::new(cfg.clone(), Sources::from_config(&cfg).unwrap());
        let sent: Arc<Mutex<Vec<Alert>>> = Arc::default();
        let log = sent.clone();
        engine.set_alert_sink(Arc::new(move |a| log.lock().unwrap().push(a)));
        let now: DateTime<Utc> = "2026-12-14T12:00:00Z".parse().unwrap();
        let day = |s: &str| s.parse::<NaiveDate>().unwrap();

        // A small difference is not alerted, but the NAV counts as seen.
        engine.funds[0].finals = vec![final_on(day("2026-12-10"), 0.010, 0.012)];
        engine.check_alerts(now);
        assert!(sent.lock().unwrap().is_empty());

        // A large one is alerted once.
        engine.funds[0].finals.push(final_on(day("2026-12-11"), 0.010, 0.025));
        engine.check_alerts(now);
        engine.check_alerts(now);
        let got = sent.lock().unwrap().clone();
        assert_eq!(got.len(), 1);
        match &got[0] {
            Alert::NavDiffers {
                fund,
                nav_date,
                nav_return,
                estimated,
            } => {
                assert_eq!(fund, "Tech");
                assert_eq!(*nav_date, day("2026-12-11"));
                assert!((nav_return - 0.025).abs() < 1e-12, "{nav_return}");
                assert!((estimated - 0.010).abs() < 1e-12, "{estimated}");
            }
            other => panic!("expected a NAV alert, got {other:?}"),
        }

        // Old NAVs are not alerted on.
        let mut stale = Engine::new(cfg.clone(), Sources::from_config(&cfg).unwrap());
        let log = sent.clone();
        stale.set_alert_sink(Arc::new(move |a| log.lock().unwrap().push(a)));
        stale.funds[0].finals = vec![final_on(day("2026-12-01"), 0.0, 0.05)];
        stale.check_alerts(now);
        assert_eq!(sent.lock().unwrap().len(), 1);
    }
}
