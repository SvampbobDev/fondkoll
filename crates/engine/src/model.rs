//! From holdings, reference prices and current prices to an estimate.
//!
//! Each holding gets the best signal available, in this order:
//!
//! 1. its own listing, once it has traded since the reference `R` (live);
//! 2. closed, if its market stays closed from `R` until the next valuation
//!    instant (a holiday): the NAV keeps it at its last close, so neither an
//!    ADR nor a proxy trading meanwhile moves it;
//! 3. an alternative listing (ADR/GDR) that has traded since `R`;
//! 4. while its own market has not traded since `R`: the country proxy that
//!    traded most recently since `R`, with beta 1;
//! 5. otherwise, if its market has not opened since `R`, closed: unchanged,
//!    and known to be (covered);
//! 6. otherwise the holding stays stale (unchanged, not covered) or, without
//!    any listing, untracked.
//!
//! Untracked holdings and the undisclosed remainder form the residual. It is
//! modelled by the whole-fund regression on proxies when that fits well,
//! otherwise by the country proxies weighted by the residual's country mix
//! (FX only for a country whose exchanges stay closed until the next
//! valuation instant). Funds without holdings use the regression alone.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Utc};
use fondkoll_core::currency::fx_return;
use fondkoll_core::{
    AssetClass, Bucket, Confidence, ConfidenceInputs, CountryCode, Currency, Estimate, EstimateInput, FxSnapshot,
    Holding, PriceSignal, ResidualSignal, SignalStatus, Symbol,
};
use fondkoll_data::exchanges::EXCHANGES;
use fondkoll_data::{CountryProxies, IntradayPoint, MarketCalendar, ResidualPart};

use crate::fund::FundState;
use crate::pricing::{self, NoSignal, PriceView, ReferenceData, SignalInput};
use crate::view::{EstimateView, HoldingView, Region, ResidualView};

/// Fit needed before the regression replaces the country model.
pub const MIN_MODEL_R2: f64 = 0.5;
/// Quality credited to the country-proxy residual model.
const COUNTRY_MODEL_QUALITY: f64 = 0.5;

/// What the estimate is computed from.
pub struct ModelContext<'a> {
    pub fund: &'a FundState,
    pub reference: &'a ReferenceData,
    /// The valuation instant returns are measured from.
    pub r: DateTime<Utc>,
    /// The valuation instant after `r`: the NAV being estimated.
    pub next: Option<DateTime<Utc>>,
    pub base_currency: Currency,
    pub proxies: &'a CountryProxies,
    /// Trading hours, to tell a closed market from a missing price.
    pub calendar: &'a dyn MarketCalendar,
    /// FX at the fund's fixing, for funds that convert at one.
    pub fx_fix: Option<FxFix<'a>>,
}

/// FX rates at a fund's fixings: the last one at or before `R` replaces
/// the reference FX, and the next one, once it has passed, the current FX.
#[derive(Debug, Clone, Copy)]
pub struct FxFix<'a> {
    pub start: &'a FxSnapshot,
    pub end: Option<(DateTime<Utc>, &'a FxSnapshot)>,
}

/// Prices from `inner` with FX from a fixing.
struct FixedFx<'a> {
    inner: &'a dyn PriceView,
    fx: &'a FxSnapshot,
}

impl PriceView for FixedFx<'_> {
    fn observe(&self, symbol: &Symbol) -> Option<pricing::Observation> {
        self.inner.observe(symbol)
    }

    fn fx(&self) -> &FxSnapshot {
        self.fx
    }
}

/// A signal and the symbol it came from.
type Chosen = (PriceSignal, Symbol);

