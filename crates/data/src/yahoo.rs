//! Prices, FX and futures from Yahoo Finance (unofficial endpoints).
//!
//! * Latest prices: `/v7/finance/spark`, up to [`SPARK_BATCH`] symbols per request.
//! * History: `/v8/finance/chart/{symbol}` with `period1`/`period2`.
//!
//! Yahoo only keeps fine bars for a while: 1-minute bars for the last 30
//! days (at most 8 days per request), 5- and 15-minute bars for 60 days and
//! hourly bars for 730 days. [`YahooSource::history`] steps down to a coarser
//! interval when the requested one is not available for the range.
//!
//! Prices quoted in minor units (`GBp`, `ZAc`, `ILA`) are converted to the
//! major currency.

use std::collections::BTreeMap;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use fondkoll_core::{Currency, Symbol};
use serde::Deserialize;

use crate::error::{DataError, Result};
use crate::http::{RateLimiter, Retry, send_with_retry};
use crate::traits::{FxSource, QuoteSource};
use crate::types::{Bar, FxQuote, Interval, PriceHistory, Quote, TimeRange};

pub const SOURCE_ID: &str = "yahoo";

/// Yahoo rejects spark requests with more than 20 symbols.
pub const SPARK_BATCH: usize = 20;

/// The Yahoo symbol for an FX pair: one `base` in `quote`.
pub fn fx_symbol(base: Currency, quote: Currency) -> Symbol {
    Symbol::new(format!("{base}{quote}=X"))
}

/// Map a Yahoo currency code to the major currency and the factor that
/// converts prices into it (`GBp` → GBP × 0.01).
pub fn normalise_currency(code: &str) -> Option<(Currency, f64)> {
    match code {
        "GBp" | "GBX" => Some((Currency::GBP, 0.01)),
        "ZAc" | "ZAC" => Some(("ZAR".parse().ok()?, 0.01)),
        "ILA" => Some(("ILS".parse().ok()?, 0.01)),
        "KWF" => Some(("KWD".parse().ok()?, 0.001)),
        other => other.parse().ok().map(|c| (c, 1.0)),
    }
}

/// How far back Yahoo serves each interval, with a day of margin.
fn max_age(interval: Interval) -> Option<TimeDelta> {
    match interval {
        Interval::M1 => Some(TimeDelta::days(29)),
        Interval::M5 | Interval::M15 => Some(TimeDelta::days(59)),
        Interval::H1 => Some(TimeDelta::days(729)),
        Interval::D1 => None,
    }
}

/// Calendar days covered by spark's named range `60d`, which counts
/// trading days: intraday bars that way reach back about 12 weeks, further
/// than a request with a start time (about 60 calendar days) is served.
pub const INTRADAY_RANGE_DAYS: u32 = 84;

/// The longest range Yahoo accepts in one request.
fn max_span(interval: Interval) -> Option<TimeDelta> {
    match interval {
        Interval::M1 => Some(TimeDelta::days(7)),
        _ => None,
    }
}

/// The finest interval at least as coarse as `requested` that Yahoo serves
/// for a range starting at `start`.
pub fn usable_interval(requested: Interval, start: DateTime<Utc>, now: DateTime<Utc>) -> Interval {
    Interval::LADDER
        .into_iter()
        .filter(|i| *i >= requested)
        .find(|i| max_age(*i).is_none_or(|age| now - start <= age))
        .unwrap_or(Interval::D1)
}

#[derive(Debug, Deserialize)]
struct SparkEnvelope {
    spark: SparkBody,
}

#[derive(Debug, Deserialize)]
struct SparkBody {
    result: Option<Vec<SparkItem>>,
}

#[derive(Debug, Deserialize)]
struct SparkItem {
    symbol: String,
    #[serde(default)]
    response: Vec<ChartResult>,
}

#[derive(Debug, Deserialize)]
struct ChartEnvelope {
    chart: ChartBody,
}

#[derive(Debug, Deserialize)]
struct ChartBody {
    result: Option<Vec<ChartResult>>,
}

