//! Accuracy tracking and tuning from final estimates and published NAVs.
//!
//! Each valuation day's final estimate is compared with the NAV return the
//! fund then published. From that history:
//!
//! * the **tracking error** (exponentially weighted RMSE of the errors)
//!   feeds the confidence score and gives today's estimate an expected
//!   error band, widened or narrowed by how today's data score (confidence
//!   without the tracking factor) compares with the history's;
//! * the **scale** multiplies the whole estimate. It corrects estimates that
//!   are systematically too large or small on big days (holdings that have
//!   changed since the filing, or prices taken at another time than the
//!   fund's). Fitted like the residual beta below, with a prior around 1;
//! * the **residual beta** rescales the modelled part of the fund (the
//!   undisclosed weight and holdings without a price). It is the Bayesian
//!   least-squares fit of what the modelled part should have returned, with
//!   a normal prior around 1. The daily estimate errors are the noise, so a
//!   modelled part that is small next to them stays close to 1.
//!
//! Days whose error is larger than [`OUTLIER`] are left out: those are almost
//! always distributions (ex-dividend days) or data errors, not estimate error.
//!
//! A fund may publish no NAV on a valuation day (a Swedish fund of US stocks
//! on a US holiday). The next NAV then covers both days, so it is compared
//! with both days' estimates compounded; see [`settle`].

use std::collections::BTreeMap;

use chrono::NaiveDate;
use fondkoll_core::accuracy::{ewma_rms, ewma_rmse};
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
/// Days needed before the scale moves away from 1.
const MIN_SCALE_DAYS: usize = 15;
/// Prior standard deviation of the scale around 1.
const SCALE_PRIOR_SD: f64 = 0.25;
const SCALE_RANGE: (f64, f64) = (0.5, 1.5);
/// Consecutive valuation days without a NAV folded into the next one.
const MAX_SKIPPED: usize = 5;

/// What has been learned from a fund's accuracy history.
#[derive(Debug, Clone, PartialEq)]
pub struct Tuning {
    /// Factor applied to the whole estimate.
    pub scale: f64,
    /// Factor applied to the residual model's return.
    pub residual_beta: f64,
    /// Exponentially weighted RMSE of the daily errors.
    pub tracking_error: Option<f64>,
    /// Exponentially weighted RMS of the published daily returns on the same
    /// days: the size of a typical day's move.
    pub daily_volatility: Option<f64>,
    /// Mean data score (confidence without the tracking factor) of the days
    /// behind `tracking_error`.
    pub mean_confidence: Option<f64>,
    pub stats: Option<AccuracyStats>,
    /// Days with an actual that were left out as outliers.
    pub outliers: usize,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            scale: 1.0,
            residual_beta: 1.0,
            tracking_error: None,
            daily_volatility: None,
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
        let actuals: Vec<f64> = points.iter().map(|p| p.actual).collect();
        let daily_volatility = (n >= MIN_TE_DAYS).then(|| ewma_rms(&actuals, TE_HALF_LIFE)).flatten();
        let mean_confidence =
            (n >= MIN_TE_DAYS).then(|| usable.iter().map(|(f, _)| f.confidence).sum::<f64>() / n as f64);
        let scale = fit_scale(&usable);
        Tuning {
            scale,
            residual_beta: residual_beta(&usable, scale),
            tracking_error,
            daily_volatility,
            mean_confidence,
            stats: AccuracyStats::compute(&points),
            outliers: outliers.len(),
        }
    }

    /// The tracking error relative to the fund's daily volatility, for the
    /// confidence score.
    pub fn relative_error(&self) -> Option<f64> {
        let vol = self.daily_volatility.filter(|v| *v > 0.0)?;
        Some(self.tracking_error? / vol)
    }

    /// Expected size of today's error: the tracking error scaled by how
    /// today's data score compares with the history's. Both leave out the
    /// tracking factor, which the tracking error itself already measures.
    pub fn expected_error(&self, confidence: f64) -> Option<f64> {
        let te = self.tracking_error?;
        let mean = self.mean_confidence.filter(|m| *m > 0.0)?;
        let ratio = if confidence > 0.0 { mean / confidence } else { 3.0 };
        Some(te * ratio.clamp(0.5, 3.0))
    }
}

