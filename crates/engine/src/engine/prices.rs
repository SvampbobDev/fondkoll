//! Reference prices at the valuation point, and polling live prices and FX.

use super::*;

impl Engine {
    pub(super) async fn update_references(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) {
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
    pub(super) fn load_reference(&self, r: DateTime<Utc>, now: DateTime<Utc>) -> ReferenceData {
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
    pub(super) fn fund_currencies(&self, f: &FundState) -> HashSet<Currency> {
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

    /// FX at the fixings of funds that convert at one (`fx_fixing`): the
    /// last fixing at or before each fund's `R`, and the next one once it
    /// has passed. Read from 5-minute FX bars, at most every `FX_FIX_RETRY`.
    pub(super) async fn update_fx_fixes(&mut self, now: DateTime<Utc>) {
        let mut wanted: BTreeMap<DateTime<Utc>, HashSet<Currency>> = BTreeMap::new();
        for f in &self.funds {
            let Some(fix) = f.cfg.fx_fixing else { continue };
            let (Some(r), _) = f.valuation_window(&self.sources.calendar, now) else {
                continue;
            };
            let currencies = self.fund_currencies(f);
            let instants = [fix.at_or_before(r), fix.after(r).filter(|e| *e + FX_FIX_DELAY <= now)];
            for t in instants.into_iter().flatten() {
                wanted.entry(t).or_default().extend(currencies.iter().copied());
            }
        }
        self.fx_fixes.retain(|t, _| wanted.contains_key(t));
        let missing: Vec<(DateTime<Utc>, HashSet<Currency>)> = wanted
            .into_iter()
            .filter(|(t, cs)| {
                !self
                    .fx_fixes
                    .get(t)
                    .is_some_and(|fx| cs.iter().all(|c| fx.contains(*c)))
            })
            .collect();
        let Some(oldest) = missing.first().map(|(t, _)| *t) else {
            return;
        };
        if self.fx_fixes_tried.is_some_and(|t| now - t < FX_FIX_RETRY) {
            return;
        }
        self.fx_fixes_tried = Some(now);
        let currencies: HashSet<Currency> = missing.iter().flat_map(|(_, cs)| cs.iter().copied()).collect();
        let symbols: Vec<Symbol> = currencies
            .iter()
            .filter(|c| **c != Currency::USD)
            .map(|c| fx_symbol(Currency::USD, *c))
            .collect();
        let days = u32::try_from((now - oldest).num_days() + 2).unwrap_or(u32::MAX);
        match self.sources.quotes.recent(&symbols, days, Interval::M5).await {
            Ok(hs) => {
                let bars: HashMap<Symbol, PriceHistory> = hs.into_iter().map(|h| (h.symbol.clone(), h)).collect();
                for (t, cs) in missing {
                    let fx = HistoricalPrices::new(&bars, t, &cs).fx;
                    tracing::debug!(at = %t, "FX at fixing");
                    self.fx_fixes.insert(t, fx);
                }
            }
            Err(e) => tracing::warn!("FX at fixings: {e}"),
        }
    }

    // ---------------------------------------------------------------- live prices

    pub(super) fn should_poll(&self, symbol: &Symbol, mic: Option<&str>, now: DateTime<Utc>) -> bool {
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

    pub(super) async fn poll_prices(&mut self, now: DateTime<Utc>, publish: &dyn Fn(Arc<Snapshot>)) {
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
