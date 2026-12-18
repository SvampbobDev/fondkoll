//! Read-only snapshots the engine publishes for the UI.
//!
//! Everything here is plain data, cheap to clone behind an `Arc`, and
//! independent of egui so a server can serialise it later.

use chrono::{DateTime, NaiveDate, Utc};
use fondkoll_core::{
    Bucket, Candidate, Confidence, CountryCode, Currency, Isin, SignalStatus, SourceKind, ValuationFit,
};
use fondkoll_data::{FinalEstimate, IntradayPoint};

use crate::accuracy::Tuning;

/// Everything the UI shows, replaced as a whole on every update.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub funds: Vec<FundView>,
    /// Configured benchmark symbols for the History tab.
    pub benchmarks: Vec<String>,
    pub status: EngineStatus,
    /// Everything you own together; `None` when no fund has an amount.
    pub portfolio: Option<PortfolioView>,
}

#[derive(Debug, Clone, Default)]
pub struct EngineStatus {
    /// What the engine is doing right now, e.g. "Resolving symbols 120/1480".
    pub activity: Option<String>,
    pub last_update: Option<DateTime<Utc>>,
    pub next_update: Option<DateTime<Utc>>,
    /// Markets (MIC) among the funds' holdings that are open now.
    pub open_markets: Vec<String>,
    /// Recent problems, newest last.
    pub errors: Vec<String>,
    /// Where the config was read from, or why none was found.
    pub config_note: Option<String>,
    /// Each data source's last success and failure.
    pub sources: Vec<crate::health::SourceHealth>,
}

#[derive(Debug, Clone)]
pub struct FundView {
    pub isin: Isin,
    pub name: String,
    pub nav_currency: Currency,
    pub base_currency: Currency,
    pub hedged: bool,
    pub holdings: Option<HoldingsInfo>,
    /// Valuation point the estimate is measured from.
    pub reference: Option<DateTime<Utc>>,
    /// The next valuation point: the NAV the estimate is for.
    pub next_valuation: Option<DateTime<Utc>>,
    pub estimate: Option<EstimateView>,
    /// The estimate since `reference`, oldest first.
    pub series: Vec<IntradayPoint>,
    /// Why there is no estimate, or a problem with the last update.
    pub problem: Option<String>,
    /// The latest official NAV.
    pub last_nav: Option<NavInfo>,
    /// Whole-fund regression on proxies, if one has been fitted.
    pub model: Option<ModelInfo>,
    /// Final estimates against published NAVs.
    pub accuracy: Option<AccuracyView>,
    /// Candidate valuation points tested against the published NAVs.
    pub valuation_fit: Option<ValuationFitView>,
    /// How much of the fund you own; `None` when no amount is set.
    pub owned: Option<OwnedView>,
    /// The latest official price in the base currency at today's rate: what
    /// one unit is worth, for turning an amount in money into units.
    pub unit_price: Option<f64>,
}

/// How much of a fund you own, in the base currency.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnedView {
    pub units: f64,
    /// Worth at the official price the estimate is measured from; `None`
    /// without a price or an exchange rate.
    pub value_then: Option<f64>,
    /// `value_then` plus today's gain (just `value_then` without a gain).
    pub value_now: Option<f64>,
    /// Today's gain or loss.
    pub gain: Option<f64>,
    /// The gain comes from a stored estimate (marked like the percent).
    pub stored: bool,
}

/// Every fund you own, together.
#[derive(Debug, Clone, PartialEq)]
pub struct PortfolioView {
    /// Today's gain or loss of the funds that have one.
    pub gain: Option<f64>,
    /// `gain` as a share of what those funds were worth then.
    pub change: Option<f64>,
    /// What the funds with a value were worth then.
    pub value_then: f64,
    /// Funds with a gain.
    pub covered: usize,
    /// Funds with an amount.
    pub owned: usize,
    /// Some counted gain comes from a stored estimate.
    pub stored: bool,
}

