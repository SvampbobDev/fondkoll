//! US fund holdings from SEC EDGAR N-PORT filings (`NPORT-P`, public for
//! quarter-end months, filed up to 60 days later).
//!
//! The fund is identified by its series id (`S000009228`) or a share class
//! ticker (`AGTHX`) in `source_keys = { sec_nport = "..." }`. Tickers are
//! mapped to series via SEC's `company_tickers_mf.json`. The newest filing
//! for the series is found through EDGAR's company browse feed and its
//! `primary_doc.xml` is parsed.
//!
//! SEC requires a User-Agent with contact details; it comes from the config
//! or `FONDKOLL_SEC_UA` and the source is disabled without it.

use std::collections::HashMap;
use std::io::Cursor;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::time::Duration;

use async_trait::async_trait;
use chrono::NaiveDate;
use fondkoll_core::{AssetClass, Holding, HoldingsSnapshot, SecurityId, SourceKind};
use serde::Deserialize;

use crate::error::{DataError, Result};
use crate::http::{RateLimiter, Retry, send_with_retry};
use crate::traits::HoldingsSource;
use crate::types::FundQuery;
use crate::xml::{XmlEvent, walk};

pub const SOURCE_ID: &str = "sec_nport";
/// Shorter alias accepted in `source_keys`.
pub const KEY_ALIAS: &str = "sec";
const WWW: &str = "https://www.sec.gov";
const TICKERS_TTL: Duration = Duration::from_secs(7 * 24 * 3600);

#[derive(Debug)]
pub struct SecNportSource {
    http: reqwest::Client,
    user_agent: Option<String>,
    base_url: String,
    cache_dir: PathBuf,
    /// SEC allows 10 requests per second.
    limiter: RateLimiter,
}

impl SecNportSource {
    /// `cache_dir` gets a `sec` subfolder. Without `user_agent` the source
    /// reports an error for funds that ask for it.
    pub fn new(http: reqwest::Client, user_agent: Option<String>, cache_dir: impl Into<PathBuf>) -> Self {
        Self::with_base_url(http, user_agent, cache_dir, WWW)
    }

    pub fn with_base_url(
        http: reqwest::Client,
        user_agent: Option<String>,
        cache_dir: impl Into<PathBuf>,
        base_url: impl Into<String>,
    ) -> Self {
        SecNportSource {
            http,
            user_agent,
            base_url: base_url.into(),
            cache_dir: cache_dir.into().join("sec"),
            limiter: RateLimiter::new(Duration::from_millis(150)),
        }
    }

    async fn get(&self, url: &str) -> Result<Vec<u8>> {
        let ua = self.user_agent.as_deref().ok_or_else(|| {
            DataError::Config("SEC needs a User-Agent with contact details: set FONDKOLL_SEC_UA".into())
        })?;
        Ok(send_with_retry(
            || self.http.get(url).header(reqwest::header::USER_AGENT, ua),
            Retry::default(),
            Some(&self.limiter),
        )
        .await?
        .bytes()
        .await?
        .to_vec())
    }

    /// Fetch `url` unless a cached copy at `name` is younger than `ttl`
    /// (`None`: cached copies never expire).
    async fn cached(&self, url: &str, name: &str, ttl: Option<Duration>) -> Result<Vec<u8>> {
        let path = self.cache_dir.join(name);
        if let Ok(meta) = tokio::fs::metadata(&path).await {
            let fresh = match (ttl, meta.modified().ok().and_then(|m| m.elapsed().ok())) {
                (None, _) => true,
                (Some(ttl), Some(age)) => age < ttl,
                (Some(_), None) => false,
            };
            if fresh {
                return Ok(tokio::fs::read(&path).await?);
            }
        }
        let body = self.get(url).await?;
        tokio::fs::create_dir_all(&self.cache_dir).await?;
        tokio::fs::write(&path, &body).await?;
        Ok(body)
    }

    async fn series_for(&self, key: &str) -> Result<Option<String>> {
        if is_series_id(key) {
            return Ok(Some(key.to_owned()));
        }
        let url = format!("{}/files/company_tickers_mf.json", self.base_url);
        let body = self.cached(&url, "company_tickers_mf.json", Some(TICKERS_TTL)).await?;
        series_from_tickers(&body, key)
    }

