//! Security identifiers: ISIN, CUSIP, SEDOL, FIGI and provider symbols.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

fn invalid(kind: &'static str, value: &str, reason: &'static str) -> CoreError {
    CoreError::InvalidIdentifier {
        kind,
        value: value.to_owned(),
        reason,
    }
}

/// Value of an alphanumeric character as used by ISIN/CUSIP/SEDOL check digits:
/// `0-9` map to 0-9 and `A-Z` to 10-35.
fn alnum_value(c: u8) -> Option<u32> {
    match c {
        b'0'..=b'9' => Some(u32::from(c - b'0')),
        b'A'..=b'Z' => Some(u32::from(c - b'A') + 10),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// ISIN
// ---------------------------------------------------------------------------

/// An ISO 6166 International Securities Identification Number, validated
/// including its check digit. Stored inline so it is cheap to copy and hash.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Isin([u8; 12]);

impl Isin {
    pub fn as_str(&self) -> &str {
        // Only ASCII alphanumerics are ever stored.
        std::str::from_utf8(&self.0).expect("ISIN is ASCII")
    }

    /// The two-letter country prefix (the issuing country, not necessarily the
    /// listing country).
    pub fn country_prefix(&self) -> &str {
        &self.as_str()[..2]
    }

    fn check_digit_ok(bytes: &[u8; 12]) -> bool {
        // Expand letters into two digits, then apply the Luhn algorithm over
        // the full digit string (including the check digit).
        let mut digits = Vec::with_capacity(24);
        for &c in bytes {
            match alnum_value(c) {
                Some(v) if v >= 10 => {
                    digits.push(v / 10);
                    digits.push(v % 10);
                }
                Some(v) => digits.push(v),
                None => return false,
            }
        }
        let sum: u32 = digits
            .iter()
            .rev()
            .enumerate()
            .map(|(i, &d)| {
                if i % 2 == 1 {
                    let x = d * 2;
                    if x > 9 { x - 9 } else { x }
                } else {
                    d
                }
            })
            .sum();
        sum.is_multiple_of(10)
    }
}

impl FromStr for Isin {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let t = s.trim().to_ascii_uppercase();
        let b = t.as_bytes();
        if b.len() != 12 {
            return Err(invalid("ISIN", s, "must be 12 characters"));
        }
        if !b[..2].iter().all(u8::is_ascii_uppercase) {
            return Err(invalid("ISIN", s, "must start with a two-letter country code"));
        }
        if !b[2..11].iter().all(u8::is_ascii_alphanumeric) {
            return Err(invalid("ISIN", s, "characters 3-11 must be alphanumeric"));
        }
        if !b[11].is_ascii_digit() {
            return Err(invalid("ISIN", s, "check digit must be numeric"));
        }
        let mut arr = [0u8; 12];
        arr.copy_from_slice(b);
        if !Self::check_digit_ok(&arr) {
            return Err(invalid("ISIN", s, "check digit mismatch"));
        }
        Ok(Isin(arr))
    }
}

impl TryFrom<String> for Isin {
    type Error = CoreError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl From<Isin> for String {
    fn from(i: Isin) -> Self {
        i.as_str().to_owned()
    }
}

impl fmt::Display for Isin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Debug for Isin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Isin({})", self.as_str())
    }
}

// ---------------------------------------------------------------------------
// CUSIP
// ---------------------------------------------------------------------------

/// A 9-character CUSIP, validated including its check digit.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Cusip(String);

impl Cusip {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn char_value(c: u8) -> Option<u32> {
        match c {
            b'*' => Some(36),
            b'@' => Some(37),
            b'#' => Some(38),
            _ => alnum_value(c),
        }
    }
}

impl FromStr for Cusip {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let t = s.trim().to_ascii_uppercase();
        let b = t.as_bytes();
        if b.len() != 9 {
            return Err(invalid("CUSIP", s, "must be 9 characters"));
        }
        let mut sum = 0u32;
        for (i, &c) in b[..8].iter().enumerate() {
            let mut v = Self::char_value(c).ok_or_else(|| invalid("CUSIP", s, "invalid character"))?;
            if i % 2 == 1 {
                v *= 2;
            }
            sum += v / 10 + v % 10;
        }
        let check = (10 - sum % 10) % 10;
        if alnum_value(b[8]) != Some(check) {
            return Err(invalid("CUSIP", s, "check digit mismatch"));
        }
        Ok(Cusip(t))
    }
}

impl TryFrom<String> for Cusip {
    type Error = CoreError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl From<Cusip> for String {
    fn from(c: Cusip) -> Self {
        c.0
    }
}

impl fmt::Display for Cusip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for Cusip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Cusip({})", self.0)
    }
}

// ---------------------------------------------------------------------------
// SEDOL
// ---------------------------------------------------------------------------

/// A 7-character SEDOL, validated including its check digit.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Sedol(String);

impl Sedol {
    const WEIGHTS: [u32; 6] = [1, 3, 1, 7, 3, 9];

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Sedol {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let t = s.trim().to_ascii_uppercase();
        let b = t.as_bytes();
        if b.len() != 7 {
            return Err(invalid("SEDOL", s, "must be 7 characters"));
        }
        let mut sum = 0u32;
        for (i, &c) in b[..6].iter().enumerate() {
            if matches!(c, b'A' | b'E' | b'I' | b'O' | b'U') {
                return Err(invalid("SEDOL", s, "vowels are not allowed"));
            }
            let v = alnum_value(c).ok_or_else(|| invalid("SEDOL", s, "invalid character"))?;
            sum += v * Self::WEIGHTS[i];
        }
        let check = (10 - sum % 10) % 10;
        if !b[6].is_ascii_digit() || u32::from(b[6] - b'0') != check {
            return Err(invalid("SEDOL", s, "check digit mismatch"));
        }
        Ok(Sedol(t))
    }
}

