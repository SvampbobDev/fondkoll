//! Avanza's public fund pages (unofficial JSON endpoints, no login).
//!
//! * `POST /_api/search/filtered-search` finds funds by name or ISIN.
//! * `GET /_api/fund-guide/guide/{id}` has the latest NAV, the top holdings
//!   (about 25, with ISIN, currency and country) and a full country breakdown.
//! * `GET /_api/fund-guide/chart/{id}/{from}/{to}?raw=true` has daily NAVs.
//!
//! Covers funds sold in Sweden, including many LU/IE share classes. Exchange
//! traded funds are not in the fund guide.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, NaiveDateTime};
use chrono_tz::Europe::Stockholm;
use fondkoll_core::{CountryCode, Currency, Isin};
use serde::Deserialize;

use crate::error::{DataError, Result};
use crate::http::{RateLimiter, Retry, send_with_retry};
use crate::types::FundQuery;

pub const SOURCE_ID: &str = "avanza";
const BASE_URL: &str = "https://www.avanza.se";

#[derive(Debug, Deserialize)]
struct SearchResponse {
    #[serde(default)]
    hits: Vec<SearchHit>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchHit {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    title: String,
    order_book_id: Option<String>,
}

/// A fund found by [`AvanzaClient::search_funds`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FundHit {
    /// Order book id, for [`AvanzaClient::guide`].
    pub id: String,
    pub name: String,
}

/// The parts of a fund guide Fondkoll uses.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FundGuide {
    pub isin: Option<String>,
    pub name: Option<String>,
    pub nav: Option<f64>,
    /// Local date and time, e.g. `2026-12-10T00:00:00`.
    pub nav_date: Option<String>,
    pub currency: Option<String>,
    /// Date the holdings refer to, e.g. `2026-10-31`.
    pub portfolio_date: Option<String>,
    #[serde(default)]
    pub holding_chart_data: Vec<ChartItem>,
    #[serde(default)]
    pub country_chart_data: Vec<ChartItem>,
}

/// One slice of a guide's holdings or country breakdown. `y` is in percent.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartItem {
    pub name: String,
    pub y: f64,
    #[serde(rename = "type", default)]
    pub kind: String,
    pub currency: Option<String>,
    pub country_code: Option<String>,
    pub isin: Option<String>,
}

impl FundGuide {
    pub fn currency(&self) -> Option<Currency> {
        self.currency.as_deref().and_then(|c| c.parse().ok())
    }

    pub fn nav_date(&self) -> Option<NaiveDate> {
        parse_date(self.nav_date.as_deref()?)
    }

    pub fn portfolio_date(&self) -> Option<NaiveDate> {
        parse_date(self.portfolio_date.as_deref()?)
    }

    /// Whole-fund country weights as fractions.
    pub fn country_weights(&self) -> Vec<(CountryCode, f64)> {
        self.country_chart_data
            .iter()
            .filter_map(|c| Some((c.country_code.as_deref()?.parse().ok()?, c.y / 100.0)))
            .filter(|(_, w)| *w > 0.0)
            .collect()
    }
}

