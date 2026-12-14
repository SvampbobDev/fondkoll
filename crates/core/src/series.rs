//! Helpers for dated level series: alignment, returns and history statistics.

use std::collections::BTreeMap;

use chrono::{Datelike, Months, NaiveDate, TimeDelta};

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

/// Days in an average year, for annualising.
const YEAR_DAYS: f64 = 365.25;

/// A series must reach back to within this many days of a period's start for
/// the period's return to be reported (weekends and holidays leave gaps).
const START_SLACK_DAYS: i64 = 7;

/// A trailing period ending at the latest level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Period {
    /// Since the level before the latest one.
    Day,
    Week,
    Months(u32),
    /// Since the last level of the previous calendar year.
    YearToDate,
    Years(u32),
    /// Since the first level.
    Max,
}

impl Period {
    /// The start date of the period ending on `end`. `None` for
    /// [`Period::Day`] and [`Period::Max`], which depend on the series.
    pub fn start(self, end: NaiveDate) -> Option<NaiveDate> {
        match self {
            Period::Day | Period::Max => None,
            Period::Week => Some(end - TimeDelta::days(7)),
            Period::Months(m) => end.checked_sub_months(Months::new(m)),
            Period::YearToDate => NaiveDate::from_ymd_opt(end.year() - 1, 12, 31),
            Period::Years(y) => end.checked_sub_months(Months::new(12 * y)),
        }
    }

    pub fn label(self) -> String {
        match self {
            Period::Day => "1D".into(),
            Period::Week => "1W".into(),
            Period::Months(m) => format!("{m}M"),
            Period::YearToDate => "YTD".into(),
            Period::Years(y) => format!("{y}Y"),
            Period::Max => "Max".into(),
        }
    }
}

/// Return over a trailing period.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PeriodReturn {
    /// Date of the level the return is measured from.
    pub from: NaiveDate,
    /// Date of the latest level.
    pub to: NaiveDate,
    pub total: f64,
    /// Compound annual rate, for spans of at least a year.
    pub annualised: Option<f64>,
}

/// Statistics of a series over its whole span.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeriesStats {
    pub total: f64,
    /// Compound annual rate, for spans of at least a year.
    pub annualised: Option<f64>,
    /// Standard deviation of returns, annualised by the observed number of
    /// returns per year. `None` with fewer than two returns.
    pub volatility: Option<f64>,
    /// Largest fall from a running peak, as a negative fraction (0 if none).
    pub max_drawdown: f64,
}

fn valid_points(series: &DatedSeries) -> impl Iterator<Item = (NaiveDate, f64)> + '_ {
    series.iter().copied().filter(|(_, v)| v.is_finite() && *v > 0.0)
}

/// The last valid level on or before `date`. `series` must be sorted by date.
pub fn level_on_or_before(series: &DatedSeries, date: NaiveDate) -> Option<(NaiveDate, f64)> {
    valid_points(series).take_while(|(d, _)| *d <= date).last()
}

/// Compound annual rate of `total` over `days`, for spans of at least a year.
pub fn annualise(total: f64, days: i64) -> Option<f64> {
    let years = days as f64 / YEAR_DAYS;
    (years >= 1.0 && total > -1.0).then(|| (1.0 + total).powf(1.0 / years) - 1.0)
}

/// Return over `period` up to the latest level. `None` when the series does
/// not reach back to the period's start. `series` must be sorted by date.
pub fn period_return(series: &DatedSeries, period: Period) -> Option<PeriodReturn> {
    let points: Vec<(NaiveDate, f64)> = valid_points(series).collect();
    let &(to, last) = points.last()?;
    let (from, base) = match period {
        Period::Day => *points.get(points.len().checked_sub(2)?)?,
        Period::Max => points[0],
        p => {
            let start = p.start(to)?;
            let found = level_on_or_before(series, start);
            match found {
                Some(x) => x,
                // Allow a short gap at the start (the series may begin just after it).
                None if points[0].0 <= start + TimeDelta::days(START_SLACK_DAYS) => points[0],
                None => return None,
            }
        }
    };
    if from >= to {
        return None;
    }
    let total = last / base - 1.0;
    Some(PeriodReturn {
        from,
        to,
        total,
        annualised: annualise(total, (to - from).num_days()),
    })
}

