//! Identifier mapping via the OpenFIGI v3 API.
//!
//! Without an API key: 25 requests/minute and 10 identifiers per request.
//! With a free key: 25 requests per 6 seconds and 100 identifiers per request.
//! The response has no currency; it comes from the exchange table.

use std::time::Duration;

use async_trait::async_trait;
use fondkoll_core::SecurityId;
use serde::{Deserialize, Serialize};

use super::rank::{Candidate, rank, yahoo_symbol_from_figi};
use crate::error::Result;
use crate::exchanges::by_figi_code;
use crate::http::{RateLimiter, Retry, send_with_retry};
use crate::traits::SymbolResolver;
use crate::types::{Resolution, ResolveRequest};

pub const SOURCE_ID: &str = "openfigi";

#[derive(Debug, Serialize)]
struct Job<'a> {
    #[serde(rename = "idType")]
    id_type: &'static str,
    #[serde(rename = "idValue")]
    id_value: &'a str,
}

#[derive(Debug, Deserialize)]
struct JobResult {
    data: Option<Vec<FigiRecord>>,
    warning: Option<String>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FigiRecord {
    figi: String,
    name: Option<String>,
    ticker: Option<String>,
    #[serde(rename = "exchCode")]
    exch_code: Option<String>,
    #[serde(rename = "compositeFIGI")]
    composite_figi: Option<String>,
    #[serde(rename = "securityType")]
    security_type: Option<String>,
    #[serde(rename = "securityType2")]
    security_type2: Option<String>,
}

fn id_type(id: &SecurityId) -> Option<(&'static str, String)> {
    Some(match id {
        SecurityId::Isin(v) => ("ID_ISIN", v.to_string()),
        SecurityId::Cusip(v) => ("ID_CUSIP", v.to_string()),
        SecurityId::Sedol(v) => ("ID_SEDOL", v.to_string()),
        SecurityId::Figi(v) => ("ID_BB_GLOBAL", v.to_string()),
        SecurityId::Symbol(_) => return None,
    })
}

#[derive(Debug)]
pub struct OpenFigiResolver {
    http: reqwest::Client,
    base_url: String,
    api_key: Option<String>,
    batch_size: usize,
    limiter: RateLimiter,
}

impl OpenFigiResolver {
    /// `api_key` is optional; it raises the rate limits.
    pub fn new(http: reqwest::Client, api_key: Option<String>) -> Self {
        Self::with_base_url(http, api_key, "https://api.openfigi.com")
    }

    pub fn with_base_url(http: reqwest::Client, api_key: Option<String>, base_url: impl Into<String>) -> Self {
        let keyed = api_key.is_some();
        OpenFigiResolver {
            http,
            base_url: base_url.into(),
            api_key,
            batch_size: if keyed { 100 } else { 10 },
            limiter: if keyed {
                RateLimiter::per(25, Duration::from_secs(6))
            } else {
                RateLimiter::per(25, Duration::from_secs(60))
            },
        }
    }

    fn to_resolution(req: &ResolveRequest, records: Vec<FigiRecord>) -> Option<Resolution> {
        let name = records.iter().find_map(|r| r.name.clone());
        let security_type = records
            .iter()
            .find_map(|r| r.security_type2.clone().or_else(|| r.security_type.clone()));
        let candidates: Vec<Candidate> = records
            .iter()
            // Composite listings only: one per country, not per trading venue.
            .filter(|r| r.composite_figi.as_deref() == Some(r.figi.as_str()))
            .enumerate()
            .filter_map(|(i, r)| {
                let exchange = by_figi_code(r.exch_code.as_deref()?)?;
                let symbol = yahoo_symbol_from_figi(r.ticker.as_deref()?, exchange, r.name.as_deref())?;
                let dr = r
                    .security_type
                    .as_deref()
                    .is_some_and(|t| t.contains("ADR") || t.contains("GDR"));
                Some(Candidate {
                    symbol,
                    exchange: Some(exchange),
                    provider_rank: i,
                    is_depositary_receipt: dr,
                })
            })
            .collect();
        if candidates.is_empty() {
            return None;
        }
        Some(Resolution {
            id: req.id.clone(),
            listings: rank(req, candidates),
            name,
            security_type,
            source: SOURCE_ID.to_owned(),
        })
    }
}

#[async_trait]
impl SymbolResolver for OpenFigiResolver {
    fn id(&self) -> &str {
        SOURCE_ID
    }

