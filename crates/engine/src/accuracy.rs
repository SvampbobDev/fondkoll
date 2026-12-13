//! Accuracy tracking and tuning from final estimates and published NAVs.
//!
//! Each valuation day's final estimate is compared with the NAV return the
//! fund then published. From that history:
//!
//! * the **tracking error** (exponentially weighted RMSE of the errors)
//!   feeds the confidence score and gives today's estimate an expected
//!   error band, widened or narrowed by how today's confidence compares with
//!   the history's;
//! * the **residual beta** rescales the modelled part of the fund (the
//!   undisclosed weight and holdings without a price). It is the Bayesian
//!   least-squares fit of what the modelled part should have returned, with
//!   a normal prior around 1. The daily estimate errors are the noise, so a
//!   modelled part that is small next to them stays close to 1.
//!
//! Days whose error is larger than [`OUTLIER`] are left out: those are almost
//! always distributions (ex-dividend days) or data errors, not estimate error.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use fondkoll_core::accuracy::ewma_rmse;
use fondkoll_core::{AccuracyPoint, AccuracyStats};
use fondkoll_data::FinalEstimate;

/// Errors beyond this are treated as distributions or bad data.
pub const OUTLIER: f64 = 0.03;
/// Days with an actual needed before the tracking error is used.
const MIN_TE_DAYS: usize = 5;
/// Half-life of the tracking error weighting, in days.
const TE_HALF_LIFE: f64 = 20.0;
/// Days needed before the residual beta moves away from 1.
const MIN_BETA_DAYS: usize = 15;
/// Prior standard deviation of the residual beta around 1.
const BETA_PRIOR_SD: f64 = 0.5;
/// Modelled weight below which a day says little about the residual model.
const MIN_RESIDUAL_WEIGHT: f64 = 0.02;
const BETA_RANGE: (f64, f64) = (0.0, 2.0);

/// What has been learned from a fund's accuracy history.
#[derive(Debug, Clone, PartialEq)]
pub struct Tuning {
    /// Factor applied to the residual model's return.
    pub residual_beta: f64,
    /// Exponentially weighted RMSE of the daily errors.
    pub tracking_error: Option<f64>,
    /// Mean confidence score of the days behind `tracking_error`.
    pub mean_confidence: Option<f64>,
    pub stats: Option<AccuracyStats>,
    /// Days with an actual that were left out as outliers.
    pub outliers: usize,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            residual_beta: 1.0,
            tracking_error: None,
            mean_confidence: None,
            stats: None,
            outliers: 0,
        }
    }
}

impl Tuning {
    /// Learn from finals (oldest first).
    pub fn from_finals(finals: &[FinalEstimate]) -> Tuning {
        let with_actual: Vec<(&FinalEstimate, f64)> = finals.iter().filter_map(|f| f.actual.map(|a| (f, a))).collect();
        let (usable, outliers): (Vec<_>, Vec<_>) = with_actual
            .into_iter()
            .partition(|(f, a)| (f.estimated - a).abs() <= OUTLIER && a.is_finite());
        let points: Vec<AccuracyPoint> = usable
            .iter()
            .map(|(f, a)| AccuracyPoint {
                date: f.nav_date,
                estimated: f.estimated,
                actual: *a,
            })
            .collect();
        let n = points.len();
        let tracking_error = (n >= MIN_TE_DAYS).then(|| ewma_rmse(&points, TE_HALF_LIFE)).flatten();
        let mean_confidence =
            (n >= MIN_TE_DAYS).then(|| usable.iter().map(|(f, _)| f.confidence).sum::<f64>() / n as f64);
        Tuning {
            residual_beta: residual_beta(&usable),
            tracking_error,
            mean_confidence,
            stats: AccuracyStats::compute(&points),
            outliers: outliers.len(),
        }
    }

    /// Expected size of today's error: the tracking error scaled by how
    /// today's confidence compares with the history's.
    pub fn expected_error(&self, confidence: f64) -> Option<f64> {
        let te = self.tracking_error?;
        let mean = self.mean_confidence.filter(|m| *m > 0.0)?;
        let ratio = if confidence > 0.0 { mean / confidence } else { 3.0 };
        Some(te * ratio.clamp(0.5, 3.0))
    }
}

/// Factor on the modelled part: what it should have contributed (actual
/// minus the priced part) regressed on what the raw model said, with prior
/// beta ~ N(1, BETA_PRIOR_SD²) and the mean squared estimate error as noise.
fn residual_beta(days: &[(&FinalEstimate, f64)]) -> f64 {
    let xy: Vec<(f64, f64)> = days
        .iter()
        .filter(|(f, _)| f.residual.weight >= MIN_RESIDUAL_WEIGHT)
        .map(|(f, a)| (f.residual.weight * f.residual.raw_return, a - f.priced()))
        .filter(|(x, y)| x.is_finite() && y.is_finite())
        .collect();
    let n = xy.len();
    if n < MIN_BETA_DAYS {
        return 1.0;
    }
    let sxx: f64 = xy.iter().map(|(x, _)| x * x).sum();
    let sxy: f64 = xy.iter().map(|(x, y)| x * y).sum();
    if sxx <= 0.0 {
        return 1.0;
    }
    let noise = days.iter().map(|(f, a)| (f.estimated - a).powi(2)).sum::<f64>() / days.len() as f64;
    let prior = noise / (BETA_PRIOR_SD * BETA_PRIOR_SD);
    ((sxy + prior) / (sxx + prior)).clamp(BETA_RANGE.0, BETA_RANGE.1)
}

