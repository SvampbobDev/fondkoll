//! Which valuation point fits a fund. Past days are replayed at several
//! candidate valuation points and FX fixings, and each candidate is scored
//! by how well its estimates follow the published NAV returns.
//!
//! The score is R²: the squared correlation of the estimates with the NAV
//! returns (0 when they move against each other). It does not depend on the
//! estimate's scale, so holdings that have drifted since the filing hurt
//! every candidate alike, while a valuation point that misses part of the
//! day's moves shows up as a poor fit.

use std::fmt;

use chrono::{NaiveDate, NaiveTime};

use crate::accuracy::{AccuracyPoint, AccuracyStats};
use crate::valuation::{FxFixing, ValuationPoint};

/// Days scored before a candidate can be suggested.
pub const MIN_FIT_DAYS: usize = 20;
/// How much better (in R²) a candidate must fit than the current setting to
/// be suggested.
pub const MIN_FIT_GAIN: f64 = 0.1;
/// A suggested candidate fits at least this well.
pub const MIN_SUGGESTED_FIT: f64 = 0.3;

/// A valuation point and FX fixing to test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    pub valuation: ValuationPoint,
    /// `None`: FX at the valuation point.
    pub fx_fixing: Option<FxFixing>,
}

impl Candidate {
    /// The settings worth testing for a fund set to `current`, `current`
    /// first. Times are in the current setting's time zone: a 16:00
    /// snapshot, the closes up to 18:00 (European markets closed, US still
    /// trading) and the closes up to 23:00 (after the US close). Each is
    /// tried with FX at the valuation point and at the 16:00 London fixing,
    /// unless the fund is hedged, where FX does not count.
    pub fn candidates(current: Candidate, hedged: bool) -> Vec<Candidate> {
        let tz = current.valuation.tz();
        let at = |h| NaiveTime::from_hms_opt(h, 0, 0).expect("valid time");
        let points = [
            ValuationPoint::Snapshot { time: at(16), tz },
            ValuationPoint::MarketCloses { cutoff: at(18), tz },
            ValuationPoint::MarketCloses { cutoff: at(23), tz },
        ];
        let fixings = if hedged {
            vec![current.fx_fixing]
        } else {
            vec![None, Some(FxFixing::london_close())]
        };
        let mut out = vec![current];
        for valuation in points {
            for &fx_fixing in &fixings {
                let c = Candidate { valuation, fx_fixing };
                if !out.contains(&c) {
                    out.push(c);
                }
            }
        }
        out
    }

    /// Stored form: `<valuation point>|<FX fixing or empty>`.
    pub fn key(&self) -> String {
        format!(
            "{}|{}",
            self.valuation,
            self.fx_fixing.map(|f| f.to_string()).unwrap_or_default()
        )
    }

    pub fn from_key(s: &str) -> Option<Candidate> {
        let (v, fx) = s.split_once('|')?;
        Some(Candidate {
            valuation: v.parse().ok()?,
            fx_fixing: if fx.is_empty() { None } else { Some(fx.parse().ok()?) },
        })
    }
}

impl fmt::Display for Candidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.fx_fixing {
            Some(fx) => write!(f, "{}, FX at {fx}", self.valuation),
            None => self.valuation.fmt(f),
        }
    }
}

/// How well one candidate followed the published NAVs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CandidateScore {
    pub candidate: Candidate,
    /// Days scored.
    pub days: usize,
    /// Squared correlation of the estimates with the NAV returns.
    pub r_squared: f64,
    /// Root mean square error of the untuned estimates.
    pub rmse: f64,
}

/// Every candidate's score, best first, and when they were scored.
#[derive(Debug, Clone, PartialEq)]
pub struct ValuationFit {
    pub scored_on: NaiveDate,
    pub scores: Vec<CandidateScore>,
}

