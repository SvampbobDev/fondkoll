//! Reference prices and price signals.
//!
//! The estimate is measured from the fund's last valuation point `R`. For
//! each holding the reference price is:
//!
//! * its market's official close, when the market was closed at `R`
//!   (from daily bars: the last bar that opened before that close);
//! * the intraday price at `R` otherwise (the last bar that ended at or
//!   before `R`).
//!
//! The signal is `Live` once the listing has traded after `R`, `Stale`
//! (price assumed unchanged) before that.
//!
//! Current prices come through [`PriceView`]: the latest quotes while
//! running live, or bars up to a past instant when backfilling.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, TimeDelta, Utc};
use fondkoll_core::{Currency, FxSnapshot, PriceSignal, Symbol};
use fondkoll_data::yahoo::fx_symbol;
use fondkoll_data::{PriceHistory, Quote};

/// A price observed at a point in time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Observation {
    pub price: f64,
    pub time: DateTime<Utc>,
    pub currency: Option<Currency>,
}

impl From<&Quote> for Observation {
    fn from(q: &Quote) -> Self {
        Observation {
            price: q.price,
            time: q.time,
            currency: q.currency,
        }
    }
}

/// Current prices and FX, live or as of a past instant.
pub trait PriceView {
    fn observe(&self, symbol: &Symbol) -> Option<Observation>;
    fn fx(&self) -> &FxSnapshot;
}

/// The latest polled quotes.
#[derive(Debug, Clone, Copy)]
pub struct LivePrices<'a> {
    pub quotes: &'a HashMap<Symbol, (Quote, DateTime<Utc>)>,
    pub fx: &'a FxSnapshot,
}

impl PriceView for LivePrices<'_> {
    fn observe(&self, symbol: &Symbol) -> Option<Observation> {
        self.quotes.get(symbol).map(|(q, _)| q.into())
    }

    fn fx(&self) -> &FxSnapshot {
        self.fx
    }
}

/// Prices as they were at `at`, from intraday bars: the close of the last
/// bar that had ended, stamped with the bar's end time.
#[derive(Debug)]
pub struct HistoricalPrices<'a> {
    pub bars: &'a HashMap<Symbol, PriceHistory>,
    pub at: DateTime<Utc>,
    pub fx: FxSnapshot,
}

impl<'a> HistoricalPrices<'a> {
    /// Prices at `at`, with USD→currency rates for `currencies` taken from
    /// the `USD{CCY}=X` histories in `bars`.
    pub fn new(bars: &'a HashMap<Symbol, PriceHistory>, at: DateTime<Utc>, currencies: &HashSet<Currency>) -> Self {
        let mut fx = FxSnapshot::new(Currency::USD);
        for &c in currencies {
            if c == Currency::USD {
                continue;
            }
            if let Some(rate) = bars.get(&fx_symbol(Currency::USD, c)).and_then(|h| price_at(h, at)) {
                fx.set_pair(Currency::USD, c, rate);
            }
        }
        HistoricalPrices { bars, at, fx }
    }
}

impl PriceView for HistoricalPrices<'_> {
    fn observe(&self, symbol: &Symbol) -> Option<Observation> {
        let h = self.bars.get(symbol)?;
        let step = TimeDelta::from_std(h.interval.duration()).ok()?;
        let b = h.bars.iter().rev().find(|b| b.ts + step <= self.at)?;
        Some(Observation {
            price: b.close,
            time: b.ts + step,
            currency: h.currency,
        })
    }

    fn fx(&self) -> &FxSnapshot {
        &self.fx
    }
}

/// Reference prices and FX for one valuation instant, shared by the funds
/// that use it. A price of `None` records that none was found.
#[derive(Debug)]
pub struct ReferenceData {
    pub prices: HashMap<Symbol, Option<f64>>,
    pub fx: FxSnapshot,
    pub fx_tried: HashSet<Currency>,
}

impl ReferenceData {
    pub fn new() -> Self {
        ReferenceData {
            prices: HashMap::new(),
            fx: FxSnapshot::new(Currency::USD),
            fx_tried: HashSet::new(),
        }
    }

    pub fn price(&self, s: &Symbol) -> Option<f64> {
        self.prices.get(s).copied().flatten()
    }
}

/// Returns beyond this are treated as bad data (unit mix-ups, splits).
pub const MAX_PLAUSIBLE_RETURN: f64 = 0.5;
/// Prices stamped this soon after the reference are closing prints of the
/// session the reference already reflects, not news since it.
pub const CLOSE_PRINT_GRACE: TimeDelta = TimeDelta::minutes(5);

/// Close of the last bar that ended at or before `t`.
pub fn price_at(h: &PriceHistory, t: DateTime<Utc>) -> Option<f64> {
    let step = TimeDelta::from_std(h.interval.duration()).ok()?;
    h.bars.iter().rev().find(|b| b.ts + step <= t).map(|b| b.close)
}

/// Close of the daily bar for the session that closed at `close`: the last
/// bar that opened before it.
pub fn session_close(daily: &PriceHistory, close: DateTime<Utc>) -> Option<f64> {
    daily.bars.iter().rev().find(|b| b.ts < close).map(|b| b.close)
}

/// What is known about one listing for the estimate.
#[derive(Debug, Clone, Copy)]
pub struct SignalInput {
    pub quote: Option<Observation>,
    pub reference_price: Option<f64>,
    pub reference_time: DateTime<Utc>,
    /// Listing currency from the exchange table, used when the quote has none.
    pub listing_currency: Option<Currency>,
}

/// Why a listing has no usable signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoSignal {
    NoReferencePrice,
    NoCurrency,
    Implausible,
}

