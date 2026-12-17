//! Shared chart pieces: round axis steps and their labels, view limits, the
//! fitted up/down scale and hover snapping.
//!
//! `x` values are Unix seconds on time charts, `NaiveDate::num_days_from_ce`
//! on date charts and the day index on the Accuracy charts. `y` values are
//! percent (`r * 100`).

// Used by the charts from the next commit on.
#![allow(dead_code)]

use chrono::{Datelike, Local, NaiveDate, TimeZone, Utc, Weekday};

use crate::i18n::{Language, language};
use crate::locale;

/// Least room between two axis labels, in points.
const X_LABEL_PX: f64 = 90.0;
const Y_LABEL_PX: f64 = 32.0;

/// Time steps in seconds, on round local times.
pub(crate) const TIME_STEPS: [i64; 7] = [900, 1800, 3600, 10_800, 21_600, 43_200, 86_400];

/// The smallest time step that leaves room for its labels.
pub(crate) fn time_step(span_secs: f64, width_px: f32) -> i64 {
    let least = span_secs.abs() * X_LABEL_PX / f64::from(width_px.max(1.0));
    TIME_STEPS
        .into_iter()
        .find(|s| *s as f64 >= least)
        .unwrap_or_else(|| (least / 86_400.0).ceil() as i64 * 86_400)
}

/// The instants within `bounds` (inclusive) where local time, UTC plus
/// `offset(utc_secs)` seconds, is a multiple of `step`. A local time that does
/// not exist (the hour skipped in spring) gives no mark.
pub(crate) fn time_marks(bounds: (f64, f64), step: i64, offset: impl Fn(i64) -> i64) -> Vec<f64> {
    let (lo, hi) = (bounds.0.min(bounds.1), bounds.0.max(bounds.1));
    if !lo.is_finite() || !hi.is_finite() || step <= 0 {
        return Vec::new();
    }
    let (lo, hi) = (lo.ceil() as i64, hi.floor() as i64);
    let mut marks: Vec<f64> = Vec::new();
    let mut local = (lo + offset(lo)).div_euclid(step) * step;
    loop {
        // UTC for this local time: two rounds settle the offset.
        let guess = local - offset(local - offset(lo));
        let utc = local - offset(guess);
        if utc > hi {
            break;
        }
        if utc >= lo && utc + offset(utc) == local && marks.last() != Some(&(utc as f64)) {
            marks.push(utc as f64);
        }
        local += step;
    }
    marks
}

/// The window's local offset from UTC at `utc_secs`, in seconds.
pub(crate) fn local_offset(utc_secs: i64) -> i64 {
    Local
        .timestamp_opt(utc_secs, 0)
        .single()
        .map_or(0, |t| i64::from(t.offset().local_minus_utc()))
}

/// `16:00`, or `tor 16:00` when the visible span crosses midnight.
pub(crate) fn time_label(x: f64, crosses_midnight: bool) -> String {
    let Some(t) = Utc.timestamp_opt(x as i64, 0).single() else {
        return String::new();
    };
    if crosses_midnight {
        locale::day_time(t)
    } else {
        locale::time(t)
    }
}

