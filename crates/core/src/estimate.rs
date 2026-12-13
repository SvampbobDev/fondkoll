//! The intraday return estimate.
//!
//! For each holding *i* with weight *wᵢ*, measured from the fund's reference
//! instant (its previous valuation point):
//!
//! * price return `rᵢ` in the signal's currency,
//! * FX return `fᵢ` of that currency against the NAV currency
//!   (zero for hedged share classes),
//! * contribution `wᵢ · ((1 + rᵢ)(1 + fᵢ) − 1)`.
//!
//! The fund's return in its NAV currency is the sum of the contributions plus
//! the residual (undisclosed or untracked weight). Converted to the base
//! currency: `R_base = (1 + R_nav)(1 + f_nav→base) − 1`. The FX contribution is
//! `R_base − R_local`, where `R_local` is the return with every FX move set to
//! zero.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::currency::{CountryCode, Currency, FxSnapshot, fx_return};
use crate::error::CoreError;
use crate::holding::{AssetClass, Holding};
use crate::signal::{PriceSignal, SignalStatus};

/// A model for the part of the fund that is not priced individually
/// (undisclosed weight plus untracked holdings), e.g. a regression on proxies.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ResidualSignal {
    /// Modelled return of the residual, in the NAV currency.
    pub nav_return: f64,
    /// Goodness of fit of the model (R², 0–1), used for confidence.
    pub quality: f64,
}

/// Everything the estimator needs.
#[derive(Debug, Clone, Copy)]
pub struct EstimateInput<'a> {
    pub nav_currency: Currency,
    pub base_currency: Currency,
    pub hedged: bool,
    pub holdings: &'a [Holding],
    /// Same length as `holdings`. `None` means no price source.
    pub signals: &'a [Option<PriceSignal>],
    /// Weights to use instead of `holdings[i].weight` (e.g. drift-adjusted).
    /// Same length as `holdings` when given.
    pub weights: Option<&'a [f64]>,
    pub fx_reference: &'a FxSnapshot,
    pub fx_now: &'a FxSnapshot,
    pub residual: Option<ResidualSignal>,
}

/// One holding's part of the estimate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Contribution {
    /// Index into the input holdings.
    pub index: usize,
    pub weight: f64,
    pub status: SignalStatus,
    pub price_return: f64,
    pub fx_return: f64,
    /// `weight × total return` in the NAV currency.
    pub contribution: f64,
    /// `weight × price return` (FX excluded).
    pub local_contribution: f64,
    pub country: Option<CountryCode>,
}

/// Weight and contribution of a group of holdings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Bucket {
    pub weight: f64,
    pub contribution: f64,
}

/// The estimated return of a fund since its reference instant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Estimate {
    /// Return in the NAV currency.
    pub nav_return: f64,
    /// Return in the base (display) currency.
    pub base_return: f64,
    /// Return with all FX moves removed.
    pub local_return: f64,
    /// `base_return − local_return`.
    pub fx_contribution: f64,
    /// FX move of the NAV currency against the base currency.
    pub nav_to_base_fx: f64,
    /// Share of the fund priced individually (live, alt listing, proxy, cash).
    pub coverage: f64,
    /// Weight modelled by the residual signal (0 if none was given).
    pub residual_weight: f64,
    /// Contribution of the residual model (0 if none was given).
    pub residual_contribution: f64,
    pub contributions: Vec<Contribution>,
    /// Currencies needed but missing from an FX snapshot (their FX move was
    /// taken as zero).
    pub missing_fx: Vec<Currency>,
}