#[derive(Debug, Deserialize)]
struct ChartResult {
    meta: Meta,
    #[serde(default)]
    timestamp: Vec<i64>,
    indicators: Option<Indicators>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    currency: Option<String>,
    regular_market_price: Option<f64>,
    regular_market_time: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct Indicators {
    #[serde(default)]
    quote: Vec<QuoteSeries>,
}

#[derive(Debug, Deserialize)]
struct QuoteSeries {
    #[serde(default)]
    close: Vec<Option<f64>>,
}

impl ChartResult {
    fn currency(&self) -> (Option<Currency>, f64) {
        match self.meta.currency.as_deref().and_then(normalise_currency) {
            Some((c, f)) => (Some(c), f),
            None => (None, 1.0),
        }
    }

    /// Bars with a finite, positive close, in major currency units.
    fn bars(&self) -> Vec<Bar> {
        let (_, factor) = self.currency();
        let closes = self
            .indicators
            .as_ref()
            .and_then(|i| i.quote.first())
            .map(|q| q.close.as_slice())
            .unwrap_or_default();
        self.timestamp
            .iter()
            .zip(closes)
            .filter_map(|(&ts, close)| {
                let close = (*close)?;
                let ts = DateTime::from_timestamp(ts, 0)?;
                (close.is_finite() && close > 0.0).then_some(Bar {
                    ts,
                    close: close * factor,
                })
            })
            .collect()
    }

    fn quote(&self, symbol: Symbol) -> Option<Quote> {
        let (currency, factor) = self.currency();
        let last_bar = self.bars().last().copied();
        let price = self
            .meta
            .regular_market_price
            .map(|p| p * factor)
            .or(last_bar.map(|b| b.close))?;
        let time = self
            .meta
            .regular_market_time
            .and_then(|t| DateTime::from_timestamp(t, 0))
            .or(last_bar.map(|b| b.ts))?;
        (price.is_finite() && price > 0.0).then_some(Quote {
            symbol,
            price,
            currency,
            time,
        })
    }
}

/// Yahoo Finance as a [`QuoteSource`] and [`FxSource`].
#[derive(Debug)]
pub struct YahooSource {
    http: reqwest::Client,
    base_url: String,
    limiter: RateLimiter,
}

impl YahooSource {
    pub fn new(http: reqwest::Client) -> Self {
        Self::with_base_url(http, "https://query1.finance.yahoo.com")
    }

    pub fn with_base_url(http: reqwest::Client, base_url: impl Into<String>) -> Self {
        YahooSource {
            http,
            base_url: base_url.into(),
            limiter: RateLimiter::new(Duration::from_millis(250)),
        }
    }

    /// Spark requests in batches of [`SPARK_BATCH`]; one result per known symbol.
    ///
    /// Yahoo refuses a whole batch (422) when one symbol has no data at the
    /// interval for the range, e.g. a recent listing asked for 60 days of
    /// 15-minute bars. Such a batch is split in halves and retried, so only
    /// the symbols refused on their own are left out.
    async fn spark(&self, symbols: &[Symbol], range: &str, interval: Interval) -> Result<Vec<(Symbol, ChartResult)>> {
        let url = format!("{}/v7/finance/spark", self.base_url);
        let mut out = Vec::with_capacity(symbols.len());
        let mut queue: Vec<&[Symbol]> = symbols.chunks(SPARK_BATCH).rev().collect();
        while let Some(chunk) = queue.pop() {
            let list = chunk.iter().map(Symbol::as_str).collect::<Vec<_>>().join(",");
            let sent = send_with_retry(
                || {
                    self.http.get(&url).query(&[
                        ("symbols", list.as_str()),
                        ("range", range),
                        ("interval", interval.as_str()),
                    ])
                },
                Retry::default(),
                Some(&self.limiter),
            )
            .await;
            let env: SparkEnvelope = match sent {
                Ok(resp) => resp.json().await?,
                // A batch where no symbol is known is a 404 rather than an
                // empty result.
                Err(DataError::Status { status: 404, .. }) => {
                    tracing::debug!(symbols = %list, "no known symbols in batch");
                    continue;
                }
                Err(DataError::Status { status: 422, .. }) if chunk.len() > 1 => {
                    let (a, b) = chunk.split_at(chunk.len() / 2);
                    queue.push(b);
                    queue.push(a);
                    continue;
                }
                Err(DataError::Status { status: 422, .. }) => {
                    tracing::debug!(symbol = %list, %range, ?interval, "no data at this interval for the range");
                    continue;
                }
                Err(e) => return Err(e),
            };
            for item in env.spark.result.unwrap_or_default() {
                if let Some(r) = item.response.into_iter().next() {
                    out.push((Symbol::new(item.symbol), r));
                }
            }
        }
        Ok(out)
    }

