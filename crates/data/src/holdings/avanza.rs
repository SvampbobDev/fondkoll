//! Holdings from Avanza's fund guide: the top ~25 holdings plus the whole
//! fund's country breakdown (used to model the undisclosed rest).

use std::sync::Arc;

use async_trait::async_trait;
use fondkoll_core::{AssetClass, Holding, HoldingsSnapshot, SecurityId, SourceKind};

use crate::avanza::{AvanzaClient, ChartItem, SOURCE_ID};
use crate::error::Result;
use crate::traits::HoldingsSource;
use crate::types::FundQuery;

#[derive(Debug, Clone)]
pub struct AvanzaHoldingsSource {
    client: Arc<AvanzaClient>,
}

impl AvanzaHoldingsSource {
    pub fn new(client: Arc<AvanzaClient>) -> Self {
        AvanzaHoldingsSource { client }
    }
}

fn asset_class(kind: &str) -> AssetClass {
    match kind {
        "HOLDING_TYPE_EQUITY" => AssetClass::Equity,
        "HOLDING_TYPE_BOND" => AssetClass::Bond,
        "HOLDING_TYPE_FUND" => AssetClass::Fund,
        "HOLDING_TYPE_CASH" => AssetClass::Cash,
        "HOLDING_TYPE_DERIVATIVE" => AssetClass::Derivative,
        _ => AssetClass::Other,
    }
}

fn holding(item: &ChartItem) -> Holding {
    Holding {
        id: item.isin.as_deref().and_then(SecurityId::detect),
        name: item.name.clone(),
        weight: item.y / 100.0,
        currency: item.currency.as_deref().and_then(|c| c.parse().ok()),
        country: item.country_code.as_deref().and_then(|c| c.parse().ok()),
        asset_class: asset_class(&item.kind),
    }
}

#[async_trait]
impl HoldingsSource for AvanzaHoldingsSource {
    fn id(&self) -> &str {
        SOURCE_ID
    }

    fn kind(&self) -> SourceKind {
        SourceKind::Aggregator
    }

    async fn holdings(&self, fund: &FundQuery) -> Result<Option<HoldingsSnapshot>> {
        let (Some(isin), Some(id)) = (fund.isin, self.client.fund_id(fund).await?) else {
            return Ok(None);
        };
        let guide = self.client.guide(&id).await?;
        let Some(as_of) = guide.portfolio_date() else {
            return Ok(None);
        };
        let holdings: Vec<Holding> = guide
            .holding_chart_data
            .iter()
            .filter(|h| h.y.is_finite() && h.y != 0.0)
            .map(holding)
            .collect();
        if holdings.is_empty() {
            return Ok(None);
        }
        Ok(Some(HoldingsSnapshot {
            fund: isin,
            as_of,
            source: SourceKind::Aggregator,
            source_id: SOURCE_ID.into(),
            holdings,
            country_weights: guide.country_weights(),
            refresh: Default::default(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::avanza::tests::{client, mock_avanza};
    use crate::traits::NavSource as _;
    use chrono::NaiveDate;
    use fondkoll_core::Currency;

    #[tokio::test]
    async fn top_holdings_and_countries() {
        let server = mock_avanza().await;
        let src = AvanzaHoldingsSource::new(Arc::new(client(&server)));
        let q = FundQuery::isin("LU0099574567".parse().unwrap());
        let snap = src.holdings(&q).await.unwrap().unwrap();
        assert_eq!(snap.as_of, NaiveDate::from_ymd_opt(2026, 9, 30).unwrap());
        assert_eq!(snap.holdings.len(), 25);
        let tsmc = &snap.holdings[0];
        assert_eq!(tsmc.id, SecurityId::detect("TW0002330008"));
        assert_eq!(tsmc.currency, Some("TWD".parse::<Currency>().unwrap()));
        assert!((tsmc.weight - 0.0957).abs() < 1e-12);
        assert!(snap.disclosed_weight() > 0.6 && snap.disclosed_weight() < 0.7);
        // The undisclosed third is spread over the remaining countries.
        let rest = snap.undisclosed_countries();
        assert!(!rest.is_empty());
        assert!((rest.iter().map(|(_, w)| w).sum::<f64>() - 1.0).abs() < 1e-9);

        let unknown = FundQuery::isin("SE0003299999".parse().unwrap());
        assert!(src.holdings(&unknown).await.unwrap().is_none());
    }

    #[tokio::test]
    #[ignore = "calls avanza.se"]
    async fn live_avanza() {
        let c = Arc::new(AvanzaClient::new(
            crate::http::client(crate::http::BROWSER_USER_AGENT).unwrap(),
        ));
        let q = FundQuery::isin("SE0000709123".parse().unwrap());
        let s = AvanzaHoldingsSource::new(c.clone())
            .holdings(&q)
            .await
            .unwrap()
            .unwrap();
        println!(
            "{} holdings, {:.1}% disclosed, {} countries, as of {}",
            s.holdings.len(),
            s.disclosed_weight() * 100.0,
            s.country_weights.len(),
            s.as_of
        );
        let navs = crate::nav::AvanzaNavSource::new(c)
            .navs(&q, chrono::Utc::now().date_naive() - chrono::TimeDelta::days(30))
            .await
            .unwrap();
        println!("{} NAVs, last {:?}", navs.len(), navs.last());
        assert!(navs.len() > 10);
    }
}