/// Bayesian slope of `y` on `x` with prior N(1, sd²), the mean squared
/// residual `noise` as noise variance, clamped to `range`.
fn shrunk_slope(sxx: f64, sxy: f64, noise: f64, sd: f64, range: (f64, f64)) -> f64 {
    let prior = noise / (sd * sd);
    if sxx + prior <= 0.0 {
        return 1.0;
    }
    ((sxy + prior) / (sxx + prior)).clamp(range.0, range.1)
}

/// Weight of each of `n` days (oldest first) for the scale and residual
/// beta: halves every [`TE_HALF_LIFE`] days back. Holdings drift away from
/// the last filing, so recent days say more about today's correction.
fn recency_weights(n: usize) -> Vec<f64> {
    let decay = 0.5_f64.powf(1.0 / TE_HALF_LIFE);
    (0..n).map(|i| decay.powi((n - 1 - i) as i32)).collect()
}

/// Weighted slope through the origin of `y` on `x`, shrunk towards 1:
/// prior ~ N(1, sd²) with `noise` (per-day variance) as noise. Weights
/// below 1 count as fractions of a day, so the prior weighs relatively more
/// when the recent history is short.
fn weighted_shrunk_slope(xyw: &[(f64, f64, f64)], noise: f64, sd: f64, range: (f64, f64)) -> f64 {
    let sxx: f64 = xyw.iter().map(|(x, _, w)| w * x * x).sum();
    let sxy: f64 = xyw.iter().map(|(x, y, w)| w * x * y).sum();
    if sxx <= 0.0 {
        return 1.0;
    }
    shrunk_slope(sxx, sxy, noise, sd, range)
}

/// Factor on the whole estimate: actual returns regressed on the unscaled
/// estimates through the origin, recent days weighted more, with prior
/// scale ~ N(1, SCALE_PRIOR_SD²) and the regression's residuals as noise.
fn fit_scale(days: &[(&FinalEstimate, f64)]) -> f64 {
    let w = recency_weights(days.len());
    let xyw: Vec<(f64, f64, f64)> = days
        .iter()
        .zip(w)
        .map(|((f, a), w)| (f.unscaled(), *a, w))
        .filter(|(x, y, _)| x.is_finite() && y.is_finite())
        .collect();
    if xyw.len() < MIN_SCALE_DAYS {
        return 1.0;
    }
    let sxx: f64 = xyw.iter().map(|(x, _, w)| w * x * x).sum();
    let sxy: f64 = xyw.iter().map(|(x, y, w)| w * x * y).sum();
    if sxx <= 0.0 {
        return 1.0;
    }
    let ols = sxy / sxx;
    // Weighted mean squared residual; one slope was fitted.
    let sw: f64 = xyw.iter().map(|(_, _, w)| w).sum();
    let n = xyw.len() as f64;
    let noise = xyw.iter().map(|(x, y, w)| w * (y - ols * x).powi(2)).sum::<f64>() / sw * n / (n - 1.0);
    weighted_shrunk_slope(&xyw, noise, SCALE_PRIOR_SD, SCALE_RANGE)
}

/// Factor on the modelled part: what it should have contributed (actual,
/// with the fund-wide `scale` taken out, minus the priced part) regressed on
/// what the raw model said, recent days weighted more, with prior beta
/// ~ N(1, BETA_PRIOR_SD²) and the mean squared estimate error as noise.
fn residual_beta(days: &[(&FinalEstimate, f64)], scale: f64) -> f64 {
    let w = recency_weights(days.len());
    let xyw: Vec<(f64, f64, f64)> = days
        .iter()
        .zip(&w)
        .filter(|((f, _), _)| f.residual.weight >= MIN_RESIDUAL_WEIGHT)
        .map(|((f, a), w)| (f.residual.weight * f.residual.raw_return, a / scale - f.priced(), *w))
        .filter(|(x, y, _)| x.is_finite() && y.is_finite())
        .collect();
    if xyw.len() < MIN_BETA_DAYS {
        return 1.0;
    }
    let sw: f64 = w.iter().sum();
    let noise = days
        .iter()
        .zip(&w)
        .map(|((f, a), w)| w * (f.unscaled() - a / scale).powi(2))
        .sum::<f64>()
        / sw;
    weighted_shrunk_slope(&xyw, noise, BETA_PRIOR_SD, BETA_RANGE)
}

