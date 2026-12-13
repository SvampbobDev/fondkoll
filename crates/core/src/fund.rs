//! Fund specification and NAV observations.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::currency::Currency;
use crate::ids::Isin;
use crate::valuation::ValuationPoint;

/// Static description of a fund share class, as needed by the calculations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FundSpec {
    pub isin: Isin,
    pub name: String,
    /// Currency the NAV is published in.
    pub nav_currency: Currency,
    /// Currency-hedged share class: FX moves of the holdings against the NAV
    /// currency are removed from the estimate.
    pub hedged: bool,
    pub valuation: ValuationPoint,
}

/// One official NAV observation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NavPoint {
    pub date: NaiveDate,
    pub value: f64,
    pub currency: Currency,
}

impl NavPoint {
    /// Simple return from `prev` to `self`; `None` if currencies differ or the
    /// previous value is not positive.
    pub fn return_since(&self, prev: &NavPoint) -> Option<f64> {
        (self.currency == prev.currency && prev.value > 0.0).then(|| self.value / prev.value - 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;

    #[test]
    fn nav_return() {
        let d = |day| NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
        let a = NavPoint {
            date: d(10),
            value: 100.0,
            currency: Currency::SEK,
        };
        let b = NavPoint {
            date: d(11),
            value: 101.5,
            currency: Currency::SEK,
        };
        assert_relative_eq!(b.return_since(&a).unwrap(), 0.015, epsilon = 1e-12);
        let c = NavPoint {
            date: d(11),
            value: 10.0,
            currency: Currency::EUR,
        };
        assert_eq!(c.return_since(&a), None);
    }
}
