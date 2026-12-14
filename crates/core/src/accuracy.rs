//! Accuracy of final estimates against the official NAV.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

/// One day's final estimate and the realised NAV return, both in the NAV
/// currency.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AccuracyPoint {
    pub date: NaiveDate,
    pub estimated: f64,
    pub actual: f64,
}

impl AccuracyPoint {
    /// `estimated − actual`.
    pub fn error(&self) -> f64 {
        self.estimated - self.actual
    }
}

/// Summary statistics over a set of accuracy points.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AccuracyStats {
    pub n: usize,
    /// Mean error (bias).
    pub mean_error: f64,
    pub mean_abs_error: f64,
    pub rmse: f64,
    /// Sample standard deviation of the errors.
    pub tracking_error: f64,
    pub max_abs_error: f64,
    /// Share of days where the estimate had the same sign as the actual
    /// return (days with a zero actual return are skipped).
    pub direction_hit_rate: Option<f64>,
    /// Pearson correlation between estimates and actuals.
    pub correlation: Option<f64>,
}

impl AccuracyStats {
    /// `None` if there are no finite points.
    pub fn compute(points: &[AccuracyPoint]) -> Option<AccuracyStats> {
        let pts: Vec<&AccuracyPoint> = points
            .iter()
            .filter(|p| p.estimated.is_finite() && p.actual.is_finite())
            .collect();
        let n = pts.len();
        if n == 0 {
            return None;
        }
        let nf = n as f64;
        let errors: Vec<f64> = pts.iter().map(|p| p.error()).collect();
        let mean_error = errors.iter().sum::<f64>() / nf;
        let mean_abs_error = errors.iter().map(|e| e.abs()).sum::<f64>() / nf;
        let rmse = (errors.iter().map(|e| e * e).sum::<f64>() / nf).sqrt();
        let max_abs_error = errors.iter().fold(0.0_f64, |m, e| m.max(e.abs()));
        let tracking_error = if n > 1 {
            (errors.iter().map(|e| (e - mean_error).powi(2)).sum::<f64>() / (nf - 1.0)).sqrt()
        } else {
            0.0
        };

        let signed: Vec<&&AccuracyPoint> = pts.iter().filter(|p| p.actual != 0.0).collect();
        let direction_hit_rate = (!signed.is_empty()).then(|| {
            signed
                .iter()
                .filter(|p| p.estimated.signum() == p.actual.signum() && p.estimated != 0.0)
                .count() as f64
                / signed.len() as f64
        });

        let correlation = if n > 1 {
            let me = pts.iter().map(|p| p.estimated).sum::<f64>() / nf;
            let ma = pts.iter().map(|p| p.actual).sum::<f64>() / nf;
            let (mut sea, mut see, mut saa) = (0.0, 0.0, 0.0);
            for p in &pts {
                let (de, da) = (p.estimated - me, p.actual - ma);
                sea += de * da;
                see += de * de;
                saa += da * da;
            }
            (see > 0.0 && saa > 0.0).then(|| sea / (see * saa).sqrt())
        } else {
            None
        };

        Some(AccuracyStats {
            n,
            mean_error,
            mean_abs_error,
            rmse,
            tracking_error,
            max_abs_error,
            direction_hit_rate,
            correlation,
        })
    }
}

/// Exponentially weighted RMSE of the errors, most recent last. `half_life`
/// is in observations. Used to weight recent accuracy more when tuning.
pub fn ewma_rmse(points: &[AccuracyPoint], half_life: f64) -> Option<f64> {
    let errors: Vec<f64> = points.iter().map(AccuracyPoint::error).collect();
    ewma_rms(&errors, half_life)
}

/// Exponentially weighted root mean square of `values`, most recent last,
/// skipping values that are not finite. `half_life` is in observations.
pub fn ewma_rms(values: &[f64], half_life: f64) -> Option<f64> {
    if !(half_life.is_finite() && half_life > 0.0) {
        return None;
    }
    let decay = 0.5_f64.powf(1.0 / half_life);
    let mut w = 1.0;
    let (mut num, mut den) = (0.0, 0.0);
    for v in values.iter().rev().filter(|v| v.is_finite()) {
        num += w * v * v;
        den += w;
        w *= decay;
    }
    (den > 0.0).then(|| (num / den).sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;

    fn p(day: u32, est: f64, act: f64) -> AccuracyPoint {
        AccuracyPoint {
            date: NaiveDate::from_ymd_opt(2026, 12, day).unwrap(),
            estimated: est,
            actual: act,
        }
    }

    #[test]
    fn stats_by_hand() {
        let pts = [p(7, 0.010, 0.012), p(8, -0.005, -0.004), p(9, 0.002, -0.001)];
        let s = AccuracyStats::compute(&pts).unwrap();
        // errors: -0.002, -0.001, 0.003
        assert_eq!(s.n, 3);
        assert_relative_eq!(s.mean_error, 0.0, epsilon = 1e-15);
        assert_relative_eq!(s.mean_abs_error, 0.002, epsilon = 1e-15);
        assert_relative_eq!(s.rmse, (14e-6_f64 / 3.0).sqrt(), epsilon = 1e-15);
        assert_relative_eq!(s.tracking_error, (14e-6_f64 / 2.0).sqrt(), epsilon = 1e-15);
        assert_relative_eq!(s.max_abs_error, 0.003, epsilon = 1e-15);
        assert_relative_eq!(s.direction_hit_rate.unwrap(), 2.0 / 3.0, epsilon = 1e-15);
        assert!(s.correlation.unwrap() > 0.9);
    }

    #[test]
    fn empty_and_single() {
        assert!(AccuracyStats::compute(&[]).is_none());
        let s = AccuracyStats::compute(&[p(7, 0.01, 0.01)]).unwrap();
        assert_eq!(s.tracking_error, 0.0);
        assert!(s.correlation.is_none());
    }

    #[test]
    fn ewma_weights_recent_errors_more() {
        let old_bad = [p(7, 0.05, 0.0), p(8, 0.0, 0.0), p(9, 0.0, 0.0)];
        let new_bad = [p(7, 0.0, 0.0), p(8, 0.0, 0.0), p(9, 0.05, 0.0)];
        assert!(ewma_rmse(&new_bad, 1.0).unwrap() > ewma_rmse(&old_bad, 1.0).unwrap());
        assert!(ewma_rmse(&old_bad, 0.0).is_none());
        assert!(ewma_rmse(&[], 1.0).is_none());
    }
}