/// Rows to store once NAVs are known: each pending final estimate whose
/// day has a NAV gets the return against the previous NAV. Valuation days
/// before it without a NAV (`previous` gives the valuation day before a day)
/// are folded into it: its estimate becomes all their estimates compounded,
/// and they are marked `no_nav`. `finals` is oldest first.
pub fn settle(
    finals: &[FinalEstimate],
    navs: &BTreeMap<NaiveDate, f64>,
    previous: impl Fn(NaiveDate) -> Option<NaiveDate>,
) -> Vec<FinalEstimate> {
    let by_day: BTreeMap<NaiveDate, &FinalEstimate> = finals.iter().map(|f| (f.nav_date, f)).collect();
    let mut out = Vec::new();
    for f in finals.iter().filter(|f| f.actual.is_none() && !f.no_nav) {
        let Some(now) = navs.get(&f.nav_date) else {
            continue;
        };
        // Walk back to the last day with a NAV, collecting days without one.
        let mut skipped: Vec<&FinalEstimate> = Vec::new();
        let mut p = previous(f.nav_date);
        let before = loop {
            let Some(d) = p else { break None };
            if let Some(v) = navs.get(&d) {
                break Some(*v);
            }
            match by_day.get(&d) {
                Some(s) if skipped.len() < MAX_SKIPPED => skipped.push(s),
                _ => break None,
            }
            p = previous(d);
        };
        let Some(before) = before.filter(|b| *b > 0.0) else {
            continue;
        };
        let actual = now / before - 1.0;
        if skipped.is_empty() {
            out.push(FinalEstimate {
                actual: Some(actual),
                ..*f
            });
            continue;
        }
        skipped.reverse();
        let days: Vec<&FinalEstimate> = skipped.iter().copied().chain([f]).collect();
        out.extend(skipped.iter().map(|s| FinalEstimate {
            no_nav: true,
            actual: None,
            ..**s
        }));
        out.push(fold(&days, actual));
    }
    out
}