/// What `units` of a fund are worth: at `last_nav`, converted at `rate_now`
/// (base currency per unit of the NAV's), moved by the estimate's
/// `returns` (in the NAV currency, in the base currency).
pub fn owned_view(
    units: Option<f64>,
    last_nav: Option<&NavInfo>,
    rate_now: Option<f64>,
    returns: Option<(f64, f64)>,
    stored: bool,
) -> Option<OwnedView> {
    let units = units?;
    let p = last_nav
        .zip(rate_now)
        .map(|(n, rate)| fondkoll_core::portfolio::position(units, n.value, rate, returns));
    Some(OwnedView {
        units,
        value_then: p.map(|p| p.value_then),
        value_now: p.map(|p| p.value_then + p.gain.unwrap_or(0.0)),
        gain: p.and_then(|p| p.gain),
        stored: stored && p.is_some_and(|p| p.gain.is_some()),
    })
}

/// The funds you own, together; `None` when no fund has an amount.
pub fn portfolio_view(funds: &[FundView]) -> Option<PortfolioView> {
    let owned: Vec<&OwnedView> = funds.iter().filter_map(|f| f.owned.as_ref()).collect();
    if owned.is_empty() {
        return None;
    }
    let positions: Vec<fondkoll_core::Position> = owned
        .iter()
        .filter_map(|o| {
            o.value_then.map(|v| fondkoll_core::Position {
                value_then: v,
                gain: o.gain,
            })
        })
        .collect();
    let t = fondkoll_core::portfolio::total(&positions);
    Some(PortfolioView {
        gain: t.and_then(|t| t.gain),
        change: t.and_then(|t| t.change),
        value_then: t.map_or(0.0, |t| t.value_then),
        covered: t.map_or(0, |t| t.covered),
        owned: owned.len(),
        stored: owned.iter().any(|o| o.stored),
    })
}

impl FundView {
    /// Until the first live estimate: the latest one stored since the
    /// valuation point, from an earlier update or run. Shown marked as such.
    pub fn stored_estimate(&self) -> Option<&IntradayPoint> {
        self.estimate.is_none().then(|| self.series.last()).flatten()
    }
}

/// How the fund's current valuation setting compares with the alternatives.
#[derive(Debug, Clone)]
pub struct ValuationFitView {
    /// The valuation point and FX fixing in use.
    pub current: Candidate,
    pub fit: ValuationFit,
}

#[derive(Debug, Clone)]
pub struct AccuracyView {
    pub tuning: Tuning,
    /// Final estimates, oldest first.
    pub days: Vec<FinalEstimate>,
    /// The valuation window of each day in `days` (same order).
    pub windows: Vec<ValuationWindow>,
}

/// The span a day's estimate covers: from the previous valuation instant to
/// the day's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValuationWindow {
    pub nav_date: NaiveDate,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NavInfo {
    pub date: NaiveDate,
    pub value: f64,
    pub currency: Currency,
    pub source_id: Option<String>,
    /// Return against the previous NAV.
    pub change: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct ModelInfo {
    pub symbols: Vec<String>,
    pub betas: Vec<f64>,
    pub r_squared: f64,
    pub n_obs: usize,
    /// Used for the part of the fund not priced holding by holding.
    pub used: bool,
}

#[derive(Debug, Clone)]
pub struct HoldingsInfo {
    pub source_id: String,
    pub source_kind: SourceKind,
    pub as_of: NaiveDate,
    pub count: usize,
    /// Sum of disclosed weights (1.0 = fully disclosed).
    pub disclosed_weight: f64,
    /// Weight of holdings mapped to a tradable symbol.
    pub resolved_weight: f64,
    /// Holdings still waiting for symbol lookup.
    pub unresolved_pending: usize,
    /// Source and date of the newer list the largest holdings were
    /// re-weighted to, when they were.
    pub reweighted: Option<(String, NaiveDate)>,
}

impl HoldingsInfo {
    pub fn source_kind_label(&self) -> &'static str {
        match self.source_kind {
            SourceKind::Regulatory => "regulatory filing",
            SourceKind::Issuer => "issuer file",
            SourceKind::Aggregator => "aggregator",
            SourceKind::Manual => "manual file",
            SourceKind::Proxy => "proxy model",
        }
    }
}