impl TryFrom<String> for Sedol {
    type Error = CoreError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl From<Sedol> for String {
    fn from(c: Sedol) -> Self {
        c.0
    }
}

impl fmt::Display for Sedol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for Sedol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Sedol({})", self.0)
    }
}

// ---------------------------------------------------------------------------
// FIGI and provider symbols
// ---------------------------------------------------------------------------

/// A 12-character Financial Instrument Global Identifier (OpenFIGI).
/// Only the format is checked.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Figi(String);

impl Figi {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Figi {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let t = s.trim().to_ascii_uppercase();
        if t.len() != 12 || !t.bytes().all(|c| c.is_ascii_alphanumeric()) {
            return Err(invalid("FIGI", s, "must be 12 alphanumeric characters"));
        }
        Ok(Figi(t))
    }
}

impl TryFrom<String> for Figi {
    type Error = CoreError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl From<Figi> for String {
    fn from(c: Figi) -> Self {
        c.0
    }
}

impl fmt::Display for Figi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for Figi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Figi({})", self.0)
    }
}

/// A tradable symbol in a quote provider's namespace, e.g. Yahoo's `VOLV-B.ST`
/// or `EURSEK=X`. Core treats it as opaque.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Symbol(String);

impl Symbol {
    pub fn new(s: impl Into<String>) -> Self {
        Symbol(s.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Symbol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for Symbol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Symbol({})", self.0)
    }
}

/// Any identifier that can name a security.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum SecurityId {
    Isin(Isin),
    Cusip(Cusip),
    Sedol(Sedol),
    Figi(Figi),
    Symbol(Symbol),
}

impl SecurityId {
    /// Parse a string, trying ISIN, then CUSIP, then SEDOL, then FIGI.
    /// Returns `None` if none of them validates.
    pub fn detect(s: &str) -> Option<SecurityId> {
        let t = s.trim();
        match t.len() {
            12 => t
                .parse()
                .map(SecurityId::Isin)
                .ok()
                .or_else(|| t.parse().map(SecurityId::Figi).ok()),
            9 => t.parse().map(SecurityId::Cusip).ok(),
            7 => t.parse().map(SecurityId::Sedol).ok(),
            _ => None,
        }
    }

    pub fn as_isin(&self) -> Option<&Isin> {
        match self {
            SecurityId::Isin(i) => Some(i),
            _ => None,
        }
    }
}

impl From<Isin> for SecurityId {
    fn from(i: Isin) -> Self {
        SecurityId::Isin(i)
    }
}

impl fmt::Display for SecurityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SecurityId::Isin(v) => write!(f, "ISIN:{v}"),
            SecurityId::Cusip(v) => write!(f, "CUSIP:{v}"),
            SecurityId::Sedol(v) => write!(f, "SEDOL:{v}"),
            SecurityId::Figi(v) => write!(f, "FIGI:{v}"),
            SecurityId::Symbol(v) => write!(f, "SYM:{v}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_isins() {
        for s in [
            "US0378331005", // Apple
            "SE0000115446", // Volvo B
            "LU0099574567", // Fidelity Global Technology
            "TW0002330008", // TSMC
            "SE0003299999", // AP7 Aktiefond
            "IE00B4BNMY34", // Accenture
            "KYG0535Q1331", // ASMPT
        ] {
            let isin: Isin = s.parse().unwrap_or_else(|e| panic!("{s}: {e}"));
            assert_eq!(isin.as_str(), s);
        }
    }

    #[test]
    fn isin_normalises_case_and_whitespace() {
        let isin: Isin = "  us0378331005 ".parse().unwrap();
        assert_eq!(isin.to_string(), "US0378331005");
        assert_eq!(isin.country_prefix(), "US");
    }

    #[test]
    fn invalid_isins() {
        assert!("US0378331006".parse::<Isin>().is_err()); // wrong check digit
        assert!("US037833100".parse::<Isin>().is_err()); // too short
        assert!("1S0378331005".parse::<Isin>().is_err()); // bad country
        assert!("US03783310-5".parse::<Isin>().is_err()); // bad char
    }

    #[test]
    fn isin_string_roundtrip() {
        // Serde goes through these two conversions.
        let isin: Isin = "SE0000115446".parse().unwrap();
        let s: String = isin.into();
        assert_eq!(Isin::try_from(s).unwrap(), isin);
    }

    #[test]
    fn cusip_check_digit() {
        assert!("037833100".parse::<Cusip>().is_ok()); // Apple
        assert!("594918104".parse::<Cusip>().is_ok()); // Microsoft
        assert!("037833101".parse::<Cusip>().is_err());
    }

    #[test]
    fn sedol_check_digit() {
        assert!("2046251".parse::<Sedol>().is_ok()); // Apple
        assert!("B0YBKJ7".parse::<Sedol>().is_ok());
        assert!("2046252".parse::<Sedol>().is_err());
        assert!("A046251".parse::<Sedol>().is_err()); // vowel
    }

    #[test]
    fn detect_identifier_kind() {
        assert!(matches!(SecurityId::detect("US0378331005"), Some(SecurityId::Isin(_))));
        assert!(matches!(SecurityId::detect("BBG000BCH2F1"), Some(SecurityId::Figi(_))));
        assert!(matches!(SecurityId::detect("037833100"), Some(SecurityId::Cusip(_))));
        assert!(matches!(SecurityId::detect("2046251"), Some(SecurityId::Sedol(_))));
        assert_eq!(SecurityId::detect("hello"), None);
    }
}
