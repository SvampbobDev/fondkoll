//! ISIN → Yahoo symbol via Yahoo's (unofficial) search endpoint.
//!
//! Searching by ISIN reliably returns the primary listing for equities
//! (e.g. `SE0000115446` → `VOLV-B.ST`, `TW0002330008` → `2330.TW`). For
//! funds it may return a secondary exchange listing instead.

use std::time::Duration;

use async_trait::async_trait;
use fondkoll_core::SecurityId;
use serde::Deserialize;

use super::rank::{Candidate, rank};
use crate::error::Result;
use crate::exchanges::by_yahoo_code;
use crate::http::{RateLimiter, Retry, send_with_retry};
use crate::traits::SymbolResolver;
use crate::types::{Resolution, ResolveRequest};

pub const SOURCE_ID: &str = "yahoo_search";

#[derive(Debug, Deserialize)]
struct SearchResponse {
    #[serde(default)]
    quotes: Vec<SearchQuote>,
}

#[derive(Debug, Deserialize)]
struct SearchQuote {
    symbol: Option<String>,
    exchange: Option<String>,
    #[serde(rename = "quoteType")]
    quote_type: Option<String>,
    longname: Option<String>,
    shortname: Option<String>,
}

#[derive(Debug)]
pub struct YahooSearchResolver {
    http: reqwest::Client,
    base_url: String,
    limiter: RateLimiter,
}

impl YahooSearchResolver {
    pub fn new(http: reqwest::Client) -> Self {
        Self::with_base_url(http, "https://query2.finance.yahoo.com")
    }

    pub fn with_base_url(http: reqwest::Client, base_url: impl Into<String>) -> Self {
        YahooSearchResolver {
            http,
            base_url: base_url.into(),
            limiter: RateLimiter::new(Duration::from_millis(400)),
        }
    }

    async fn resolve_one(&self, req: &ResolveRequest) -> Result<Option<Resolution>> {
        let SecurityId::Isin(isin) = &req.id else {
            return Ok(None);
        };
        let url = format!("{}/v1/finance/search", self.base_url);
        let q = isin.to_string();
        let resp: SearchResponse = send_with_retry(
            || {
                self.http.get(&url).query(&[
                    ("q", q.as_str()),
                    ("quotesCount", "6"),
                    ("newsCount", "0"),
                    ("listsCount", "0"),
                ])
            },
            Retry::default(),
            Some(&self.limiter),
        )
        .await?
        .json()
        .await?;

        let mut name = None;
        let mut security_type = None;
        let candidates: Vec<Candidate> = resp
            .quotes
            .into_iter()
            .filter_map(|q| {
                let symbol = q.symbol?;
                if name.is_none() {
                    name = q.longname.or(q.shortname);
                    security_type = q.quote_type;
                }
                Some((symbol, q.exchange))
            })
            .enumerate()
            .map(|(i, (symbol, exchange))| Candidate {
                symbol,
                exchange: exchange.as_deref().and_then(by_yahoo_code),
                provider_rank: i,
                is_depositary_receipt: false,
            })
            .collect();
        if candidates.is_empty() {
            return Ok(None);
        }
        Ok(Some(Resolution {
            id: req.id.clone(),
            listings: rank(req, candidates),
            name,
            security_type,
            source: SOURCE_ID.to_owned(),
        }))
    }
}

#[async_trait]
impl SymbolResolver for YahooSearchResolver {
    fn id(&self) -> &str {
        SOURCE_ID
    }

    /// One search per ISIN; other identifier types are not supported.
    async fn resolve(&self, requests: &[ResolveRequest]) -> Result<Vec<Option<Resolution>>> {
        let mut out = Vec::with_capacity(requests.len());
        for r in requests {
            out.push(self.resolve_one(r).await?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ListingKind;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn resolves_isin_and_skips_other_ids() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/finance/search"))
            .and(query_param("q", "SE0000115446"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                r#"{"count":2,"quotes":[
                    {"exchange":"FRA","shortname":"VOLVO B","quoteType":"EQUITY","symbol":"VOL1.F"},
                    {"exchange":"STO","shortname":"Volvo, AB ser. B","longname":"AB Volvo (publ)","quoteType":"EQUITY","symbol":"VOLV-B.ST"}],
                    "news":[]}"#,
            ))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/finance/search"))
            .and(query_param("q", "US0378331005"))
            .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"quotes":[]}"#))
            .mount(&server)
            .await;

        let r = YahooSearchResolver::with_base_url(crate::http::client("test").unwrap(), server.uri());
        let reqs = [
            ResolveRequest::new(SecurityId::Isin("SE0000115446".parse().unwrap())),
            ResolveRequest::new(SecurityId::Isin("US0378331005".parse().unwrap())),
            ResolveRequest::new(SecurityId::Cusip("037833100".parse().unwrap())),
        ];
        let out = r.resolve(&reqs).await.unwrap();
        let volvo = out[0].as_ref().unwrap();
        assert_eq!(volvo.primary().unwrap().symbol.as_str(), "VOLV-B.ST");
        assert_eq!(volvo.primary().unwrap().kind, ListingKind::Primary);
        assert_eq!(volvo.primary().unwrap().mic.as_deref(), Some("XSTO"));
        assert_eq!(volvo.listings.len(), 2);
        assert_eq!(volvo.name.as_deref(), Some("VOLVO B"));
        assert!(out[1].is_none());
        assert!(out[2].is_none());
    }
}
