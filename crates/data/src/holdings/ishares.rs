//! Holdings of US-listed iShares ETFs from the issuer's daily CSV
//! (`<product page>/latest-holdings.csv`).
//!
//! `source_keys = { ishares = "https://www.ishares.com/us/products/239726/ishares-core-s-p-500-etf" }`
//! (the product page, or the CSV URL itself).
//!
//! The CSV has tickers and exchange names but no ISINs, so each holding gets
//! a Yahoo symbol built from its ticker and exchange. Holdings on exchanges
//! not in the table keep no identifier but carry their country, so the
//! country proxies still cover them.
//!
//! The UCITS (European) iShares sites no longer serve a CSV; use Avanza or a
//! manual file for those.

use std::time::Duration;

use async_trait::async_trait;
use chrono::NaiveDate;
use fondkoll_core::{AssetClass, CountryCode, Holding, HoldingsSnapshot, SecurityId, SourceKind, Symbol};

use crate::error::{DataError, Result};
use crate::exchanges::by_mic;
use crate::http::{RateLimiter, Retry, send_with_retry};
use crate::traits::HoldingsSource;
use crate::types::FundQuery;

pub const SOURCE_ID: &str = "ishares";

#[derive(Debug)]
pub struct ISharesSource {
    http: reqwest::Client,
    limiter: RateLimiter,
}

impl ISharesSource {
    pub fn new(http: reqwest::Client) -> Self {
        ISharesSource {
            http,
            limiter: RateLimiter::new(Duration::from_millis(500)),
        }
    }
}

/// The CSV URL for a configured product page or CSV link.
pub fn csv_url(key: &str) -> String {
    let key = key.trim().trim_end_matches('/');
    if key.ends_with(".csv") || key.contains(".ajax?") {
        key.to_owned()
    } else {
        format!("{key}/latest-holdings.csv")
    }
}