impl Estimate {
    /// Compute the estimate. Errors if the slice lengths do not match or an
    /// input is not finite.
    pub fn compute(input: &EstimateInput<'_>) -> Result<Estimate, CoreError> {
        let n = input.holdings.len();
        if input.signals.len() != n {
            return Err(CoreError::LengthMismatch {
                expected: n,
                actual: input.signals.len(),
            });
        }
        if let Some(w) = input.weights
            && w.len() != n
        {
            return Err(CoreError::LengthMismatch {
                expected: n,
                actual: w.len(),
            });
        }

        let mut missing_fx: Vec<Currency> = Vec::new();
        let mut fx_to_nav = |ccy: Currency| -> f64 {
            if input.hedged {
                return 0.0;
            }
            match fx_return(input.fx_reference, input.fx_now, ccy, input.nav_currency) {
                Some(f) => f,
                None => {
                    if !missing_fx.contains(&ccy) {
                        missing_fx.push(ccy);
                    }
                    0.0
                }
            }
        };

        let mut contributions = Vec::with_capacity(n);
        let mut nav_return = 0.0;
        let mut local_return = 0.0;
        let mut coverage = 0.0;
        let mut untracked_weight = 0.0;
        let mut untracked_contributions: Vec<usize> = Vec::new();
        let mut disclosed = 0.0;

        for (i, h) in input.holdings.iter().enumerate() {
            let weight = input.weights.map_or(h.weight, |w| w[i]);
            if !weight.is_finite() {
                return Err(CoreError::NonFinite("holding weight"));
            }
            disclosed += weight;

            // Cash without an explicit signal is still perfectly known.
            let signal = input.signals[i].or_else(|| match (h.asset_class, h.currency) {
                (AssetClass::Cash, Some(c)) => Some(PriceSignal::cash(c)),
                _ => None,
            });

            let (status, price_return, ccy) = match signal {
                Some(s) => {
                    if !s.price_return.is_finite() {
                        return Err(CoreError::NonFinite("price return"));
                    }
                    (s.status, s.price_return, Some(s.currency))
                }
                None => (SignalStatus::Untracked, 0.0, h.currency),
            };

            // An untracked holding with a known currency still moves with FX.
            let fx = ccy.map_or(0.0, &mut fx_to_nav);
            let total = (1.0 + price_return) * (1.0 + fx) - 1.0;
            let contribution = weight * total;
            let local_contribution = weight * price_return;

            if status.is_covered() {
                coverage += weight;
            }
            if status == SignalStatus::Untracked {
                untracked_weight += weight;
                untracked_contributions.push(contributions.len());
            }
            nav_return += contribution;
            local_return += local_contribution;
            contributions.push(Contribution {
                index: i,
                weight,
                status,
                price_return,
                fx_return: fx,
                contribution,
                local_contribution,
                country: h.country,
            });
        }

        // The residual model replaces untracked holdings and covers the
        // undisclosed remainder.
        let undisclosed = (1.0 - disclosed).max(0.0);
        let (residual_weight, residual_contribution) = match input.residual {
            Some(r) => {
                if !r.nav_return.is_finite() {
                    return Err(CoreError::NonFinite("residual return"));
                }
                for &k in &untracked_contributions {
                    let c = &mut contributions[k];
                    nav_return -= c.contribution;
                    local_return -= c.local_contribution;
                    c.contribution = 0.0;
                    c.local_contribution = 0.0;
                }
                let w = untracked_weight + undisclosed;
                (w, w * r.nav_return)
            }
            None => (0.0, 0.0),
        };
        nav_return += residual_contribution;
        local_return += residual_contribution;

        let nav_to_base_fx = match fx_return(
            input.fx_reference,
            input.fx_now,
            input.nav_currency,
            input.base_currency,
        ) {
            Some(f) => f,
            None => {
                for c in [input.nav_currency, input.base_currency] {
                    if !missing_fx.contains(&c) {
                        missing_fx.push(c);
                    }
                }
                0.0
            }
        };
        let base_return = (1.0 + nav_return) * (1.0 + nav_to_base_fx) - 1.0;

        Ok(Estimate {
            nav_return,
            base_return,
            local_return,
            fx_contribution: base_return - local_return,
            nav_to_base_fx,
            coverage,
            residual_weight,
            residual_contribution,
            contributions,
            missing_fx,
        })
    }

    /// Weight and contribution per signal status.
    pub fn by_status(&self) -> BTreeMap<SignalStatus, Bucket> {
        let mut out: BTreeMap<SignalStatus, Bucket> = BTreeMap::new();
        for c in &self.contributions {
            let b = out.entry(c.status).or_default();
            b.weight += c.weight;
            b.contribution += c.contribution;
        }
        out
    }

    /// Weight and contribution per issuer country (`None` = unknown).
    pub fn by_country(&self) -> BTreeMap<Option<CountryCode>, Bucket> {
        let mut out: BTreeMap<Option<CountryCode>, Bucket> = BTreeMap::new();
        for c in &self.contributions {
            let b = out.entry(c.country).or_default();
            b.weight += c.weight;
            b.contribution += c.contribution;
        }
        out
    }

    /// The `n` holdings with the largest absolute contribution, largest first.
    pub fn top_contributors(&self, n: usize) -> Vec<&Contribution> {
        let mut v: Vec<&Contribution> = self.contributions.iter().collect();
        v.sort_by(|a, b| b.contribution.abs().total_cmp(&a.contribution.abs()));
        v.truncate(n);
        v
    }