impl ModelContext<'_> {
    fn observe(&self, prices: &dyn PriceView, s: &Symbol, ccy: Option<Currency>) -> Result<PriceSignal, NoSignal> {
        pricing::signal(SignalInput {
            quote: prices.observe(s),
            reference_price: self.reference.price(s),
            reference_time: self.r,
            listing_currency: ccy,
        })
    }

    /// The country proxy with the most recent price, live ones only if
    /// `live_only`.
    fn best_proxy(&self, prices: &dyn PriceView, country: Option<CountryCode>, live_only: bool) -> Option<Chosen> {
        let candidates = self.proxies.for_country(country);
        let candidates = if candidates.is_empty() {
            self.proxies.for_country(None)
        } else {
            candidates
        };
        candidates
            .iter()
            .filter_map(|s| {
                let sig = self.observe(prices, s, None).ok()?;
                if live_only && sig.status != SignalStatus::Live {
                    return None;
                }
                let time = prices.observe(s).map(|o| o.time);
                Some((time, sig, s))
            })
            .max_by_key(|(time, ..)| *time)
            .map(|(_, sig, s)| (sig, s.clone()))
    }

    /// Whether market `mic` has been closed throughout `(R, at]`, so a listing
    /// there is known not to have moved. False for markets without a calendar.
    fn closed_since_r(&self, mic: Option<&str>, at: DateTime<Utc>) -> bool {
        let Some(mic) = mic else {
            return false;
        };
        !self.calendar.is_open(mic, self.r) && self.calendar.next_open(mic, self.r).is_some_and(|open| open > at)
    }

    /// Whether market `mic` is closed at `R` and does not open before the
    /// next valuation instant, as on a holiday: the NAV being estimated
    /// keeps a listing there at its last close, whatever proxies do. False
    /// for markets without a calendar.
    fn closed_until_next(&self, mic: &str) -> bool {
        let Some(next) = self.next else {
            return false;
        };
        !self.calendar.is_open(mic, self.r) && self.calendar.next_open(mic, self.r).is_some_and(|open| open >= next)
    }

    /// The currency of `country`'s exchanges when all of them stay closed
    /// until the next valuation instant ([`Self::closed_until_next`]).
    fn country_closed_until_next(&self, country: Option<CountryCode>) -> Option<Currency> {
        let country = country?;
        let mut exchanges = EXCHANGES.iter().filter(|e| e.country() == country).peekable();
        let currency = exchanges.peek()?.currency();
        exchanges.all(|e| self.closed_until_next(e.mic)).then_some(currency)
    }

    /// The signal for holding `i` at `at`, or why there is none.
    fn choose(&self, prices: &dyn PriceView, i: usize, h: &Holding, at: DateTime<Utc>) -> Result<Chosen, NoSignal> {
        let f = self.fund;
        let own = f.listings[i]
            .as_ref()
            .map(|l| (l.symbol.clone(), self.observe(prices, &l.symbol, l.currency)));
        if let Some((s, Ok(sig))) = &own {
            if sig.status == SignalStatus::Live {
                return Ok((*sig, s.clone()));
            }
            // Neither an ADR nor a proxy moves what the NAV will use.
            if f.listings[i]
                .as_ref()
                .and_then(|l| l.mic.as_deref())
                .is_some_and(|mic| self.closed_until_next(mic))
            {
                return Ok((PriceSignal::closed(sig.currency), s.clone()));
            }
        }
        if let Some(alt) = &f.alts[i]
            && let Ok(sig) = self.observe(prices, alt, None)
            && sig.status == SignalStatus::Live
        {
            return Ok((PriceSignal::alt_listing(sig.price_return, sig.currency), alt.clone()));
        }
        match own {
            Some((s, Ok(stale))) => match self.best_proxy(prices, h.country, true) {
                Some((p, ps)) => Ok((PriceSignal::proxy(p.price_return, 1.0, p.currency), ps)),
                None if self.closed_since_r(f.listings[i].as_ref().and_then(|l| l.mic.as_deref()), at) => {
                    Ok((PriceSignal::closed(stale.currency), s))
                }
                None => Ok((stale, s)),
            },
            Some((_, Err(why))) => Err(why),
            None => Err(NoSignal::NoReferencePrice),
        }
    }

    /// Return of `s` since `R` converted to the NAV currency.
    fn nav_return_of(&self, prices: &dyn PriceView, s: &Symbol) -> Option<f64> {
        let sig = self.observe(prices, s, None).ok()?;
        Some((1.0 + sig.price_return) * (1.0 + self.fx_to_nav(prices, sig.currency)) - 1.0)
    }

    fn fx_to_nav(&self, prices: &dyn PriceView, ccy: Currency) -> f64 {
        if self.fund.spec.hedged {
            return 0.0;
        }
        fx_return(self.fx_start(), prices.fx(), ccy, self.fund.nav_currency()).unwrap_or(0.0)
    }

    /// FX the returns are measured from: the fixing at or before `R`, or the
    /// reference FX.
    fn fx_start(&self) -> &FxSnapshot {
        self.fx_fix.map_or(&self.reference.fx, |f| f.start)
    }

    /// The whole-fund regression's prediction, if a usable model exists.
    fn regression(&self, prices: &dyn PriceView, min_r2: f64) -> Option<(ResidualSignal, String)> {
        let m = self.fund.model.as_ref().filter(|m| m.model.r_squared >= min_r2)?;
        let x: Vec<f64> = m
            .symbols
            .iter()
            .map(|s| self.nav_return_of(prices, s))
            .collect::<Option<_>>()?;
        let ret = m.model.intercept + m.model.betas.iter().zip(&x).map(|(b, x)| b * x).sum::<f64>();
        let names: Vec<&str> = m.symbols.iter().map(Symbol::as_str).collect();
        Some((
            ResidualSignal {
                nav_return: ret,
                quality: m.model.r_squared,
            },
            format!("regression on {}", names.join(", ")),
        ))
    }

    /// Country proxies weighted by the residual's country mix.
    fn country_model(
        &self,
        prices: &dyn PriceView,
        holdings: &[Holding],
        signals: &[Option<PriceSignal>],
    ) -> Option<(ResidualSignal, String)> {
        let mut mix: HashMap<Option<CountryCode>, f64> = HashMap::new();
        let mut disclosed = 0.0;
        for (h, s) in holdings.iter().zip(signals) {
            disclosed += h.weight;
            let cash = h.asset_class == AssetClass::Cash && h.currency.is_some();
            if s.is_none() && !cash {
                *mix.entry(h.country).or_default() += h.weight;
            }
        }
        let undisclosed = (1.0 - disclosed).max(0.0);
        if undisclosed > 1e-6 {
            let snap = self.fund.snapshot.as_ref();
            let mut rest: Vec<(Option<CountryCode>, f64)> = snap
                .map(|s| {
                    s.undisclosed_countries()
                        .into_iter()
                        .map(|(c, w)| (Some(c), w))
                        .collect()
                })
                .unwrap_or_default();
            if rest.is_empty() {
                // Assume the undisclosed part looks like the disclosed one.
                let mut by: HashMap<Option<CountryCode>, f64> = HashMap::new();
                for h in holdings
                    .iter()
                    .filter(|h| h.asset_class != AssetClass::Cash && h.weight > 0.0)
                {
                    *by.entry(h.country).or_default() += h.weight;
                }
                let total: f64 = by.values().sum();
                rest = if total > 0.0 {
                    by.into_iter().map(|(c, w)| (c, w / total)).collect()
                } else {
                    vec![(None, 1.0)]
                };
            }
            for (c, share) in rest {
                *mix.entry(c).or_default() += undisclosed * share;
            }
        }
        let mut sum = 0.0;
        let mut covered = 0.0;
        for (c, w) in mix {
            if w <= 0.0 {
                continue;
            }
            // A market closed until the next valuation moves with FX only.
            if let Some(ccy) = self.country_closed_until_next(c) {
                sum += w * self.fx_to_nav(prices, ccy);
                covered += w;
                continue;
            }
            if let Some((_, s)) = self.best_proxy(prices, c, false)
                && let Some(r) = self.nav_return_of(prices, &s)
            {
                sum += w * r;
                covered += w;
            }
        }
        (covered > 0.0).then(|| {
            (
                ResidualSignal {
                    nav_return: sum / covered,
                    quality: COUNTRY_MODEL_QUALITY,
                },
                "country proxies".to_owned(),
            )
        })
    }

    /// The estimate at `at` from `prices`. `Ok(None)` while there is nothing
    /// to estimate from yet.
    pub fn estimate(&self, prices: &dyn PriceView, at: DateTime<Utc>) -> Result<Option<EstimateView>, String> {
        // After the fund's next fixing, its FX no longer moves.
        let fixed;
        let prices: &dyn PriceView = match self.fx_fix.and_then(|f| f.end).filter(|(t, _)| *t <= at) {
            Some((_, fx)) => {
                fixed = FixedFx { inner: prices, fx };
                &fixed
            }
            None => prices,
        };
        let f = self.fund;
        let empty = Vec::new();
        let holdings: &[Holding] = f.snapshot.as_ref().map_or(&empty, |s| &s.holdings);

        let mut dropped: Vec<(f64, String, NoSignal)> = Vec::new();
        let chosen: Vec<Option<Chosen>> = holdings
            .iter()
            .enumerate()
            .map(|(i, h)| {
                if f.listings[i].is_none() && f.alts[i].is_none() {
                    return None;
                }
                self.choose(prices, i, h, at)
                    .inspect_err(|why| {
                        let s = f.listings[i].as_ref().map(|l| l.symbol.to_string()).unwrap_or_default();
                        dropped.push((h.weight, s, *why));
                    })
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
        let signals: Vec<Option<PriceSignal>> = chosen.iter().map(|c| c.as_ref().map(|(s, _)| *s)).collect();

        let residual = match f.snapshot {
            Some(_) => self
                .regression(prices, MIN_MODEL_R2)
                .or_else(|| self.country_model(prices, holdings, &signals)),
            None => match self.regression(prices, 0.0) {
                Some(r) => Some(r),
                None if f.model.is_some() => return Ok(None), // proxy prices not in yet
                None => return Err("no holdings, and no NAV history to fit a proxy model on yet".into()),
            },
        };

        // Tuning from past errors rescales the modelled part.
        let beta = f.tuning.residual_beta;
        let residual = residual.map(|(r, method)| {
            (
                ResidualSignal {
                    nav_return: r.nav_return * beta,
                    quality: r.quality,
                },
                r.nav_return,
                method,
            )
        });
        let input = EstimateInput {
            nav_currency: f.spec.nav_currency,
            base_currency: self.base_currency,
            hedged: f.spec.hedged,
            holdings,
            signals: &signals,
            weights: None,
            fx_reference: self.fx_start(),
            fx_now: prices.fx(),
            residual: residual.as_ref().map(|(r, ..)| *r),
        };
        let est = Estimate::compute(&input).map_err(|e| e.to_string())?;
        // Fund-wide tuning from past errors.
        let scale = f.tuning.scale;
        let nav_return = scale * est.nav_return;
        let local_return = scale * est.local_return;
        let base_return = (1.0 + nav_return) * (1.0 + est.nav_to_base_fx) - 1.0;
        let confidence = Confidence::score(&ConfidenceInputs {
            coverage: est.coverage,
            residual_weight: est.residual_weight,
            residual_quality: residual.as_ref().map_or(0.0, |(r, ..)| r.quality),
            live_share: est.live_share(),
            holdings_age_days: f.snapshot.as_ref().map(|s| s.age_days(at.date_naive())),
            relative_error: f.tuning.relative_error(),
            missing_fx: !est.missing_fx.is_empty(),
        });

        let mut rows: Vec<HoldingView> = est
            .contributions
            .iter()
            .map(|c| HoldingView {
                name: holdings[c.index].name.clone(),
                id: holdings[c.index].id.as_ref().map(ToString::to_string),
                currency: holdings[c.index].currency,
                country: holdings[c.index].country,
                symbol: chosen[c.index]
                    .as_ref()
                    .map(|(_, s)| s.to_string())
                    .or_else(|| f.listings[c.index].as_ref().map(|l| l.symbol.to_string())),
                weight: c.weight,
                status: c.status,
                price_return: c.price_return,
                fx_return: c.fx_return,
                contribution: c.contribution,
            })
            .collect();
        rows.sort_by(|a, b| b.weight.total_cmp(&a.weight));

        let mut by_region: BTreeMap<Region, Bucket> = BTreeMap::new();
        let mut by_currency: BTreeMap<Option<Currency>, Bucket> = BTreeMap::new();
        for c in &est.contributions {
            let ccy = signals[c.index].map(|s| s.currency).or(holdings[c.index].currency);
            for b in [
                by_region.entry(Region::of(c.country)).or_default(),
                by_currency.entry(ccy).or_default(),
            ] {
                b.weight += c.weight;
                b.contribution += c.contribution;
            }
        }

        Ok(Some(EstimateView {
            at,
            nav_return,
            base_return,
            local_return,
            fx_contribution: base_return - local_return,
            scale,
            nav_to_base_fx: est.nav_to_base_fx,
            coverage: est.coverage,
            confidence,
            holdings: rows,
            by_status: est.by_status().into_iter().collect(),
            by_region: by_weight(by_region),
            by_currency: by_weight(by_currency),
            missing_fx: est.missing_fx.clone(),
            expected_error: f.tuning.expected_error(confidence.data_score),
            residual: residual.map(|(r, raw, method)| ResidualView {
                weight: est.residual_weight,
                contribution: est.residual_contribution,
                nav_return: r.nav_return,
                raw_return: raw,
                beta,
                method,
                quality: r.quality,
            }),
        }))
    }
}

/// The stored form of an estimate.
pub fn point(view: &EstimateView, ts: DateTime<Utc>, backfilled: bool) -> IntradayPoint {
    IntradayPoint {
        ts,
        nav_return: view.nav_return,
        base_return: view.base_return,
        fx_return: view.fx_contribution,
        coverage: view.coverage,
        confidence: view.confidence.data_score,
        backfilled,
        residual: view
            .residual
            .as_ref()
            .map_or_else(ResidualPart::default, |r| ResidualPart {
                weight: r.weight,
                raw_return: r.raw_return,
                beta: r.beta,
            }),
        scale: view.scale,
    }
}

/// Buckets, largest weight first.
fn by_weight<K>(m: BTreeMap<K, Bucket>) -> Vec<(K, Bucket)> {
    let mut v: Vec<_> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.weight.total_cmp(&a.1.weight));
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fund::{ProxyModel, Tables};
    use crate::pricing::LivePrices;
    use approx::assert_relative_eq;
    use fondkoll_core::{FxSnapshot, HoldingsSnapshot, LinearModel, SecurityId, SourceKind};
    use fondkoll_data::resolve::MemoryCache;
    use fondkoll_data::{Config, Listing, ListingKind, Quote, TomlCalendar};
    use std::sync::Arc;

    const R: &str = "2026-12-11T15:00:00Z";

    fn t(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn holding(isin: &str, w: f64, country: &str) -> Holding {
        Holding {
            id: Some(SecurityId::detect(isin).unwrap()),
            name: isin.into(),
            weight: w,
            currency: Some(Currency::SEK),
            country: Some(country.parse().unwrap()),
            asset_class: AssetClass::Equity,
        }
    }

    fn listing(s: &str) -> Option<Listing> {
        listing_on(s, None)
    }

    fn listing_on(s: &str, mic: Option<&str>) -> Option<Listing> {
        Some(Listing {
            symbol: Symbol::new(s),
            mic: mic.map(str::to_owned),
            currency: Some(Currency::SEK),
            kind: ListingKind::Primary,
        })
    }

    struct Fixture {
        cfg: Config,
        tables: Tables,
        fund: FundState,
        reference: ReferenceData,
        quotes: HashMap<Symbol, (Quote, DateTime<Utc>)>,
        fx: FxSnapshot,
        /// The reference valuation instant and the next one.
        r: DateTime<Utc>,
        next: DateTime<Utc>,
    }

    impl Fixture {
        /// A SEK fund: a Swedish share (A), a Japanese share with an ADR (J),
        /// an unlisted Japanese share (U) and 20% undisclosed.
        fn new() -> Self {
            let cfg = Config::from_toml(
                r#"
                base_currency = "SEK"
                [country_proxies]
                JP = ["NIY=F", "EWJ"]
                default = ["ACWI"]
                [alt_listings]
                JP3633400001 = "TM"
                [[fund]]
                isin = "SE0003299999"
                name = "Test"
                nav_currency = "SEK"
                valuation_point = "16:00 Europe/Stockholm"
                "#,
            )
            .unwrap();
            let tables = Tables {
                alt_listings: cfg.alt_listings(),
                proxies: cfg.country_proxies(),
            };
            let mut fund = FundState::new(&cfg, &cfg.funds[0], Arc::new(MemoryCache::default()), Vec::new());
            fund.set_snapshot(
                HoldingsSnapshot {
                    fund: "SE0003299999".parse().unwrap(),
                    as_of: "2026-11-30".parse().unwrap(),
                    source: SourceKind::Manual,
                    source_id: "manual".into(),
                    holdings: vec![
                        holding("SE0000115446", 0.4, "SE"),
                        holding("JP3633400001", 0.3, "JP"),
                        holding("JP3435000009", 0.1, "JP"),
                    ],
                    country_weights: Vec::new(),
                    refresh: Default::default(),
                },
                &tables,
            );
            fund.listings = vec![listing("A.ST"), listing("7203.T"), None];
            fund.pending.clear();
            let mut reference = ReferenceData::new();
            for (s, p) in [
                ("A.ST", 100.0),
                ("7203.T", 2000.0),
                ("TM", 200.0),
                ("NIY=F", 50_000.0),
                ("EWJ", 70.0),
                ("ACWI", 100.0),
            ] {
                reference.prices.insert(Symbol::new(s), Some(p));
            }
            let mut fx = FxSnapshot::new(Currency::USD);
            fx.set_pair(Currency::USD, Currency::SEK, 10.0);
            fx.set_pair(Currency::USD, Currency::JPY, 150.0);
            reference.fx = fx.clone();
            Fixture {
                cfg,
                tables,
                fund,
                reference,
                quotes: HashMap::new(),
                fx,
                r: t(R),
                // Monday 14 Dec, 16:00 Stockholm.
                next: t("2026-12-14T15:00:00Z"),
            }
        }

        fn quote(&mut self, s: &str, price: f64, ccy: Currency, time: &str) {
            let q = Quote {
                symbol: Symbol::new(s),
                price,
                currency: Some(ccy),
                time: t(time),
            };
            self.quotes.insert(q.symbol.clone(), (q, t(time)));
        }

        fn estimate(&self) -> EstimateView {
            self.estimate_at("2026-12-11T20:00:00Z")
        }

        fn estimate_at(&self, at: &str) -> EstimateView {
            let proxies = self.cfg.country_proxies();
            let calendar = TomlCalendar::bundled();
            let ctx = ModelContext {
                fx_fix: None,
                fund: &self.fund,
                reference: &self.reference,
                r: self.r,
                next: Some(self.next),
                base_currency: Currency::SEK,
                proxies: &proxies,
                calendar: &calendar,
            };
            let prices = LivePrices {
                quotes: &self.quotes,
                fx: &self.fx,
            };
            ctx.estimate(&prices, t(at)).unwrap().unwrap()
        }
    }

    #[test]
    fn fx_stops_moving_at_the_funds_fixing() {
        let mut fx = Fixture::new();
        // Prices flat since R; SEK 1% weaker against USD and JPY now.
        for (s, p, c) in [
            ("A.ST", 100.0, Currency::SEK),
            ("7203.T", 2000.0, Currency::JPY),
            ("TM", 200.0, Currency::USD),
            ("NIY=F", 50_000.0, Currency::JPY),
            ("EWJ", 70.0, Currency::USD),
            ("ACWI", 100.0, Currency::USD),
        ] {
            fx.quote(s, p, c, "2026-12-11T19:58:00Z");
        }
        fx.fx.set_pair(Currency::USD, Currency::SEK, 10.1);
        // At the fixing (16:00 London) SEK was only 0.5% weaker.
        let mut at_fix = fx.reference.fx.clone();
        at_fix.set_pair(Currency::USD, Currency::SEK, 10.05);
        let fixing = t("2026-12-11T16:00:00Z");
        let proxies = fx.cfg.country_proxies();
        let calendar = TomlCalendar::bundled();
        let ctx = ModelContext {
            fx_fix: Some(FxFix {
                start: &fx.reference.fx,
                end: Some((fixing, &at_fix)),
            }),
            fund: &fx.fund,
            reference: &fx.reference,
            r: fx.r,
            next: Some(fx.next),
            base_currency: Currency::SEK,
            proxies: &proxies,
            calendar: &calendar,
        };
        let prices = LivePrices {
            quotes: &fx.quotes,
            fx: &fx.fx,
        };
        let before = ctx.estimate(&prices, t("2026-12-11T15:30:00Z")).unwrap().unwrap();
        let after = ctx.estimate(&prices, t("2026-12-11T20:00:00Z")).unwrap().unwrap();
        // 60% of the fund is outside Sweden: +0.6% at live FX, +0.3% at the fixing.
        assert!((before.nav_return - 0.006).abs() < 1e-9, "{}", before.nav_return);
        assert!((after.nav_return - 0.003).abs() < 1e-9, "{}", after.nav_return);
    }

    fn status_of(e: &EstimateView, s: SignalStatus) -> f64 {
        e.by_status.iter().find(|(k, _)| *k == s).map_or(0.0, |(_, b)| b.weight)
    }

    #[test]
    fn evening_after_tokyo_close_uses_adr_then_proxy() {
        let mut fx = Fixture::new();
        assert!(fx.tables.alt_listings.contains_key(&"JP3633400001".parse().unwrap()));
        fx.quote("A.ST", 101.0, Currency::SEK, "2026-12-11T16:25:00Z"); // +1%
        fx.quote("7203.T", 2000.0, Currency::JPY, "2026-12-11T06:00:00Z"); // closed before R
        fx.quote("TM", 202.0, Currency::USD, "2026-12-11T19:59:00Z"); // ADR +1%
        fx.quote("NIY=F", 50_500.0, Currency::JPY, "2026-12-11T19:58:00Z"); // +1%
        fx.quote("EWJ", 70.0, Currency::USD, "2026-12-11T19:59:30Z"); // flat, but newer
        fx.quote("ACWI", 102.0, Currency::USD, "2026-12-11T19:59:00Z");
        let e = fx.estimate();
        assert_relative_eq!(status_of(&e, SignalStatus::Live), 0.4);
        assert_relative_eq!(status_of(&e, SignalStatus::AltListing), 0.3);
        assert_relative_eq!(status_of(&e, SignalStatus::Untracked), 0.1);
        let tm = e.holdings.iter().find(|c| c.symbol.as_deref() == Some("TM")).unwrap();
        assert_eq!(tm.status, SignalStatus::AltListing);

        // Residual = unlisted JP share (0.1, EWJ: most recent JP proxy, flat)
        // + 20% undisclosed shaped like the disclosed mix (SE 4/8, JP 4/8):
        // SE has no proxy configured besides the bundled ones.
        let r = e.residual.as_ref().unwrap();
        assert_eq!(r.method, "country proxies");
        assert_relative_eq!(r.weight, 0.3, epsilon = 1e-12);
    }

    #[test]
    fn stale_share_without_alt_uses_country_proxy() {
        let mut fx = Fixture::new();
        fx.fund.alts = vec![None; 3];
        fx.quote("A.ST", 100.0, Currency::SEK, "2026-12-11T16:25:00Z");
        fx.quote("7203.T", 2000.0, Currency::JPY, "2026-12-11T06:00:00Z");
        fx.quote("NIY=F", 50_500.0, Currency::JPY, "2026-12-11T19:58:00Z");
        fx.quote("EWJ", 70.0, Currency::USD, "2026-12-11T14:00:00Z"); // not since R
        let e = fx.estimate();
        let c = e.holdings.iter().find(|c| c.status == SignalStatus::Proxy).unwrap();
        assert_eq!(c.symbol.as_deref(), Some("NIY=F"));
        assert_relative_eq!(c.price_return, 0.01, epsilon = 1e-12);
        assert_relative_eq!(c.weight, 0.3);
    }

    /// The fixture with calendars: A.ST on Stockholm (open at R, Friday
    /// 16:00), 7203.T on Tokyo (closed since Friday 07:00 CET), no ADR.
    fn with_markets() -> Fixture {
        let mut fx = Fixture::new();
        fx.fund.alts = vec![None; 3];
        fx.fund.listings = vec![
            listing_on("A.ST", Some("XSTO")),
            listing_on("7203.T", Some("XTKS")),
            None,
        ];
        fx.quote("A.ST", 100.0, Currency::SEK, "2026-12-11T14:55:00Z");
        fx.quote("7203.T", 2000.0, Currency::JPY, "2026-12-11T06:00:00Z");
        fx
    }

    #[test]
    fn market_closed_since_r_counts_as_covered() {
        // Saturday: Tokyo has not opened since R, so 7203.T is known to be
        // unchanged. Stockholm was still open at R and traded on after it, so
        // A.ST's last price before R is stale.
        let e = with_markets().estimate_at("2026-12-12T12:00:00Z");
        assert_relative_eq!(status_of(&e, SignalStatus::Closed), 0.3);
        assert_relative_eq!(status_of(&e, SignalStatus::Stale), 0.4);
        assert_relative_eq!(e.coverage, 0.3, epsilon = 1e-12);
        let c = e.holdings.iter().find(|c| c.status == SignalStatus::Closed).unwrap();
        assert_eq!(c.symbol.as_deref(), Some("7203.T"));
        assert_relative_eq!(c.price_return, 0.0);
    }

    #[test]
    fn market_that_opened_since_r_without_a_price_is_stale() {
        // Monday 03:00 UTC: Tokyo opened at 00:00 but no new price came in.
        let e = with_markets().estimate_at("2026-12-14T03:00:00Z");
        assert_relative_eq!(status_of(&e, SignalStatus::Closed), 0.0);
        assert_relative_eq!(status_of(&e, SignalStatus::Stale), 0.7);
        assert_relative_eq!(e.coverage, 0.0);
    }

    #[test]
    fn live_proxy_beats_closed_market() {
        let mut fx = with_markets();
        fx.quote("NIY=F", 50_500.0, Currency::JPY, "2026-12-11T19:58:00Z");
        let e = fx.estimate_at("2026-12-11T20:00:00Z");
        assert_relative_eq!(status_of(&e, SignalStatus::Proxy), 0.3);
        assert_relative_eq!(status_of(&e, SignalStatus::Closed), 0.0);
    }

    #[test]
    fn market_closed_until_the_next_valuation_takes_no_proxy_move() {
        // Tokyo is closed 31 Dec - 2 Jan; Stockholm values on Tuesday 30 Dec
        // and Friday 2 Jan. Friday's NAV keeps the Japanese shares at their
        // 30 Dec close, so NIY=F trading on 2 Jan is not part of it.
        let mut fx = with_markets();
        fx.r = t("2025-12-30T15:00:00Z");
        fx.next = t("2026-01-02T15:00:00Z");
        fx.quote("7203.T", 2000.0, Currency::JPY, "2025-12-30T06:00:00Z");
        fx.quote("NIY=F", 50_500.0, Currency::JPY, "2026-01-02T13:58:00Z"); // +1%
        let e = fx.estimate_at("2026-01-02T14:00:00Z");
        assert_relative_eq!(status_of(&e, SignalStatus::Proxy), 0.0);
        assert_relative_eq!(status_of(&e, SignalStatus::Closed), 0.3);
        // The unlisted Japanese share and the Japanese part of the
        // undisclosed weight move with FX only (flat here), not with NIY=F.
        let r = e.residual.as_ref().unwrap();
        assert_relative_eq!(r.raw_return, 0.0, epsilon = 1e-12);
    }

    #[test]
    fn regression_replaces_country_model_when_it_fits() {
        let mut fx = Fixture::new();
        fx.quote("ACWI", 102.0, Currency::USD, "2026-12-11T19:59:00Z");
        fx.fund.model = Some(ProxyModel {
            symbols: vec![Symbol::new("ACWI")],
            model: LinearModel {
                intercept: 0.0,
                betas: vec![0.5],
                r_squared: 0.9,
                residual_std: 0.002,
                n_obs: 200,
            },
            last_nav: "2026-12-10".parse().unwrap(),
        });
        let e = fx.estimate();
        let r = e.residual.unwrap();
        assert_eq!(r.method, "regression on ACWI");
        assert_relative_eq!(r.nav_return, 0.01, epsilon = 1e-12);

        // Without holdings the regression is the whole estimate.
        fx.fund.snapshot = None;
        fx.fund.listings.clear();
        fx.fund.alts.clear();
        let e = fx.estimate();
        assert_relative_eq!(e.nav_return, 0.01, epsilon = 1e-12);
        assert_relative_eq!(e.coverage, 0.0);
    }
}
