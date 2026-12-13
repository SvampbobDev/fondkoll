//! Holdings, holdings snapshots, weight drift and fund-of-funds look-through.

use std::collections::HashSet;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::currency::{CountryCode, Currency};
use crate::ids::{Isin, SecurityId};

/// Broad asset class of a holding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetClass {
    Equity,
    Bond,
    /// Another fund or ETF; may be resolved recursively.
    Fund,
    Cash,
    Derivative,
    Other,
}

/// Where a holdings snapshot came from, in rough order of preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    /// Regulatory filing (FI Sweden, SEC N-PORT, …).
    Regulatory,
    /// Fund company / ETF issuer file.
    Issuer,
    /// Third-party aggregator (e.g. a broker's fund page).
    Aggregator,
    /// User-maintained file.
    Manual,
    /// No holdings: the fund is modelled by proxies only.
    Proxy,
}

/// One position in a fund.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Holding {
    pub id: Option<SecurityId>,
    pub name: String,
    /// Share of the fund's net assets as a fraction (0.05 = 5 %). Can be
    /// negative for short positions or liabilities.
    pub weight: f64,
    /// Currency the position is priced in.
    pub currency: Option<Currency>,
    /// Issuer country, used for regional breakdowns and proxies.
    pub country: Option<CountryCode>,
    pub asset_class: AssetClass,
}

/// A fund's holdings as published by one source on one date.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HoldingsSnapshot {
    pub fund: Isin,
    /// Date the holdings refer to (not when they were fetched).
    pub as_of: NaiveDate,
    pub source: SourceKind,
    /// Identifier of the concrete source adapter, e.g. `"fi_se"`.
    pub source_id: String,
    pub holdings: Vec<Holding>,
    /// Whole-fund weight per country (fractions), when the source publishes
    /// it separately from a partial holdings list. Used to model the
    /// undisclosed remainder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub country_weights: Vec<(CountryCode, f64)>,
}

impl HoldingsSnapshot {
    /// Weight per country of the part not covered by listed holdings, as
    /// fractions of that part (summing to 1). Uses `country_weights` minus
    /// the listed holdings' countries; empty when unknown.
    pub fn undisclosed_countries(&self) -> Vec<(CountryCode, f64)> {
        let undisclosed = self.undisclosed_weight();
        if self.country_weights.is_empty() || undisclosed < 1e-6 {
            return Vec::new();
        }
        let mut rest: Vec<(CountryCode, f64)> = self
            .country_weights
            .iter()
            .map(|&(c, w)| {
                let listed: f64 = self
                    .holdings
                    .iter()
                    .filter(|h| h.country == Some(c))
                    .map(|h| h.weight)
                    .sum();
                (c, (w - listed).max(0.0))
            })
            .filter(|(_, w)| *w > 1e-9)
            .collect();
        let total: f64 = rest.iter().map(|(_, w)| w).sum();
        if total < 1e-9 {
            return Vec::new();
        }
        for (_, w) in &mut rest {
            *w /= total;
        }
        rest
    }

    /// Sum of the listed weights. For a top-10 factsheet this is well below 1.
    pub fn disclosed_weight(&self) -> f64 {
        self.holdings.iter().map(|h| h.weight).sum()
    }

    /// Weight not described by any listed holding (never negative).
    pub fn undisclosed_weight(&self) -> f64 {
        (1.0 - self.disclosed_weight()).max(0.0)
    }

    /// Age of the holdings in days at `today`.
    pub fn age_days(&self, today: NaiveDate) -> i64 {
        (today - self.as_of).num_days()
    }

    /// Weights adjusted for price moves since `as_of`.
    ///
    /// `growth[i]` is holding *i*'s value relative (in the fund's currency) from
    /// `as_of` until now; `None` means unknown and is treated as unchanged.
    /// The undisclosed remainder is also treated as unchanged in value. The
    /// weights are renormalised against the new total fund value:
    /// `w'ᵢ = wᵢ·gᵢ / (Σⱼ wⱼ·gⱼ + undisclosed)`.
    ///
    /// # Panics
    /// If `growth` does not have one entry per holding.
    pub fn drift_adjusted_weights(&self, growth: &[Option<f64>]) -> Vec<f64> {
        assert_eq!(growth.len(), self.holdings.len(), "one growth factor per holding");
        let grown: Vec<f64> = self
            .holdings
            .iter()
            .zip(growth)
            .map(|(h, g)| h.weight * g.filter(|g| g.is_finite() && *g > 0.0).unwrap_or(1.0))
            .collect();
        let total: f64 = grown.iter().sum::<f64>() + self.undisclosed_weight();
        if total.abs() < f64::EPSILON {
            return self.holdings.iter().map(|h| h.weight).collect();
        }
        grown.iter().map(|w| w / total).collect()
    }
}