    async fn latest_quotes(&self, symbols: &[Symbol]) -> Result<Vec<Quote>> {
        Ok(self
            .spark(symbols, "1d", Interval::D1)
            .await?
            .into_iter()
            .filter_map(|(s, r)| r.quote(s))
            .collect())
    }

    /// One chart request. `Ok(None)` when Yahoo rejects the range for this
    /// interval (HTTP 422).
    async fn chart(
        &self,
        symbol: &Symbol,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        interval: Interval,
    ) -> Result<Option<(Option<Currency>, Vec<Bar>)>> {
        let url = format!("{}/v8/finance/chart/{}", self.base_url, symbol.as_str());
        let (p1, p2) = (start.timestamp().to_string(), end.timestamp().to_string());
        let resp = send_with_retry(
            || {
                self.http.get(&url).query(&[
                    ("period1", p1.as_str()),
                    ("period2", p2.as_str()),
                    ("interval", interval.as_str()),
                    ("includePrePost", "false"),
                ])
            },
            Retry::default(),
            Some(&self.limiter),
        )
        .await;
        let resp = match resp {
            Ok(r) => r,
            Err(DataError::Status { status: 404, .. }) => return Err(DataError::NotFound(symbol.to_string())),
            Err(DataError::Status { status: 422, .. }) => return Ok(None),
            Err(e) => return Err(e),
        };
        let env: ChartEnvelope = resp.json().await?;
        let Some(result) = env.chart.result.and_then(|mut r| r.pop()) else {
            return Err(DataError::NotFound(symbol.to_string()));
        };
        Ok(Some((result.currency().0, result.bars())))
    }

    async fn history_at(&self, symbol: &Symbol, range: TimeRange, interval: Interval) -> Result<Option<PriceHistory>> {
        let span = max_span(interval).unwrap_or(range.end - range.start);
        let mut bars = BTreeMap::new();
        let mut currency = None;
        let mut from = range.start;
        loop {
            let to = (from + span).min(range.end);
            let Some((ccy, chunk)) = self.chart(symbol, from, to, interval).await? else {
                return Ok(None);
            };
            currency = currency.or(ccy);
            bars.extend(chunk.into_iter().map(|b| (b.ts, b)));
            if to >= range.end {
                break;
            }
            from = to;
        }
        Ok(Some(PriceHistory {
            symbol: symbol.clone(),
            currency,
            interval,
            bars: bars
                .into_values()
                .filter(|b| b.ts >= range.start && b.ts <= range.end)
                .collect(),
        }))
    }
}

#[async_trait]
impl QuoteSource for YahooSource {
    fn id(&self) -> &str {
        SOURCE_ID
    }

    async fn latest(&self, symbols: &[Symbol]) -> Result<Vec<Quote>> {
        self.latest_quotes(symbols).await
    }

    /// One spark request per 20 symbols. 1-minute bars are not offered for
    /// batches; finer requests are served as 5-minute bars. Intraday bars
    /// for up to [`INTRADAY_RANGE_DAYS`] use the `60d` range, which may start
    /// a few days later than asked.
    async fn recent(&self, symbols: &[Symbol], days: u32, interval: Interval) -> Result<Vec<PriceHistory>> {
        let interval = interval.max(Interval::M5);
        let (range, interval) = match days {
            0..=1 => ("1d", interval),
            2..=5 => ("5d", interval),
            6..=31 => ("1mo", interval),
            32..=INTRADAY_RANGE_DAYS if interval < Interval::H1 => ("60d", interval),
            32..=93 => ("3mo", interval),
            94..=365 => ("1y", interval),
            366..=730 => ("2y", interval),
            _ => ("5y", interval),
        };
        let start = Utc::now() - TimeDelta::days(i64::from(days.max(1)));
        let interval = if range == "60d" {
            interval
        } else {
            usable_interval(interval, start, Utc::now())
        };
        Ok(self
            .spark(symbols, range, interval)
            .await?
            .into_iter()
            .map(|(symbol, r)| PriceHistory {
                symbol,
                currency: r.currency().0,
                interval,
                bars: r.bars(),
            })
            .collect())
    }