impl ValuationFit {
    /// Score `candidates` from their estimates (`estimates[c][day]`) and
    /// the published returns (`actuals[day]`). Only days every candidate
    /// has an estimate for count, so the candidates are compared on the
    /// same days; days where any estimate misses by more than `outlier`
    /// (dividends, data errors) are left out.
    pub fn score(
        scored_on: NaiveDate,
        candidates: &[Candidate],
        estimates: &[Vec<Option<f64>>],
        actuals: &[f64],
        outlier: f64,
    ) -> ValuationFit {
        let days: Vec<usize> = (0..actuals.len())
            .filter(|&d| {
                let a = actuals[d];
                a.is_finite()
                    && estimates.iter().all(|e| {
                        e.get(d)
                            .copied()
                            .flatten()
                            .is_some_and(|x| x.is_finite() && (x - a).abs() <= outlier)
                    })
            })
            .collect();
        let mut scores: Vec<CandidateScore> = candidates
            .iter()
            .zip(estimates)
            .map(|(c, e)| {
                let points: Vec<AccuracyPoint> = days
                    .iter()
                    .map(|&d| AccuracyPoint {
                        date: scored_on,
                        estimated: e[d].unwrap_or_default(),
                        actual: actuals[d],
                    })
                    .collect();
                let stats = AccuracyStats::compute(&points);
                CandidateScore {
                    candidate: *c,
                    days: days.len(),
                    r_squared: stats
                        .as_ref()
                        .and_then(|s| s.correlation)
                        .map_or(0.0, |r| r.max(0.0).powi(2)),
                    rmse: stats.map_or(0.0, |s| s.rmse),
                }
            })
            .collect();
        // Stable: on a tie the earlier candidate (the current one) stays first.
        scores.sort_by(|a, b| b.r_squared.total_cmp(&a.r_squared));
        ValuationFit { scored_on, scores }
    }

    /// The score of `c`, if it was tested.
    pub fn get(&self, c: &Candidate) -> Option<&CandidateScore> {
        self.scores.iter().find(|s| s.candidate == *c)
    }

    /// The best candidate, if it fits clearly better than `current` over
    /// enough days.
    pub fn suggestion(&self, current: &Candidate) -> Option<&CandidateScore> {
        let best = self.scores.first()?;
        let now = self.get(current)?;
        (best.candidate != *current
            && best.days >= MIN_FIT_DAYS
            && best.r_squared >= MIN_SUGGESTED_FIT
            && best.r_squared - now.r_squared >= MIN_FIT_GAIN)
            .then_some(best)
    }

    /// Stored form: the date, then one tab-separated line per candidate.
    pub fn encode(&self) -> String {
        let mut s = self.scored_on.to_string();
        for c in &self.scores {
            s.push_str(&format!(
                "\n{}\t{}\t{}\t{}",
                c.candidate.key(),
                c.days,
                c.r_squared,
                c.rmse
            ));
        }
        s
    }