/// A holding after fund-of-funds look-through, with the chain of funds it
/// was reached through.
#[derive(Debug, Clone, PartialEq)]
pub struct LookThroughHolding {
    pub holding: Holding,
    /// Underlying funds between the root fund and this holding (empty for a
    /// direct holding).
    pub via: Vec<SecurityId>,
}

/// Flatten fund-of-funds holdings.
///
/// Holdings of class [`AssetClass::Fund`] whose identifier `lookup` can resolve
/// are replaced by the underlying fund's holdings, scaled by the parent weight.
/// The underlying fund's undisclosed remainder is kept as a residual holding
/// of the underlying fund itself, so total weight is preserved. Cycles and
/// depth beyond `max_depth` stop the recursion; the fund holding is then kept
/// as is.
pub fn look_through<F>(root: &HoldingsSnapshot, lookup: F, max_depth: usize) -> Vec<LookThroughHolding>
where
    F: Fn(&SecurityId) -> Option<HoldingsSnapshot>,
{
    let mut out = Vec::new();
    let mut visiting: HashSet<SecurityId> = HashSet::new();
    visiting.insert(SecurityId::Isin(root.fund));
    expand(&root.holdings, 1.0, &[], &lookup, max_depth, &mut visiting, &mut out);
    out
}

fn expand<F>(
    holdings: &[Holding],
    scale: f64,
    via: &[SecurityId],
    lookup: &F,
    depth_left: usize,
    visiting: &mut HashSet<SecurityId>,
    out: &mut Vec<LookThroughHolding>,
) where
    F: Fn(&SecurityId) -> Option<HoldingsSnapshot>,
{
    for h in holdings {
        let underlying = match (&h.id, h.asset_class) {
            (Some(id), AssetClass::Fund) if depth_left > 0 && !visiting.contains(id) => {
                lookup(id).map(|s| (id.clone(), s))
            }
            _ => None,
        };
        match underlying {
            Some((id, snap)) => {
                let w = scale * h.weight;
                let mut path = via.to_vec();
                path.push(id.clone());
                visiting.insert(id.clone());
                expand(&snap.holdings, w, &path, lookup, depth_left - 1, visiting, out);
                visiting.remove(&id);
                let rest = snap.undisclosed_weight();
                if rest > 0.0 {
                    let mut residual = h.clone();
                    residual.weight = w * rest;
                    out.push(LookThroughHolding {
                        holding: residual,
                        via: via.to_vec(),
                    });
                }
            }
            None => {
                let mut scaled = h.clone();
                scaled.weight *= scale;
                out.push(LookThroughHolding {
                    holding: scaled,
                    via: via.to_vec(),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;

    fn isin(s: &str) -> Isin {
        s.parse().unwrap()
    }

    fn h(id: Option<&str>, w: f64, class: AssetClass) -> Holding {
        Holding {
            id: id.map(|s| SecurityId::Isin(isin(s))),
            name: id.unwrap_or("cash").to_owned(),
            weight: w,
            currency: Some(Currency::SEK),
            country: None,
            asset_class: class,
        }
    }

    fn snap(fund: &str, holdings: Vec<Holding>) -> HoldingsSnapshot {
        HoldingsSnapshot {
            fund: isin(fund),
            as_of: NaiveDate::from_ymd_opt(2026, 9, 30).unwrap(),
            source: SourceKind::Regulatory,
            source_id: "test".into(),
            holdings,
            country_weights: Vec::new(),
        }
    }

    const ROOT: &str = "SE0003299999";
    const A: &str = "US0378331005";
    const B: &str = "SE0000115446";
    const FUND2: &str = "LU0099574567";

    #[test]
    fn disclosed_and_age() {
        let s = snap(
            ROOT,
            vec![h(Some(A), 0.4, AssetClass::Equity), h(Some(B), 0.2, AssetClass::Equity)],
        );
        assert_relative_eq!(s.disclosed_weight(), 0.6, epsilon = 1e-12);
        assert_relative_eq!(s.undisclosed_weight(), 0.4, epsilon = 1e-12);
        assert_eq!(s.age_days(NaiveDate::from_ymd_opt(2026, 12, 13).unwrap()), 74);
    }

    #[test]
    fn undisclosed_countries_subtract_listed_holdings() {
        let us: CountryCode = "US".parse().unwrap();
        let se: CountryCode = "SE".parse().unwrap();
        let mut a = h(Some(A), 0.3, AssetClass::Equity);
        a.country = Some(us);
        let mut b = h(Some(B), 0.1, AssetClass::Equity);
        b.country = Some(se);
        let mut s = snap(ROOT, vec![a, b]);
        assert!(s.undisclosed_countries().is_empty(), "no country breakdown");
        // Whole fund: 60% US, 40% SE. Listed: 30% US, 10% SE. Rest: 30/30.
        s.country_weights = vec![(us, 0.6), (se, 0.4)];
        let rest = s.undisclosed_countries();
        assert_eq!(rest.len(), 2);
        for (_, w) in &rest {
            assert_relative_eq!(*w, 0.5, epsilon = 1e-12);
        }
    }

    #[test]
    fn drift_full_disclosure() {
        // 50/50 fund; A doubles, B unchanged → 2/3 and 1/3.
        let s = snap(
            ROOT,
            vec![h(Some(A), 0.5, AssetClass::Equity), h(Some(B), 0.5, AssetClass::Equity)],
        );
        let w = s.drift_adjusted_weights(&[Some(2.0), Some(1.0)]);
        assert_relative_eq!(w[0], 2.0 / 3.0, epsilon = 1e-12);
        assert_relative_eq!(w[1], 1.0 / 3.0, epsilon = 1e-12);
    }

    #[test]
    fn drift_partial_disclosure_keeps_remainder_flat() {
        // Only A listed at 40 %; A +50 % → 0.6 / (0.6 + 0.6) = 0.5.
        let s = snap(ROOT, vec![h(Some(A), 0.4, AssetClass::Equity)]);
        let w = s.drift_adjusted_weights(&[Some(1.5)]);
        assert_relative_eq!(w[0], 0.5, epsilon = 1e-12);
        // Unknown growth leaves the weight unchanged.
        let w = s.drift_adjusted_weights(&[None]);
        assert_relative_eq!(w[0], 0.4, epsilon = 1e-12);
    }

    #[test]
    fn look_through_scales_and_keeps_residual() {
        let root = snap(
            ROOT,
            vec![
                h(Some(FUND2), 0.6, AssetClass::Fund),
                h(Some(B), 0.4, AssetClass::Equity),
            ],
        );
        // Underlying fund only discloses 50 % (A).
        let inner = snap(FUND2, vec![h(Some(A), 0.5, AssetClass::Equity)]);
        let flat = look_through(
            &root,
            |id| (id.as_isin() == Some(&isin(FUND2))).then(|| inner.clone()),
            3,
        );
        assert_eq!(flat.len(), 3);
        let total: f64 = flat.iter().map(|x| x.holding.weight).sum();
        assert_relative_eq!(total, 1.0, epsilon = 1e-12);
        let a = flat.iter().find(|x| x.holding.name == A).unwrap();
        assert_relative_eq!(a.holding.weight, 0.3, epsilon = 1e-12);
        assert_eq!(a.via, vec![SecurityId::Isin(isin(FUND2))]);
        // Residual of the underlying fund, reached directly from the root.
        let resid = flat.iter().find(|x| x.holding.name == FUND2).unwrap();
        assert_relative_eq!(resid.holding.weight, 0.3, epsilon = 1e-12);
        assert!(resid.via.is_empty());
    }

    #[test]
    fn look_through_stops_on_cycles() {
        // ROOT holds FUND2, which holds ROOT again.
        let root = snap(ROOT, vec![h(Some(FUND2), 1.0, AssetClass::Fund)]);
        let inner = snap(FUND2, vec![h(Some(ROOT), 1.0, AssetClass::Fund)]);
        let flat = look_through(
            &root,
            |id| {
                if id.as_isin() == Some(&isin(FUND2)) {
                    Some(inner.clone())
                } else if id.as_isin() == Some(&isin(ROOT)) {
                    Some(root.clone())
                } else {
                    None
                }
            },
            10,
        );
        assert_eq!(flat.len(), 1);
        assert_eq!(flat[0].holding.name, ROOT);
        assert_relative_eq!(flat[0].holding.weight, 1.0);
    }

    #[test]
    fn look_through_respects_depth() {
        let root = snap(ROOT, vec![h(Some(FUND2), 1.0, AssetClass::Fund)]);
        let inner = snap(FUND2, vec![h(Some(A), 1.0, AssetClass::Equity)]);
        let flat = look_through(&root, |_| Some(inner.clone()), 0);
        assert_eq!(flat[0].holding.name, FUND2);
    }
}