#[derive(Debug, Clone)]
pub struct EstimateView {
    pub at: DateTime<Utc>,
    /// Return since the reference in the NAV currency.
    pub nav_return: f64,
    /// The same in the base currency.
    pub base_return: f64,
    /// Return with all FX moves removed.
    pub local_return: f64,
    /// `base_return - local_return`.
    pub fx_contribution: f64,
    /// Fund-wide tuning factor the returns above include (1 = untuned).
    /// Contributions and the breakdowns are before it.
    pub scale: f64,
    /// NAV currency against the base currency.
    pub nav_to_base_fx: f64,
    /// Weight priced live (or known cash).
    pub coverage: f64,
    pub confidence: Confidence,
    /// Every holding, largest weight first.
    pub holdings: Vec<HoldingView>,
    pub by_status: Vec<(SignalStatus, Bucket)>,
    pub by_region: Vec<(Region, Bucket)>,
    pub by_currency: Vec<(Option<Currency>, Bucket)>,
    pub missing_fx: Vec<Currency>,
    /// Typical size of the error at this confidence, from accuracy history.
    pub expected_error: Option<f64>,
    /// The modelled part: undisclosed weight and untracked holdings.
    pub residual: Option<ResidualView>,
}

#[derive(Debug, Clone)]
pub struct ResidualView {
    pub weight: f64,
    pub contribution: f64,
    /// Modelled return of the residual in the NAV currency, after tuning.
    pub nav_return: f64,
    /// The model's return before tuning.
    pub raw_return: f64,
    /// Tuning factor from accuracy history (1 = untuned).
    pub beta: f64,
    /// How it was modelled, e.g. "country proxies".
    pub method: String,
    pub quality: f64,
}

impl EstimateView {
    /// The `n` holdings with the largest absolute contribution, largest first.
    pub fn top_contributors(&self, n: usize) -> Vec<&HoldingView> {
        let mut v: Vec<&HoldingView> = self.holdings.iter().collect();
        v.sort_by(|a, b| b.contribution.abs().total_cmp(&a.contribution.abs()));
        v.truncate(n);
        v
    }
}

/// One holding in today's estimate.
#[derive(Debug, Clone)]
pub struct HoldingView {
    pub name: String,
    /// ISIN or other identifier from the holdings source.
    pub id: Option<String>,
    /// The symbol priced: own listing, alternative listing or proxy.
    pub symbol: Option<String>,
    pub currency: Option<Currency>,
    pub country: Option<CountryCode>,
    pub weight: f64,
    pub status: SignalStatus,
    pub price_return: f64,
    pub fx_return: f64,
    pub contribution: f64,
}

/// Coarse regions for the breakdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Region {
    Sweden,
    Nordics,
    Europe,
    NorthAmerica,
    Japan,
    AsiaPacific,
    Emerging,
    Unknown,
}

