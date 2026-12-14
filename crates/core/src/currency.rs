//! Currencies, country codes and FX snapshots.

use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// An ISO 4217 currency code (three uppercase ASCII letters).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Currency([u8; 3]);

impl Currency {
    pub const SEK: Currency = Currency(*b"SEK");
    pub const USD: Currency = Currency(*b"USD");
    pub const EUR: Currency = Currency(*b"EUR");
    pub const GBP: Currency = Currency(*b"GBP");
    pub const NOK: Currency = Currency(*b"NOK");
    pub const DKK: Currency = Currency(*b"DKK");
    pub const JPY: Currency = Currency(*b"JPY");
    pub const CHF: Currency = Currency(*b"CHF");

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).expect("currency is ASCII")
    }
}

impl FromStr for Currency {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let t = s.trim().to_ascii_uppercase();
        let b = t.as_bytes();
        if b.len() != 3 || !b.iter().all(u8::is_ascii_uppercase) {
            return Err(CoreError::InvalidCurrency(s.to_owned()));
        }
        Ok(Currency([b[0], b[1], b[2]]))
    }
}

impl TryFrom<String> for Currency {
    type Error = CoreError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl From<Currency> for String {
    fn from(c: Currency) -> Self {
        c.as_str().to_owned()
    }
}

impl fmt::Display for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Debug for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// An ISO 3166-1 alpha-2 country code.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CountryCode([u8; 2]);

impl CountryCode {
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).expect("country code is ASCII")
    }
}

impl FromStr for CountryCode {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let t = s.trim().to_ascii_uppercase();
        let b = t.as_bytes();
        if b.len() != 2 || !b.iter().all(u8::is_ascii_uppercase) {
            return Err(CoreError::InvalidCountry(s.to_owned()));
        }
        Ok(CountryCode([b[0], b[1]]))
    }
}

impl TryFrom<String> for CountryCode {
    type Error = CoreError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl From<CountryCode> for String {
    fn from(c: CountryCode) -> Self {
        c.as_str().to_owned()
    }
}

impl fmt::Display for CountryCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Debug for CountryCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// FX levels at one instant, each stored as the value of one unit of a
/// currency expressed in a common pivot currency. Any cross rate can be
/// derived from it.
///
/// Two snapshots (at the reference time and now) give FX returns; their pivots
/// may differ, because only cross rates are compared.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FxSnapshot {
    pivot: Currency,
    values: HashMap<Currency, f64>,
}

impl FxSnapshot {
    pub fn new(pivot: Currency) -> Self {
        let mut values = HashMap::new();
        values.insert(pivot, 1.0);
        FxSnapshot { pivot, values }
    }

    pub fn pivot(&self) -> Currency {
        self.pivot
    }

    /// Set how many units of the pivot currency one unit of `ccy` is worth.
    /// Non-finite or non-positive values are ignored.
    pub fn set(&mut self, ccy: Currency, value_in_pivot: f64) {
        if value_in_pivot.is_finite() && value_in_pivot > 0.0 && ccy != self.pivot {
            self.values.insert(ccy, value_in_pivot);
        }
    }

    /// Record a quoted pair: one unit of `base` costs `rate` units of `quote`
    /// (e.g. EURSEK = 11.2 means `base = EUR`, `quote = SEK`, `rate = 11.2`).
    /// One side must already be known; the pivot stays fixed, so a pair with
    /// the pivot updates the other currency, also when it is already known.
    pub fn set_pair(&mut self, base: Currency, quote: Currency, rate: f64) -> bool {
        if !(rate.is_finite() && rate > 0.0) || base == quote {
            return false;
        }
        if base == self.pivot {
            self.set(quote, 1.0 / rate);
            return true;
        }
        if quote == self.pivot {
            self.set(base, rate);
            return true;
        }
        match (self.values.get(&base).copied(), self.values.get(&quote).copied()) {
            (_, Some(q)) => {
                self.set(base, rate * q);
                true
            }
            (Some(b), None) => {
                self.set(quote, b / rate);
                true
            }
            (None, None) => false,
        }
    }

