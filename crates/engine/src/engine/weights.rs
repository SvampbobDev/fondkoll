//! Newer weights for a filing's largest holdings: Avanza's list is fetched
//! with each filing and kept inside it, the fund uses the mix when its
//! `fresher_weights` setting is on, and its past days are replayed when the
//! weights it uses switch between the mix and the filing's own.

use fondkoll_core::{NewerWeights, SourceKind, WeightRefresh};
use fondkoll_data::avanza::SOURCE_ID as NEWER_SOURCE;

use super::*;

/// Store key for the weights a fund's stored estimates were made with:
/// `on` (the mix) or `off` (the filing's own; also when missing).
fn meta_key(isin: &Isin) -> String {
    format!("fresher_weights:{isin}")
}

/// The holdings a fund estimates with: the filing re-weighted to its newer
/// list when `on` and there is a newer list, else the snapshot as it is.
pub(super) fn effective(mut raw: HoldingsSnapshot, on: bool) -> HoldingsSnapshot {
    raw.refresh.applied = false;
    if on
        && raw.source == SourceKind::Regulatory
        && let Some(mixed) = raw.reweighted()
    {
        return mixed;
    }
    raw
}

/// A filing not yet checked for a newer list (stored before there was one).
pub(super) fn needs_newer(snap: &HoldingsSnapshot) -> bool {
    snap.source == SourceKind::Regulatory && !snap.refresh.checked
}

/// Date of the newer list a snapshot carries.
pub(super) fn newer_as_of(snap: &HoldingsSnapshot) -> Option<NaiveDate> {
    snap.refresh.newer.as_ref().map(|n| n.as_of)
}

impl Engine {
    /// Look for Avanza's list of the largest holdings of fund `i` and keep
    /// it inside its filing `snap`. When Avanza fails, `previous` (what the
    /// same filing had) is kept, and the check is repeated with the next
    /// holdings check.
    pub(super) async fn attach_newer(&self, i: usize, snap: &mut HoldingsSnapshot, previous: Option<&WeightRefresh>) {
        if snap.source != SourceKind::Regulatory {
            return;
        }
        let query = self.funds[i].cfg.query();
        let result = self.sources.holdings.fetch(&query, &[NEWER_SOURCE.to_owned()]).await;
        let failed = result.attempts.iter().find_map(|a| match &a.outcome {
            AttemptOutcome::Failed(e) => Some(e.clone()),
            _ => None,
        });
        snap.refresh = match (result.snapshot, failed) {
            (Some(list), _) => WeightRefresh {
                checked: true,
                newer: Some(NewerWeights {
                    source_id: list.source_id,
                    as_of: list.as_of,
                    holdings: list.holdings,
                }),
                applied: false,
            },
            (None, Some(e)) => {
                tracing::warn!(fund = %snap.fund, "newer weights from {NEWER_SOURCE}: {e}");
                previous
                    .cloned()
                    .map_or_else(WeightRefresh::default, |p| WeightRefresh { applied: false, ..p })
            }
            (None, None) => WeightRefresh {
                checked: true,
                newer: None,
                applied: false,
            },
        };
    }