/// Several days' final estimates as one, for the NAV that covers them all
/// (the last day's row).
fn fold(days: &[&FinalEstimate], actual: f64) -> FinalEstimate {
    let last = days[days.len() - 1];
    let compound = |r: &dyn Fn(&FinalEstimate) -> f64| days.iter().fold(1.0, |acc, f| acc * (1.0 + r(f))) - 1.0;
    let estimated = compound(&|f| f.estimated);
    let unscaled = compound(&|f| f.unscaled());
    let scale = if unscaled.abs() > 1e-12 {
        estimated / unscaled
    } else {
        last.scale
    };
    let mut residual = last.residual;
    let wb = residual.weight * residual.beta;
    residual.raw_return = if wb > 0.0 {
        days.iter().map(|f| f.residual.contribution()).sum::<f64>() / wb
    } else {
        0.0
    };
    FinalEstimate {
        nav_date: last.nav_date,
        estimated,
        actual: Some(actual),
        confidence: days.iter().map(|f| f.confidence).fold(f64::INFINITY, f64::min),
        coverage: days.iter().map(|f| f.coverage).fold(f64::INFINITY, f64::min),
        residual,
        replayed: days.iter().any(|f| f.replayed),
        scale,
        no_nav: false,
    }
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
            scale: 1.0,
            no_nav: false,
        }
    }

    #[test]
    fn scale_follows_recent_days() {
        // Holdings drift: the first 40 days match the estimate, the last 20
        // move 0.8 times as much.
        let finals: Vec<FinalEstimate> = (0..60)
            .map(|i| {
                let est = if i % 2 == 0 { 0.012 } else { -0.01 } * (1.0 + f64::from(i % 7) / 10.0);
                let actual = if i < 40 { est } else { 0.8 * est };
                let mut f = fin(i, est, 0.0, Some(actual));
                f.residual.weight = 0.0;
                f
            })
            .collect();
        let scale = Tuning::from_finals(&finals).scale;
        // Unweighted the 60 days give 0.93; weighted, the last 20 days carry
        // about 60% of the weight: 0.88.
        assert!(scale < 0.9, "scale {scale}");
        assert!(scale > 0.78, "scale {scale}");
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
        // The scale and the residual beta share the correction; together they
        // must remove most of the error.
        assert!(t.residual_beta < 0.95, "beta {}", t.residual_beta);
        let rmse = |pred: &dyn Fn(&FinalEstimate) -> f64| {
            (finals
                .iter()
                .map(|f| (pred(f) - f.actual.unwrap()).powi(2))
                .sum::<f64>()
                / finals.len() as f64)
                .sqrt()
        };
        let before = rmse(&|f| f.estimated);
        let after = rmse(&|f| t.scale * (f.priced() + f.residual.weight * t.residual_beta * f.residual.raw_return));
        assert!(after < 0.5 * before, "rmse {before} -> {after}");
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
    fn relative_error_compares_with_the_daily_moves() {
        let t = Tuning {
            tracking_error: Some(0.004),
            daily_volatility: Some(0.02),
            ..Tuning::default()
        };
        assert_relative_eq!(t.relative_error().unwrap(), 0.2);
        let calm = Tuning {
            daily_volatility: Some(0.0),
            ..t.clone()
        };
        assert!(calm.relative_error().is_none());
    }

    /// Valuation days 0, 3, 4, 5, 6 (1 and 2 are a weekend).
    fn prev(x: NaiveDate) -> Option<NaiveDate> {
        match (x - d(0)).num_days() {
            3 => Some(d(0)),
            n @ 4..=6 => Some(d(n as u32 - 1)),
            _ => None,
        }
    }

    #[test]
    fn settle_uses_previous_valuation_day() {
        let navs: BTreeMap<NaiveDate, f64> = [(d(0), 100.0), (d(3), 102.0), (d(4), 101.0)].into();
        let finals = [
            fin(3, 0.02, 0.0, None),
            fin(4, -0.01, 0.0, None),
            fin(5, 0.0, 0.0, None),
        ];
        let got = settle(&finals, &navs, prev);
        assert_eq!(got.len(), 2, "no NAV yet for day 5");
        assert_relative_eq!(got[0].actual.unwrap(), 0.02, epsilon = 1e-12);
        assert_relative_eq!(got[1].actual.unwrap(), 101.0 / 102.0 - 1.0);
        assert_eq!(got[1].estimated, finals[1].estimated);
    }

    #[test]
    fn days_without_nav_fold_into_the_next() {
        // No NAV on day 4 (a US holiday); day 5's NAV covers days 4 and 5.
        let navs: BTreeMap<NaiveDate, f64> = [(d(3), 100.0), (d(5), 103.0)].into();
        let mut finals = vec![fin(4, 0.01, 0.0, None), fin(5, 0.02, 0.0, None)];
        finals[0].confidence = 0.5;
        finals[1].replayed = true;
        let got = settle(&finals, &navs, prev);
        assert_eq!(got.len(), 2);
        assert!(got[0].no_nav && got[0].nav_date == d(4) && got[0].actual.is_none());
        let m = &got[1];
        assert_eq!(m.nav_date, d(5));
        assert_relative_eq!(m.actual.unwrap(), 0.03, epsilon = 1e-12);
        assert_relative_eq!(m.estimated, 1.01 * (1.0 + finals[1].estimated) - 1.0, epsilon = 1e-12);
        assert_eq!(m.confidence, 0.5);
        assert!(m.replayed && !m.no_nav);
        // Already settled: nothing more to do.
        let done: Vec<FinalEstimate> = got.clone();
        assert!(settle(&done, &navs, prev).is_empty());
        // Day 4 alone, before day 5's NAV is out, stays pending.
        assert!(settle(&finals[..1], &navs, prev).is_empty());
    }

    #[test]
    fn scale_corrects_estimates_that_overshoot() {
        // The fund moves 85% as much as the estimates, plus noise.
        let finals: Vec<FinalEstimate> = (0..30)
            .map(|i| {
                let e = 0.02 * ((i as f64) * 1.3).sin();
                let noise = if i % 3 == 0 { 0.002 } else { -0.001 };
                let mut f = fin(i, e, 0.0, Some(0.85 * e + noise));
                f.residual.weight = 0.0;
                f
            })
            .collect();
        let t = Tuning::from_finals(&finals);
        assert!((t.scale - 0.85).abs() < 0.03, "scale {}", t.scale);
        // A scaled estimate is unscaled before fitting, so tuning is stable.
        let rescaled: Vec<FinalEstimate> = finals
            .iter()
            .map(|f| FinalEstimate {
                estimated: f.estimated * t.scale,
                scale: t.scale,
                ..*f
            })
            .collect();
        assert_relative_eq!(Tuning::from_finals(&rescaled).scale, t.scale, epsilon = 1e-12);
        // Too few days: no scaling.
        assert_eq!(Tuning::from_finals(&finals[..10]).scale, 1.0);
    }
}
