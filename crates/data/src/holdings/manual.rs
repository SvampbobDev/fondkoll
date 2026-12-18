//! User-maintained holdings files.
//!
//! One TOML file per fund in a directory, named `<ISIN>.toml`:
//!
//! ```toml
//! as_of = "2026-11-30"
//!
//! [[holding]]
//! id = "US0378331005"    # ISIN, CUSIP, SEDOL, FIGI, or "symbol:AAPL"
//! name = "Apple"
//! weight = 5.2           # percent of the fund
//! currency = "USD"       # optional
//! country = "US"         # optional
//! class = "equity"       # equity | bond | fund | cash | derivative | other (default equity)
//! ```

use std::path::PathBuf;

use async_trait::async_trait;
use chrono::NaiveDate;
use fondkoll_core::{AssetClass, CountryCode, Currency, Holding, HoldingsSnapshot, SecurityId, SourceKind, Symbol};
use serde::Deserialize;

use crate::error::{DataError, Result};
use crate::traits::HoldingsSource;
use crate::types::FundQuery;

pub const SOURCE_ID: &str = "manual";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManualFile {
    as_of: NaiveDate,
    #[serde(default, rename = "holding")]
    holdings: Vec<ManualHolding>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManualHolding {
    id: Option<String>,
    name: Option<String>,
    weight: f64,
    currency: Option<Currency>,
    country: Option<CountryCode>,
    #[serde(default = "default_class")]
    class: AssetClass,
}

fn default_class() -> AssetClass {
    AssetClass::Equity
}

fn parse_id(s: &str) -> Result<SecurityId> {
    if let Some(sym) = s.strip_prefix("symbol:") {
        return Ok(SecurityId::Symbol(Symbol::new(sym.trim())));
    }
    SecurityId::detect(s)
        .ok_or_else(|| DataError::parse("manual holding id", format!("'{s}' is not a valid identifier")))
}

/// Holdings from `<dir>/<ISIN>.toml`.
#[derive(Debug, Clone)]
pub struct ManualHoldingsSource {
    dir: PathBuf,
}

impl ManualHoldingsSource {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        ManualHoldingsSource { dir: dir.into() }
    }

    /// Parse one file's contents for `fund`.
    pub fn parse(fund: fondkoll_core::Isin, text: &str) -> Result<HoldingsSnapshot> {
        let file: ManualFile = toml::from_str(text).map_err(|e| DataError::parse("manual holdings file", e))?;
        let holdings = file
            .holdings
            .into_iter()
            .map(|h| {
                if !h.weight.is_finite() {
                    return Err(DataError::parse("manual holding", "weight must be a number"));
                }
                let id = h.id.as_deref().map(parse_id).transpose()?;
                let name = h
                    .name
                    .or_else(|| h.id.clone())
                    .ok_or_else(|| DataError::parse("manual holding", "needs an id or a name"))?;
                Ok(Holding {
                    id,
                    name,
                    weight: h.weight / 100.0,
                    currency: h.currency,
                    country: h.country,
                    asset_class: h.class,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(HoldingsSnapshot {
            fund,
            as_of: file.as_of,
            source: SourceKind::Manual,
            source_id: SOURCE_ID.to_owned(),
            holdings,
            country_weights: Vec::new(),
            refresh: Default::default(),
        })
    }
}

#[async_trait]
impl HoldingsSource for ManualHoldingsSource {
    fn id(&self) -> &str {
        SOURCE_ID
    }

    fn kind(&self) -> SourceKind {
        SourceKind::Manual
    }

    async fn holdings(&self, fund: &FundQuery) -> Result<Option<HoldingsSnapshot>> {
        let Some(isin) = fund.isin else {
            return Ok(None);
        };
        let file_stem = fund.key_for(SOURCE_ID).map_or_else(|| isin.to_string(), str::to_owned);
        let path = self.dir.join(format!("{file_stem}.toml"));
        let text = match tokio::fs::read_to_string(&path).await {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        Self::parse(isin, &text)
            .map(Some)
            .map_err(|e| DataError::parse(path.display().to_string(), e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;
    use fondkoll_core::Isin;

    const FILE: &str = r#"
as_of = "2026-11-30"

[[holding]]
id = "US0378331005"
name = "Apple"
weight = 5.2
currency = "USD"
country = "US"

[[holding]]
id = "symbol:ES=F"
name = "S&P 500 future"
weight = 1.5
class = "derivative"

[[holding]]
name = "Cash"
weight = 2
currency = "SEK"
class = "cash"
"#;

    fn fund() -> Isin {
        "SE0003299999".parse().unwrap()
    }

    #[test]
    fn parses_file() {
        let s = ManualHoldingsSource::parse(fund(), FILE).unwrap();
        assert_eq!(s.as_of, NaiveDate::from_ymd_opt(2026, 11, 30).unwrap());
        assert_eq!(s.source, SourceKind::Manual);
        assert_eq!(s.holdings.len(), 3);
        assert_relative_eq!(s.holdings[0].weight, 0.052, epsilon = 1e-12);
        assert!(matches!(s.holdings[0].id, Some(SecurityId::Isin(_))));
        assert_eq!(s.holdings[0].asset_class, AssetClass::Equity);
        assert_eq!(s.holdings[1].id, Some(SecurityId::Symbol(Symbol::new("ES=F"))));
        assert_eq!(s.holdings[1].asset_class, AssetClass::Derivative);
        assert_eq!(s.holdings[2].asset_class, AssetClass::Cash);
    }

    #[test]
    fn rejects_bad_input() {
        let bad_id = "as_of = \"2026-11-30\"\n[[holding]]\nid = \"NOPE\"\nweight = 1";
        assert!(ManualHoldingsSource::parse(fund(), bad_id).is_err());
        let no_name = "as_of = \"2026-11-30\"\n[[holding]]\nweight = 1";
        assert!(ManualHoldingsSource::parse(fund(), no_name).is_err());
        let typo = "as_of = \"2026-11-30\"\n[[holding]]\nname = \"x\"\nwieght = 1";
        assert!(ManualHoldingsSource::parse(fund(), typo).is_err());
        let bad_ccy = "as_of = \"2026-11-30\"\n[[holding]]\nname = \"x\"\nweight = 1\ncurrency = \"usdollar\"";
        assert!(ManualHoldingsSource::parse(fund(), bad_ccy).is_err());
    }

    #[tokio::test]
    async fn reads_from_directory() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("SE0003299999.toml"), FILE).unwrap();
        let src = ManualHoldingsSource::new(dir.path());
        let got = src.holdings(&FundQuery::isin(fund())).await.unwrap();
        assert_eq!(got.unwrap().holdings.len(), 3);
        let other = FundQuery::isin("US0378331005".parse().unwrap());
        assert!(src.holdings(&other).await.unwrap().is_none());
    }
}
