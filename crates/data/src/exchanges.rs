//! Static exchange reference data: MIC, Yahoo symbol suffix and exchange
//! codes, OpenFIGI composite exchange codes, country, currency and time zone.
//!
//! The market calendar ([`crate::calendar`]) uses the same table (plus `markets.toml` for
//! sessions and holidays).

use fondkoll_core::{CountryCode, Currency};

/// Reference data for one exchange.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exchange {
    /// ISO 10383 market identifier code.
    pub mic: &'static str,
    pub name: &'static str,
    /// Suffix Yahoo appends to tickers, including the dot (empty for US).
    pub yahoo_suffix: &'static str,
    /// Exchange codes Yahoo reports in search/quote results.
    pub yahoo_codes: &'static [&'static str],
    /// OpenFIGI `exchCode` values for composite listings on this exchange.
    pub figi_codes: &'static [&'static str],
    pub country: &'static str,
    pub currency: &'static str,
    /// IANA time zone.
    pub tz: &'static str,
}

impl Exchange {
    pub fn currency(&self) -> Currency {
        self.currency.parse().expect("valid currency in table")
    }

    pub fn country(&self) -> CountryCode {
        self.country.parse().expect("valid country in table")
    }
}

macro_rules! ex {
    ($mic:literal, $name:literal, $suffix:literal, [$($y:literal),*], [$($f:literal),*], $cc:literal, $ccy:literal, $tz:literal) => {
        Exchange {
            mic: $mic,
            name: $name,
            yahoo_suffix: $suffix,
            yahoo_codes: &[$($y),*],
            figi_codes: &[$($f),*],
            country: $cc,
            currency: $ccy,
            tz: $tz,
        }
    };
}

