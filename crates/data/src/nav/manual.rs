//! User-maintained NAV files: `<navs_dir>/<ISIN>.csv` with lines
//! `date,nav[,currency]`, e.g. `2026-12-11,133.53,SEK`, or separated by `;`
//! with a decimal comma (`2026-12-11;133,53`). A header line and `#`
//! comments are allowed. Without a currency column the fund's configured
//! `nav_currency` is used.

use std::path::PathBuf;

use async_trait::async_trait;
use chrono::NaiveDate;
use fondkoll_core::{Currency, NavPoint};

use crate::error::{DataError, Result};
use crate::traits::NavSource;
use crate::types::FundQuery;

pub const SOURCE_ID: &str = "manual";

#[derive(Debug, Clone)]
pub struct ManualNavSource {
    dir: PathBuf,
}

impl ManualNavSource {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        ManualNavSource { dir: dir.into() }
    }
}

fn parse(text: &str, default_ccy: Option<Currency>, file: &str) -> Result<Vec<NavPoint>> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // A line with `;` is split on it and may use a decimal comma, as
        // spreadsheets in Swedish and other locales save a CSV.
        let semicolon = line.contains(';');
        let cols: Vec<&str> = line.split(if semicolon { ';' } else { ',' }).map(str::trim).collect();
        let Ok(date) = NaiveDate::parse_from_str(cols[0], "%Y-%m-%d") else {
            if n == 0 && !cols[0].chars().any(|c| c.is_ascii_digit()) {
                continue; // header
            }
            return Err(DataError::parse(
                file,
                format!("line {}: bad date '{}'", n + 1, cols[0]),
            ));
        };
        let value: f64 = cols
            .get(1)
            .and_then(|v| {
                if semicolon {
                    v.replace(',', ".").parse().ok()
                } else {
                    v.parse().ok()
                }
            })
            .filter(|v: &f64| v.is_finite() && *v > 0.0)
            .ok_or_else(|| DataError::parse(file, format!("line {}: bad NAV", n + 1)))?;
        let currency = match cols.get(2).filter(|c| !c.is_empty()) {
            Some(c) => c
                .parse()
                .map_err(|_| DataError::parse(file, format!("line {}: bad currency '{c}'", n + 1)))?,
            None => default_ccy.ok_or_else(|| {
                DataError::parse(
                    file,
                    format!("line {}: no currency and no nav_currency configured", n + 1),
                )
            })?,
        };
        out.push(NavPoint { date, value, currency });
    }
    out.sort_by_key(|p| p.date);
    out.dedup_by_key(|p| p.date);
    Ok(out)
}

#[async_trait]
impl NavSource for ManualNavSource {
    fn id(&self) -> &str {
        SOURCE_ID
    }

    async fn navs(&self, fund: &FundQuery, since: NaiveDate) -> Result<Vec<NavPoint>> {
        let Some(isin) = fund.isin else { return Ok(Vec::new()) };
        let path = self.dir.join(format!("{isin}.csv"));
        let text = match tokio::fs::read_to_string(&path).await {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        let mut navs = parse(&text, fund.nav_currency, &path.display().to_string())?;
        navs.retain(|n| n.date >= since);
        Ok(navs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reads_csv() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("SE0003299999.csv"),
            "date,nav,currency\n# comment\n2026-12-11,101.5,SEK\n2026-12-10;100\n",
        )
        .unwrap();
        let src = ManualNavSource::new(dir.path());
        let mut q = FundQuery::isin("SE0003299999".parse().unwrap());
        assert!(
            src.navs(&q, NaiveDate::MIN).await.is_err(),
            "second line lacks a currency"
        );
        q.nav_currency = Some(Currency::SEK);
        let navs = src.navs(&q, NaiveDate::MIN).await.unwrap();
        assert_eq!(navs.len(), 2);
        assert_eq!(navs[0].date, NaiveDate::from_ymd_opt(2026, 12, 10).unwrap());
        let other = FundQuery::isin("US0378331005".parse().unwrap());
        assert!(src.navs(&other, NaiveDate::MIN).await.unwrap().is_empty());
    }

    #[test]
    fn semicolon_lines_take_a_decimal_comma() {
        // As Swedish Excel saves a CSV.
        let navs = parse(
            "Datum;NAV\n2026-12-10;123,45\n2026-12-11;124,5;SEK\n",
            Some(Currency::SEK),
            "f",
        )
        .unwrap();
        let values: Vec<f64> = navs.iter().map(|n| n.value).collect();
        assert_eq!(values, [123.45, 124.5]);
    }

    #[test]
    fn rejects_bad_rows() {
        assert!(parse("2026-12-11,abc,SEK", None, "f").is_err());
        assert!(parse("2026-13-11,1,SEK", None, "f").is_err());
        assert!(parse("2026-12-11,1,XXXX", None, "f").is_err());
    }
}