/// Split one CSV line (quoted fields, `""` escapes).
fn split_csv(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            ('"', _) => quoted = !quoted,
            (',', false) => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

fn number(s: &str) -> Option<f64> {
    s.replace(',', "").trim().parse().ok().filter(|v: &f64| v.is_finite())
}

/// iShares exchange names → MIC.
const EXCHANGE_NAMES: &[(&str, &str)] = &[
    ("NASDAQ", "XNAS"),
    ("NYSE", "XNYS"),
    ("New York Stock Exchange Inc.", "XNYS"),
    ("Nyse Mkt Llc", "XASE"),
    ("NYSE Arca", "ARCX"),
    ("Cboe BZX", "BATS"),
    ("Cboe BZX formerly known as BATS", "BATS"),
    ("Toronto Stock Exchange", "XTSE"),
    ("Mexican Stock Exchange", "XMEX"),
    ("Bolsa Mexicana De Valores", "XMEX"),
    ("XBSP", "XBSP"),
    ("B3 S.A.", "XBSP"),
    ("Nasdaq Omx Nordic", "XSTO"),
    ("Nasdaq Omx Helsinki Ltd.", "XHEL"),
    ("Omx Nordic Exchange Copenhagen A/S", "XCSE"),
    ("Oslo Bors Asa", "XOSL"),
    ("London Stock Exchange", "XLON"),
    ("Xetra", "XETR"),
    ("Deutsche Boerse Xetra", "XETR"),
    ("Euronext Amsterdam", "XAMS"),
    ("Nyse Euronext - Euronext Paris", "XPAR"),
    ("Nyse Euronext - Euronext Brussels", "XBRU"),
    ("Nyse Euronext - Euronext Lisbon", "XLIS"),
    ("Irish Stock Exchange - All Market", "XDUB"),
    ("Borsa Italiana", "XMIL"),
    ("Bolsa De Madrid", "XMAD"),
    ("SIX Swiss Exchange", "XSWX"),
    ("Wiener Boerse Ag", "XWBO"),
    ("Warsaw Stock Exchange/Equities/Main Market", "XWAR"),
    ("Athens Exchange S.A. Cash Market", "XATH"),
    ("Tokyo Stock Exchange", "XTKS"),
    ("Hong Kong Exchanges And Clearing Ltd", "XHKG"),
    ("Taiwan Stock Exchange", "XTAI"),
    ("Gretai Securities Market", "ROCO"),
    ("Korea Exchange (Stock Market)", "XKRX"),
    ("Korea Exchange (Kosdaq)", "XKOS"),
    ("Shanghai Stock Exchange", "XSHG"),
    ("Shenzhen Stock Exchange", "XSHE"),
    ("National Stock Exchange Of India", "XNSE"),
    ("Singapore Exchange", "XSES"),
    ("Asx - All Markets", "XASX"),
    ("New Zealand Exchange Ltd", "XNZE"),
    ("Indonesia Stock Exchange", "XIDX"),
    ("Stock Exchange Of Thailand", "XBKK"),
    ("Bursa Malaysia", "XKLS"),
    ("Tel Aviv Stock Exchange", "XTAE"),
    ("Johannesburg Stock Exchange", "XJSE"),
    ("Saudi Stock Exchange", "XSAU"),
];

/// English country names used in the `Location` column → ISO code.
const COUNTRY_NAMES: &[(&str, &str)] = &[
    ("United States", "US"),
    ("Canada", "CA"),
    ("Mexico", "MX"),
    ("Brazil", "BR"),
    ("Chile", "CL"),
    ("Argentina", "AR"),
    ("Peru", "PE"),
    ("Colombia", "CO"),
    ("United Kingdom", "GB"),
    ("Ireland", "IE"),
    ("Sweden", "SE"),
    ("Denmark", "DK"),
    ("Norway", "NO"),
    ("Finland", "FI"),
    ("Iceland", "IS"),
    ("Germany", "DE"),
    ("France", "FR"),
    ("Netherlands", "NL"),
    ("Belgium", "BE"),
    ("Luxembourg", "LU"),
    ("Switzerland", "CH"),
    ("Austria", "AT"),
    ("Italy", "IT"),
    ("Spain", "ES"),
    ("Portugal", "PT"),
    ("Greece", "GR"),
    ("Poland", "PL"),
    ("Czech Republic", "CZ"),
    ("Hungary", "HU"),
    ("Turkey", "TR"),
    ("Israel", "IL"),
    ("Saudi Arabia", "SA"),
    ("United Arab Emirates", "AE"),
    ("Qatar", "QA"),
    ("Kuwait", "KW"),
    ("South Africa", "ZA"),
    ("Egypt", "EG"),
    ("Japan", "JP"),
    ("Hong Kong", "HK"),
    ("China", "CN"),
    ("Taiwan", "TW"),
    ("Korea (South)", "KR"),
    ("Korea", "KR"),
    ("India", "IN"),
    ("Singapore", "SG"),
    ("Australia", "AU"),
    ("New Zealand", "NZ"),
    ("Indonesia", "ID"),
    ("Thailand", "TH"),
    ("Malaysia", "MY"),
    ("Philippines", "PH"),
    ("Macau", "MO"),
    ("Bermuda", "BM"),
    ("Cayman Islands", "KY"),
    ("Jersey", "JE"),
    ("Guernsey", "GG"),
    ("Isle Of Man", "IM"),
    ("Puerto Rico", "PR"),
];

fn country(name: &str) -> Option<CountryCode> {
    COUNTRY_NAMES
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name.trim()))
        .and_then(|(_, c)| c.parse().ok())
}

/// The Yahoo symbol for an iShares ticker on a named exchange.
pub fn yahoo_symbol(ticker: &str, exchange: &str) -> Option<Symbol> {
    let ticker = ticker.trim().trim_end_matches('.');
    if ticker.is_empty() || ticker == "-" {
        return None;
    }
    let mic = EXCHANGE_NAMES
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(exchange.trim()))
        .map(|(_, m)| *m)?;
    let ex = by_mic(mic)?;
    let base = match mic {
        // Hong Kong codes are zero-padded to four digits on Yahoo.
        "XHKG" if ticker.bytes().all(|b| b.is_ascii_digit()) => format!("{ticker:0>4}"),
        _ => ticker.replace([' ', '.', '/'], "-"),
    };
    Some(Symbol::new(format!("{base}{}", ex.yahoo_suffix)))
}