/// Exchanges with Yahoo coverage, roughly by importance for typical funds.
pub static EXCHANGES: &[Exchange] = &[
    // Americas
    ex!(
        "XNAS",
        "Nasdaq",
        "",
        ["NMS", "NGM", "NCM", "NAS"],
        ["US", "UW", "UQ", "UR"],
        "US",
        "USD",
        "America/New_York"
    ),
    ex!(
        "XNYS",
        "New York Stock Exchange",
        "",
        ["NYQ", "NYS"],
        ["UN"],
        "US",
        "USD",
        "America/New_York"
    ),
    ex!(
        "ARCX",
        "NYSE Arca",
        "",
        ["PCX"],
        ["UP"],
        "US",
        "USD",
        "America/New_York"
    ),
    ex!(
        "XASE",
        "NYSE American",
        "",
        ["ASE"],
        ["UA"],
        "US",
        "USD",
        "America/New_York"
    ),
    ex!("BATS", "Cboe BZX", "", ["BTS"], ["UF"], "US", "USD", "America/New_York"),
    ex!(
        "XTSE",
        "Toronto Stock Exchange",
        ".TO",
        ["TOR"],
        ["CN", "CT"],
        "CA",
        "CAD",
        "America/Toronto"
    ),
    ex!(
        "XBSP",
        "B3",
        ".SA",
        ["SAO"],
        ["BZ", "BS"],
        "BR",
        "BRL",
        "America/Sao_Paulo"
    ),
    ex!(
        "XMEX",
        "Bolsa Mexicana",
        ".MX",
        ["MEX"],
        ["MM"],
        "MX",
        "MXN",
        "America/Mexico_City"
    ),
    // Nordics
    ex!(
        "XSTO",
        "Nasdaq Stockholm",
        ".ST",
        ["STO"],
        ["SS"],
        "SE",
        "SEK",
        "Europe/Stockholm"
    ),
    ex!(
        "XHEL",
        "Nasdaq Helsinki",
        ".HE",
        ["HEL"],
        ["FH"],
        "FI",
        "EUR",
        "Europe/Helsinki"
    ),
    ex!(
        "XCSE",
        "Nasdaq Copenhagen",
        ".CO",
        ["CPH"],
        ["DC"],
        "DK",
        "DKK",
        "Europe/Copenhagen"
    ),
    ex!("XOSL", "Oslo Børs", ".OL", ["OSL"], ["NO"], "NO", "NOK", "Europe/Oslo"),
    ex!(
        "XICE",
        "Nasdaq Iceland",
        ".IC",
        ["ICE"],
        ["IR"],
        "IS",
        "ISK",
        "Atlantic/Reykjavik"
    ),
    // Rest of Europe
    ex!(
        "XLON",
        "London Stock Exchange",
        ".L",
        ["LSE", "IOB"],
        ["LN"],
        "GB",
        "GBP",
        "Europe/London"
    ),
    ex!(
        "XETR",
        "Xetra",
        ".DE",
        ["GER"],
        ["GR", "GY"],
        "DE",
        "EUR",
        "Europe/Berlin"
    ),
    ex!("XFRA", "Frankfurt", ".F", ["FRA"], ["GF"], "DE", "EUR", "Europe/Berlin"),
    ex!(
        "XAMS",
        "Euronext Amsterdam",
        ".AS",
        ["AMS"],
        ["NA"],
        "NL",
        "EUR",
        "Europe/Amsterdam"
    ),
    ex!(
        "XPAR",
        "Euronext Paris",
        ".PA",
        ["PAR"],
        ["FP"],
        "FR",
        "EUR",
        "Europe/Paris"
    ),
    ex!(
        "XBRU",
        "Euronext Brussels",
        ".BR",
        ["BRU"],
        ["BB"],
        "BE",
        "EUR",
        "Europe/Brussels"
    ),
    ex!(
        "XLIS",
        "Euronext Lisbon",
        ".LS",
        ["LIS"],
        ["PL"],
        "PT",
        "EUR",
        "Europe/Lisbon"
    ),
    ex!(
        "XDUB",
        "Euronext Dublin",
        ".IR",
        ["ISE"],
        ["ID"],
        "IE",
        "EUR",
        "Europe/Dublin"
    ),
    ex!(
        "XMIL",
        "Borsa Italiana",
        ".MI",
        ["MIL"],
        ["IM"],
        "IT",
        "EUR",
        "Europe/Rome"
    ),
    ex!(
        "XMAD",
        "Bolsa de Madrid",
        ".MC",
        ["MCE"],
        ["SM"],
        "ES",
        "EUR",
        "Europe/Madrid"
    ),
    ex!(
        "XSWX",
        "SIX Swiss Exchange",
        ".SW",
        ["EBS"],
        ["SW", "SE", "VX"],
        "CH",
        "CHF",
        "Europe/Zurich"
    ),
    ex!(
        "XWBO",
        "Wiener Börse",
        ".VI",
        ["VIE"],
        ["AV"],
        "AT",
        "EUR",
        "Europe/Vienna"
    ),
    ex!(
        "XWAR",
        "Warsaw Stock Exchange",
        ".WA",
        ["WSE"],
        ["PW"],
        "PL",
        "PLN",
        "Europe/Warsaw"
    ),
    ex!(
        "XATH",
        "Athens Stock Exchange",
        ".AT",
        ["ATH"],
        ["GA"],
        "GR",
        "EUR",
        "Europe/Athens"
    ),
    // Asia-Pacific
    ex!(
        "XTKS",
        "Tokyo Stock Exchange",
        ".T",
        ["JPX"],
        ["JP", "JT"],
        "JP",
        "JPY",
        "Asia/Tokyo"
    ),
    ex!(
        "XHKG",
        "Hong Kong Exchanges",
        ".HK",
        ["HKG"],
        ["HK"],
        "HK",
        "HKD",
        "Asia/Hong_Kong"
    ),
    ex!(
        "XTAI",
        "Taiwan Stock Exchange",
        ".TW",
        ["TAI"],
        ["TT"],
        "TW",
        "TWD",
        "Asia/Taipei"
    ),
    ex!(
        "ROCO",
        "Taipei Exchange",
        ".TWO",
        ["TWO"],
        ["TO"],
        "TW",
        "TWD",
        "Asia/Taipei"
    ),
    ex!(
        "XKRX",
        "Korea Exchange",
        ".KS",
        ["KSC"],
        ["KS"],
        "KR",
        "KRW",
        "Asia/Seoul"
    ),
    ex!("XKOS", "KOSDAQ", ".KQ", ["KOE"], ["KQ"], "KR", "KRW", "Asia/Seoul"),
    ex!(
        "XSHG",
        "Shanghai Stock Exchange",
        ".SS",
        ["SHH"],
        ["CG", "C1"],
        "CN",
        "CNY",
        "Asia/Shanghai"
    ),
    ex!(
        "XSHE",
        "Shenzhen Stock Exchange",
        ".SZ",
        ["SHZ"],
        ["CS", "C2"],
        "CN",
        "CNY",
        "Asia/Shanghai"
    ),
    ex!(
        "XNSE",
        "National Stock Exchange of India",
        ".NS",
        ["NSI"],
        ["IS", "IN"],
        "IN",
        "INR",
        "Asia/Kolkata"
    ),
    ex!("XBOM", "BSE India", ".BO", ["BSE"], ["IB"], "IN", "INR", "Asia/Kolkata"),
    ex!(
        "XSES",
        "Singapore Exchange",
        ".SI",
        ["SES"],
        ["SP"],
        "SG",
        "SGD",
        "Asia/Singapore"
    ),
    ex!(
        "XASX",
        "Australian Securities Exchange",
        ".AX",
        ["ASX"],
        ["AU", "AT"],
        "AU",
        "AUD",
        "Australia/Sydney"
    ),
    ex!("XNZE", "NZX", ".NZ", ["NZE"], ["NZ"], "NZ", "NZD", "Pacific/Auckland"),
    ex!(
        "XIDX",
        "Indonesia Stock Exchange",
        ".JK",
        ["JKT"],
        ["IJ"],
        "ID",
        "IDR",
        "Asia/Jakarta"
    ),
    ex!(
        "XBKK",
        "Stock Exchange of Thailand",
        ".BK",
        ["SET"],
        ["TB"],
        "TH",
        "THB",
        "Asia/Bangkok"
    ),
    ex!(
        "XKLS",
        "Bursa Malaysia",
        ".KL",
        ["KLS"],
        ["MK"],
        "MY",
        "MYR",
        "Asia/Kuala_Lumpur"
    ),
    // Middle East / Africa
    ex!(
        "XTAE",
        "Tel Aviv Stock Exchange",
        ".TA",
        ["TLV"],
        ["IT"],
        "IL",
        "ILS",
        "Asia/Jerusalem"
    ),
    ex!(
        "XJSE",
        "Johannesburg Stock Exchange",
        ".JO",
        ["JNB"],
        ["SJ"],
        "ZA",
        "ZAR",
        "Africa/Johannesburg"
    ),
    ex!(
        "XSAU",
        "Saudi Exchange",
        ".SR",
        ["SAU"],
        ["AB"],
        "SA",
        "SAR",
        "Asia/Riyadh"
    ),
];

