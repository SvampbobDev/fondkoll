//! Choosing the best listing among candidates, and turning OpenFIGI tickers
//! into Yahoo symbols.

use fondkoll_core::{CountryCode, Currency, SecurityId, Symbol};

use crate::exchanges::Exchange;
use crate::types::{Listing, ListingKind, ResolveRequest};

/// A candidate listing before ranking.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub symbol: String,
    pub exchange: Option<&'static Exchange>,
    /// Provider order (lower = the provider ranked it higher).
    pub provider_rank: usize,
    pub is_depositary_receipt: bool,
}

fn hint_country(req: &ResolveRequest) -> Option<CountryCode> {
    req.country.or_else(|| match &req.id {
        SecurityId::Isin(i) => i.country_prefix().parse().ok(),
        _ => None,
    })
}

fn score(c: &Candidate, currency: Option<Currency>, country: Option<CountryCode>) -> i32 {
    let mut s = 0;
    if let Some(ex) = c.exchange {
        if currency == Some(ex.currency()) {
            s += 4;
        }
        if country == Some(ex.country()) {
            s += 2;
        }
        s += 1; // known exchange
    }
    if c.is_depositary_receipt {
        s -= 3;
    }
    s
}

/// Rank candidates for a request: currency match first, then country match,
/// then the provider's own order. The best becomes `Primary`.
pub fn rank(req: &ResolveRequest, mut candidates: Vec<Candidate>) -> Vec<Listing> {
    let currency = req.currency;
    let country = hint_country(req);
    candidates.sort_by(|a, b| {
        score(b, currency, country)
            .cmp(&score(a, currency, country))
            .then(a.provider_rank.cmp(&b.provider_rank))
    });
    let mut seen: Vec<String> = Vec::new();
    candidates
        .into_iter()
        .filter(|c| {
            let new = !seen.contains(&c.symbol);
            seen.push(c.symbol.clone());
            new
        })
        .enumerate()
        .map(|(i, c)| Listing {
            symbol: Symbol::new(c.symbol),
            mic: c.exchange.map(|e| e.mic.to_owned()),
            currency: c.exchange.map(Exchange::currency),
            kind: if c.is_depositary_receipt {
                ListingKind::DepositaryReceipt
            } else if i == 0 {
                ListingKind::Primary
            } else {
                ListingKind::Secondary
            },
        })
        .collect()
}

/// Convert an OpenFIGI ticker on `exchange` to a Yahoo symbol.
///
/// * `/` separates share classes (`BRK/B` → `BRK-B`); a trailing `/` is dropped (`BP/` → `BP.L`).
/// * Stockholm and Copenhagen glue the class letter on (`VOLVB` → `VOLV-B`)
///   when the name says which class it is (`VOLVO AB-B SHS`).
/// * Hong Kong codes are zero-padded to four digits (`700` → `0700.HK`).
pub fn yahoo_symbol_from_figi(ticker: &str, exchange: &Exchange, name: Option<&str>) -> Option<String> {
    let t = ticker.trim().trim_end_matches('/');
    if t.is_empty() || t.contains(' ') {
        return None;
    }
    let mut base = t.replace('/', "-");
    match exchange.mic {
        "XHKG" if base.chars().all(|c| c.is_ascii_digit()) => base = format!("{base:0>4}"),
        "XSTO" | "XCSE" => {
            if let Some(class) = name.and_then(share_class_letter)
                && !base.contains('-')
                && base.len() > 1
                && base.ends_with(class)
            {
                base.insert(base.len() - 1, '-');
            }
        }
        _ => {}
    }
    Some(format!("{base}{}", exchange.yahoo_suffix))
}

/// The class letter in names like `VOLVO AB-B SHS` or `NOVO NORDISK A/S-B`.
fn share_class_letter(name: &str) -> Option<char> {
    let upper = name.to_ascii_uppercase();
    let idx = upper.rfind('-')?;
    let mut rest = upper[idx + 1..].chars();
    let letter = rest.next()?;
    let terminated = matches!(rest.next(), None | Some(' '));
    (letter.is_ascii_uppercase() && terminated).then_some(letter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exchanges::{by_figi_code, by_mic};

    fn ex(code: &str) -> &'static Exchange {
        by_figi_code(code).unwrap()
    }

    #[test]
    fn figi_to_yahoo() {
        assert_eq!(
            yahoo_symbol_from_figi("VOLVB", ex("SS"), Some("VOLVO AB-B SHS")).unwrap(),
            "VOLV-B.ST"
        );
        assert_eq!(
            yahoo_symbol_from_figi("NOVOB", ex("DC"), Some("NOVO NORDISK A/S-B")).unwrap(),
            "NOVO-B.CO"
        );
        assert_eq!(
            yahoo_symbol_from_figi("SAND", ex("SS"), Some("SANDVIK AB")).unwrap(),
            "SAND.ST"
        );
        assert_eq!(yahoo_symbol_from_figi("BRK/B", ex("US"), None).unwrap(), "BRK-B");
        assert_eq!(yahoo_symbol_from_figi("BP/", ex("LN"), None).unwrap(), "BP.L");
        assert_eq!(yahoo_symbol_from_figi("700", ex("HK"), None).unwrap(), "0700.HK");
        assert_eq!(yahoo_symbol_from_figi("4063", ex("JP"), None).unwrap(), "4063.T");
        assert_eq!(yahoo_symbol_from_figi("2330", ex("TT"), None).unwrap(), "2330.TW");
        assert!(yahoo_symbol_from_figi("BAD TICKER", ex("US"), None).is_none());
    }

    #[test]
    fn ranking_prefers_currency_then_country() {
        let req = ResolveRequest {
            currency: Some("USD".parse().unwrap()),
            ..ResolveRequest::new(SecurityId::Isin("IE00B4BNMY34".parse().unwrap()))
        };
        let c = |s: &str, mic: &str, r| Candidate {
            symbol: s.into(),
            exchange: by_mic(mic),
            provider_rank: r,
            is_depositary_receipt: false,
        };
        let out = rank(
            &req,
            vec![c("CSA.F", "XFRA", 0), c("ACN", "XNYS", 1), c("ACN", "XNYS", 2)],
        );
        assert_eq!(out.len(), 2); // duplicate dropped
        assert_eq!(out[0].symbol.as_str(), "ACN");
        assert_eq!(out[0].kind, ListingKind::Primary);
        assert_eq!(out[0].mic.as_deref(), Some("XNYS"));
        assert_eq!(out[1].kind, ListingKind::Secondary);

        // Without a currency hint the ISIN country decides.
        let req = ResolveRequest::new(SecurityId::Isin("SE0000115446".parse().unwrap()));
        let out = rank(&req, vec![c("VOL1.F", "XFRA", 0), c("VOLV-B.ST", "XSTO", 1)]);
        assert_eq!(out[0].symbol.as_str(), "VOLV-B.ST");
    }
}