/// Published returns for final estimates still without one: the NAV on the
/// day against the NAV on the previous valuation day (`previous`).
pub fn actuals(
    pending: impl IntoIterator<Item = NaiveDate>,
    navs: &BTreeMap<NaiveDate, f64>,
    previous: impl Fn(NaiveDate) -> Option<NaiveDate>,
) -> Vec<(NaiveDate, f64)> {
    pending
        .into_iter()
        .filter_map(|d| {
            let now = navs.get(&d)?;
            let before = navs.get(&previous(d)?)?;
            (*before > 0.0).then(|| (d, now / before - 1.0))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;
    use fondkoll_data::ResidualPart;

    fn d(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 1).unwrap() + chrono::TimeDelta::days(i64::from(day))
    }

    fn fin(day: u32, priced: f64, raw: f64, actual: Option<f64>) -> FinalEstimate {
        let residual = ResidualPart {
            weight: 0.3,
            raw_return: raw,
            beta: 1.0,
        };
        FinalEstimate {
            nav_date: d(day),
            estimated: priced + residual.contribution(),
            actual,
            confidence: 0.8,
            coverage: 0.7,
            residual,
            replayed: false,
        }
    }

    #[test]
    fn residual_beta_is_fitted_and_shrunk() {
        // The modelled part really moves half as much as the model says.
        let finals: Vec<FinalEstimate> = (0..40)
            .map(|i| {
                let raw = if i % 2 == 0 { 0.01 } else { -0.008 } * (1.0 + f64::from(i) / 40.0);
                let priced = 0.002 * f64::from(i % 3);
                fin(i, priced, raw, Some(priced + 0.3 * 0.5 * raw))
            })
            .collect();
        let t = Tuning::from_finals(&finals);
        // All error comes from the modelled part: noise = Σ(0.15·raw)²/n and
        // sxx = Σ(0.3·raw)², so the prior weighs sxx/n: (0.5·n + 1)/(n + 1).
        assert_relative_eq!(t.residual_beta, 21.0 / 41.0, epsilon = 1e-9);
        assert_eq!(t.stats.unwrap().n, 40);
        assert!(t.tracking_error.unwrap() > 0.0);

        // Too little history: no tuning.
        assert_eq!(Tuning::from_finals(&finals[..10]).residual_beta, 1.0);
    }

    #[test]
    fn small_modelled_part_drowned_in_noise_stays_near_one() {
        // 2% modelled weight; the priced part misses by ±0.4% a day,
        // independently of the model's sign.
        let finals: Vec<FinalEstimate> = (0..32)
            .map(|i| {
                let raw = if i % 2 == 0 { 0.01 } else { -0.01 };
                let mut f = fin(i, 0.0, raw, None);
                f.residual.weight = 0.02;
                f.estimated = f.residual.contribution();
                let noise = if (i / 2) % 2 == 0 { 0.004 } else { -0.004 };
                f.actual = Some(f.estimated + noise);
                f
            })
            .collect();
        let b = Tuning::from_finals(&finals).residual_beta;
        assert!((b - 1.0).abs() < 0.05, "beta {b}");
    }

    #[test]
    fn outliers_and_missing_actuals_are_left_out() {
        let finals = vec![
            fin(0, 0.01, 0.0, Some(0.011)),
            fin(1, 0.01, 0.0, Some(-0.04)), // ex-dividend day
            fin(2, 0.01, 0.0, None),
        ];
        let t = Tuning::from_finals(&finals);
        assert_eq!(t.outliers, 1);
        assert_eq!(t.stats.unwrap().n, 1);
        assert!(t.tracking_error.is_none(), "too few days");
    }

    #[test]
    fn expected_error_scales_with_confidence() {
        let t = Tuning {
            tracking_error: Some(0.002),
            mean_confidence: Some(0.8),
            ..Tuning::default()
        };
        assert_relative_eq!(t.expected_error(0.8).unwrap(), 0.002);
        assert_relative_eq!(t.expected_error(0.4).unwrap(), 0.004);
        assert_relative_eq!(t.expected_error(0.0).unwrap(), 0.006); // capped
        assert!(Tuning::default().expected_error(0.8).is_none());
    }

    #[test]
    fn actuals_use_previous_valuation_day() {
        let navs: BTreeMap<NaiveDate, f64> = [(d(0), 100.0), (d(3), 102.0), (d(4), 101.0)].into();
        // Valuation days 0, 3, 4 (1 and 2 are a weekend).
        let prev = |x: NaiveDate| match (x - d(0)).num_days() {
            3 => Some(d(0)),
            4 => Some(d(3)),
            5 => Some(d(4)),
            _ => None,
        };
        let got = actuals([d(3), d(4), d(5)], &navs, prev);
        assert_eq!(got.len(), 2, "no NAV yet for day 5");
        assert_relative_eq!(got[0].1, 0.02, epsilon = 1e-12);
        assert_relative_eq!(got[1].1, 101.0 / 102.0 - 1.0);
    }
}