    /// The newest N-PORT filing's folder URL and accession number.
    async fn latest_filing(&self, series: &str) -> Result<Option<(String, String)>> {
        let url = format!(
            "{}/cgi-bin/browse-edgar?action=getcompany&CIK={series}&type=NPORT-P&dateb=&owner=include&count=10&output=atom",
            self.base_url
        );
        let body = self.get(&url).await?;
        latest_from_atom(&body)
    }
}

fn is_series_id(s: &str) -> bool {
    s.len() == 10 && s.starts_with('S') && s[1..].bytes().all(|b| b.is_ascii_digit())
}

#[derive(Deserialize)]
struct TickerFile {
    fields: Vec<String>,
    data: Vec<Vec<serde_json::Value>>,
}

fn series_from_tickers(body: &[u8], ticker: &str) -> Result<Option<String>> {
    let f: TickerFile = serde_json::from_slice(body).map_err(|e| DataError::parse("company_tickers_mf.json", e))?;
    let col = |name: &str| {
        f.fields
            .iter()
            .position(|x| x == name)
            .ok_or_else(|| DataError::parse("company_tickers_mf.json", format!("no '{name}' column")))
    };
    let (sym, series) = (col("symbol")?, col("seriesId")?);
    Ok(f.data.iter().find_map(|row| {
        let s = row.get(sym)?.as_str()?;
        s.eq_ignore_ascii_case(ticker)
            .then(|| row.get(series)?.as_str().map(str::to_owned))
            .flatten()
    }))
}

