//! CSV export of what is stored per fund: NAV history, intraday estimates and
//! final estimates against published NAVs.
//!
//! Plain comma-separated files with a header row, a decimal point, UTC
//! timestamps in RFC 3339 and returns as fractions (0.0123 = +1.23 %), so
//! they read the same in any spreadsheet or script.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use fondkoll_core::Isin;

use crate::error::Result;
use crate::store::Store;
use crate::types::TimeRange;

/// File names written into the export folder.
pub const NAV_FILE: &str = "navs.csv";
pub const INTRADAY_FILE: &str = "intraday.csv";
pub const FINALS_FILE: &str = "finals.csv";

/// Rows written per file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExportSummary {
    pub navs: usize,
    pub intraday: usize,
    pub finals: usize,
}

/// Write the three files for `funds` (ISIN and display name) into `dir`,
/// creating it if needed. Existing files are replaced.
pub fn export_csv(store: &Store, funds: &[(Isin, String)], dir: &Path) -> Result<ExportSummary> {
    fs::create_dir_all(dir)?;
    let mut sum = ExportSummary::default();
    let since = NaiveDate::MIN;
    let all = TimeRange {
        start: DateTime::UNIX_EPOCH,
        end: Utc::now() + TimeDelta::days(1),
    };

    let mut navs = String::from("isin,fund,date,nav,currency,return\n");
    let mut intraday = String::from(
        "isin,fund,time_utc,nav_return,base_return,fx_return,coverage,confidence,backfilled,scale,modelled_weight\n",
    );
    let mut finals = String::from(
        "isin,fund,nav_date,estimated,actual,error,confidence,coverage,scale,modelled_weight,replayed,no_nav\n",
    );
    for (isin, name) in funds {
        let name = field(name);
        let mut prev = None;
        for p in store.navs(isin, since)? {
            let ret = prev.and_then(|q| p.return_since(&q));
            let _ = writeln!(navs, "{isin},{name},{},{},{},{}", p.date, p.value, p.currency, opt(ret));
            prev = Some(p);
            sum.navs += 1;
        }
        for p in store.intraday(isin, all)? {
            let _ = writeln!(
                intraday,
                "{isin},{name},{},{},{},{},{},{},{},{},{}",
                p.ts.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                p.nav_return,
                p.base_return,
                p.fx_return,
                p.coverage,
                p.confidence,
                p.backfilled,
                p.scale,
                p.residual.weight
            );
            sum.intraday += 1;
        }
        for f in store.finals(isin, since)? {
            let _ = writeln!(
                finals,
                "{isin},{name},{},{},{},{},{},{},{},{},{},{}",
                f.nav_date,
                f.estimated,
                opt(f.actual),
                opt(f.actual.map(|a| f.estimated - a)),
                f.confidence,
                f.coverage,
                f.scale,
                f.residual.weight,
                f.replayed,
                f.no_nav
            );
            sum.finals += 1;
        }
    }
    fs::write(dir.join(NAV_FILE), navs)?;
    fs::write(dir.join(INTRADAY_FILE), intraday)?;
    fs::write(dir.join(FINALS_FILE), finals)?;
    Ok(sum)
}

/// A new folder name for an export made at `now`, under `parent`.
pub fn export_dir(parent: &Path, now: DateTime<chrono::Local>) -> PathBuf {
    parent.join(format!("fondkoll-export-{}", now.format("%Y-%m-%d-%H%M%S")))
}

fn opt(v: Option<f64>) -> String {
    v.map(|v| v.to_string()).unwrap_or_default()
}

/// Quote a text field when it holds a comma, quote or line break.
fn field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use fondkoll_core::{Currency, NavPoint};

    use super::*;
    use crate::store::{FinalEstimate, IntradayPoint, ResidualPart};

    #[test]
    fn writes_three_files() {
        let store = Store::open_in_memory().unwrap();
        let isin: Isin = "SE0000538944".parse().unwrap();
        let day = |s: &str| s.parse::<NaiveDate>().unwrap();
        let nav = |d: &str, v: f64| NavPoint {
            date: day(d),
            value: v,
            currency: Currency::SEK,
        };
        store
            .put_navs(&isin, "test", &[nav("2026-12-10", 100.0), nav("2026-12-11", 101.0)])
            .unwrap();
        store
            .put_intraday(
                &isin,
                &[IntradayPoint {
                    ts: "2026-12-11T10:00:00Z".parse().unwrap(),
                    nav_return: 0.01,
                    base_return: 0.01,
                    fx_return: 0.0,
                    coverage: 0.9,
                    confidence: 0.7,
                    backfilled: false,
                    residual: ResidualPart::default(),
                    scale: 1.0,
                }],
            )
            .unwrap();
        store
            .put_final(
                &isin,
                &FinalEstimate {
                    nav_date: day("2026-12-11"),
                    estimated: 0.012,
                    actual: Some(0.01),
                    confidence: 0.7,
                    coverage: 0.9,
                    residual: ResidualPart::default(),
                    replayed: true,
                    scale: 1.0,
                    no_nav: false,
                },
            )
            .unwrap();

        let dir = tempfile::tempdir().unwrap();
        let funds = [(isin, "Robur, Technology \"A\"".to_owned())];
        let sum = export_csv(&store, &funds, dir.path()).unwrap();
        assert_eq!(
            sum,
            ExportSummary {
                navs: 2,
                intraday: 1,
                finals: 1
            }
        );
        let navs = fs::read_to_string(dir.path().join(NAV_FILE)).unwrap();
        let lines: Vec<&str> = navs.lines().collect();
        assert_eq!(
            lines[1],
            "SE0000538944,\"Robur, Technology \"\"A\"\"\",2026-12-10,100,SEK,"
        );
        assert!(lines[2].starts_with("SE0000538944,\"Robur, Technology \"\"A\"\"\",2026-12-11,101,SEK,0.01"));
        let intraday = fs::read_to_string(dir.path().join(INTRADAY_FILE)).unwrap();
        assert!(intraday.lines().nth(1).unwrap().contains(",2026-12-11T10:00:00Z,0.01,"));
        let finals = fs::read_to_string(dir.path().join(FINALS_FILE)).unwrap();
        let row = finals.lines().nth(1).unwrap();
        assert!(row.contains(",2026-12-11,0.012,0.01,"), "{row}");
        assert!(row.ends_with(",true,false"), "{row}");
    }
}