fn field(row: &[String], c: Option<usize>) -> &str {
    c.and_then(|i| row.get(i)).map(String::as_str).unwrap_or("")
}

fn asset_class(s: &str) -> AssetClass {
    match s.trim() {
        "Equity" => AssetClass::Equity,
        "Fixed Income" => AssetClass::Bond,
        "Cash" | "Money Market" | "Cash Collateral and Margins" => AssetClass::Cash,
        "Futures" | "FX" | "Swaps" | "Options" => AssetClass::Derivative,
        _ => AssetClass::Other,
    }
}

fn parse(text: &str, fund: fondkoll_core::Isin) -> Result<HoldingsSnapshot> {
    let lines: Vec<&str> = text.lines().collect();
    let as_of = lines
        .iter()
        .find_map(|l| {
            let c = split_csv(l);
            (c.first().map(String::as_str) == Some("Fund Holdings as of"))
                .then(|| NaiveDate::parse_from_str(c.get(1)?.trim(), "%b %d, %Y").ok())
                .flatten()
        })
        .ok_or_else(|| DataError::parse("iShares holdings", "no 'Fund Holdings as of' date"))?;
    let header_at = lines
        .iter()
        .position(|l| l.starts_with("Ticker,"))
        .ok_or_else(|| DataError::parse("iShares holdings", "no header row"))?;
    let header = split_csv(lines[header_at]);
    let col = |name: &str| header.iter().position(|h| h.trim() == name);
    let weight_col = col("Weight (%)")
        .or_else(|| col("Market Weight"))
        .ok_or_else(|| DataError::parse("iShares holdings", "no weight column"))?;
    let (ticker, name, class, location, exchange) = (
        col("Ticker"),
        col("Name"),
        col("Asset Class"),
        col("Location"),
        col("Exchange"),
    );
    let currency = col("Market Currency").or(col("Currency"));

    let mut holdings = Vec::new();
    for line in &lines[header_at + 1..] {
        let row = split_csv(line);
        if row.len() < header.len() {
            continue; // blank lines and the disclaimer footer
        }
        let Some(pct) = number(&row[weight_col]) else { continue };
        if pct == 0.0 {
            continue;
        }
        let asset_class = asset_class(field(&row, class));
        let id = match asset_class {
            AssetClass::Equity | AssetClass::Fund | AssetClass::Other => {
                yahoo_symbol(field(&row, ticker), field(&row, exchange)).map(SecurityId::Symbol)
            }
            _ => None,
        };
        holdings.push(Holding {
            id,
            name: field(&row, name).to_owned(),
            weight: pct / 100.0,
            currency: field(&row, currency).parse().ok(),
            country: country(field(&row, location)),
            asset_class,
        });
    }
    if holdings.is_empty() {
        return Err(DataError::parse("iShares holdings", "no holdings rows"));
    }
    Ok(HoldingsSnapshot {
        fund,
        as_of,
        source: SourceKind::Issuer,
        source_id: SOURCE_ID.into(),
        holdings,
        country_weights: Vec::new(),
    })
}

#[async_trait]
impl HoldingsSource for ISharesSource {
    fn id(&self) -> &str {
        SOURCE_ID
    }

    fn kind(&self) -> SourceKind {
        SourceKind::Issuer
    }