    async fn history(&self, symbol: &Symbol, range: TimeRange, interval: Interval) -> Result<PriceHistory> {
        let first = usable_interval(interval, range.start, Utc::now());
        for i in Interval::LADDER.into_iter().filter(|i| *i >= first) {
            if let Some(h) = self.history_at(symbol, range, i).await? {
                return Ok(h);
            }
            tracing::debug!(%symbol, interval = ?i, "interval not available for range, trying coarser");
        }
        Err(DataError::NotFound(format!("{symbol}: no history for range")))
    }
}

#[async_trait]
impl FxSource for YahooSource {
    fn id(&self) -> &str {
        SOURCE_ID
    }

    async fn latest(&self, pairs: &[(Currency, Currency)]) -> Result<Vec<FxQuote>> {
        let now = Utc::now();
        let mut out = Vec::with_capacity(pairs.len());
        let mut wanted = Vec::new();
        for &(base, quote) in pairs {
            if base == quote {
                out.push(FxQuote {
                    base,
                    quote,
                    rate: 1.0,
                    time: now,
                });
            } else {
                wanted.push((base, quote, fx_symbol(base, quote)));
            }
        }
        let symbols: Vec<Symbol> = wanted.iter().map(|(_, _, s)| s.clone()).collect();
        for q in self.latest_quotes(&symbols).await? {
            if let Some((base, quote, _)) = wanted.iter().find(|(_, _, s)| *s == q.symbol) {
                out.push(FxQuote {
                    base: *base,
                    quote: *quote,
                    rate: q.price,
                    time: q.time,
                });
            }
        }
        Ok(out)
    }

    async fn history(
        &self,
        base: Currency,
        quote: Currency,
        range: TimeRange,
        interval: Interval,
    ) -> Result<PriceHistory> {
        QuoteSource::history(self, &fx_symbol(base, quote), range, interval).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    fn source(server: &MockServer) -> YahooSource {
        YahooSource::with_base_url(crate::http::client("test").unwrap(), server.uri())
    }

    fn ts(s: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(s, 0).unwrap()
    }

    #[test]
    fn currencies_and_intervals() {
        assert_eq!(normalise_currency("GBp"), Some((Currency::GBP, 0.01)));
        assert_eq!(normalise_currency("SEK"), Some((Currency::SEK, 1.0)));
        assert_eq!(normalise_currency("ZAc").unwrap().0.as_str(), "ZAR");
        assert_eq!(normalise_currency("KWF"), Some(("KWD".parse().unwrap(), 0.001)));
        assert!(normalise_currency("??").is_none());
        assert_eq!(fx_symbol(Currency::EUR, Currency::SEK).as_str(), "EURSEK=X");

        let now = Utc::now();
        assert_eq!(
            usable_interval(Interval::M1, now - TimeDelta::days(3), now),
            Interval::M1
        );
        assert_eq!(
            usable_interval(Interval::M1, now - TimeDelta::days(40), now),
            Interval::M5
        );
        assert_eq!(
            usable_interval(Interval::M5, now - TimeDelta::days(90), now),
            Interval::H1
        );
        assert_eq!(
            usable_interval(Interval::M1, now - TimeDelta::days(1000), now),
            Interval::D1
        );
        assert_eq!(
            usable_interval(Interval::H1, now - TimeDelta::days(1), now),
            Interval::H1
        );
    }

    #[tokio::test]
    async fn latest_batches_and_converts_pence() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v7/finance/spark"))
            .respond_with(ResponseTemplate::new(200).set_body_string(fixture("yahoo_spark.json")))
            .expect(2) // 25 symbols → 20 + 5
            .mount(&server)
            .await;
        let y = source(&server);
        let mut symbols: Vec<Symbol> = ["VOD.L", "VOLV-B.ST", "ES=F", "NOPE.XX"].map(Symbol::new).to_vec();
        symbols.extend((0..21).map(|i| Symbol::new(format!("X{i}"))));
        let quotes = QuoteSource::latest(&y, &symbols).await.unwrap();
        // Same fixture for both batches: 4 known symbols each, NOPE.XX left out.
        assert_eq!(quotes.len(), 8);
        let vod = quotes.iter().find(|q| q.symbol.as_str() == "VOD.L").unwrap();
        assert_relative_eq!(vod.price, 1.155, epsilon = 1e-12);
        assert_eq!(vod.currency, Some(Currency::GBP));
        assert_eq!(vod.time, ts(1_797_007_487));
        let volvo = quotes.iter().find(|q| q.symbol.as_str() == "VOLV-B.ST").unwrap();
        assert_relative_eq!(volvo.price, 341.1);
    }

