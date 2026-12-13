//! NAVs from Avanza's fund chart.
//!
//! The chart is daily for ranges up to about nine months and weekly beyond,
//! so longer histories are fetched in chunks.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{NaiveDate, TimeDelta, Utc};
use chrono_tz::Europe::Stockholm;
use fondkoll_core::NavPoint;

use crate::avanza::{AvanzaClient, SOURCE_ID};
use crate::error::{DataError, Result};
use crate::traits::NavSource;
use crate::types::FundQuery;

/// Longest chart range requested at once (daily resolution is kept below
/// about 270 days).
const CHUNK_DAYS: i64 = 180;

#[derive(Debug, Clone)]
pub struct AvanzaNavSource {
    client: Arc<AvanzaClient>,
}

impl AvanzaNavSource {
    pub fn new(client: Arc<AvanzaClient>) -> Self {
        AvanzaNavSource { client }
    }
}

#[async_trait]
impl NavSource for AvanzaNavSource {
    fn id(&self) -> &str {
        SOURCE_ID
    }

    async fn navs(&self, fund: &FundQuery, since: NaiveDate) -> Result<Vec<NavPoint>> {
        let Some(id) = self.client.fund_id(fund).await? else {
            return Ok(Vec::new());
        };
        let guide = self.client.guide(&id).await?;
        let currency = guide
            .currency()
            .or(fund.nav_currency)
            .ok_or_else(|| DataError::parse("Avanza fund guide", "no currency"))?;
        let today = Utc::now().with_timezone(&Stockholm).date_naive();
        let mut by_date: BTreeMap<NaiveDate, f64> = BTreeMap::new();
        let mut start = since;
        while start <= today {
            let end = (start + TimeDelta::days(CHUNK_DAYS - 1)).min(today);
            by_date.extend(self.client.chart(&id, start, end).await?);
            start = end + TimeDelta::days(1);
        }
        let mut navs: Vec<NavPoint> = by_date
            .into_iter()
            .filter(|(d, _)| *d >= since)
            .map(|(date, value)| NavPoint { date, value, currency })
            .collect();
        // The guide can be a day ahead of the chart.
        if let (Some(date), Some(value)) = (guide.nav_date(), guide.nav)
            && date >= since
            && navs.last().is_none_or(|n| n.date < date)
        {
            navs.push(NavPoint { date, value, currency });
        }
        Ok(navs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::avanza::tests::{client, fixture};
    use fondkoll_core::Currency;
    use wiremock::matchers::{method, path, path_regex};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn chart_plus_guide() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/_api/fund-guide/guide/379"))
            .respond_with(ResponseTemplate::new(200).set_body_string(fixture("avanza_guide.json")))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path_regex("^/_api/fund-guide/chart/379/2026-11-25/"))
            .respond_with(ResponseTemplate::new(200).set_body_string(fixture("avanza_chart.json")))
            .mount(&server)
            .await;
        let src = AvanzaNavSource::new(Arc::new(client(&server)));
        let mut q = FundQuery::isin("LU0099574567".parse().unwrap());
        q.source_keys.insert("avanza".into(), "379".into());
        let navs = src
            .navs(&q, NaiveDate::from_ymd_opt(2026, 11, 25).unwrap())
            .await
            .unwrap();
        assert_eq!(navs.len(), 13);
        assert!(navs.iter().all(|n| n.currency == Currency::EUR));
        assert_eq!(
            navs.last().unwrap().date,
            NaiveDate::from_ymd_opt(2026, 12, 11).unwrap()
        );
    }

    #[tokio::test]
    async fn long_ranges_are_chunked() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/_api/fund-guide/guide/379"))
            .respond_with(ResponseTemplate::new(200).set_body_string(fixture("avanza_guide.json")))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path_regex("^/_api/fund-guide/chart/379/"))
            .respond_with(ResponseTemplate::new(200).set_body_string(fixture("avanza_chart.json")))
            .mount(&server)
            .await;
        let src = AvanzaNavSource::new(Arc::new(client(&server)));
        let mut q = FundQuery::isin("LU0099574567".parse().unwrap());
        q.source_keys.insert("avanza".into(), "379".into());
        let since = Utc::now().date_naive() - TimeDelta::days(400);
        let navs = src.navs(&q, since).await.unwrap();
        let charts = server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|r| r.url.path().contains("/chart/"))
            .count();
        assert_eq!(charts, 3, "400 days in chunks of 180");
        assert_eq!(navs.len(), 13, "overlapping chunks are de-duplicated");
    }
}
