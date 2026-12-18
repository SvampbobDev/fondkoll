//! Holdings: from the store or the source chain, looking through funds of funds, and
//! resolving holdings to symbols.

use super::*;

impl Engine {
    pub(super) async fn ensure_holdings(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) {
        for i in 0..self.funds.len() {
            let isin = self.funds[i].spec.isin;
            if self.funds[i].snapshot.is_none() {
                match self.sources.store.latest_holdings(&isin, None) {
                    Ok(Some((mut snap, fetched))) => {
                        if weights::needs_newer(&snap) {
                            self.attach_newer(i, &mut snap, None).await;
                            if snap.refresh.checked
                                && let Err(e) = self.sources.store.put_holdings(&snap)
                            {
                                tracing::warn!("database: {e}");
                            }
                        }
                        let on = self.cfg.fresher_weights(&self.funds[i].cfg);
                        let snap = self.look_through(weights::effective(snap, on), now, publish).await;
                        self.funds[i].set_snapshot(snap, &self.tables);
                        self.funds[i].holdings_checked = Some(fetched);
                        self.note_weights(i, now);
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
                Some(mut snap) => {
                    let same_filing = |s: &&HoldingsSnapshot| s.as_of == snap.as_of && s.source_id == snap.source_id;
                    let previous = self.funds[i]
                        .snapshot
                        .as_ref()
                        .filter(same_filing)
                        .map(|s| s.refresh.clone());
                    self.attach_newer(i, &mut snap, previous.as_ref()).await;
                    if let Err(e) = self.sources.store.put_holdings(&snap) {
                        tracing::warn!("database: {e}");
                    }
                    let fund = &mut self.funds[i];
                    fund.holdings_checked = Some(now);
                    fund.problem = None;
                    let changed = fund.snapshot.as_ref().is_none_or(|s| {
                        s.as_of != snap.as_of
                            || s.source_id != snap.source_id
                            || weights::newer_as_of(s) != weights::newer_as_of(&snap)
                    });
                    if changed {
                        tracing::info!(fund = %isin, source = %snap.source_id, as_of = %snap.as_of, n = snap.holdings.len(),
                            newer = ?weights::newer_as_of(&snap), "new holdings");
                        let on = self.cfg.fresher_weights(&self.funds[i].cfg);
                        let snap = self.look_through(weights::effective(snap, on), now, publish).await;
                        self.funds[i].set_snapshot(snap, &self.tables);
                        self.note_weights(i, now);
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
    pub(super) async fn look_through(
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
    pub(super) async fn underlying(&mut self, isin: Isin, now: DateTime<Utc>) -> Option<HoldingsSnapshot> {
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

    pub(super) async fn resolve_some(&mut self, publish: &dyn Fn(Arc<Snapshot>)) -> bool {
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
}