    async fn holdings(&self, fund: &FundQuery) -> Result<Option<HoldingsSnapshot>> {
        let (Some(isin), Some(key)) = (fund.isin, fund.key_for(SOURCE_ID)) else {
            return Ok(None);
        };
        let url = csv_url(key);
        let text = send_with_retry(|| self.http.get(&url), Retry::default(), Some(&self.limiter))
            .await?
            .text()
            .await?;
        if text.trim_start().starts_with('<') {
            return Err(DataError::parse(
                "iShares holdings",
                format!("{url} returned a web page, not a CSV (UCITS sites no longer offer one)"),
            ));
        }
        parse(&text, isin).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const NEW_FORMAT: &str = "\u{feff}iShares Core S&P 500 ETF\nFund Holdings as of,\"Dec 10, 2026\"\nInception Date,\"May 15, 2000\"\n\nTicker,Name,Type,Sector,Asset Class,Market Value,Notional Value,Quantity,Price,Location,Exchange,Currency,FX Rate,Market Currency,Accrual Date,Notional Weight,Market Weight\n\
\"AAPL\",\"APPLE\",\"EQUITY\",\"Information Technology\",\"Equity\",\"65,275,467,265.11\",\"65,275,467,265.11\",\"191,182,577.00\",\"341.43\",\"United States\",\"NASDAQ\",\"USD\",\"1.00\",\"USD\",\"-\",\"8.17\",\"8.19\"\n\
\"BRK.B\",\"BERKSHIRE HATHAWAY INC CLASS B\",\"EQUITY\",\"Financials\",\"Equity\",\"1\",\"1\",\"1\",\"1\",\"United States\",\"NYSE\",\"USD\",\"1.00\",\"USD\",\"-\",\"1.60\",\"1.61\"\n\
\"XTSLA\",\"BLK CSH FND TREASURY SL AGENCY\",\"MONEY MARKET\",\"Cash and/or Derivatives\",\"Money Market\",\"1\",\"1\",\"1\",\"1\",\"United States\",\"-\",\"USD\",\"1.00\",\"USD\",\"-\",\"0.10\",\"0.10\"\n\
\"ESZ6\",\"S&P500 EMINI DEC 26\",\"FUTURES\",\"Cash and/or Derivatives\",\"Futures\",\"0\",\"1\",\"1\",\"1\",\"United States\",\"Index And Options Market\",\"USD\",\"1.00\",\"USD\",\"-\",\"0.20\",\"0.00\"\n\
\n\"The content contained herein is owned or licensed by BlackRock\"\n";

    const OLD_FORMAT: &str = "iShares Core MSCI EAFE ETF\nFund Holdings as of,\"Dec 10, 2026\"\n\nTicker,Name,Sector,Asset Class,Market Value,Weight (%),Notional Value,Quantity,Price,Location,Exchange,Currency,FX Rate,Market Currency,Accrual Date\n\
\"7203\",\"TOYOTA MOTOR CORP\",\"Consumer Discretionary\",\"Equity\",\"1\",\"1.20\",\"1\",\"1\",\"1\",\"Japan\",\"Tokyo Stock Exchange\",\"JPY\",\"150\",\"JPY\",\"-\"\n\
\"INVE B\",\"INVESTOR CLASS B\",\"Industrials\",\"Equity\",\"1\",\"0.50\",\"1\",\"1\",\"1\",\"Sweden\",\"Nasdaq Omx Nordic\",\"SEK\",\"10\",\"SEK\",\"-\"\n\
\"388\",\"HONG KONG EXCHANGES AND CLEARING\",\"Financials\",\"Equity\",\"1\",\"0.30\",\"1\",\"1\",\"1\",\"Hong Kong\",\"Hong Kong Exchanges And Clearing Ltd\",\"HKD\",\"7.8\",\"HKD\",\"-\"\n\
\"ZZZ\",\"SOMEWHERE ELSE\",\"Industrials\",\"Equity\",\"1\",\"0.05\",\"1\",\"1\",\"1\",\"Peru\",\"Lima Stock Exchange\",\"PEN\",\"3.7\",\"PEN\",\"-\"\n";

    fn isin() -> fondkoll_core::Isin {
        "US4642872000".parse().unwrap()
    }

    #[test]
    fn symbols() {
        assert_eq!(yahoo_symbol("BRK.B", "NYSE"), Some(Symbol::new("BRK-B")));
        assert_eq!(
            yahoo_symbol("NOVO B", "Omx Nordic Exchange Copenhagen A/S"),
            Some(Symbol::new("NOVO-B.CO"))
        );
        assert_eq!(
            yahoo_symbol("1", "Hong Kong Exchanges And Clearing Ltd"),
            Some(Symbol::new("0001.HK"))
        );
        assert_eq!(yahoo_symbol("BP.", "London Stock Exchange"), Some(Symbol::new("BP.L")));
        assert_eq!(yahoo_symbol("X", "Unknown Exchange"), None);
        assert_eq!(
            csv_url("https://x/us/products/1/a/"),
            "https://x/us/products/1/a/latest-holdings.csv"
        );
    }

    #[test]
    fn parses_both_formats() {
        let s = parse(NEW_FORMAT, isin()).unwrap();
        assert_eq!(s.as_of, NaiveDate::from_ymd_opt(2026, 12, 10).unwrap());
        assert_eq!(s.holdings.len(), 3, "zero-weight future dropped");
        assert_eq!(s.holdings[0].id, Some(SecurityId::Symbol(Symbol::new("AAPL"))));
        assert!((s.holdings[0].weight - 0.0819).abs() < 1e-12, "market weight column");
        assert_eq!(s.holdings[1].id, Some(SecurityId::Symbol(Symbol::new("BRK-B"))));
        assert_eq!(s.holdings[2].asset_class, AssetClass::Cash);
        assert_eq!(s.holdings[2].id, None);

        let s = parse(OLD_FORMAT, isin()).unwrap();
        let ids: Vec<Option<String>> = s
            .holdings
            .iter()
            .map(|h| match &h.id {
                Some(SecurityId::Symbol(s)) => Some(s.to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(
            ids,
            [
                Some("7203.T".into()),
                Some("INVE-B.ST".into()),
                Some("0388.HK".into()),
                None
            ]
        );
        assert_eq!(s.holdings[3].country, Some("PE".parse().unwrap()));
        assert!((s.holdings[0].weight - 0.012).abs() < 1e-12);
    }

    #[tokio::test]
    async fn fetches_with_configured_page() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/us/products/239726/ishares-core-s-p-500-etf/latest-holdings.csv"))
            .respond_with(ResponseTemplate::new(200).set_body_string(NEW_FORMAT))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/uk/page/latest-holdings.csv"))
            .respond_with(ResponseTemplate::new(200).set_body_string("<!doctype html><html></html>"))
            .mount(&server)
            .await;
        let src = ISharesSource::new(crate::http::client("test").unwrap());
        let mut q = FundQuery::isin(isin());
        assert!(src.holdings(&q).await.unwrap().is_none());
        q.source_keys.insert(
            "ishares".into(),
            format!("{}/us/products/239726/ishares-core-s-p-500-etf", server.uri()),
        );
        assert_eq!(src.holdings(&q).await.unwrap().unwrap().holdings.len(), 3);
        q.source_keys
            .insert("ishares".into(), format!("{}/uk/page", server.uri()));
        assert!(src.holdings(&q).await.is_err());
    }

    #[tokio::test]
    #[ignore = "calls ishares.com"]
    async fn live_ishares() {
        let src = ISharesSource::new(crate::http::client(crate::http::BROWSER_USER_AGENT).unwrap());
        for page in [
            "https://www.ishares.com/us/products/239726/ishares-core-s-p-500-etf",
            "https://www.ishares.com/us/products/244049/ishares-core-msci-eafe-etf",
        ] {
            let mut q = FundQuery::isin(isin());
            q.source_keys.insert("ishares".into(), page.into());
            let s = src.holdings(&q).await.unwrap().unwrap();
            let with_id: f64 = s.holdings.iter().filter(|h| h.id.is_some()).map(|h| h.weight).sum();
            println!(
                "{page}: {} holdings, {:.1}% weight, {:.1}% with a symbol, as of {}",
                s.holdings.len(),
                s.disclosed_weight() * 100.0,
                with_id * 100.0,
                s.as_of
            );
            assert!(with_id > 0.9);
        }
    }
}