impl Region {
    pub fn label(self) -> &'static str {
        match self {
            Region::Sweden => "Sweden",
            Region::Nordics => "Nordics ex Sweden",
            Region::Europe => "Europe",
            Region::NorthAmerica => "North America",
            Region::Japan => "Japan",
            Region::AsiaPacific => "Asia-Pacific",
            Region::Emerging => "Emerging markets",
            Region::Unknown => "Unknown",
        }
    }

    pub fn of(country: Option<CountryCode>) -> Region {
        let Some(c) = country else {
            return Region::Unknown;
        };
        match c.as_str() {
            "SE" => Region::Sweden,
            "NO" | "DK" | "FI" | "IS" => Region::Nordics,
            "US" | "CA" => Region::NorthAmerica,
            "JP" => Region::Japan,
            "AU" | "NZ" | "HK" | "SG" => Region::AsiaPacific,
            "GB" | "IE" | "DE" | "FR" | "NL" | "BE" | "LU" | "CH" | "AT" | "IT" | "ES" | "PT" | "GR" | "PL" | "CZ"
            | "HU" | "JE" | "GG" | "IM" | "FO" | "LI" | "MC" | "MT" | "CY" | "EE" | "LV" | "LT" | "SI" | "SK" => {
                Region::Europe
            }
            // Offshore incorporation (Cayman, Bermuda, …) is mostly Chinese/HK
            // companies or US-listed groups; count it as emerging.
            _ => Region::Emerging,
        }
    }
}

/// `meta` key holding the currency of a symbol's stored daily closes (the
/// History tab reads it to convert benchmarks).
pub fn daily_currency_key(symbol: &fondkoll_core::Symbol) -> String {
    format!("daily_ccy:{symbol}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nav(value: f64, currency: Currency) -> NavInfo {
        NavInfo {
            date: "2026-12-14".parse().unwrap(),
            value,
            currency,
            source_id: None,
            change: None,
        }
    }

    fn fund(owned: Option<OwnedView>) -> FundView {
        FundView {
            isin: "SE0000538944".parse().unwrap(),
            name: "Tech".into(),
            nav_currency: Currency::SEK,
            base_currency: Currency::SEK,
            hedged: false,
            holdings: None,
            reference: None,
            next_valuation: None,
            estimate: None,
            series: Vec::new(),
            problem: None,
            last_nav: None,
            model: None,
            accuracy: None,
            valuation_fit: None,
            owned,
            unit_price: None,
        }
    }

    #[test]
    fn owned_view_without_rate_shows_units_only() {
        let o = owned_view(
            Some(2.0),
            Some(&nav(50.0, Currency::USD)),
            None,
            Some((0.01, 0.02)),
            false,
        )
        .unwrap();
        assert_eq!(o.units, 2.0);
        assert_eq!((o.value_then, o.value_now, o.gain), (None, None, None));
    }

    #[test]
    fn owned_view_from_stored_estimate_is_marked() {
        let o = owned_view(
            Some(10.0),
            Some(&nav(100.0, Currency::SEK)),
            Some(1.0),
            Some((0.02, 0.02)),
            true,
        )
        .unwrap();
        assert!(o.stored);
        assert!((o.value_now.unwrap() - 1020.0).abs() < 1e-9);
    }

    #[test]
    fn owned_view_before_an_estimate_has_a_value_and_no_gain() {
        let o = owned_view(Some(10.0), Some(&nav(100.0, Currency::SEK)), Some(1.0), None, false).unwrap();
        assert_eq!(o.gain, None);
        assert_eq!(o.value_now, Some(1000.0));
    }

    #[test]
    fn owned_view_needs_units() {
        assert!(owned_view(None, Some(&nav(100.0, Currency::SEK)), Some(1.0), None, false).is_none());
    }

    #[test]
    fn portfolio_view_counts_owned_funds() {
        let n = nav(100.0, Currency::SEK);
        let funds = [
            fund(owned_view(Some(10.0), Some(&n), Some(1.0), Some((0.02, 0.02)), false)),
            fund(owned_view(Some(1.0), Some(&n), Some(1.0), None, false)),
            fund(owned_view(
                Some(1.0),
                Some(&nav(50.0, Currency::USD)),
                None,
                None,
                false,
            )),
            fund(None),
        ];
        let p = portfolio_view(&funds).unwrap();
        assert_eq!((p.covered, p.owned), (1, 3));
        assert!((p.gain.unwrap() - 20.0).abs() < 1e-9);
        assert!(!p.stored);
        assert!(portfolio_view(&[fund(None)]).is_none());
    }
}