    /// Share of the covered weight whose signal is the holding's own or an
    /// alternative listing, including a closed market's unchanged price (as
    /// opposed to a proxy). 1.0 when nothing is covered.
    pub fn live_share(&self) -> f64 {
        let mut live = 0.0;
        let mut covered = 0.0;
        for c in &self.contributions {
            if c.status.is_covered() {
                covered += c.weight;
                if matches!(
                    c.status,
                    SignalStatus::Live | SignalStatus::AltListing | SignalStatus::Cash | SignalStatus::Closed
                ) {
                    live += c.weight;
                }
            }
        }
        if covered > 0.0 { live / covered } else { 1.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;

    const EPS: f64 = 1e-12;

    fn holding(w: f64, ccy: Currency, class: AssetClass, country: &str) -> Holding {
        Holding {
            id: None,
            name: format!("{ccy}-{w}"),
            weight: w,
            currency: Some(ccy),
            country: Some(country.parse().unwrap()),
            asset_class: class,
        }
    }

    /// Reference: USDSEK 10, EURSEK 11. Now: USDSEK 10.2 (+2 %), EURSEK 11 (flat).
    fn fx() -> (FxSnapshot, FxSnapshot) {
        let mut a = FxSnapshot::new(Currency::SEK);
        a.set(Currency::USD, 10.0);
        a.set(Currency::EUR, 11.0);
        let mut b = FxSnapshot::new(Currency::SEK);
        b.set(Currency::USD, 10.2);
        b.set(Currency::EUR, 11.0);
        (a, b)
    }

    fn input<'a>(
        holdings: &'a [Holding],
        signals: &'a [Option<PriceSignal>],
        fx: &'a (FxSnapshot, FxSnapshot),
    ) -> EstimateInput<'a> {
        EstimateInput {
            nav_currency: Currency::SEK,
            base_currency: Currency::SEK,
            hedged: false,
            holdings,
            signals,
            weights: None,
            fx_reference: &fx.0,
            fx_now: &fx.1,
            residual: None,
        }
    }

    #[test]
    fn single_currency_weighted_sum() {
        let h = [
            holding(0.6, Currency::SEK, AssetClass::Equity, "SE"),
            holding(0.4, Currency::SEK, AssetClass::Equity, "SE"),
        ];
        let s = [
            Some(PriceSignal::live(0.01, Currency::SEK)),
            Some(PriceSignal::live(-0.02, Currency::SEK)),
        ];
        let fx = fx();
        let e = Estimate::compute(&input(&h, &s, &fx)).unwrap();
        assert_relative_eq!(e.nav_return, 0.6 * 0.01 - 0.4 * 0.02, epsilon = EPS);
        assert_relative_eq!(e.base_return, e.nav_return, epsilon = EPS);
        assert_relative_eq!(e.fx_contribution, 0.0, epsilon = EPS);
        assert_relative_eq!(e.coverage, 1.0, epsilon = EPS);
    }

    #[test]
    fn foreign_holding_compounds_price_and_fx() {
        // 50 % US stock +1 % in USD while USD +2 % vs SEK; 50 % SEK cash.
        let h = [
            holding(0.5, Currency::USD, AssetClass::Equity, "US"),
            holding(0.5, Currency::SEK, AssetClass::Cash, "SE"),
        ];
        let s = [Some(PriceSignal::live(0.01, Currency::USD)), None];
        let fx = fx();
        let e = Estimate::compute(&input(&h, &s, &fx)).unwrap();
        let us_total = 1.01 * 1.02 - 1.0;
        assert_relative_eq!(e.nav_return, 0.5 * us_total, epsilon = EPS);
        assert_relative_eq!(e.local_return, 0.5 * 0.01, epsilon = EPS);
        assert_relative_eq!(e.fx_contribution, 0.5 * us_total - 0.005, epsilon = EPS);
        assert_relative_eq!(e.contributions[0].fx_return, 0.02, epsilon = EPS);
        // Cash is covered even without a signal.
        assert_eq!(e.contributions[1].status, SignalStatus::Cash);
        assert_relative_eq!(e.coverage, 1.0, epsilon = EPS);
    }

    #[test]
    fn hedged_class_removes_holding_fx() {
        let h = [holding(1.0, Currency::USD, AssetClass::Equity, "US")];
        let s = [Some(PriceSignal::live(0.01, Currency::USD))];
        let fx = fx();
        let mut inp = input(&h, &s, &fx);
        inp.hedged = true;
        let e = Estimate::compute(&inp).unwrap();
        assert_relative_eq!(e.nav_return, 0.01, epsilon = EPS);
        assert_relative_eq!(e.fx_contribution, 0.0, epsilon = EPS);
    }