pub fn by_mic(mic: &str) -> Option<&'static Exchange> {
    EXCHANGES.iter().find(|e| e.mic == mic)
}

pub fn by_yahoo_code(code: &str) -> Option<&'static Exchange> {
    EXCHANGES.iter().find(|e| e.yahoo_codes.contains(&code))
}

pub fn by_figi_code(code: &str) -> Option<&'static Exchange> {
    EXCHANGES.iter().find(|e| e.figi_codes.contains(&code))
}

/// Exchange of a Yahoo symbol, from its suffix (no suffix = US).
/// Futures (`=F`), FX (`=X`) and indices (`^`) return `None`.
pub fn by_yahoo_symbol(symbol: &str) -> Option<&'static Exchange> {
    if symbol.starts_with('^') || symbol.contains('=') {
        return None;
    }
    match symbol.rfind('.') {
        Some(i) => {
            let suffix = &symbol[i..];
            EXCHANGES
                .iter()
                .find(|e| !e.yahoo_suffix.is_empty() && e.yahoo_suffix == suffix)
        }
        None => by_mic("XNAS"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn table_is_consistent() {
        let mut mics = HashSet::new();
        for e in EXCHANGES {
            assert!(mics.insert(e.mic), "duplicate MIC {}", e.mic);
            e.currency();
            e.country();
            assert!(e.tz.parse::<chrono_tz::Tz>().is_ok(), "bad tz {}", e.tz);
        }
        // Non-empty suffixes are unique.
        let mut suffixes = HashSet::new();
        for e in EXCHANGES.iter().filter(|e| !e.yahoo_suffix.is_empty()) {
            assert!(suffixes.insert(e.yahoo_suffix), "duplicate suffix {}", e.yahoo_suffix);
        }
    }

    #[test]
    fn lookups() {
        assert_eq!(by_yahoo_code("STO").unwrap().mic, "XSTO");
        assert_eq!(by_yahoo_code("NMS").unwrap().mic, "XNAS");
        assert_eq!(by_figi_code("SS").unwrap().yahoo_suffix, ".ST");
        assert_eq!(by_yahoo_symbol("VOLV-B.ST").unwrap().mic, "XSTO");
        assert_eq!(by_yahoo_symbol("2330.TW").unwrap().mic, "XTAI");
        assert_eq!(by_yahoo_symbol("BRK-B").unwrap().country, "US");
        assert!(by_yahoo_symbol("ES=F").is_none());
        assert!(by_yahoo_symbol("^STOXX50E").is_none());
    }
}