    pub fn decode(s: &str) -> Option<ValuationFit> {
        let mut lines = s.lines();
        let scored_on = lines.next()?.parse().ok()?;
        let scores = lines
            .map(|l| {
                let mut p = l.split('\t');
                Some(CandidateScore {
                    candidate: Candidate::from_key(p.next()?)?,
                    days: p.next()?.parse().ok()?,
                    r_squared: p.next()?.parse().ok()?,
                    rmse: p.next()?.parse().ok()?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(ValuationFit { scored_on, scores })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(v: &str, fx: Option<&str>) -> Candidate {
        Candidate {
            valuation: v.parse().unwrap(),
            fx_fixing: fx.map(|f| f.parse().unwrap()),
        }
    }

    #[test]
    fn candidates_start_with_the_current_setting() {
        let current = cand("16:00 Europe/Stockholm", None);
        let c = Candidate::candidates(current, false);
        assert_eq!(c[0], current);
        assert_eq!(c.len(), 6, "three points, with and without the London fixing");
        assert!(c.contains(&cand("close 23:00 Europe/Stockholm", Some("16:00 Europe/London"))));
        assert!(c.contains(&cand("close 18:00 Europe/Stockholm", None)));

        // An unusual current setting is tested too; a hedged fund keeps its FX.
        let odd = cand("close 22:00 Europe/Luxembourg", None);
        let c = Candidate::candidates(odd, true);
        assert_eq!(c.len(), 4);
        assert_eq!(c[0], odd);
        assert!(
            c.iter()
                .all(|x| x.fx_fixing.is_none() && x.valuation.tz() == odd.valuation.tz())
        );
    }

    #[test]
    fn the_candidate_that_follows_the_navs_wins() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let early = cand("16:00 Europe/Stockholm", None);
        let late = cand("close 23:00 Europe/Stockholm", None);
        // The fund strikes its NAV late: the late replay follows it (with
        // drifted holdings, at 80%), the early one sees only half the day.
        let actuals: Vec<f64> = (0..30).map(|i| ((i * 7 % 11) as f64 - 5.0) / 500.0).collect();
        let late_est: Vec<Option<f64>> = actuals.iter().map(|a| Some(0.8 * a)).collect();
        let early_est: Vec<Option<f64>> = actuals
            .iter()
            .enumerate()
            .map(|(i, a)| Some(0.5 * a + if i % 2 == 0 { 0.004 } else { -0.004 }))
            .collect();
        let fit = ValuationFit::score(today, &[early, late], &[early_est, late_est], &actuals, 0.03);
        assert_eq!(fit.scores[0].candidate, late);
        assert!(
            (fit.scores[0].r_squared - 1.0).abs() < 1e-9,
            "scale does not lower the fit"
        );
        assert!(fit.scores[1].r_squared < 0.7);
        assert_eq!(fit.suggestion(&early).map(|s| s.candidate), Some(late));
        assert_eq!(fit.suggestion(&late), None, "already the best");

        // Too few days: no suggestion.
        let short = ValuationFit::score(
            today,
            &[early, late],
            &[vec![Some(0.0); 5], actuals[..5].iter().map(|a| Some(*a)).collect()],
            &actuals[..5],
            0.03,
        );
        assert_eq!(short.suggestion(&early), None);
    }

    #[test]
    fn candidates_are_compared_on_the_same_days() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let a = cand("16:00 Europe/Stockholm", None);
        let b = cand("close 23:00 Europe/Stockholm", None);
        let actuals = [0.01, -0.01, 0.05, 0.002];
        let fit = ValuationFit::score(
            today,
            &[a, b],
            &[
                vec![Some(0.01), None, Some(0.0), Some(0.002)],
                vec![Some(0.01), Some(-0.01), Some(0.05), Some(0.002)],
            ],
            &actuals,
            0.03,
        );
        // Day 1 lacks a's estimate, day 2 is an outlier for a.
        assert!(fit.scores.iter().all(|s| s.days == 2));
    }

    #[test]
    fn encode_round_trips() {
        let fit = ValuationFit {
            scored_on: NaiveDate::from_ymd_opt(2026, 12, 14).unwrap(),
            scores: vec![
                CandidateScore {
                    candidate: cand("close 23:00 Europe/Stockholm", Some("16:00 Europe/London")),
                    days: 38,
                    r_squared: 0.66,
                    rmse: 0.0041,
                },
                CandidateScore {
                    candidate: cand("16:00 Europe/Stockholm", None),
                    days: 38,
                    r_squared: 0.0,
                    rmse: 0.012,
                },
            ],
        };
        assert_eq!(ValuationFit::decode(&fit.encode()), Some(fit.clone()));
        assert_eq!(ValuationFit::decode("garbage"), None);
        assert_eq!(
            fit.scores[0].candidate.to_string(),
            "close 23:00 Europe/Stockholm, FX at 16:00 Europe/London"
        );
    }
}
