//! Helpers for dated level series: alignment and returns.

use std::collections::BTreeMap;

use chrono::NaiveDate;

/// A series of `(date, level)` points, e.g. daily NAVs or closing prices.
pub type DatedSeries = [(NaiveDate, f64)];

/// Returns aligned across a target and several proxy series.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AlignedReturns {
    /// End date of each return interval.
    pub dates: Vec<NaiveDate>,
    /// Target return per interval.
    pub target: Vec<f64>,
    /// One row per interval with one return per proxy.
    pub proxies: Vec<Vec<f64>>,
}

/// Align a target series with proxy series and compute simple returns.
///
/// Only dates on which the target and every proxy have a positive, finite
/// level are kept. Returns are then computed between consecutive kept dates,
/// so all returns in a row span the same interval even across holidays that
/// differ between markets.
pub fn align_returns(target: &DatedSeries, proxies: &[&DatedSeries]) -> AlignedReturns {
    let valid = |v: f64| v.is_finite() && v > 0.0;
    let maps: Vec<BTreeMap<NaiveDate, f64>> = proxies
        .iter()
        .map(|s| s.iter().copied().filter(|(_, v)| valid(*v)).collect())
        .collect();
    let target_map: BTreeMap<NaiveDate, f64> = target.iter().copied().filter(|(_, v)| valid(*v)).collect();

    let common: Vec<(NaiveDate, f64, Vec<f64>)> = target_map
        .iter()
        .filter_map(|(d, t)| {
            let row: Option<Vec<f64>> = maps.iter().map(|m| m.get(d).copied()).collect();
            row.map(|r| (*d, *t, r))
        })
        .collect();

    let mut out = AlignedReturns::default();
    for pair in common.windows(2) {
        let (_, t0, p0) = &pair[0];
        let (d1, t1, p1) = &pair[1];
        out.dates.push(*d1);
        out.target.push(t1 / t0 - 1.0);
        out.proxies.push(p0.iter().zip(p1).map(|(a, b)| b / a - 1.0).collect());
    }
    out
}

/// Simple returns between consecutive levels.
pub fn simple_returns(levels: &[f64]) -> Vec<f64> {
    levels.windows(2).map(|w| w[1] / w[0] - 1.0).collect()
}

/// Compound a sequence of returns into one.
pub fn compound(returns: &[f64]) -> f64 {
    returns.iter().fold(1.0, |acc, r| acc * (1.0 + r)) - 1.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;

    fn d(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
    }

    #[test]
    fn aligns_on_common_dates() {
        // Proxy misses day 9 (holiday); target misses day 11.
        let target = [(d(7), 100.0), (d(8), 101.0), (d(9), 102.0), (d(10), 103.0)];
        let proxy = [(d(7), 50.0), (d(8), 50.5), (d(10), 52.0), (d(11), 53.0)];
        let a = align_returns(&target, &[&proxy]);
        assert_eq!(a.dates, vec![d(8), d(10)]);
        assert_relative_eq!(a.target[0], 0.01, epsilon = 1e-12);
        // Interval 8→10 spans the proxy's holiday on both series.
        assert_relative_eq!(a.target[1], 103.0 / 101.0 - 1.0, epsilon = 1e-12);
        assert_relative_eq!(a.proxies[1][0], 52.0 / 50.5 - 1.0, epsilon = 1e-12);
    }

    #[test]
    fn skips_invalid_levels() {
        let target = [(d(7), 100.0), (d(8), f64::NAN), (d(9), 0.0), (d(10), 110.0)];
        let a = align_returns(&target, &[]);
        assert_eq!(a.dates, vec![d(10)]);
        assert_relative_eq!(a.target[0], 0.1, epsilon = 1e-12);
        assert!(a.proxies[0].is_empty());
    }

    #[test]
    fn returns_and_compounding() {
        let r = simple_returns(&[100.0, 110.0, 99.0]);
        assert_relative_eq!(r[0], 0.1, epsilon = 1e-12);
        assert_relative_eq!(r[1], -0.1, epsilon = 1e-12);
        assert_relative_eq!(compound(&r), -0.01, epsilon = 1e-12);
        assert_eq!(compound(&[]), 0.0);
    }
}
