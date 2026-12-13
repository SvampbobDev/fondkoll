//! NAVs from Yahoo daily bars, for funds with a Yahoo symbol: US mutual
//! fund tickers (`VFIAX`) or Morningstar ids (`0P0000XXXX.ST`).
//!
//! The symbol comes from `nav = ["yahoo:SYMBOL"]` or
//! `source_keys = { yahoo = "SYMBOL" }`.

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{NaiveDate, NaiveTime, TimeZone, Utc};
use fondkoll_core::{NavPoint, Symbol};

use crate::error::{DataError, Result};
use crate::exchanges::by_yahoo_symbol;
use crate::traits::{NavSource, QuoteSource};
use crate::types::{FundQuery, Interval, TimeRange};

pub const SOURCE_ID: &str = "yahoo";

#[derive(Clone)]
pub struct YahooNavSource {
    quotes: Arc<dyn QuoteSource>,
}

impl std::fmt::Debug for YahooNavSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YahooNavSource").finish_non_exhaustive()
    }
}

impl YahooNavSource {
    pub fn new(quotes: Arc<dyn QuoteSource>) -> Self {
        YahooNavSource { quotes }
    }
}

#[async_trait]
impl NavSource for YahooNavSource {
    fn id(&self) -> &str {
        SOURCE_ID
    }

    async fn navs(&self, fund: &FundQuery, since: NaiveDate) -> Result<Vec<NavPoint>> {
        let Some(symbol) = fund.key_for(SOURCE_ID).map(Symbol::new) else {
            return Ok(Vec::new());
        };
        // Daily bars are stamped at the session start in the exchange's time
        // zone, so the date is read in that zone.
        let tz: chrono_tz::Tz = by_yahoo_symbol(symbol.as_str())
            .and_then(|e| e.tz.parse().ok())
            .unwrap_or(chrono_tz::America::New_York);
        let start = tz
            .from_local_datetime(&since.and_time(NaiveTime::MIN))
            .earliest()
            .map_or_else(Utc::now, |t| t.with_timezone(&Utc));
        let history = match self
            .quotes
            .history(&symbol, TimeRange { start, end: Utc::now() }, Interval::D1)
            .await
        {
            Ok(h) => h,
            Err(DataError::NotFound(_)) => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let currency = history
            .currency
            .or(fund.nav_currency)
            .ok_or_else(|| DataError::parse("Yahoo NAV", format!("{symbol} has no currency")))?;
        let mut navs: Vec<NavPoint> = history
            .bars
            .iter()
            .map(|b| NavPoint {
                date: b.ts.with_timezone(&tz).date_naive(),
                value: b.close,
                currency,
            })
            .filter(|n| n.date >= since)
            .collect();
        navs.dedup_by_key(|n| n.date);
        Ok(navs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Bar, PriceHistory, Quote};
    use chrono::DateTime;
    use fondkoll_core::Currency;

    struct OneSymbol;

    #[async_trait]
    impl QuoteSource for OneSymbol {
        fn id(&self) -> &str {
            "test"
        }

        async fn latest(&self, _: &[Symbol]) -> Result<Vec<Quote>> {
            Ok(Vec::new())
        }

        async fn history(&self, symbol: &Symbol, _: TimeRange, interval: Interval) -> Result<PriceHistory> {
            if symbol.as_str() != "0P0000ABCD.ST" {
                return Err(DataError::NotFound(symbol.to_string()));
            }
            // Stockholm midnight bars (23:00 UTC the day before).
            let bar = |s: &str, close| Bar {
                ts: s.parse::<DateTime<Utc>>().unwrap(),
                close,
            };
            Ok(PriceHistory {
                symbol: symbol.clone(),
                currency: Some(Currency::SEK),
                interval,
                bars: vec![bar("2026-12-09T23:00:00Z", 100.0), bar("2026-12-10T23:00:00Z", 101.0)],
            })
        }
    }

    #[tokio::test]
    async fn dates_follow_the_exchange_zone() {
        let src = YahooNavSource::new(Arc::new(OneSymbol));
        let mut q = FundQuery::isin("SE0003299999".parse().unwrap());
        assert!(
            src.navs(&q, NaiveDate::MIN).await.unwrap().is_empty(),
            "no symbol configured"
        );
        q.source_keys.insert("yahoo".into(), "0P0000ABCD.ST".into());
        let navs = src
            .navs(&q, NaiveDate::from_ymd_opt(2026, 12, 1).unwrap())
            .await
            .unwrap();
        let dates: Vec<String> = navs.iter().map(|n| n.date.to_string()).collect();
        assert_eq!(dates, ["2026-12-10", "2026-12-11"]);
        q.source_keys.insert("yahoo".into(), "NOPE".into());
        assert!(src.navs(&q, NaiveDate::MIN).await.unwrap().is_empty());
    }
}