    #[test]
    fn base_currency_conversion() {
        // EUR-denominated fund holding a USD stock (flat in USD), displayed in SEK.
        let h = [holding(1.0, Currency::USD, AssetClass::Equity, "US")];
        let s = [Some(PriceSignal::live(0.0, Currency::USD))];
        let fx = fx();
        let mut inp = input(&h, &s, &fx);
        inp.nav_currency = Currency::EUR;
        let e = Estimate::compute(&inp).unwrap();
        // USD in EUR: (10.2/11)/(10/11) − 1 = 2 %. EUR→SEK flat.
        assert_relative_eq!(e.nav_return, 0.02, epsilon = EPS);
        assert_relative_eq!(e.nav_to_base_fx, 0.0, epsilon = EPS);
        assert_relative_eq!(e.base_return, 0.02, epsilon = EPS);
        assert_relative_eq!(e.fx_contribution, 0.02, epsilon = EPS);

        // Same fund, now with EURSEK +1 % as well.
        let mut now = fx.1.clone();
        now.set(Currency::EUR, 11.11);
        now.set(Currency::USD, 10.2 * 1.01); // keep USD/EUR move at +2 %
        let fx2 = (fx.0.clone(), now);
        let mut inp = input(&h, &s, &fx2);
        inp.nav_currency = Currency::EUR;
        let e = Estimate::compute(&inp).unwrap();
        assert_relative_eq!(e.nav_return, 0.02, epsilon = 1e-9);
        assert_relative_eq!(e.nav_to_base_fx, 0.01, epsilon = 1e-9);
        assert_relative_eq!(e.base_return, 1.02 * 1.01 - 1.0, epsilon = 1e-9);
    }

    #[test]
    fn closed_holding_moves_with_fx_and_is_covered() {
        let h = [holding(1.0, Currency::USD, AssetClass::Equity, "US")];
        let s = [Some(PriceSignal::closed(Currency::USD))];
        let fx = fx();
        let e = Estimate::compute(&input(&h, &s, &fx)).unwrap();
        assert_relative_eq!(e.nav_return, 0.02, epsilon = EPS);
        assert_relative_eq!(e.coverage, 1.0, epsilon = EPS);
        assert_relative_eq!(e.live_share(), 1.0, epsilon = EPS);
    }

    #[test]
    fn stale_holding_still_moves_with_fx_but_is_not_covered() {
        let h = [holding(1.0, Currency::USD, AssetClass::Equity, "US")];
        let s = [Some(PriceSignal::stale(Currency::USD))];
        let fx = fx();
        let e = Estimate::compute(&input(&h, &s, &fx)).unwrap();
        assert_relative_eq!(e.nav_return, 0.02, epsilon = EPS);
        assert_relative_eq!(e.coverage, 0.0, epsilon = EPS);
    }

    #[test]
    fn alt_listing_uses_its_own_currency() {
        // Taiwanese stock priced through a USD ADR: +3 % in USD, USD +2 %.
        let h = [holding(1.0, "TWD".parse().unwrap(), AssetClass::Equity, "TW")];
        let s = [Some(PriceSignal::alt_listing(0.03, Currency::USD))];
        let fx = fx();
        let e = Estimate::compute(&input(&h, &s, &fx)).unwrap();
        assert_relative_eq!(e.nav_return, 1.03 * 1.02 - 1.0, epsilon = EPS);
        assert!(e.missing_fx.is_empty()); // TWD not needed
    }

    #[test]
    fn untracked_and_undisclosed_without_residual() {
        // 40 % priced (+1 %), 30 % untracked in EUR (EUR flat), 30 % undisclosed.
        let h = [
            holding(0.4, Currency::SEK, AssetClass::Equity, "SE"),
            holding(0.3, Currency::EUR, AssetClass::Bond, "DE"),
        ];
        let s = [Some(PriceSignal::live(0.01, Currency::SEK)), None];
        let fx = fx();
        let e = Estimate::compute(&input(&h, &s, &fx)).unwrap();
        assert_relative_eq!(e.nav_return, 0.004, epsilon = EPS);
        assert_relative_eq!(e.coverage, 0.4, epsilon = EPS);
        assert_eq!(e.residual_weight, 0.0);
    }