    pub fn contains(&self, ccy: Currency) -> bool {
        self.values.contains_key(&ccy)
    }

    /// Units of `to` per one unit of `from`.
    pub fn rate(&self, from: Currency, to: Currency) -> Option<f64> {
        if from == to {
            return Some(1.0);
        }
        Some(self.values.get(&from)? / self.values.get(&to)?)
    }
}

/// Return of holding `from` measured in `to` between two snapshots.
/// `None` if either snapshot lacks one of the currencies.
pub fn fx_return(reference: &FxSnapshot, now: &FxSnapshot, from: Currency, to: Currency) -> Option<f64> {
    if from == to {
        return Some(0.0);
    }
    Some(now.rate(from, to)? / reference.rate(from, to)? - 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;

    fn ccy(s: &str) -> Currency {
        s.parse().unwrap()
    }

    #[test]
    fn parse_currency() {
        assert_eq!(ccy("sek"), Currency::SEK);
        assert!("SE".parse::<Currency>().is_err());
        assert!("SE1".parse::<Currency>().is_err());
    }

    #[test]
    fn cross_rates() {
        let mut fx = FxSnapshot::new(Currency::SEK);
        fx.set(Currency::EUR, 11.0);
        fx.set(Currency::USD, 10.0);
        assert_relative_eq!(fx.rate(Currency::EUR, Currency::SEK).unwrap(), 11.0);
        assert_relative_eq!(fx.rate(Currency::SEK, Currency::EUR).unwrap(), 1.0 / 11.0);
        assert_relative_eq!(fx.rate(Currency::EUR, Currency::USD).unwrap(), 1.1);
        assert_eq!(fx.rate(Currency::JPY, Currency::SEK), None);
    }

    #[test]
    fn set_pair_either_side() {
        let mut fx = FxSnapshot::new(Currency::SEK);
        assert!(fx.set_pair(Currency::USD, Currency::SEK, 10.0)); // USDSEK
        assert!(fx.set_pair(Currency::USD, Currency::JPY, 150.0)); // USDJPY, quote unknown
        assert!(!fx.set_pair(Currency::GBP, Currency::CHF, 1.1)); // neither known
        assert_relative_eq!(fx.rate(Currency::JPY, Currency::SEK).unwrap(), 10.0 / 150.0);
    }

    #[test]
    fn pairs_with_the_pivot_update_known_rates() {
        let mut fx = FxSnapshot::new(Currency::USD);
        fx.set_pair(Currency::USD, Currency::SEK, 10.0);
        fx.set_pair(Currency::USD, Currency::SEK, 10.5);
        assert_relative_eq!(fx.rate(Currency::USD, Currency::SEK).unwrap(), 10.5);
        fx.set_pair(Currency::EUR, Currency::USD, 1.1);
        fx.set_pair(Currency::EUR, Currency::USD, 1.2);
        assert_relative_eq!(fx.rate(Currency::EUR, Currency::USD).unwrap(), 1.2);
    }

    #[test]
    fn fx_return_independent_of_pivot() {
        let mut a = FxSnapshot::new(Currency::SEK);
        a.set(Currency::USD, 10.0);
        let mut b = FxSnapshot::new(Currency::USD);
        b.set(Currency::SEK, 1.0 / 10.5);
        // USD strengthened 5 % against SEK.
        assert_relative_eq!(
            fx_return(&a, &b, Currency::USD, Currency::SEK).unwrap(),
            0.05,
            epsilon = 1e-12
        );
        assert_relative_eq!(
            fx_return(&a, &b, Currency::SEK, Currency::USD).unwrap(),
            10.0 / 10.5 - 1.0,
            epsilon = 1e-12
        );
        assert_eq!(fx_return(&a, &b, Currency::SEK, Currency::SEK), Some(0.0));
    }
}