    #[tokio::test]
    async fn recent_uses_spark_bars() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v7/finance/spark"))
            .and(query_param("range", "5d"))
            .and(query_param("interval", "5m"))
            .respond_with(ResponseTemplate::new(200).set_body_string(fixture("yahoo_spark.json")))
            .expect(1)
            .mount(&server)
            .await;
        let y = source(&server);
        let symbols = ["VOD.L", "NOPE.XX"].map(Symbol::new);
        // 1-minute bars are not offered over spark; 5m is the finest used.
        let out = y.recent(&symbols, 3, Interval::M1).await.unwrap();
        let vod = out.iter().find(|h| h.symbol.as_str() == "VOD.L").unwrap();
        assert_eq!(vod.interval, Interval::M5);
        assert_eq!(vod.currency, Some(Currency::GBP));
        assert!(!vod.bars.is_empty());
        assert!(
            vod.bars.iter().all(|b| b.close > 0.5 && b.close < 2.0),
            "pence converted to pounds"
        );
        assert!(vod.bars.windows(2).all(|w| w[0].ts < w[1].ts));
    }

    #[tokio::test]
    async fn recent_intraday_beyond_two_months_uses_the_trading_day_range() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v7/finance/spark"))
            .and(query_param("range", "60d"))
            .and(query_param("interval", "15m"))
            .respond_with(ResponseTemplate::new(200).set_body_string(fixture("yahoo_spark.json")))
            .expect(1)
            .mount(&server)
            .await;
        let y = source(&server);
        let out = y.recent(&[Symbol::new("VOD.L")], 80, Interval::M15).await.unwrap();
        assert_eq!(out[0].interval, Interval::M15);
    }

    #[tokio::test]
    async fn recent_beyond_a_year_asks_for_two_years() {
        // The proxy regression asks for its whole NAV history, ~400 days.
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v7/finance/spark"))
            .and(query_param("range", "2y"))
            .and(query_param("interval", "1h"))
            .respond_with(ResponseTemplate::new(200).set_body_string(fixture("yahoo_spark.json")))
            .expect(1)
            .mount(&server)
            .await;
        let y = source(&server);
        let out = y.recent(&[Symbol::new("VOD.L")], 405, Interval::H1).await.unwrap();
        assert_eq!(out[0].interval, Interval::H1);
    }

    #[tokio::test]
    async fn refused_batch_is_split_until_the_refused_symbol_is_alone() {
        let server = MockServer::start().await;
        for (symbols, status) in [("VOD.L,NEW", 422), ("NEW", 422), ("VOD.L", 200)] {
            let mut resp = ResponseTemplate::new(status);
            if status == 200 {
                resp = resp.set_body_string(fixture("yahoo_spark.json"));
            }
            Mock::given(method("GET"))
                .and(path("/v7/finance/spark"))
                .and(query_param("symbols", symbols))
                .respond_with(resp)
                .expect(1)
                .mount(&server)
                .await;
        }
        let y = source(&server);
        let out = y
            .recent(&["VOD.L", "NEW"].map(Symbol::new), 80, Interval::M15)
            .await
            .unwrap();
        assert!(out.iter().any(|h| h.symbol.as_str() == "VOD.L"));
    }

    #[tokio::test]
    async fn fx_latest_includes_identity() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v7/finance/spark"))
            .and(query_param("symbols", "EURSEK=X"))
            .respond_with(ResponseTemplate::new(200).set_body_string(fixture("yahoo_spark.json")))
            .mount(&server)
            .await;
        let y = source(&server);
        let out = FxSource::latest(&y, &[(Currency::SEK, Currency::SEK), (Currency::EUR, Currency::SEK)])
            .await
            .unwrap();
        assert_eq!(out.len(), 2);
        assert_relative_eq!(out[0].rate, 1.0);
        assert_eq!((out[1].base, out[1].quote), (Currency::EUR, Currency::SEK));
        assert_relative_eq!(out[1].rate, 11.2675);
    }

    #[tokio::test]
    async fn history_parses_and_falls_back_on_422() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v8/finance/chart/VOD.L"))
            .and(query_param("interval", "15m"))
            .respond_with(ResponseTemplate::new(422).set_body_string(fixture("yahoo_chart_422.json")))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v8/finance/chart/VOD.L"))
            .and(query_param("interval", "1h"))
            .respond_with(ResponseTemplate::new(200).set_body_string(fixture("yahoo_chart_vod_15m.json")))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v8/finance/chart/NOPE.XX"))
            .respond_with(ResponseTemplate::new(404).set_body_string(fixture("yahoo_chart_404.json")))
            .mount(&server)
            .await;
        let y = source(&server);
        let range = TimeRange {
            start: ts(1_796_976_000),
            end: ts(1_797_006_600),
        };
        let h = QuoteSource::history(&y, &Symbol::new("VOD.L"), range, Interval::M15)
            .await
            .unwrap();
        assert_eq!(h.interval, Interval::H1);
        assert_eq!(h.currency, Some(Currency::GBP));
        assert_eq!(h.bars.len(), 35);
        assert_eq!(h.bars[0].ts, ts(1_796_976_000));
        assert_relative_eq!(h.bars[0].close, 1.1355000305175781, epsilon = 1e-12);
        assert!(h.bars.windows(2).all(|w| w[0].ts < w[1].ts));

        let err = QuoteSource::history(&y, &Symbol::new("NOPE.XX"), range, Interval::D1)
            .await
            .unwrap_err();
        assert!(matches!(err, DataError::NotFound(_)), "{err}");
    }

    #[tokio::test]
    async fn one_minute_history_is_chunked() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v8/finance/chart/VOD.L"))
            .and(query_param("interval", "1m"))
            .respond_with(ResponseTemplate::new(200).set_body_string(fixture("yahoo_chart_vod_15m.json")))
            .expect(3) // 20 days → 7 + 7 + 6
            .mount(&server)
            .await;
        let y = source(&server);
        let end = Utc::now();
        let range = TimeRange {
            start: end - TimeDelta::days(20),
            end,
        };
        // Fixture bars fall outside this range, so they are filtered out;
        // the point is the number of requests.
        let h = QuoteSource::history(&y, &Symbol::new("VOD.L"), range, Interval::M1)
            .await
            .unwrap();
        assert_eq!(h.interval, Interval::M1);
    }

    /// Run with `cargo test -p fondkoll-data -- --ignored`.
    #[tokio::test]
    #[ignore = "calls Yahoo"]
    async fn live_yahoo() {
        let y = YahooSource::new(crate::http::client(crate::http::BROWSER_USER_AGENT).unwrap());
        let syms = ["VOD.L", "VOLV-B.ST", "AAPL", "ES=F"].map(Symbol::new);
        let q = QuoteSource::latest(&y, &syms).await.unwrap();
        assert_eq!(q.len(), 4, "{q:?}");
        let vod = q.iter().find(|q| q.symbol.as_str() == "VOD.L").unwrap();
        assert!(vod.price < 20.0, "VOD.L should be in GBP, got {}", vod.price);
        let fx = FxSource::latest(&y, &[(Currency::USD, Currency::SEK)]).await.unwrap();
        assert!(fx[0].rate > 5.0 && fx[0].rate < 20.0);
        let end = Utc::now();
        let h = QuoteSource::history(
            &y,
            &Symbol::new("AAPL"),
            TimeRange {
                start: end - TimeDelta::days(10),
                end,
            },
            Interval::M1,
        )
        .await
        .unwrap();
        assert_eq!(h.interval, Interval::M1);
        assert!(h.bars.len() > 1000);
    }
}