/// (folder URL, accession number) of the first entry in an EDGAR feed.
fn latest_from_atom(body: &[u8]) -> Result<Option<(String, String)>> {
    let mut href = None;
    let mut accession = None;
    walk(Cursor::new(body), |ev| {
        if let XmlEvent::Leaf(p, text) = ev {
            match p.last().map(String::as_str) {
                Some("filing-href") if href.is_none() => href = Some(text.to_owned()),
                Some("accession-number") if accession.is_none() => accession = Some(text.to_owned()),
                _ => {}
            }
            if href.is_some() && accession.is_some() {
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    })?;
    Ok(match (href, accession) {
        (Some(h), Some(a)) => h.rsplit_once('/').map(|(folder, _)| (folder.to_owned(), a)),
        _ => None,
    })
}

#[derive(Debug, Default)]
struct Item {
    name: String,
    title: String,
    cusip: Option<String>,
    isin: Option<String>,
    currency: Option<String>,
    pct: Option<f64>,
    asset_cat: String,
    country: Option<String>,
}

#[derive(Debug, Default)]
struct Report {
    series: Option<String>,
    period: Option<NaiveDate>,
    items: Vec<Item>,
}

fn parse_nport(body: &[u8]) -> Result<Report> {
    let mut r = Report::default();
    let mut cur: Option<Item> = None;
    walk(Cursor::new(body), |ev| {
        match ev {
            XmlEvent::Open(p) => {
                if p.last().map(String::as_str) == Some("invstOrSec") {
                    cur = Some(Item::default());
                }
            }
            XmlEvent::Attr(p, key, value) => {
                if let Some(i) = cur.as_mut() {
                    match (p.last().map(String::as_str), key) {
                        (Some("isin"), "value") => i.isin = Some(value.to_owned()),
                        (Some("currencyConditional"), "curCd") => i.currency = Some(value.to_owned()),
                        _ => {}
                    }
                }
            }
            XmlEvent::Leaf(p, text) => {
                let field = p.last().map(String::as_str).unwrap_or("");
                match cur.as_mut() {
                    Some(i) => match field {
                        "name" => i.name = text.to_owned(),
                        "title" => i.title = text.to_owned(),
                        "cusip" if text != "N/A" && !text.is_empty() => i.cusip = Some(text.to_owned()),
                        "curCd" if !text.is_empty() => i.currency = Some(text.to_owned()),
                        "pctVal" => i.pct = text.parse().ok(),
                        "assetCat" => i.asset_cat = text.to_owned(),
                        "invCountry" if !text.is_empty() => i.country = Some(text.to_owned()),
                        _ => {}
                    },
                    None => match field {
                        "seriesId" if r.series.is_none() => r.series = Some(text.to_owned()),
                        "repPdDate" => r.period = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok(),
                        _ => {}
                    },
                }
            }
            XmlEvent::Close(p) => {
                if p.last().map(String::as_str) == Some("invstOrSec")
                    && let Some(i) = cur.take()
                {
                    r.items.push(i);
                }
            }
        }
        ControlFlow::Continue(())
    })?;
    Ok(r)
}

/// N-PORT `assetCat` codes.
fn asset_class(code: &str) -> AssetClass {
    match code {
        "EC" | "EP" => AssetClass::Equity,
        "RF" => AssetClass::Fund,
        "STIV" => AssetClass::Cash,
        "DBT" | "ABS-MBS" | "ABS-ABCP" | "ABS-CBDO" | "ABS-O" | "LON" => AssetClass::Bond,
        c if c.starts_with('D') => AssetClass::Derivative,
        _ => AssetClass::Other,
    }
}

fn to_holding(i: &Item) -> Option<Holding> {
    let weight = i.pct? / 100.0;
    if !weight.is_finite() || weight == 0.0 {
        return None;
    }
    let id = i
        .isin
        .as_deref()
        .and_then(SecurityId::detect)
        .or_else(|| i.cusip.as_deref().and_then(SecurityId::detect));
    Some(Holding {
        id,
        name: if i.name.is_empty() {
            i.title.clone()
        } else {
            i.name.clone()
        },
        weight,
        currency: i.currency.as_deref().and_then(|c| c.parse().ok()),
        country: i.country.as_deref().and_then(|c| c.parse().ok()),
        asset_class: asset_class(&i.asset_cat),
    })
}

#[async_trait]
impl HoldingsSource for SecNportSource {
    fn id(&self) -> &str {
        SOURCE_ID
    }

    fn kind(&self) -> SourceKind {
        SourceKind::Regulatory
    }

    async fn holdings(&self, fund: &FundQuery) -> Result<Option<HoldingsSnapshot>> {
        let (Some(isin), Some(key)) = (fund.isin, fund.key_for(SOURCE_ID).or(fund.key_for(KEY_ALIAS))) else {
            return Ok(None);
        };
        let Some(series) = self.series_for(key).await? else {
            return Err(DataError::NotFound(format!("SEC has no mutual fund ticker '{key}'")));
        };
        let Some((folder, accession)) = self.latest_filing(&series).await? else {
            return Ok(None);
        };
        // Filings never change, so a cached copy is kept for good.
        let body = self
            .cached(&format!("{folder}/primary_doc.xml"), &format!("{accession}.xml"), None)
            .await?;
        let report = parse_nport(&body)?;
        if report.series.as_deref() != Some(series.as_str()) {
            return Err(DataError::parse(
                "N-PORT filing",
                format!("{accession} is for series {:?}, not {series}", report.series),
            ));
        }
        let Some(as_of) = report.period else {
            return Err(DataError::parse("N-PORT filing", "no reporting date"));
        };
        // Merge repeated lines of the same security (e.g. several lots).
        let mut holdings: Vec<Holding> = Vec::new();
        let mut index: HashMap<SecurityId, usize> = HashMap::new();
        for h in report.items.iter().filter_map(to_holding) {
            match h.id.clone().and_then(|id| index.get(&id).copied()) {
                Some(k) => holdings[k].weight += h.weight,
                None => {
                    if let Some(id) = h.id.clone() {
                        index.insert(id, holdings.len());
                    }
                    holdings.push(h);
                }
            }
        }
        Ok(Some(HoldingsSnapshot {
            fund: isin,
            as_of,
            source: SourceKind::Regulatory,
            source_id: SOURCE_ID.into(),
            holdings,
            country_weights: Vec::new(),
            refresh: Default::default(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fondkoll_core::Currency;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn parses_feed_and_tickers() {
        let (folder, acc) = latest_from_atom(&fixture("sec_atom.xml")).unwrap().unwrap();
        assert_eq!(
            folder,
            "https://www.sec.gov/Archives/edgar/data/44201/000119312526439060"
        );
        assert_eq!(acc, "0001193125-26-439060");
        let tickers = fixture("sec_company_tickers_mf.json");
        assert_eq!(
            series_from_tickers(&tickers, "agthx").unwrap().as_deref(),
            Some("S000009228")
        );
        assert_eq!(series_from_tickers(&tickers, "NOPE").unwrap(), None);
        assert!(is_series_id("S000009228") && !is_series_id("AGTHX"));
    }

    #[test]
    fn parses_holdings() {
        let r = parse_nport(&fixture("sec_nport.xml")).unwrap();
        assert_eq!(r.series.as_deref(), Some("S000009228"));
        assert_eq!(r.period, NaiveDate::from_ymd_opt(2026, 8, 31));
        let h: Vec<Holding> = r.items.iter().filter_map(to_holding).collect();
        let hynix = h.iter().find(|h| h.name == "SK HYNIX INC").unwrap();
        assert_eq!(hynix.id, SecurityId::detect("KR7000660001"));
        assert_eq!(hynix.currency, Some("KRW".parse::<Currency>().unwrap()));
        assert_eq!(hynix.country, Some("KR".parse().unwrap()));
        assert!((hynix.weight - 0.011700806081).abs() < 1e-12);
        let cash = h
            .iter()
            .find(|h| h.name.starts_with("CAPITAL GROUP CENTRAL CASH"))
            .unwrap();
        assert_eq!(cash.asset_class, AssetClass::Cash);
        // A zero-weight line is dropped.
        assert!(!h.iter().any(|h| h.name.starts_with("CONSTELLATION")));
    }

    #[tokio::test]
    async fn end_to_end_with_user_agent_and_cache() {
        let server = MockServer::start().await;
        let ua = "Test agent test@example.org";
        Mock::given(method("GET"))
            .and(path("/files/company_tickers_mf.json"))
            .and(header("user-agent", ua))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(fixture("sec_company_tickers_mf.json")))
            .expect(1)
            .mount(&server)
            .await;
        let atom = String::from_utf8_lossy(&fixture("sec_atom.xml")).replace("https://www.sec.gov", &server.uri());
        Mock::given(method("GET"))
            .and(path("/cgi-bin/browse-edgar"))
            .and(query_param("CIK", "S000009228"))
            .respond_with(ResponseTemplate::new(200).set_body_string(atom))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/Archives/edgar/data/44201/000119312526439060/primary_doc.xml"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(fixture("sec_nport.xml")))
            .expect(1)
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let src = SecNportSource::with_base_url(
            crate::http::client("test").unwrap(),
            Some(ua.into()),
            dir.path(),
            server.uri(),
        );
        let mut q = FundQuery::isin("US3998741066".parse().unwrap());
        assert!(src.holdings(&q).await.unwrap().is_none(), "no key: not covered");
        q.source_keys.insert("sec".into(), "AGTHX".into());
        let snap = src.holdings(&q).await.unwrap().unwrap();
        assert_eq!(snap.as_of, NaiveDate::from_ymd_opt(2026, 8, 31).unwrap());
        // Three L'Oréal lines have different ISINs and stay separate.
        assert_eq!(snap.holdings.len(), 7);
        // Second call uses the cached ticker file and filing.
        assert!(src.holdings(&q).await.unwrap().is_some());

        let no_ua = SecNportSource::with_base_url(crate::http::client("test").unwrap(), None, dir.path(), server.uri());
        q.source_keys.insert("sec".into(), "S000009228".into());
        assert!(matches!(no_ua.holdings(&q).await, Err(DataError::Config(_))));
    }

    #[tokio::test]
    #[ignore = "calls sec.gov; needs FONDKOLL_SEC_UA"]
    async fn live_sec() {
        // CI passes an empty value when the repository has no such secret.
        let Some(ua) = std::env::var("FONDKOLL_SEC_UA").ok().filter(|s| !s.trim().is_empty()) else {
            eprintln!("FONDKOLL_SEC_UA not set; skipped");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let src = SecNportSource::new(crate::http::client("fondkoll").unwrap(), Some(ua), dir.path());
        let mut q = FundQuery::isin("US3998741066".parse().unwrap());
        q.source_keys.insert("sec".into(), "AGTHX".into());
        let s = src.holdings(&q).await.unwrap().unwrap();
        let with_id: f64 = s.holdings.iter().filter(|h| h.id.is_some()).map(|h| h.weight).sum();
        println!(
            "AGTHX: {} holdings, {:.1}% weight, {:.1}% with an id, as of {}",
            s.holdings.len(),
            s.disclosed_weight() * 100.0,
            with_id * 100.0,
            s.as_of
        );
        assert!(s.holdings.len() > 100);
    }
}
