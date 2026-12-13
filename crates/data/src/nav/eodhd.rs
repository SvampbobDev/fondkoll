//! NAVs from EODHD (paid, needs an API key): `GET /api/eod/{SYMBOL}`.
//!
//! The symbol is `source_keys.eodhd` when given, else `<ISIN>.EUFUND`, which
//! EODHD uses for European funds. Registered only when a key is configured.

use async_trait::async_trait;
use chrono::NaiveDate;
use fondkoll_core::NavPoint;
use serde::Deserialize;
use std::time::Duration;

use crate::config::Secret;
use crate::error::{DataError, Result};
use crate::http::{RateLimiter, Retry, send_with_retry};
use crate::traits::NavSource;
use crate::types::FundQuery;

pub const SOURCE_ID: &str = "eodhd";
const BASE_URL: &str = "https://eodhd.com";

#[derive(Debug)]
pub struct EodhdNavSource {
    http: reqwest::Client,
    base_url: String,
    key: Secret,
    limiter: RateLimiter,
}

#[derive(Debug, Deserialize)]
struct Row {
    date: NaiveDate,
    close: Option<f64>,
}

impl EodhdNavSource {
    pub fn new(http: reqwest::Client, key: Secret) -> Self {
        Self::with_base_url(http, key, BASE_URL)
    }

    pub fn with_base_url(http: reqwest::Client, key: Secret, base_url: impl Into<String>) -> Self {
        EodhdNavSource {
            http,
            base_url: base_url.into(),
            key,
            limiter: RateLimiter::new(Duration::from_millis(200)),
        }
    }
}

#[async_trait]
impl NavSource for EodhdNavSource {
    fn id(&self) -> &str {
        SOURCE_ID
    }

    async fn navs(&self, fund: &FundQuery, since: NaiveDate) -> Result<Vec<NavPoint>> {
        let symbol = match (fund.key_for(SOURCE_ID), fund.isin) {
            (Some(s), _) => s.to_owned(),
            (None, Some(isin)) => format!("{isin}.EUFUND"),
            (None, None) => return Ok(Vec::new()),
        };
        let Some(currency) = fund.nav_currency else {
            return Err(DataError::Config(format!(
                "EODHD does not report currencies; set nav_currency for {symbol}"
            )));
        };
        let url = format!("{}/api/eod/{symbol}", self.base_url);
        let from = since.format("%Y-%m-%d").to_string();
        let sent = send_with_retry(
            || {
                self.http.get(&url).query(&[
                    ("api_token", self.key.expose()),
                    ("fmt", "json"),
                    ("period", "d"),
                    ("from", from.as_str()),
                ])
            },
            Retry::default(),
            Some(&self.limiter),
        )
        .await;
        let rows: Vec<Row> = match sent {
            Ok(r) => r.json().await?,
            Err(DataError::Status { status: 404, .. }) => return Ok(Vec::new()),
            // Never let the URL (with the key) reach logs or the UI.
            Err(DataError::Status { status, .. }) => {
                return Err(DataError::Status {
                    url: format!("{}/api/eod/{symbol}", self.base_url),
                    status,
                });
            }
            Err(e) => return Err(e),
        };
        Ok(rows
            .into_iter()
            .filter_map(|r| {
                Some(NavPoint {
                    date: r.date,
                    value: r.close.filter(|v| v.is_finite() && *v > 0.0)?,
                    currency,
                })
            })
            .filter(|n| n.date >= since)
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fondkoll_core::Currency;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn eufund_symbol_and_key() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/eod/LU0099574567.EUFUND"))
            .and(query_param("api_token", "k123"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                r#"[{"date":"2026-12-10","open":1,"high":1,"low":1,"close":1050.02,"adjusted_close":1050.02,"volume":0},
                    {"date":"2026-12-11","open":1,"high":1,"low":1,"close":1053.91,"adjusted_close":1053.91,"volume":0}]"#,
            ))
            .mount(&server)
            .await;
        let src = EodhdNavSource::with_base_url(
            crate::http::client("test").unwrap(),
            Secret::new("k123".into()),
            server.uri(),
        );
        let mut q = FundQuery::isin("LU0099574567".parse().unwrap());
        assert!(src.navs(&q, NaiveDate::MIN).await.is_err(), "needs nav_currency");
        q.nav_currency = Some(Currency::EUR);
        let navs = src.navs(&q, NaiveDate::MIN).await.unwrap();
        assert_eq!(navs.len(), 2);
        assert_eq!(navs[1].value, 1053.91);
    }
}