pub fn signal(i: SignalInput) -> Result<PriceSignal, NoSignal> {
    let currency = i
        .quote
        .and_then(|q| q.currency)
        .or(i.listing_currency)
        .ok_or(NoSignal::NoCurrency)?;
    let p0 = i.reference_price.ok_or(NoSignal::NoReferencePrice)?;
    match i.quote {
        Some(q) if q.time > i.reference_time + CLOSE_PRINT_GRACE => {
            let r = q.price / p0 - 1.0;
            if !r.is_finite() || r.abs() > MAX_PLAUSIBLE_RETURN {
                return Err(NoSignal::Implausible);
            }
            Ok(PriceSignal::live(r, currency))
        }
        _ => Ok(PriceSignal::stale(currency)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;
    use fondkoll_core::{SignalStatus, Symbol};
    use fondkoll_data::{Bar, Interval};

    fn t(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn hist(interval: Interval, bars: &[(&str, f64)]) -> PriceHistory {
        PriceHistory {
            symbol: Symbol::new("X"),
            currency: Some(Currency::SEK),
            interval,
            bars: bars.iter().map(|(ts, c)| Bar { ts: t(ts), close: *c }).collect(),
        }
    }

    #[test]
    fn intraday_price_uses_bars_that_ended() {
        let h = hist(
            Interval::M5,
            &[
                ("2026-12-11T14:50:00Z", 10.0),
                ("2026-12-11T14:55:00Z", 11.0), // ends 15:00
                ("2026-12-11T15:00:00Z", 12.0), // ends 15:05
            ],
        );
        assert_eq!(price_at(&h, t("2026-12-11T15:00:00Z")), Some(11.0));
        assert_eq!(price_at(&h, t("2026-12-11T15:04:59Z")), Some(11.0));
        assert_eq!(price_at(&h, t("2026-12-11T16:00:00Z")), Some(12.0));
        assert_eq!(price_at(&h, t("2026-12-11T14:54:00Z")), None);
    }

    #[test]
    fn historical_prices_use_ended_bars() {
        let mut bars = HashMap::new();
        bars.insert(
            Symbol::new("X"),
            hist(
                Interval::M5,
                &[("2026-12-11T14:55:00Z", 11.0), ("2026-12-11T15:00:00Z", 12.0)],
            ),
        );
        let mut usdsek = hist(Interval::M5, &[("2026-12-11T14:55:00Z", 10.0)]);
        usdsek.symbol = fx_symbol(Currency::USD, Currency::SEK);
        bars.insert(usdsek.symbol.clone(), usdsek);
        let p = HistoricalPrices::new(&bars, t("2026-12-11T15:04:00Z"), &[Currency::SEK].into());
        let o = p.observe(&Symbol::new("X")).unwrap();
        assert_eq!((o.price, o.time), (11.0, t("2026-12-11T15:00:00Z")));
        assert_eq!(p.fx().rate(Currency::USD, Currency::SEK), Some(10.0));
        assert!(p.observe(&Symbol::new("Y")).is_none());
    }

    #[test]
    fn session_close_picks_the_right_day() {
        // Taipei daily bars open at 01:00 UTC.
        let d = hist(
            Interval::D1,
            &[
                ("2026-12-10T01:00:00Z", 100.0),
                ("2026-12-11T01:00:00Z", 101.0),
                ("2026-12-14T01:00:00Z", 103.0), // today, still trading
            ],
        );
        // Friday's session closed 05:30 UTC.
        assert_eq!(session_close(&d, t("2026-12-11T05:30:00Z")), Some(101.0));
    }

    fn quote(price: f64, time: &str) -> Quote {
        Quote {
            symbol: Symbol::new("X"),
            price,
            currency: Some(Currency::USD),
            time: t(time),
        }
    }

    #[test]
    fn signals() {
        fn input(q: Option<&Quote>, p0: Option<f64>) -> SignalInput {
            SignalInput {
                quote: q.map(Observation::from),
                reference_price: p0,
                reference_time: "2026-12-11T15:00:00Z".parse().unwrap(),
                listing_currency: Some(Currency::EUR),
            }
        }
        let traded = quote(105.0, "2026-12-11T21:00:00Z");
        let s = signal(input(Some(&traded), Some(100.0))).unwrap();
        assert_eq!(s.status, SignalStatus::Live);
        assert_relative_eq!(s.price_return, 0.05, epsilon = 1e-12);
        assert_eq!(s.currency, Currency::USD); // quote currency wins

        // A closing print just after the reference is not a move since it.
        let close_print = quote(100.2, "2026-12-11T15:00:02Z");
        let s = signal(input(Some(&close_print), Some(100.0))).unwrap();
        assert_eq!(s.status, SignalStatus::Stale);

        let not_yet = quote(100.0, "2026-12-11T05:30:00Z");
        let s = signal(input(Some(&not_yet), Some(100.0))).unwrap();
        assert_eq!((s.status, s.price_return), (SignalStatus::Stale, 0.0));

        // No quote yet: stale in the listing currency.
        let s = signal(input(None, Some(100.0))).unwrap();
        assert_eq!((s.status, s.currency), (SignalStatus::Stale, Currency::EUR));

        assert_eq!(signal(input(Some(&traded), None)), Err(NoSignal::NoReferencePrice));
        let pence_mixup = quote(10_500.0, "2026-12-11T21:00:00Z");
        assert_eq!(
            signal(input(Some(&pence_mixup), Some(100.0))),
            Err(NoSignal::Implausible)
        );
        let no_ccy = SignalInput {
            listing_currency: None,
            quote: None,
            ..input(None, Some(1.0))
        };
        assert_eq!(signal(no_ccy), Err(NoSignal::NoCurrency));
    }
}