/// `series` times `rate`'s last level on or before each date: a price series
/// converted to another currency. Points before the first rate are left out.
/// Both must be sorted by date.
pub fn convert(series: &DatedSeries, rate: &DatedSeries) -> Vec<(NaiveDate, f64)> {
    let rates: Vec<(NaiveDate, f64)> = valid_points(rate).collect();
    let mut k = 0;
    let mut current: Option<f64> = None;
    let mut out = Vec::with_capacity(series.len());
    for (d, v) in valid_points(series) {
        while k < rates.len() && rates[k].0 <= d {
            current = Some(rates[k].1);
            k += 1;
        }
        if let Some(r) = current {
            out.push((d, v * r));
        }
    }
    out
}

/// The rate from currency A to B on every date either series has, from
/// USD→A and USD→B rates (units per US dollar); `None` stands for USD
/// itself. Dates before both series have started are left out.
pub fn cross_rate(usd_to_a: Option<&DatedSeries>, usd_to_b: Option<&DatedSeries>) -> Vec<(NaiveDate, f64)> {
    let a: Vec<(NaiveDate, f64)> = usd_to_a.map(|s| valid_points(s).collect()).unwrap_or_default();
    let b: Vec<(NaiveDate, f64)> = usd_to_b.map(|s| valid_points(s).collect()).unwrap_or_default();
    let mut dates: Vec<NaiveDate> = a.iter().chain(&b).map(|(d, _)| *d).collect();
    dates.sort_unstable();
    dates.dedup();
    let (mut i, mut j) = (0, 0);
    let (mut la, mut lb) = (usd_to_a.is_none().then_some(1.0), usd_to_b.is_none().then_some(1.0));
    let mut out = Vec::with_capacity(dates.len());
    for d in dates {
        while i < a.len() && a[i].0 <= d {
            la = Some(a[i].1);
            i += 1;
        }
        while j < b.len() && b[j].0 <= d {
            lb = Some(b[j].1);
            j += 1;
        }
        if let (Some(x), Some(y)) = (la, lb) {
            out.push((d, y / x));
        }
    }
    out
}

/// Levels from `start` on, as returns relative to the last level on or before
/// `start` (or the first level, if the series begins later). The first point
/// is that base, at 0. `series` must be sorted by date.
pub fn rebase(series: &DatedSeries, start: NaiveDate) -> Vec<(NaiveDate, f64)> {
    let Some((base_date, base)) = level_on_or_before(series, start).or_else(|| valid_points(series).next()) else {
        return Vec::new();
    };
    valid_points(series)
        .filter(|(d, _)| *d >= base_date)
        .map(|(d, v)| (d, v / base - 1.0))
        .collect()
}

/// Largest fall from a running peak, as a negative fraction (0 if none).
pub fn max_drawdown(levels: &[f64]) -> f64 {
    let mut peak = f64::NAN;
    let mut worst: f64 = 0.0;
    for &v in levels.iter().filter(|v| v.is_finite() && **v > 0.0) {
        if peak.is_nan() || v > peak {
            peak = v;
        }
        worst = worst.min(v / peak - 1.0);
    }
    worst
}