    /// Note which weights fund `i` now uses. When they differ from those its
    /// stored estimates were made with, delete those of the last `REPLAY_DAYS`,
    /// so those days are replayed with the weights it now uses.
    pub(super) fn note_weights(&mut self, i: usize, at: DateTime<Utc>) {
        let store = &self.sources.store;
        let f = &mut self.funds[i];
        let isin = f.spec.isin;
        let now = if f.snapshot.as_ref().is_some_and(|s| s.refresh.applied) {
            "on"
        } else {
            "off"
        };
        let key = meta_key(&isin);
        let was = match store.meta(&key) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!("database: {e}");
                return;
            }
        };
        if was.as_deref() == Some(now) {
            return;
        }
        if was.as_deref().unwrap_or("off") != now {
            // Only the days that are replayed; older ones were made with the
            // holdings of their own time anyway.
            let from = at.date_naive() - TimeDelta::days(REPLAY_DAYS);
            match store.delete_estimates_from(&isin, from) {
                Ok(n) => {
                    tracing::info!(fund = %isin, weights = now, deleted = n,
                        "newer weights switched; past days will be replayed");
                    let _ = store.set_meta(&format!("curve_checked:{isin}"), "");
                }
                Err(e) => {
                    tracing::warn!("database: {e}");
                    return;
                }
            }
            f.finals_checked = None;
            f.backfilled_for = None;
            f.finals.clear();
            f.windows.clear();
            f.tuning = Tuning::default();
        }
        if let Err(e) = store.set_meta(&key, now) {
            tracing::warn!("database: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use fondkoll_core::{AssetClass, Holding, SourceKind};
    use fondkoll_data::{DataError, FinalEstimate, ResidualPart};

    use super::super::*;

    const FUND: &str = "SE0000538944";
    const A: &str = "US0378331005";
    const B: &str = "US5949181045";
    const C: &str = "US67066G1040";
    /// A fund the filing holds, looked through to its own holdings.
    const INNER: &str = "SE0000709123";

    fn isin(s: &str) -> Isin {
        s.parse().unwrap()
    }

    fn day(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    fn holding(id: &str, weight: f64) -> Holding {
        Holding {
            id: Some(SecurityId::Isin(isin(id))),
            name: id.to_owned(),
            weight,
            currency: Some(Currency::USD),
            country: None,
            asset_class: if id == INNER {
                AssetClass::Fund
            } else {
                AssetClass::Equity
            },
        }
    }

    fn snap(fund: &str, as_of: &str, kind: SourceKind, source_id: &str, holdings: &[(&str, f64)]) -> HoldingsSnapshot {
        HoldingsSnapshot {
            fund: isin(fund),
            as_of: day(as_of),
            source: kind,
            source_id: source_id.into(),
            holdings: holdings.iter().map(|&(id, w)| holding(id, w)).collect(),
            country_weights: Vec::new(),
            refresh: Default::default(),
        }
    }

    /// The filing: A 10 %, B 20 %, C 70 % as of 30 September.
    fn filing() -> HoldingsSnapshot {
        snap(
            FUND,
            "2026-09-30",
            SourceKind::Regulatory,
            "fi_se",
            &[(A, 0.1), (B, 0.2), (C, 0.7)],
        )
    }

    /// Avanza's list as of 30 November: A 30 %, B 10 %.
    fn avanza() -> HoldingsSnapshot {
        snap(
            FUND,
            "2026-11-30",
            SourceKind::Aggregator,
            "avanza",
            &[(A, 0.3), (B, 0.1)],
        )
    }

    /// A holdings source answering from a fixed table, counting its calls.
    struct Fake {
        id: &'static str,
        kind: SourceKind,
        answers: Vec<HoldingsSnapshot>,
        fail: bool,
        calls: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl HoldingsSource for Fake {
        fn id(&self) -> &str {
            self.id
        }

        fn kind(&self) -> SourceKind {
            self.kind
        }

        async fn holdings(&self, fund: &FundQuery) -> fondkoll_data::Result<Option<HoldingsSnapshot>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.fail {
                return Err(DataError::RateLimited("test".into()));
            }
            Ok(self.answers.iter().find(|s| Some(s.fund) == fund.isin).cloned())
        }
    }

    struct Setup {
        engine: Engine,
        filing_calls: Arc<AtomicUsize>,
        avanza_calls: Arc<AtomicUsize>,
    }

    /// An engine whose `fi_se` answers `filings` and whose `avanza` answers
    /// `lists` (or fails), with `extra` appended to the config.
    fn setup(
        dir: &std::path::Path,
        extra: &str,
        filings: Vec<HoldingsSnapshot>,
        lists: Option<Vec<HoldingsSnapshot>>,
    ) -> Setup {
        let toml = format!(
            "data_dir = \"{}\"\n{extra}\n[[fund]]\nisin = \"{FUND}\"\nname = \"Tech\"\nvaluation_point = \"16:00 Europe/Stockholm\"\nholdings = [\"fi_se\"]\n",
            dir.display().to_string().replace('\\', "/")
        );
        let cfg = Config::from_toml(&toml).unwrap();
        let mut engine = Engine::new(cfg.clone(), Sources::from_config(&cfg).unwrap());
        let filing_calls = Arc::new(AtomicUsize::new(0));
        let avanza_calls = Arc::new(AtomicUsize::new(0));
        let kind = filings.first().map_or(SourceKind::Regulatory, |s| s.source);
        engine.sources.holdings = HoldingsChain::new()
            .with(Arc::new(Fake {
                id: "fi_se",
                kind,
                answers: filings,
                fail: false,
                calls: filing_calls.clone(),
            }))
            .with(Arc::new(Fake {
                id: "avanza",
                kind: SourceKind::Aggregator,
                fail: lists.is_none(),
                answers: lists.unwrap_or_default(),
                calls: avanza_calls.clone(),
            }));
        Setup {
            engine,
            filing_calls,
            avanza_calls,
        }
    }

    fn weight(e: &Engine, id: &str) -> f64 {
        let id = SecurityId::Isin(isin(id));
        let s = e.funds[0].snapshot.as_ref().expect("holdings");
        s.holdings
            .iter()
            .find(|h| h.id.as_ref() == Some(&id))
            .map_or(0.0, |h| h.weight)
    }

    fn meta(e: &Engine) -> Option<String> {
        e.sources.store.meta(&format!("fresher_weights:{FUND}")).unwrap()
    }

    fn put_final(e: &Engine) {
        put_final_on(e, Utc::now().date_naive() - TimeDelta::days(7));
    }

    fn put_final_on(e: &Engine, nav_date: NaiveDate) {
        let fin = FinalEstimate {
            nav_date,
            estimated: 0.01,
            actual: Some(0.012),
            confidence: 0.8,
            coverage: 1.0,
            residual: ResidualPart::default(),
            replayed: false,
            scale: 1.0,
            no_nav: false,
        };
        e.sources.store.put_final(&isin(FUND), &fin).unwrap();
    }

    fn finals(e: &Engine) -> usize {
        e.sources.store.finals(&isin(FUND), day("2000-01-01")).unwrap().len()
    }

    async fn run(e: &mut Engine, now: DateTime<Utc>) {
        e.ensure_holdings(now, &|_| {}).await;
    }

    #[tokio::test]
    async fn a_filing_takes_avanzas_newer_weights() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = setup(dir.path(), "", vec![filing()], Some(vec![avanza()]));
        run(&mut s.engine, Utc::now()).await;
        let e = &s.engine;
        assert!((weight(e, A) - 0.3).abs() < 1e-12);
        assert!((weight(e, B) - 0.1).abs() < 1e-12);
        assert!(
            (weight(e, C) - 0.6).abs() < 1e-12,
            "the rest keeps the total: {}",
            weight(e, C)
        );
        let info = e.snapshot(Utc::now()).funds[0].holdings.clone().unwrap();
        assert_eq!(info.reweighted, Some(("avanza".to_owned(), day("2026-11-30"))));
        assert_eq!((info.source_id.as_str(), info.as_of), ("fi_se", day("2026-09-30")));
        let (stored, _) = e.sources.store.latest_holdings(&isin(FUND), None).unwrap().unwrap();
        assert_eq!(stored.source_id, "fi_se", "Avanza's list is kept inside the filing");
        assert!(stored.refresh.checked && !stored.refresh.applied);
        assert_eq!(stored.refresh.newer.map(|n| n.as_of), Some(day("2026-11-30")));
        assert!(
            (stored.holdings[0].weight - 0.1).abs() < 1e-12,
            "the filing's own weights are stored"
        );
        assert_eq!(meta(e).as_deref(), Some("on"));
    }

    #[tokio::test]
    async fn off_uses_the_filings_own_weights() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = setup(
            dir.path(),
            "[defaults]\nfresher_weights = false",
            vec![filing()],
            Some(vec![avanza()]),
        );
        run(&mut s.engine, Utc::now()).await;
        let e = &s.engine;
        assert!((weight(e, A) - 0.1).abs() < 1e-12);
        assert!((weight(e, C) - 0.7).abs() < 1e-12);
        assert_eq!(
            e.snapshot(Utc::now()).funds[0].holdings.clone().unwrap().reweighted,
            None
        );
        let (stored, _) = e.sources.store.latest_holdings(&isin(FUND), None).unwrap().unwrap();
        assert!(stored.refresh.newer.is_some(), "kept, so turning it on needs no fetch");
        assert_ne!(meta(e).as_deref(), Some("on"));
    }

    #[tokio::test]
    async fn switching_replays_past_days() {
        let dir = tempfile::tempdir().unwrap();
        let mut on = setup(dir.path(), "", vec![filing()], Some(vec![avanza()]));
        put_final(&on.engine);
        run(&mut on.engine, Utc::now()).await;
        assert_eq!(finals(&on.engine), 0, "first use: past days are replayed with the mix");
        put_final(&on.engine);
        run(&mut on.engine, Utc::now()).await;
        assert_eq!(finals(&on.engine), 1, "no second replay while nothing changes");
        drop(on);

        let mut off = setup(
            dir.path(),
            "[defaults]\nfresher_weights = false",
            vec![filing()],
            Some(vec![avanza()]),
        );
        run(&mut off.engine, Utc::now()).await;
        assert_eq!(
            off.filing_calls.load(Ordering::SeqCst),
            0,
            "the stored filing is recent"
        );
        assert!((weight(&off.engine, A) - 0.1).abs() < 1e-12);
        assert_eq!(finals(&off.engine), 0, "switched off: replayed again");
        assert_eq!(meta(&off.engine).as_deref(), Some("off"));
        drop(off);

        let fund_on = "[defaults]\nfresher_weights = false";
        let mut back = setup(dir.path(), fund_on, vec![filing()], Some(vec![avanza()]));
        back.engine.cfg.funds[0].fresher_weights = Some(true);
        back.engine.funds[0].cfg.fresher_weights = Some(true);
        put_final(&back.engine);
        run(&mut back.engine, Utc::now()).await;
        assert!((weight(&back.engine, A) - 0.3).abs() < 1e-12, "on for this fund alone");
        assert_eq!(finals(&back.engine), 0);
        assert_eq!(
            back.avanza_calls.load(Ordering::SeqCst),
            0,
            "Avanza's stored list is used"
        );
    }

    #[tokio::test]
    async fn switching_keeps_days_older_than_the_replay() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = setup(dir.path(), "", vec![filing()], Some(vec![avanza()]));
        let today = Utc::now().date_naive();
        put_final_on(&s.engine, today - TimeDelta::days(REPLAY_DAYS + 30));
        put_final_on(&s.engine, today - TimeDelta::days(7));
        run(&mut s.engine, Utc::now()).await;
        let left = s.engine.sources.store.finals(&isin(FUND), day("2000-01-01")).unwrap();
        assert_eq!(
            left.iter().map(|f| f.nav_date).collect::<Vec<_>>(),
            vec![today - TimeDelta::days(REPLAY_DAYS + 30)],
            "only the days that are replayed are deleted"
        );
    }

    #[tokio::test]
    async fn only_filings_are_reweighted() {
        let dir = tempfile::tempdir().unwrap();
        let mut own = filing();
        own.source = SourceKind::Manual;
        let mut s = setup(dir.path(), "", vec![own], Some(vec![avanza()]));
        put_final(&s.engine);
        run(&mut s.engine, Utc::now()).await;
        assert_eq!(s.avanza_calls.load(Ordering::SeqCst), 0);
        assert!((weight(&s.engine, A) - 0.1).abs() < 1e-12);
        assert_eq!(finals(&s.engine), 1, "nothing replayed");
        assert_ne!(meta(&s.engine).as_deref(), Some("on"));
    }

    #[tokio::test]
    async fn a_filing_stored_before_this_change_gets_avanzas_list() {
        let dir = tempfile::tempdir().unwrap();
        let s = setup(dir.path(), "", vec![filing()], Some(vec![avanza()]));
        s.engine.sources.store.put_holdings(&filing()).unwrap();
        drop(s);
        let mut s = setup(dir.path(), "", vec![filing()], Some(vec![avanza()]));
        run(&mut s.engine, Utc::now()).await;
        assert_eq!(
            s.filing_calls.load(Ordering::SeqCst),
            0,
            "the filing itself is not fetched again"
        );
        assert_eq!(s.avanza_calls.load(Ordering::SeqCst), 1);
        assert!((weight(&s.engine, A) - 0.3).abs() < 1e-12);
    }

    #[tokio::test]
    async fn a_failed_avanza_check_keeps_the_last_list() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = setup(dir.path(), "", vec![filing()], Some(vec![avanza()]));
        run(&mut s.engine, Utc::now()).await;
        drop(s);
        let mut s = setup(dir.path(), "", vec![filing()], None);
        // Two days on, the filing is checked again and Avanza fails.
        run(&mut s.engine, Utc::now() + TimeDelta::days(2)).await;
        assert_eq!(s.filing_calls.load(Ordering::SeqCst), 1);
        assert_eq!(s.avanza_calls.load(Ordering::SeqCst), 1);
        assert!((weight(&s.engine, A) - 0.3).abs() < 1e-12, "still the mix");
        let (stored, _) = s
            .engine
            .sources
            .store
            .latest_holdings(&isin(FUND), None)
            .unwrap()
            .unwrap();
        assert!(stored.refresh.newer.is_some(), "the stored list is not lost");
    }

    #[tokio::test]
    async fn the_mix_comes_before_look_through() {
        let dir = tempfile::tempdir().unwrap();
        // The filing holds INNER 50 % and A 50 %; Avanza lists A 60 %, INNER 30 %.
        let filing = snap(
            FUND,
            "2026-09-30",
            SourceKind::Regulatory,
            "fi_se",
            &[(INNER, 0.5), (A, 0.5)],
        );
        let inner = snap(INNER, "2026-09-30", SourceKind::Regulatory, "fi_se", &[(B, 1.0)]);
        let list = snap(
            FUND,
            "2026-11-30",
            SourceKind::Aggregator,
            "avanza",
            &[(A, 0.6), (INNER, 0.3)],
        );
        let mut s = setup(dir.path(), "", vec![filing, inner], Some(vec![list]));
        run(&mut s.engine, Utc::now()).await;
        // Mixed first: INNER 30 % is looked through to B 30 %.
        assert!((weight(&s.engine, A) - 0.6).abs() < 1e-12);
        assert!(
            (weight(&s.engine, B) - 0.3).abs() < 1e-12,
            "B: {}",
            weight(&s.engine, B)
        );
        assert_eq!(weight(&s.engine, INNER), 0.0);
    }
}