    #[test]
    fn residual_replaces_untracked_and_covers_undisclosed() {
        let h = [
            holding(0.4, Currency::SEK, AssetClass::Equity, "SE"),
            holding(0.3, Currency::USD, AssetClass::Equity, "US"), // untracked, USD +2 %
        ];
        let s = [Some(PriceSignal::live(0.01, Currency::SEK)), None];
        let fx = fx();
        let mut inp = input(&h, &s, &fx);
        inp.residual = Some(ResidualSignal {
            nav_return: 0.005,
            quality: 0.8,
        });
        let e = Estimate::compute(&inp).unwrap();
        // 0.4·1 % + (0.3 + 0.3)·0.5 %; the untracked holding's FX is replaced.
        assert_relative_eq!(e.residual_weight, 0.6, epsilon = EPS);
        assert_relative_eq!(e.residual_contribution, 0.003, epsilon = EPS);
        assert_relative_eq!(e.nav_return, 0.004 + 0.003, epsilon = EPS);
        assert_relative_eq!(e.contributions[1].contribution, 0.0, epsilon = EPS);
    }

    #[test]
    fn missing_fx_is_reported_and_treated_as_flat() {
        let h = [holding(1.0, Currency::JPY, AssetClass::Equity, "JP")];
        let s = [Some(PriceSignal::live(0.01, Currency::JPY))];
        let fx = fx();
        let e = Estimate::compute(&input(&h, &s, &fx)).unwrap();
        assert_relative_eq!(e.nav_return, 0.01, epsilon = EPS);
        assert_eq!(e.missing_fx, vec![Currency::JPY]);
    }

    #[test]
    fn override_weights_and_length_checks() {
        let h = [holding(0.5, Currency::SEK, AssetClass::Equity, "SE")];
        let s = [Some(PriceSignal::live(0.02, Currency::SEK))];
        let fx = fx();
        let w = [0.8];
        let mut inp = input(&h, &s, &fx);
        inp.weights = Some(&w);
        assert_relative_eq!(Estimate::compute(&inp).unwrap().nav_return, 0.016, epsilon = EPS);

        let bad_w = [0.8, 0.2];
        inp.weights = Some(&bad_w);
        assert!(matches!(Estimate::compute(&inp), Err(CoreError::LengthMismatch { .. })));

        let no_signals: [Option<PriceSignal>; 0] = [];
        let inp = input(&h, &no_signals, &fx);
        assert!(matches!(Estimate::compute(&inp), Err(CoreError::LengthMismatch { .. })));
    }

    #[test]
    fn non_finite_inputs_are_rejected() {
        let h = [holding(1.0, Currency::SEK, AssetClass::Equity, "SE")];
        let s = [Some(PriceSignal::live(f64::NAN, Currency::SEK))];
        let fx = fx();
        assert!(matches!(
            Estimate::compute(&input(&h, &s, &fx)),
            Err(CoreError::NonFinite(_))
        ));
    }

    #[test]
    fn breakdowns_and_top_contributors() {
        let h = [
            holding(0.5, Currency::USD, AssetClass::Equity, "US"),
            holding(0.3, Currency::SEK, AssetClass::Equity, "SE"),
            holding(0.2, Currency::SEK, AssetClass::Equity, "SE"),
        ];
        let s = [
            Some(PriceSignal::proxy(0.01, 1.2, Currency::USD)),
            Some(PriceSignal::live(-0.05, Currency::SEK)),
            Some(PriceSignal::live(0.001, Currency::SEK)),
        ];
        let fx = fx();
        let e = Estimate::compute(&input(&h, &s, &fx)).unwrap();
        let st = e.by_status();
        assert_relative_eq!(st[&SignalStatus::Proxy].weight, 0.5, epsilon = EPS);
        assert_relative_eq!(st[&SignalStatus::Live].weight, 0.5, epsilon = EPS);
        let ct = e.by_country();
        assert_relative_eq!(ct[&Some("SE".parse().unwrap())].weight, 0.5, epsilon = EPS);
        let top = e.top_contributors(2);
        assert_eq!(top[0].index, 0); // 0.5·(1.012·1.02 − 1) ≈ +1.61 %
        assert_eq!(top[1].index, 1); // 0.3·−5 % = −1.5 %
        assert_relative_eq!(e.live_share(), 0.5, epsilon = EPS);
        // Sum of buckets equals the total.
        let sum: f64 = st.values().map(|b| b.contribution).sum();
        assert_relative_eq!(sum, e.nav_return, epsilon = EPS);
    }
}