/// Whether the span from `lo` to `hi` (Unix seconds) holds a local midnight.
pub(crate) fn crosses_midnight(lo: f64, hi: f64) -> bool {
    let day = |x: f64| {
        let s = x as i64;
        (s + local_offset(s)).div_euclid(86_400)
    };
    lo.is_finite() && hi.is_finite() && day(lo) != day(hi)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DateStep {
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

impl DateStep {
    fn days(self) -> f64 {
        match self {
            Self::Day => 1.0,
            Self::Week => 7.0,
            Self::Month => 30.44,
            Self::Quarter => 91.3,
            Self::Year => 365.25,
        }
    }

    fn marks(self, d: NaiveDate) -> bool {
        match self {
            Self::Day => true,
            Self::Week => d.weekday() == Weekday::Mon,
            Self::Month => d.day() == 1,
            Self::Quarter => d.day() == 1 && d.month() % 3 == 1,
            Self::Year => d.day() == 1 && d.month() == 1,
        }
    }
}

/// The smallest date step that leaves room for its labels.
pub(crate) fn date_step(span_days: f64, width_px: f32) -> DateStep {
    let least = span_days.abs() * X_LABEL_PX / f64::from(width_px.max(1.0));
    [DateStep::Day, DateStep::Week, DateStep::Month, DateStep::Quarter]
        .into_iter()
        .find(|s| s.days() >= least)
        .unwrap_or(DateStep::Year)
}

/// The days within `bounds` (inclusive) that start a `step`.
pub(crate) fn date_marks(bounds: (f64, f64), step: DateStep) -> Vec<f64> {
    let (lo, hi) = (bounds.0.min(bounds.1), bounds.0.max(bounds.1));
    if !lo.is_finite() || !hi.is_finite() {
        return Vec::new();
    }
    let (lo, hi) = (lo.ceil().max(1.0) as i32, hi.floor().min(f64::from(i32::MAX)) as i32);
    (lo..=hi)
        .filter_map(NaiveDate::from_num_days_from_ce_opt)
        .filter(|d| step.marks(*d))
        .map(|d| f64::from(d.num_days_from_ce()))
        .collect()
}

/// `16 dec` for days and weeks, `jan 2026` for months and quarters, `2026`.
pub(crate) fn date_label_in(lang: Language, day: NaiveDate, step: DateStep) -> String {
    match step {
        DateStep::Day | DateStep::Week => locale::day_month_in(lang, day),
        DateStep::Month | DateStep::Quarter => {
            format!("{} {}", locale::month_name_in(lang, day.month()), day.year())
        }
        DateStep::Year => day.year().to_string(),
    }
}

pub(crate) fn date_label(day: NaiveDate, step: DateStep) -> String {
    date_label_in(language(), day, step)
}

/// Percent steps, in percentage points.
pub(crate) const PCT_STEPS: [f64; 10] = [0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0];

/// The smallest percent step that leaves room for its labels; past the
/// largest, the next multiple of 50.
pub(crate) fn pct_step(span: f64, height_px: f32) -> f64 {
    let least = span.abs() * Y_LABEL_PX / f64::from(height_px.max(1.0));
    PCT_STEPS
        .into_iter()
        .find(|s| *s >= least)
        .unwrap_or_else(|| (least / 50.0).ceil() * 50.0)
}

/// The multiples of `step` within `bounds` (inclusive).
pub(crate) fn pct_marks(bounds: (f64, f64), step: f64) -> Vec<f64> {
    let (lo, hi) = (bounds.0.min(bounds.1), bounds.0.max(bounds.1));
    if !lo.is_finite() || !hi.is_finite() || step <= 0.0 || (hi - lo) / step > 1000.0 {
        return Vec::new();
    }
    let first = (lo / step).ceil() as i64;
    let last = (hi / step).floor() as i64;
    (first..=last).map(|k| k as f64 * step).collect()
}

/// The decimals a step needs: 0 for `1`, 1 for `0.5`, 2 for `0.25`.
fn decimals(step: f64) -> usize {
    (0..2)
        .find(|d| {
            let scaled = step * 10f64.powi(*d as i32);
            (scaled - scaled.round()).abs() < 1e-9
        })
        .unwrap_or(2)
}

/// `+1 %`, `+0,5 %`, `+0,25 %`: a percent label with the decimals its step
/// needs.
pub(crate) fn pct_label_in(lang: Language, y: f64, step: f64) -> String {
    locale::pct_in(lang, y / 100.0, decimals(step))
}

pub(crate) fn pct_label(y: f64, step: f64) -> String {
    pct_label_in(language(), y, step)
}

/// `view` kept inside `data` and at least `min_span` wide. When the data is
/// shorter than `min_span`, `min_span` centred on the data.
pub(crate) fn clamp_view(view: (f64, f64), data: (f64, f64), min_span: f64) -> (f64, f64) {
    let (d0, d1) = (data.0.min(data.1), data.0.max(data.1));
    let min_span = min_span.max(0.0);
    if d1 - d0 <= min_span {
        let c = (d0 + d1) / 2.0;
        return (c - min_span / 2.0, c + min_span / 2.0);
    }
    let (v0, v1) = (view.0.min(view.1), view.0.max(view.1));
    let width = (v1 - v0).clamp(min_span, d1 - d0);
    let c = (v0 + v1) / 2.0;
    let mut lo = c - width / 2.0;
    if lo < d0 {
        lo = d0;
    }
    if lo + width > d1 {
        lo = d1 - width;
    }
    (lo, lo + width)
}

/// An up/down range for `values` (percent): their span padded by a tenth (at
/// least 0.05), including 0 when it is within 1 percentage point of them or
/// closer than twice their span. With no values, `(-0.5, 0.5)`.
pub(crate) fn fit_y(values: impl Iterator<Item = f64>) -> (f64, f64) {
    let (mut lo, mut hi) = values
        .filter(|v| v.is_finite())
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
    if lo > hi {
        return (-0.5, 0.5);
    }
    let span = hi - lo;
    let distance = if lo > 0.0 { lo } else { (-hi).max(0.0) };
    if distance <= 1.0 || distance < 2.0 * span {
        lo = lo.min(0.0);
        hi = hi.max(0.0);
    }
    let pad = (0.1 * (hi - lo)).max(0.05);
    (lo - pad, hi + pad)
}

/// The index of the x in `xs` (sorted) closest to `x`.
pub(crate) fn nearest(xs: &[f64], x: f64) -> Option<usize> {
    let i = xs.partition_point(|v| *v < x);
    match (i.checked_sub(1), xs.get(i)) {
        (Some(before), Some(after)) if x - xs[before] <= after - x => Some(before),
        (_, Some(_)) => Some(i),
        (Some(before), None) => Some(before),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use chrono::{Datelike, NaiveDate};

    use super::*;
    use crate::i18n::Language;

    #[test]
    fn time_step_gives_room_for_labels() {
        assert_eq!(time_step(86_400.0, 800.0), 10_800); // a day on 800 px: 3 h
        assert_eq!(time_step(7_200.0, 800.0), 900); // two hours: 15 min
    }

    #[test]
    fn time_marks_stay_on_local_hours_across_dst() {
        // 2026-03-29 01:00Z is when Stockholm goes from +1 h to +2 h.
        let switch = 1_774_746_000;
        let off = |t: i64| if t < switch { 3600 } else { 7200 };
        let marks = time_marks(((switch - 7200) as f64, (switch + 7200) as f64), 3600, off);
        assert!(marks.iter().all(|m| ((*m as i64) + off(*m as i64)) % 3600 == 0));
        assert_eq!(marks.len(), 5); // bounds inclusive: 23:00Z, 00:00Z … 03:00Z
    }

    #[test]
    fn time_marks_skip_the_missing_local_hour() {
        // Two-hour steps in local time across the spring change: local 02:00
        // does not exist that night (clocks go from 02:00 to 03:00).
        let switch = 1_774_746_000;
        let off = |t: i64| if t < switch { 3600 } else { 7200 };
        let marks = time_marks(((switch - 7200) as f64, (switch + 4 * 3600) as f64), 7200, off);
        let local: Vec<i64> = marks
            .iter()
            .map(|m| (*m as i64 + off(*m as i64)) % 86_400 / 3600)
            .collect();
        assert_eq!(local, vec![0, 4, 6]);
    }

    #[test]
    fn date_marks_fall_on_month_starts() {
        let d = |s: &str| f64::from(s.parse::<NaiveDate>().unwrap().num_days_from_ce());
        assert_eq!(
            date_marks((d("2026-01-10"), d("2026-04-20")), DateStep::Month),
            vec![d("2026-02-01"), d("2026-03-01"), d("2026-04-01")]
        );
    }

    #[test]
    fn date_labels_per_step() {
        let day: NaiveDate = "2026-01-16".parse().unwrap();
        assert_eq!(date_label_in(Language::Sv, day, DateStep::Day), "16 jan");
        assert_eq!(date_label_in(Language::Sv, day, DateStep::Month), "jan 2026");
        assert_eq!(date_label_in(Language::Sv, day, DateStep::Year), "2026");
    }

    #[test]
    fn pct_step_handles_tiny_and_huge_spans() {
        assert_eq!(pct_step(0.04, 240.0), 0.05);
        assert_eq!(pct_step(700.0, 280.0), 100.0);
    }

    #[test]
    fn pct_labels_drop_needless_decimals() {
        assert_eq!(pct_label_in(Language::Sv, 1.0, 1.0), "+1\u{a0}%");
        assert_eq!(pct_label_in(Language::Sv, 0.5, 0.5), "+0,5\u{a0}%");
        assert_eq!(pct_label_in(Language::Sv, 0.25, 0.25), "+0,25\u{a0}%");
        assert_eq!(pct_label_in(Language::Sv, -0.2, 0.1), "-0,2\u{a0}%");
    }

    #[test]
    fn clamp_keeps_the_view_inside_the_data() {
        assert_eq!(clamp_view((-50.0, 50.0), (0.0, 1000.0), 10.0), (0.0, 100.0));
        assert_eq!(clamp_view((990.0, 1100.0), (0.0, 1000.0), 10.0), (890.0, 1000.0));
        assert_eq!(clamp_view((500.0, 502.0), (0.0, 1000.0), 10.0), (496.0, 506.0));
    }

    #[test]
    fn clamp_keeps_the_minimum_span_when_the_data_is_shorter() {
        assert_eq!(clamp_view((0.0, 1.0), (100.0, 101.0), 7.0), (97.0, 104.0));
    }

    #[test]
    fn fit_y_includes_zero_when_near() {
        let (lo, hi) = fit_y([0.6, 0.9].into_iter());
        assert!(lo <= 0.0 && hi > 0.9);
        let (lo, _) = fit_y([20.0, 30.0].into_iter());
        assert!(lo > 0.0, "0 is more than a span away");
    }

    #[test]
    fn fit_y_with_no_points_gives_a_small_band_around_zero() {
        assert_eq!(fit_y(std::iter::empty()), (-0.5, 0.5));
    }

    #[test]
    fn nearest_snaps_to_the_closest_point() {
        assert_eq!(nearest(&[0.0, 10.0, 20.0], 14.0), Some(1));
        assert_eq!(nearest(&[0.0, 10.0, 20.0], 16.0), Some(2));
        assert_eq!(nearest(&[], 1.0), None);
    }
}