/// Total and annualised return, volatility and maximum drawdown of a series.
/// `None` with fewer than two valid levels. `series` must be sorted by date.
pub fn stats(series: &DatedSeries) -> Option<SeriesStats> {
    let points: Vec<(NaiveDate, f64)> = valid_points(series).collect();
    if points.len() < 2 {
        return None;
    }
    let (first, last) = (points[0], points[points.len() - 1]);
    let days = (last.0 - first.0).num_days();
    let total = last.1 / first.1 - 1.0;
    let levels: Vec<f64> = points.iter().map(|p| p.1).collect();
    let returns = simple_returns(&levels);
    let volatility = (returns.len() >= 2 && days > 0).then(|| {
        let n = returns.len() as f64;
        let mean = returns.iter().sum::<f64>() / n;
        let var = returns.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (n - 1.0);
        let per_year = n / (days as f64 / YEAR_DAYS);
        (var * per_year).sqrt()
    });
    Some(SeriesStats {
        total,
        annualised: annualise(total, days),
        volatility,
        max_drawdown: max_drawdown(&levels),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;

    fn ymd(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn conversion_uses_the_rate_on_or_before_each_date() {
        let navs = [
            (ymd(2026, 1, 1), 10.0),
            (ymd(2026, 1, 2), 11.0),
            (ymd(2026, 1, 5), 12.0),
        ];
        let rate = [(ymd(2026, 1, 2), 2.0), (ymd(2026, 1, 3), 3.0)];
        let out = convert(&navs, &rate);
        assert_eq!(out, vec![(ymd(2026, 1, 2), 22.0), (ymd(2026, 1, 5), 36.0)]);
    }

    #[test]
    fn cross_rates_from_dollar_rates() {
        // USD→SEK 10 then 11; USD→EUR 0.9 from the 2nd.
        let sek = [(ymd(2026, 1, 1), 10.0), (ymd(2026, 1, 3), 11.0)];
        let eur = [(ymd(2026, 1, 2), 0.9)];
        // EUR→SEK = SEK per USD / EUR per USD.
        let r = cross_rate(Some(&eur), Some(&sek));
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].0, ymd(2026, 1, 2));
        assert_relative_eq!(r[0].1, 10.0 / 0.9);
        assert_relative_eq!(r[1].1, 11.0 / 0.9);
        // USD→SEK is the SEK series itself; SEK→USD its reciprocal.
        assert_eq!(cross_rate(None, Some(&sek)), sek.to_vec());
        assert_relative_eq!(cross_rate(Some(&sek), None)[1].1, 1.0 / 11.0);
    }

    #[test]
    fn period_starts() {
        let end = ymd(2026, 3, 31);
        assert_eq!(Period::Months(1).start(end), Some(ymd(2026, 2, 28)));
        assert_eq!(Period::YearToDate.start(end), Some(ymd(2025, 12, 31)));
        assert_eq!(Period::Years(3).start(end), Some(ymd(2023, 3, 31)));
        assert_eq!(Period::Week.start(end), Some(ymd(2026, 3, 24)));
        assert_eq!(Period::Max.start(end), None);
    }

    #[test]
    fn period_returns_use_the_level_on_or_before_the_start() {
        // Dec 31 is a holiday: YTD measures from Dec 30.
        let s = [
            (ymd(2025, 12, 29), 100.0),
            (ymd(2025, 12, 30), 102.0),
            (ymd(2026, 1, 2), 104.04),
            (ymd(2026, 1, 5), 103.0),
        ];
        let ytd = period_return(&s, Period::YearToDate).unwrap();
        assert_eq!(ytd.from, ymd(2025, 12, 30));
        assert_relative_eq!(ytd.total, 103.0 / 102.0 - 1.0, epsilon = 1e-12);
        assert_eq!(ytd.annualised, None);
        let day = period_return(&s, Period::Day).unwrap();
        assert_relative_eq!(day.total, 103.0 / 104.04 - 1.0, epsilon = 1e-12);
        let max = period_return(&s, Period::Max).unwrap();
        assert_relative_eq!(max.total, 0.03, epsilon = 1e-12);
        // Too short for a year.
        assert_eq!(period_return(&s, Period::Years(1)), None);
    }

    #[test]
    fn annualised_over_years() {
        let s = [(ymd(2020, 1, 1), 100.0), (ymd(2024, 1, 1), 146.41)];
        let r = period_return(&s, Period::Max).unwrap();
        // 1.1^4 = 1.4641 over 1461 days ≈ 4.0 years.
        assert_relative_eq!(r.annualised.unwrap(), 0.1, epsilon = 1e-4);
        assert_eq!(annualise(0.05, 200), None);
    }

    #[test]
    fn rebase_from_range_start() {
        let s = [
            (ymd(2026, 1, 1), 100.0),
            (ymd(2026, 1, 5), 110.0),
            (ymd(2026, 1, 9), 99.0),
        ];
        let r = rebase(&s, ymd(2026, 1, 7));
        assert_eq!(r[0], (ymd(2026, 1, 5), 0.0));
        assert_relative_eq!(r[1].1, -0.1, epsilon = 1e-12);
        // A series starting after the range start is based on its first level.
        let r = rebase(&s, ymd(2025, 6, 1));
        assert_eq!(r.len(), 3);
        assert_eq!(r[0].1, 0.0);
        assert!(rebase(&[], ymd(2026, 1, 1)).is_empty());
    }

    #[test]
    fn drawdown_and_volatility() {
        assert_relative_eq!(
            max_drawdown(&[100.0, 120.0, 90.0, 130.0, 117.0]),
            -0.25,
            epsilon = 1e-12
        );
        assert_eq!(max_drawdown(&[1.0, 2.0, 3.0]), 0.0);
        // Alternating ±1% daily over a year: volatility ≈ 1% · sqrt(returns per year).
        let mut s = Vec::new();
        let mut v = 100.0;
        for i in 0..=365 {
            s.push((ymd(2025, 1, 1) + TimeDelta::days(i), v));
            v *= if i % 2 == 0 { 1.01 } else { 0.99 };
        }
        let st = stats(&s).unwrap();
        let expected = 0.01 * (365.0_f64 * YEAR_DAYS / 365.0).sqrt();
        assert_relative_eq!(st.volatility.unwrap(), expected, epsilon = 1e-3);
        assert!(st.max_drawdown < 0.0);
        assert_eq!(stats(&s[..1]), None);
    }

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
