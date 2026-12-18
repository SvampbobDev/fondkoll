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
    /// A newer list of the largest holdings from another source, and
    /// whether the weights above are re-weighted to it.
    #[serde(default, skip_serializing_if = "WeightRefresh::is_empty")]
    pub refresh: WeightRefresh,
}

/// A newer list of a fund's largest holdings, from another source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewerWeights {
    pub source_id: String,
    pub as_of: NaiveDate,
    pub holdings: Vec<Holding>,
}

/// Newer weights for a filing's largest holdings (see
/// [`HoldingsSnapshot::reweighted`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WeightRefresh {
    /// A newer list was looked for, whether or not one was found.
    #[serde(default)]
    pub checked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newer: Option<NewerWeights>,
    /// The holdings' weights are the mix, not the filing's own.
    #[serde(default)]
    pub applied: bool,
}

impl WeightRefresh {
    pub fn is_empty(&self) -> bool {
        *self == WeightRefresh::default()
    }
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

    /// These holdings with the weights of `refresh.newer` where it lists
    /// them: its holdings get its weights, those it adds are appended, and
    /// the others are scaled so the listed total stays the same (down to
    /// zero, never below). Entries without an identifier are ignored. `None`
    /// when there is no newer list, it is not later than `as_of`, or it
    /// shares no holding with this one.
    pub fn reweighted(&self) -> Option<HoldingsSnapshot> {
        let newer = self.refresh.newer.as_ref().filter(|n| n.as_of > self.as_of)?;
        let listed: Vec<&Holding> = newer.holdings.iter().filter(|h| h.id.is_some()).collect();
        let newer_weight = |h: &Holding| {
            h.id.as_ref()
                .and_then(|id| listed.iter().find(|n| n.id.as_ref() == Some(id)))
                .map(|n| n.weight)
        };
        let matched: f64 = self
            .holdings
            .iter()
            .filter(|h| newer_weight(h).is_some())
            .map(|h| h.weight)
            .sum();
        if !self.holdings.iter().any(|h| newer_weight(h).is_some()) {
            return None;
        }
        let total = self.disclosed_weight();
        let listed_total: f64 = listed.iter().map(|h| h.weight).sum();
        let rest = total - matched;
        let k = if rest.abs() < 1e-12 {
            1.0
        } else {
            ((total - listed_total) / rest).max(0.0)
        };
        let mut holdings: Vec<Holding> = self
            .holdings
            .iter()
            .map(|h| Holding {
                weight: newer_weight(h).unwrap_or(h.weight * k),
                ..h.clone()
            })
            .collect();
        for n in &listed {
            if !self.holdings.iter().any(|h| h.id == n.id) {
                holdings.push((*n).clone());
            }
        }
        Some(HoldingsSnapshot {
            holdings,
            refresh: WeightRefresh {
                applied: true,
                ..self.refresh.clone()
            },
            ..self.clone()
        })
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
            refresh: Default::default(),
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

    // ------------------------------------------------- re-weighting

    const RA: &str = "US0378331005";
    const RB: &str = "US5949181045";
    const RC: &str = "US67066G1040";
    const RD: &str = "US0231351067";
    const RE: &str = "US02079K1079";
    const RF: &str = "US11135F1012";

    fn day(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    /// A filing as of 2026-09-30: A 10 %, B 10 %, C 30 %, D 50 %.
    fn filing(newer: Option<(&str, Vec<Holding>)>) -> HoldingsSnapshot {
        let mut s = snap(
            ROOT,
            vec![
                h(Some(RA), 0.10, AssetClass::Equity),
                h(Some(RB), 0.10, AssetClass::Equity),
                h(Some(RC), 0.30, AssetClass::Equity),
                h(Some(RD), 0.50, AssetClass::Equity),
            ],
        );
        s.refresh.checked = true;
        s.refresh.newer = newer.map(|(as_of, holdings)| NewerWeights {
            source_id: "avanza".into(),
            as_of: day(as_of),
            holdings,
        });
        s
    }

    fn weight(s: &HoldingsSnapshot, id: &str) -> f64 {
        let id = SecurityId::Isin(isin(id));
        s.holdings.iter().find(|h| h.id.as_ref() == Some(&id)).unwrap().weight
    }

    #[test]
    fn reweight_moves_listed_holdings_and_scales_the_rest() {
        let f = filing(Some((
            "2026-11-30",
            vec![
                h(Some(RA), 0.15, AssetClass::Equity),
                h(Some(RB), 0.05, AssetClass::Equity),
            ],
        )));
        let m = f.reweighted().unwrap();
        assert_relative_eq!(weight(&m, RA), 0.15, epsilon = 1e-12);
        assert_relative_eq!(weight(&m, RB), 0.05, epsilon = 1e-12);
        assert_relative_eq!(weight(&m, RC), 0.30, epsilon = 1e-12);
        assert_relative_eq!(weight(&m, RD), 0.50, epsilon = 1e-12);
        assert_relative_eq!(m.disclosed_weight(), 1.0, epsilon = 1e-12);
        assert!(m.refresh.applied);
        assert_eq!((m.as_of, m.source_id.as_str()), (f.as_of, f.source_id.as_str()));
    }

    #[test]
    fn holdings_only_avanza_lists_are_added() {
        let mut e = h(Some(RE), 0.10, AssetClass::Equity);
        e.name = "Alphabet".into();
        let f = filing(Some(("2026-11-30", vec![h(Some(RA), 0.20, AssetClass::Equity), e])));
        let m = f.reweighted().unwrap();
        let k = (1.0 - 0.30) / (1.0 - 0.10);
        assert_relative_eq!(weight(&m, RA), 0.20, epsilon = 1e-12);
        assert_relative_eq!(weight(&m, RE), 0.10, epsilon = 1e-12);
        assert_relative_eq!(weight(&m, RC), 0.30 * k, epsilon = 1e-12);
        assert_relative_eq!(weight(&m, RD), 0.50 * k, epsilon = 1e-12);
        assert_relative_eq!(m.disclosed_weight(), 1.0, epsilon = 1e-12);
        assert!(m.holdings.iter().any(|x| x.name == "Alphabet"));
    }

    #[test]
    fn entries_without_an_identifier_are_ignored() {
        let alone = filing(Some(("2026-11-30", vec![h(Some(RA), 0.20, AssetClass::Equity)])));
        let with_future = filing(Some((
            "2026-11-30",
            vec![h(Some(RA), 0.20, AssetClass::Equity), h(None, 0.05, AssetClass::Other)],
        )));
        assert_eq!(
            alone.reweighted().unwrap().holdings,
            with_future.reweighted().unwrap().holdings
        );
    }

    #[test]
    fn rest_never_goes_negative() {
        let f = filing(Some((
            "2026-11-30",
            vec![
                h(Some(RA), 0.60, AssetClass::Equity),
                h(Some(RB), 0.50, AssetClass::Equity),
            ],
        )));
        let m = f.reweighted().unwrap();
        assert_eq!(weight(&m, RC), 0.0);
        assert_eq!(weight(&m, RD), 0.0);
    }

    #[test]
    fn not_newer_or_no_match_gives_none() {
        let same_day = filing(Some(("2026-09-30", vec![h(Some(RA), 0.20, AssetClass::Equity)])));
        assert!(same_day.reweighted().is_none());
        let no_match = filing(Some(("2026-11-30", vec![h(Some(RF), 0.20, AssetClass::Equity)])));
        assert!(no_match.reweighted().is_none());
        assert!(filing(None).reweighted().is_none());
    }

    #[test]
    fn old_snapshot_json_still_reads() {
        let json =
            r#"{"fund":"SE0003299999","as_of":"2026-09-30","source":"regulatory","source_id":"fi_se","holdings":[]}"#;
        let s: HoldingsSnapshot = serde_json::from_str(json).unwrap();
        assert_eq!(s.refresh, WeightRefresh::default());
        assert!(!serde_json::to_string(&s).unwrap().contains("refresh"));
    }
}