    async fn resolve(&self, requests: &[ResolveRequest]) -> Result<Vec<Option<Resolution>>> {
        let mut out: Vec<Option<Resolution>> = vec![None; requests.len()];
        // Requests OpenFIGI can take, with their positions.
        let mappable: Vec<(usize, &'static str, String)> = requests
            .iter()
            .enumerate()
            .filter_map(|(i, r)| id_type(&r.id).map(|(t, v)| (i, t, v)))
            .collect();
        let url = format!("{}/v3/mapping", self.base_url);
        for chunk in mappable.chunks(self.batch_size) {
            let jobs: Vec<Job<'_>> = chunk
                .iter()
                .map(|(_, t, v)| Job {
                    id_type: t,
                    id_value: v,
                })
                .collect();
            let results: Vec<JobResult> = send_with_retry(
                || {
                    let mut b = self.http.post(&url).json(&jobs);
                    if let Some(k) = &self.api_key {
                        b = b.header("X-OPENFIGI-APIKEY", k);
                    }
                    b
                },
                Retry::default(),
                Some(&self.limiter),
            )
            .await?
            .json()
            .await?;
            for ((pos, _, value), result) in chunk.iter().zip(results) {
                if let Some(e) = result.error {
                    tracing::debug!(id = %value, error = %e, "OpenFIGI job error");
                } else if let Some(w) = result.warning {
                    tracing::debug!(id = %value, warning = %w, "OpenFIGI: not found");
                }
                if let Some(data) = result.data {
                    out[*pos] = Self::to_resolution(&requests[*pos], data);
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ListingKind;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const VOLVO: &str = r#"[
      {"data":[
        {"figi":"BBG000BCH2F1","name":"VOLVO AB-B SHS","ticker":"VOLVB","exchCode":"SS","compositeFIGI":"BBG000BCH216","securityType":"Common Stock","marketSector":"Equity","securityType2":"Common Stock"},
        {"figi":"BBG000BCH216","name":"VOLVO AB-B SHS","ticker":"VOLVB","exchCode":"SS","compositeFIGI":"BBG000BCH216","securityType":"Common Stock","marketSector":"Equity","securityType2":"Common Stock"},
        {"figi":"BBG000BLPJ65","name":"VOLVO AB-B SHS","ticker":"VOL1","exchCode":"GR","compositeFIGI":"BBG000BLPJ65","securityType":"Common Stock","marketSector":"Equity","securityType2":"Common Stock"},
        {"figi":"BBG000BLPKQ0","name":"VOLVO AB-B SHS","ticker":"VOL1","exchCode":"GF","compositeFIGI":"BBG000BLPJ65","securityType":"Common Stock","marketSector":"Equity","securityType2":"Common Stock"},
        {"figi":"BBG000XXXXX1","name":"VOLVO AB-B SHS","ticker":"VOLVBEUR","exchCode":"EO","compositeFIGI":"BBG000XXXXX1","securityType":"Common Stock","marketSector":"Equity","securityType2":"Common Stock"}
      ]},
      {"warning":"No identifier found."},
      {"error":"Invalid idValue format."}
    ]"#;

    #[tokio::test]
    async fn maps_batch_and_picks_home_listing() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v3/mapping"))
            .and(header("X-OPENFIGI-APIKEY", "k"))
            .respond_with(ResponseTemplate::new(200).set_body_string(VOLVO))
            .expect(1)
            .mount(&server)
            .await;
        let r = OpenFigiResolver::with_base_url(crate::http::client("test").unwrap(), Some("k".into()), server.uri());
        let reqs = [
            ResolveRequest::new(SecurityId::Isin("SE0000115446".parse().unwrap())),
            ResolveRequest::new(SecurityId::Isin("US0378331005".parse().unwrap())),
            ResolveRequest::new(SecurityId::Cusip("037833100".parse().unwrap())),
            ResolveRequest::new(SecurityId::Symbol(fondkoll_core::Symbol::new("ES=F"))),
        ];
        let out = r.resolve(&reqs).await.unwrap();
        let v = out[0].as_ref().unwrap();
        let symbols: Vec<&str> = v.listings.iter().map(|l| l.symbol.as_str()).collect();
        // Composite listings only (SS and GR); EO has no Yahoo mapping.
        assert_eq!(symbols, vec!["VOLV-B.ST", "VOL1.DE"]);
        assert_eq!(v.listings[0].kind, ListingKind::Primary);
        assert_eq!(v.listings[0].currency, Some(fondkoll_core::Currency::SEK));
        assert_eq!(v.security_type.as_deref(), Some("Common Stock"));
        assert!(out[1].is_none());
        assert!(out[2].is_none());
        assert!(out[3].is_none());
    }
}
