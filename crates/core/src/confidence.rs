//! A heuristic 0–1 confidence score for an estimate.
//!
//! The weights here are fixed. The tracking error the engine measures against
//! published NAVs (`engine/src/accuracy.rs`) scales the score per fund.

use serde::{Deserialize, Serialize};

/// Inputs to the confidence score.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ConfidenceInputs {
    /// Share of the fund priced individually (0–1).
    pub coverage: f64,
    /// Weight modelled by a residual/proxy model (0–1).
    pub residual_weight: f64,
    /// R² of the residual model (0–1).
    pub residual_quality: f64,
    /// Share of the covered weight priced from its own listing rather than a proxy (0–1).
    pub live_share: f64,
    /// Age of the holdings in days; `None` for proxy-only funds.
    pub holdings_age_days: Option<i64>,
    /// Historical RMS of (estimate − actual) daily returns relative to the
    /// RMS of the actual daily returns: how large the error is next to a
    /// typical day's move, so volatile and calm funds are judged alike.
    pub relative_error: Option<f64>,
    /// Some FX rate was missing.
    pub missing_fx: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfidenceLevel {
    Low,
    Medium,
    High,
}

impl ConfidenceLevel {
    /// The level a score falls in: High from 0.75, Medium from 0.5.
    pub fn of(score: f64) -> ConfidenceLevel {
        if score >= 0.75 {
            ConfidenceLevel::High
        } else if score >= 0.5 {
            ConfidenceLevel::Medium
        } else {
            ConfidenceLevel::Low
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Confidence {
    pub score: f64,
    pub level: ConfidenceLevel,
    /// The score without the tracking-error factor: how complete and fresh
    /// today's inputs are, regardless of the fund's track record. Stored with
    /// each estimate and compared across days, where the track record would
    /// otherwise count twice.
    pub data_score: f64,
}

/// Relative error at which the tracking factor halves: the estimate misses
/// by half a typical day's move.
const REL_HALF: f64 = 0.5;
/// Holdings age at which the age factor reaches its floor.
const AGE_FLOOR_DAYS: f64 = 365.0;
const AGE_FLOOR: f64 = 0.6;

impl Confidence {
    pub fn score(i: &ConfidenceInputs) -> Confidence {
        let clamp01 = |x: f64| if x.is_finite() { x.clamp(0.0, 1.0) } else { 0.0 };

        // How much of the fund is explained: priced weight counts fully, the
        // residual model counts by its fit.
        let explained = clamp01(clamp01(i.coverage) + clamp01(i.residual_weight) * clamp01(i.residual_quality));

        // Proxies are less precise than the holding's own price.
        let live_factor = 0.7 + 0.3 * clamp01(i.live_share);

        let age_factor = i.holdings_age_days.map_or(1.0, |d| {
            let d = (d.max(0) as f64).min(AGE_FLOOR_DAYS);
            1.0 - (1.0 - AGE_FLOOR) * d / AGE_FLOOR_DAYS
        });

        let te_factor = i
            .relative_error
            .filter(|t| t.is_finite() && *t >= 0.0)
            .map_or(1.0, |t| 1.0 / (1.0 + t / REL_HALF));

        let fx_factor = if i.missing_fx { 0.8 } else { 1.0 };

        let data_score = clamp01(explained * live_factor * age_factor * fx_factor);
        let score = clamp01(data_score * te_factor);
        let level = ConfidenceLevel::of(score);
        Confidence {
            score,
            level,
            data_score,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_follows_the_score_thresholds() {
        assert_eq!(ConfidenceLevel::of(0.75), ConfidenceLevel::High);
        assert_eq!(ConfidenceLevel::of(0.749), ConfidenceLevel::Medium);
        assert_eq!(ConfidenceLevel::of(0.5), ConfidenceLevel::Medium);
        assert_eq!(ConfidenceLevel::of(0.49), ConfidenceLevel::Low);
        assert_eq!(ConfidenceLevel::of(f64::NAN), ConfidenceLevel::Low);
    }

    fn base() -> ConfidenceInputs {
        ConfidenceInputs {
            coverage: 1.0,
            residual_weight: 0.0,
            residual_quality: 0.0,
            live_share: 1.0,
            holdings_age_days: Some(0),
            relative_error: None,
            missing_fx: false,
        }
    }

    #[test]
    fn data_score_leaves_out_the_tracking_factor() {
        let mut i = base();
        i.coverage = 0.5;
        i.relative_error = Some(0.5);
        let c = Confidence::score(&i);
        assert!((c.data_score - 0.5).abs() < 1e-12);
        assert!(
            (c.score - 0.25).abs() < 1e-12,
            "the tracking factor halves the score when the error is half a typical move"
        );
    }

    #[test]
    fn perfect_inputs_score_one() {
        let c = Confidence::score(&base());
        assert!((c.score - 1.0).abs() < 1e-12);
        assert_eq!(c.level, ConfidenceLevel::High);
    }

    #[test]
    fn each_factor_lowers_the_score() {
        let full = Confidence::score(&base()).score;
        let tweaks: [fn(&mut ConfidenceInputs); 5] = [
            |i| i.coverage = 0.5,
            |i| i.live_share = 0.0,
            |i| i.holdings_age_days = Some(120),
            |i| i.relative_error = Some(0.2),
            |i| i.missing_fx = true,
        ];
        for t in tweaks {
            let mut i = base();
            t(&mut i);
            assert!(Confidence::score(&i).score < full);
        }
    }

    #[test]
    fn residual_model_adds_by_quality() {
        let mut i = base();
        i.coverage = 0.5;
        let without = Confidence::score(&i).score;
        i.residual_weight = 0.5;
        i.residual_quality = 0.9;
        let with = Confidence::score(&i).score;
        assert!(with > without);
        assert!((with - 0.95).abs() < 1e-12);
    }

    #[test]
    fn garbage_inputs_stay_in_range() {
        let i = ConfidenceInputs {
            coverage: f64::NAN,
            residual_weight: 7.0,
            residual_quality: -1.0,
            live_share: 2.0,
            holdings_age_days: Some(-5),
            relative_error: Some(f64::INFINITY),
            missing_fx: false,
        };
        let c = Confidence::score(&i);
        assert!((0.0..=1.0).contains(&c.score));
        assert_eq!(c.level, ConfidenceLevel::Low);
    }
}