fn parse_date(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok().or_else(|| {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S")
            .ok()
            .map(|t| t.date())
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChartResponse {
    #[serde(default)]
    data_serie: Vec<ChartPoint>,
}

#[derive(Debug, Deserialize)]
struct ChartPoint {
    /// Milliseconds since the epoch at local (Stockholm) midnight.
    x: i64,
    y: Option<f64>,
}

/// Shared client for Avanza's fund endpoints.
#[derive(Debug)]
pub struct AvanzaClient {
    http: reqwest::Client,
    base_url: String,
    limiter: RateLimiter,
    /// Order book id per ISIN (`None`: not on Avanza).
    ids: Mutex<HashMap<Isin, Option<String>>>,
}

impl AvanzaClient {
    pub fn new(http: reqwest::Client) -> Self {
        Self::with_base_url(http, BASE_URL)
    }

    pub fn with_base_url(http: reqwest::Client, base_url: impl Into<String>) -> Self {
        AvanzaClient {
            http,
            base_url: base_url.into(),
            limiter: RateLimiter::new(Duration::from_millis(300)),
            ids: Mutex::new(HashMap::new()),
        }
    }

    async fn get_json<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T> {
        Ok(
            send_with_retry(|| self.http.get(url), Retry::default(), Some(&self.limiter))
                .await?
                .json()
                .await?,
        )
    }

    /// The fund's order book id: `source_keys.avanza` from the config, else
    /// a search by ISIN. `None` when Avanza does not list the fund.
    pub async fn fund_id(&self, fund: &FundQuery) -> Result<Option<String>> {
        if let Some(id) = fund.source_keys.get(SOURCE_ID) {
            return Ok(Some(id.clone()));
        }
        let Some(isin) = fund.isin else { return Ok(None) };
        if let Some(hit) = self.ids.lock().expect("ids lock").get(&isin) {
            return Ok(hit.clone());
        }
        let id = self.search_funds(isin.as_str()).await?.into_iter().next().map(|h| h.id);
        // Searching by ISIN can match text in other funds' descriptions;
        // confirm with the guide.
        let id = match id {
            Some(id) => {
                let guide = self.guide(&id).await?;
                guide.isin.as_deref().is_some_and(|i| i == isin.as_str()).then_some(id)
            }
            None => None,
        };
        self.ids.lock().expect("ids lock").insert(isin, id.clone());
        Ok(id)
    }

    /// Funds matching a name or ISIN, best match first.
    pub async fn search_funds(&self, query: &str) -> Result<Vec<FundHit>> {
        let url = format!("{}/_api/search/filtered-search", self.base_url);
        let body = serde_json::json!({
            "query": query,
            "searchFilter": { "types": [] },
            "pagination": { "from": 0, "size": 20 },
        });
        let resp: SearchResponse = send_with_retry(
            || self.http.post(&url).json(&body),
            Retry::default(),
            Some(&self.limiter),
        )
        .await?
        .json()
        .await?;
        Ok(resp
            .hits
            .into_iter()
            .filter(|h| h.kind == "FUND")
            .filter_map(|h| {
                Some(FundHit {
                    id: h.order_book_id?,
                    name: h.title,
                })
            })
            .collect())
    }

    pub async fn guide(&self, id: &str) -> Result<FundGuide> {
        self.get_json(&format!("{}/_api/fund-guide/guide/{id}", self.base_url))
            .await
    }

    /// Daily NAVs from `from` to `to` (inclusive), oldest first.
    pub async fn chart(&self, id: &str, from: NaiveDate, to: NaiveDate) -> Result<Vec<(NaiveDate, f64)>> {
        let url = format!(
            "{}/_api/fund-guide/chart/{id}/{}/{}?raw=true",
            self.base_url,
            from.format("%Y-%m-%d"),
            to.format("%Y-%m-%d")
        );
        let resp: ChartResponse = self.get_json(&url).await?;
        let mut out: Vec<(NaiveDate, f64)> = resp
            .data_serie
            .into_iter()
            .filter_map(|p| {
                let date = DateTime::from_timestamp_millis(p.x)?
                    .with_timezone(&Stockholm)
                    .date_naive();
                Some((date, p.y.filter(|v| v.is_finite() && *v > 0.0)?))
            })
            .collect();
        out.sort_by_key(|(d, _)| *d);
        out.dedup_by_key(|(d, _)| *d);
        if out.iter().any(|(d, _)| *d < from - chrono::TimeDelta::days(1)) {
            return Err(DataError::parse("Avanza chart", "dates outside the requested range"));
        }
        Ok(out)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    pub(crate) fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    pub(crate) async fn mock_avanza() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/_api/search/filtered-search"))
            .respond_with(ResponseTemplate::new(200).set_body_string(fixture("avanza_search.json")))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/_api/fund-guide/guide/379"))
            .respond_with(ResponseTemplate::new(200).set_body_string(fixture("avanza_guide.json")))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/_api/fund-guide/chart/379/2026-11-25/2026-12-12"))
            .respond_with(ResponseTemplate::new(200).set_body_string(fixture("avanza_chart.json")))
            .mount(&server)
            .await;
        server
    }

    pub(crate) fn client(server: &MockServer) -> AvanzaClient {
        AvanzaClient::with_base_url(crate::http::client("test").unwrap(), server.uri())
    }

    fn query(isin: &str) -> FundQuery {
        FundQuery::isin(isin.parse().unwrap())
    }

    #[tokio::test]
    async fn finds_fund_and_reads_guide() {
        let server = mock_avanza().await;
        let c = client(&server);
        assert_eq!(c.fund_id(&query("LU0099574567")).await.unwrap().as_deref(), Some("379"));
        // A search hit whose guide has another ISIN is rejected.
        assert_eq!(c.fund_id(&query("SE0003299999")).await.unwrap(), None);

        let g = c.guide("379").await.unwrap();
        assert_eq!(g.currency(), Some(Currency::EUR));
        assert_eq!(g.nav_date(), Some(NaiveDate::from_ymd_opt(2026, 12, 11).unwrap()));
        assert_eq!(g.portfolio_date(), Some(NaiveDate::from_ymd_opt(2026, 9, 30).unwrap()));
        let countries = g.country_weights();
        let total: f64 = countries.iter().map(|(_, w)| w).sum();
        assert!(total > 0.95 && total < 1.05, "country weights sum to ~1: {total}");
    }

    #[tokio::test]
    async fn config_key_skips_search() {
        let c = AvanzaClient::with_base_url(crate::http::client("test").unwrap(), "http://127.0.0.1:9");
        let mut q = query("LU0099574567");
        q.source_keys.insert(SOURCE_ID.into(), "379".into());
        assert_eq!(c.fund_id(&q).await.unwrap().as_deref(), Some("379"));
    }

    #[tokio::test]
    async fn chart_dates_are_stockholm_days() {
        let server = mock_avanza().await;
        let c = client(&server);
        let from = NaiveDate::from_ymd_opt(2026, 11, 25).unwrap();
        let to = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();
        let navs = c.chart("379", from, to).await.unwrap();
        assert_eq!(navs.len(), 13);
        let (last_date, last) = *navs.last().unwrap();
        assert_eq!(last_date, NaiveDate::from_ymd_opt(2026, 12, 11).unwrap());
        assert!((last - 1053.912497).abs() < 1e-9);
        assert!(navs.windows(2).all(|w| w[0].0 < w[1].0));
    }
}
