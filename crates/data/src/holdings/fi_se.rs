//! Finansinspektionen (Sweden): quarterly holdings of Swedish UCITS funds.
//!
//! FI publishes one zip per quarter, about two months after quarter end, at
//! `fi.se/sv/vara-register/fondinnehav/fondinnehav-per-kvartal/`. Each zip has
//! one XML file per fund (namespace
//! `http://schemas.fi.se/publika/vardepappersfonder/20200331`) with every
//! holding's ISIN, currency, quantity, price, FX rate and market value.
//!
//! Notes on the data:
//! * One ISIN per fund. Share classes are listed by name only, so a share
//!   class ISIN may need a `fi_se` source key in config, or is matched by
//!   share-class name.
//! * Values are in the fund's reporting currency (almost always SEK).
//! * Derivatives are reported at market value, not notional exposure.

use std::fs::File;
use std::io::BufReader;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::NaiveDate;
use fondkoll_core::{AssetClass, CountryCode, Currency, Holding, HoldingsSnapshot, Isin, SecurityId, SourceKind};
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::error::{DataError, Result};
use crate::http::{Retry, send_with_retry};
use crate::traits::HoldingsSource;
use crate::types::FundQuery;
use crate::xml::{XmlEvent, walk};

pub const SOURCE_ID: &str = "fi_se";
const LISTING_PATH: &str = "/sv/vara-register/fondinnehav/fondinnehav-per-kvartal/";
const DOWNLOAD_PATH: &str = "/FondInnehavLista/download";

// ---------------------------------------------------------------------------
// Listing page
// ---------------------------------------------------------------------------

/// One published quarterly file.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct FiFile {
    pub year: i32,
    pub quarter: u8,
    /// Publication stamp from the file name, e.g. `2026-12-03 13.39`.
    /// Sorts chronologically, so a republished quarter wins.
    pub published: String,
    /// Full file name, e.g. `Fondinnehav_2026Q3_2026-12-03 13.39.zip`.
    pub file_name: String,
}

/// Extract the quarterly files linked from FI's listing page.
pub fn parse_listing(html: &str) -> Vec<FiFile> {
    let mut out: Vec<FiFile> = Vec::new();
    for part in html.split("filnamn=").skip(1) {
        let end = part.find(['"', '\'', '&', '<']).unwrap_or(part.len());
        let name = part[..end].replace("%20", " ").replace('+', " ");
        if let Some(f) = parse_file_name(&name)
            && !out.contains(&f)
        {
            out.push(f);
        }
    }
    out.sort();
    out
}

fn parse_file_name(name: &str) -> Option<FiFile> {
    // Fondinnehav_2026Q3_2026-12-03 13.39.zip
    let stem = name.strip_prefix("Fondinnehav_")?.strip_suffix(".zip")?;
    let (period, published) = stem.split_once('_')?;
    let (year, quarter) = period.split_once('Q')?;
    let quarter: u8 = quarter.parse().ok()?;
    if !(1..=4).contains(&quarter) {
        return None;
    }
    Some(FiFile {
        year: year.parse().ok()?,
        quarter,
        published: published.to_owned(),
        file_name: name.to_owned(),
    })
}

// ---------------------------------------------------------------------------
// Per-fund XML
// ---------------------------------------------------------------------------

/// One instrument row as reported.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FiInstrument {
    /// `Tillgångsslag_enligt_LVF_5_kap`, e.g. `ÖverlåtbartVärdepapper`.
    pub asset_class: String,
    pub name: String,
    pub isin: Option<String>,
    pub country: Option<String>,
    pub currency: Option<String>,
    pub quantity: Option<f64>,
    pub nominal: Option<f64>,
    pub price: Option<f64>,
    /// Instrument currency → reporting currency.
    pub fx_rate: Option<f64>,
    /// In the reporting currency.
    pub market_value: Option<f64>,
    /// Share of fund assets in percent (rounded to two decimals by FI).
    pub weight_pct: Option<f64>,
    pub sector: Option<String>,
}

/// A fund's quarterly report.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FiFundReport {
    pub quarter_end: Option<NaiveDate>,
    pub company: String,
    pub isin: Option<String>,
    pub name: String,
    pub share_classes: Vec<String>,
    /// Set for funds that are no longer active (they have no holdings).
    pub status: Option<String>,
    pub net_assets: Option<f64>,
    pub cash: Option<f64>,
    pub other_assets_liabilities: Option<f64>,
    pub benchmarks: Vec<String>,
    pub instruments: Vec<FiInstrument>,
}

fn num(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    t.replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite())
}

fn opt(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_owned())
}

/// Parse one fund's XML. With `header_only`, stops at the start of the
/// instrument list (used to build the index cheaply).
pub fn parse_fund_xml<R: std::io::BufRead>(input: R, header_only: bool) -> Result<FiFundReport> {
    let mut r = FiFundReport::default();
    let mut cur: Option<FiInstrument> = None;
    walk(input, |ev| {
        match ev {
            XmlEvent::Open(p) => match p.last().map(String::as_str) {
                Some("FinansiellaInstrument") if header_only => return ControlFlow::Break(()),
                Some("FinansielltInstrument") => cur = Some(FiInstrument::default()),
                _ => {}
            },
            XmlEvent::Attr(..) => {}
            XmlEvent::Close(p) => {
                if p.last().map(String::as_str) == Some("FinansielltInstrument")
                    && let Some(i) = cur.take()
                {
                    r.instruments.push(i);
                }
            }
            XmlEvent::Leaf(p, text) => {
                let field = p.last().map(String::as_str).unwrap_or("");
                if let Some(i) = cur.as_mut() {
                    match field {
                        "Tillgångsslag_enligt_LVF_5_kap" => i.asset_class = text.to_owned(),
                        "Instrumentnamn" => i.name = text.to_owned(),
                        "ISIN-kod_instrument" => i.isin = opt(text),
                        "Landkod_Emittent" => i.country = opt(text),
                        "Valuta" => i.currency = opt(text),
                        "Antal" => i.quantity = num(text),
                        "Nominellt_belopp" => i.nominal = num(text),
                        "Kurs_som_använts_vid_värdering_av_instrumentet" => i.price = num(text),
                        "Valutakurs_instrument" => i.fx_rate = num(text),
                        "Marknadsvärde_instrument" => i.market_value = num(text),
                        "Andel_av_fondförmögenhet_instrument" => i.weight_pct = num(text),
                        "Bransch_namn_instrument" => i.sector = opt(text),
                        _ => {}
                    }
                } else {
                    match field {
                        "Kvartalsslut" => r.quarter_end = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok(),
                        "Fondbolag_namn" => r.company = text.to_owned(),
                        "Fond_ISIN-kod" => r.isin = opt(text),
                        "Fond_namn" => r.name = text.to_owned(),
                        "Fond_status" => r.status = opt(text),
                        "Andelsklass_namn" => r.share_classes.extend(opt(text)),
                        "Fondförmögenhet" => r.net_assets = num(text),
                        "Likvida_medel" => r.cash = num(text),
                        "Övriga_tillgångar_och_skulder" => r.other_assets_liabilities = num(text),
                        "Jämförelseindex" => r.benchmarks.extend(opt(text)),
                        _ => {}
                    }
                }
            }
        }
        ControlFlow::Continue(())
    })?;
    Ok(r)
}

impl FiFundReport {
    /// The reporting currency: the currency whose instruments have an FX
    /// rate of exactly 1. Defaults to SEK.
    pub fn reporting_currency(&self) -> Currency {
        let mut counts: Vec<(Currency, usize)> = Vec::new();
        for i in &self.instruments {
            if i.fx_rate == Some(1.0)
                && let Some(c) = i.currency.as_deref().and_then(|c| c.parse::<Currency>().ok())
            {
                match counts.iter_mut().find(|(k, _)| *k == c) {
                    Some((_, n)) => *n += 1,
                    None => counts.push((c, 1)),
                }
            }
        }
        counts
            .into_iter()
            .max_by_key(|(_, n)| *n)
            .map_or(Currency::SEK, |(c, _)| c)
    }

    /// Convert to a holdings snapshot for `fund`.
    ///
    /// Weights are market value / net assets (more precise than FI's rounded
    /// percentages, which are used only when values are missing). Cash and
    /// other assets/liabilities become cash holdings in the reporting currency.
    pub fn to_snapshot(&self, fund: Isin) -> Result<HoldingsSnapshot> {
        let as_of = self
            .quarter_end
            .ok_or_else(|| DataError::parse("FI fund report", "missing Kvartalsslut"))?;
        let nav = self.net_assets.filter(|v| *v > 0.0);
        let weight = |mv: Option<f64>, pct: Option<f64>| match (mv, nav) {
            (Some(mv), Some(nav)) => Some(mv / nav),
            _ => pct.map(|p| p / 100.0),
        };
        let ccy = self.reporting_currency();

        let mut holdings = Vec::with_capacity(self.instruments.len() + 2);
        for i in &self.instruments {
            let Some(w) = weight(i.market_value, i.weight_pct) else {
                tracing::debug!(instrument = %i.name, "FI instrument without value or weight, skipped");
                continue;
            };
            let asset_class = match i.asset_class.as_str() {
                "Fondandel" => AssetClass::Fund,
                "Penningmarknadsinstrument" => AssetClass::Bond,
                s if s.starts_with("Derivat") => AssetClass::Derivative,
                "ÖverlåtbartVärdepapper" if i.nominal.is_some() => AssetClass::Bond,
                "ÖverlåtbartVärdepapper" => AssetClass::Equity,
                _ => AssetClass::Other,
            };
            let id = i.isin.as_deref().and_then(|s| match s.parse::<Isin>() {
                Ok(isin) => Some(SecurityId::Isin(isin)),
                Err(e) => {
                    tracing::debug!(instrument = %i.name, error = %e, "invalid ISIN in FI data");
                    None
                }
            });
            holdings.push(Holding {
                id,
                name: i.name.clone(),
                weight: w,
                currency: i.currency.as_deref().and_then(|c| c.parse().ok()),
                country: i.country.as_deref().and_then(|c| c.parse::<CountryCode>().ok()),
                asset_class,
            });
        }
        for (name, value) in [
            ("Cash", self.cash),
            ("Other assets and liabilities", self.other_assets_liabilities),
        ] {
            if let Some(w) = weight(value, None).filter(|w| *w != 0.0) {
                holdings.push(Holding {
                    id: None,
                    name: name.to_owned(),
                    weight: w,
                    currency: Some(ccy),
                    country: None,
                    asset_class: AssetClass::Cash,
                });
            }
        }

        Ok(HoldingsSnapshot {
            fund,
            as_of,
            source: SourceKind::Regulatory,
            source_id: SOURCE_ID.to_owned(),
            holdings,
            country_weights: Vec::new(),
            refresh: Default::default(),
        })
    }
}

// ---------------------------------------------------------------------------
// Index over one quarterly zip
// ---------------------------------------------------------------------------

/// Header data for one fund in a quarterly zip.
#[derive(Debug, Clone, PartialEq)]
pub struct FiFundEntry {
    pub entry_index: usize,
    pub isin: Option<Isin>,
    pub name: String,
    pub company: String,
    pub share_classes: Vec<String>,
    pub active: bool,
}

/// All funds in one quarterly zip.
#[derive(Debug, Clone)]
pub struct FiIndex {
    pub zip_path: PathBuf,
    pub quarter_end: Option<NaiveDate>,
    pub funds: Vec<FiFundEntry>,
}

fn normalise(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

impl FiIndex {
    /// Build by reading only the header of each fund's XML.
    pub fn build(zip_path: &Path) -> Result<FiIndex> {
        let mut archive = zip::ZipArchive::new(BufReader::new(File::open(zip_path)?))?;
        let mut funds = Vec::with_capacity(archive.len());
        let mut quarter_end = None;
        for idx in 0..archive.len() {
            let entry = archive.by_index(idx)?;
            if entry.is_dir() {
                continue;
            }
            let report = parse_fund_xml(BufReader::new(entry), true)?;
            quarter_end = quarter_end.or(report.quarter_end);
            funds.push(FiFundEntry {
                entry_index: idx,
                isin: report.isin.as_deref().and_then(|s| s.parse().ok()),
                active: report.status.is_none(),
                name: report.name,
                company: report.company,
                share_classes: report.share_classes,
            });
        }
        Ok(FiIndex {
            zip_path: zip_path.to_owned(),
            quarter_end,
            funds,
        })
    }

    /// Find a fund: by the configured `fi_se` key (an ISIN or exact fund
    /// name), then by ISIN, then by fund or share-class name.
    pub fn find(&self, q: &FundQuery) -> Option<&FiFundEntry> {
        let active = || self.funds.iter().filter(|f| f.active);
        let by_isin = |isin: &Isin| active().find(|f| f.isin.as_ref() == Some(isin));
        let by_name = |name: &str| {
            let n = normalise(name);
            active().find(|f| normalise(&f.name) == n || f.share_classes.iter().any(|c| normalise(c) == n))
        };
        if let Some(key) = q.key_for(SOURCE_ID) {
            return match key.parse::<Isin>() {
                Ok(isin) => by_isin(&isin),
                Err(_) => by_name(key),
            };
        }
        q.isin
            .as_ref()
            .and_then(by_isin)
            .or_else(|| q.name.as_deref().and_then(by_name))
    }

    /// Read and parse one fund's full report.
    pub fn read_report(&self, entry: &FiFundEntry) -> Result<FiFundReport> {
        let mut archive = zip::ZipArchive::new(BufReader::new(File::open(&self.zip_path)?))?;
        let file = archive.by_index(entry.entry_index)?;
        parse_fund_xml(BufReader::new(file), false)
    }
}

// ---------------------------------------------------------------------------
// The source
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct FiSwedenConfig {
    pub base_url: String,
    /// Directory for downloaded zips (a `fi_se` subfolder is created).
    pub cache_dir: PathBuf,
    /// How long the listing page is trusted before it is fetched again.
    pub listing_ttl: Duration,
}

impl FiSwedenConfig {
    pub fn new(cache_dir: impl Into<PathBuf>) -> Self {
        FiSwedenConfig {
            base_url: "https://www.fi.se".to_owned(),
            cache_dir: cache_dir.into(),
            listing_ttl: Duration::from_secs(12 * 3600),
        }
    }
}

#[derive(Debug, Default)]
struct State {
    listing_fetched: Option<Instant>,
    latest: Option<FiFile>,
    index: Option<Arc<FiIndex>>,
    /// The file whose download or indexing last failed, and when.
    failed: Option<(String, Instant)>,
}

/// Wait before trying again to download a quarter that failed.
const DOWNLOAD_RETRY: Duration = Duration::from_secs(3600);

/// Holdings from FI's quarterly files. Downloads each quarter's zip once
/// and keeps an in-memory index of the latest one.
#[derive(Debug)]
pub struct FiSwedenSource {
    http: reqwest::Client,
    cfg: FiSwedenConfig,
    state: Mutex<State>,
}

impl FiSwedenSource {
    pub fn new(http: reqwest::Client, cfg: FiSwedenConfig) -> Self {
        FiSwedenSource {
            http,
            cfg,
            state: Mutex::new(State::default()),
        }
    }

    fn dir(&self) -> PathBuf {
        self.cfg.cache_dir.join(SOURCE_ID)
    }

    async fn fetch_listing(&self) -> Result<Vec<FiFile>> {
        let url = format!("{}{}", self.cfg.base_url, LISTING_PATH);
        let html = send_with_retry(|| self.http.get(&url), Retry::default(), None)
            .await?
            .text()
            .await?;
        let files = parse_listing(&html);
        if files.is_empty() {
            return Err(DataError::parse("FI listing page", "no quarterly files found"));
        }
        Ok(files)
    }

    /// Download `file` into the cache unless it is already there.
    async fn ensure_downloaded(&self, file: &FiFile) -> Result<PathBuf> {
        let dir = self.dir();
        let path = dir.join(&file.file_name);
        if tokio::fs::try_exists(&path).await? {
            return Ok(path);
        }
        tokio::fs::create_dir_all(&dir).await?;
        let url = format!(
            "{}{}?filnamn={}",
            self.cfg.base_url,
            DOWNLOAD_PATH,
            file.file_name.replace(' ', "%20")
        );
        tracing::info!(file = %file.file_name, "downloading FI holdings");
        let bytes = send_with_retry(|| self.http.get(&url), Retry::default(), None)
            .await?
            .bytes()
            .await?;
        if !bytes.starts_with(b"PK") {
            return Err(DataError::parse("FI download", "response is not a zip file"));
        }
        let tmp = path.with_extension("part");
        tokio::fs::write(&tmp, &bytes).await?;
        tokio::fs::rename(&tmp, &path).await?;
        self.remove_old_zips(&file.file_name).await;
        Ok(path)
    }

    /// Keep only the current zip; older quarters are not used.
    async fn remove_old_zips(&self, keep: &str) {
        let Ok(mut rd) = tokio::fs::read_dir(self.dir()).await else {
            return;
        };
        while let Ok(Some(e)) = rd.next_entry().await {
            let name = e.file_name().to_string_lossy().into_owned();
            if name != keep && name.starts_with("Fondinnehav_") && name.ends_with(".zip") {
                let _ = tokio::fs::remove_file(e.path()).await;
            }
        }
    }

    /// The index of the latest quarterly file, refreshing the listing when
    /// its TTL has expired.
    pub async fn index(&self) -> Result<Arc<FiIndex>> {
        let mut st = self.state.lock().await;
        let stale = st.listing_fetched.is_none_or(|t| t.elapsed() > self.cfg.listing_ttl);
        if stale {
            match self.fetch_listing().await {
                Ok(files) => {
                    st.latest = files.last().cloned();
                    st.listing_fetched = Some(Instant::now());
                }
                // Keep serving the previous quarter if FI is unreachable.
                Err(e) if st.index.is_some() => tracing::warn!(error = %e, "FI listing refresh failed"),
                Err(e) => return Err(e),
            }
        }
        let latest = st
            .latest
            .clone()
            .ok_or_else(|| DataError::parse("FI listing page", "no quarterly files found"))?;
        if let Some(idx) = &st.index
            && idx.zip_path.file_name().is_some_and(|n| n == latest.file_name.as_str())
        {
            return Ok(idx.clone());
        }
        // After a failed download of a new quarter, keep serving the previous
        // one and try again later rather than on every call.
        if let Some(idx) = &st.index
            && st
                .failed
                .as_ref()
                .is_some_and(|(name, at)| *name == latest.file_name && at.elapsed() < DOWNLOAD_RETRY)
        {
            return Ok(idx.clone());
        }
        match self.build_index(&latest).await {
            Ok(idx) => {
                tracing::info!(funds = idx.funds.len(), quarter = ?idx.quarter_end, "FI index built");
                st.index = Some(idx.clone());
                st.failed = None;
                Ok(idx)
            }
            Err(e) => {
                st.failed = Some((latest.file_name.clone(), Instant::now()));
                match &st.index {
                    Some(idx) => {
                        tracing::warn!(file = %latest.file_name, error = %e, "new FI quarter unavailable; using the previous one");
                        Ok(idx.clone())
                    }
                    None => Err(e),
                }
            }
        }
    }

    async fn build_index(&self, file: &FiFile) -> Result<Arc<FiIndex>> {
        let path = self.ensure_downloaded(file).await?;
        Ok(Arc::new(
            tokio::task::spawn_blocking(move || FiIndex::build(&path)).await??,
        ))
    }
}

#[async_trait]
impl HoldingsSource for FiSwedenSource {
    fn id(&self) -> &str {
        SOURCE_ID
    }

    fn kind(&self) -> SourceKind {
        SourceKind::Regulatory
    }

    async fn holdings(&self, fund: &FundQuery) -> Result<Option<HoldingsSnapshot>> {
        let index = self.index().await?;
        let Some(entry) = index.find(fund).cloned() else {
            return Ok(None);
        };
        let fund_isin = fund
            .isin
            .or(entry.isin)
            .ok_or_else(|| DataError::Config(format!("fund '{}' has no ISIN", entry.name)))?;
        let idx = index.clone();
        let report = tokio::task::spawn_blocking(move || idx.read_report(&entry)).await??;
        report.to_snapshot(fund_isin).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;
    use std::io::Write;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const FUND_XML: &str = include_str!("../../tests/fixtures/fi_fund.xml");
    const INACTIVE_XML: &str = include_str!("../../tests/fixtures/fi_inactive.xml");
    const LISTING_HTML: &str = include_str!("../../tests/fixtures/fi_listing.html");
    const LATEST: &str = "Fondinnehav_2026Q3_2026-12-03 13.39.zip";

    fn isin(s: &str) -> Isin {
        s.parse().unwrap()
    }

    fn zip_bytes() -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            z.start_file("Old Fonder AB_99999\\Closed Fund_70556_VPFO_2026Q3.xml", opts)
                .unwrap();
            z.write_all(INACTIVE_XML.as_bytes()).unwrap();
            z.start_file("Testfonder AB_35153\\Testfond Norden_60734_VPFO_2026Q3.xml", opts)
                .unwrap();
            z.write_all(FUND_XML.as_bytes()).unwrap();
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn listing_is_parsed_deduplicated_and_sorted() {
        let files = parse_listing(LISTING_HTML);
        let names: Vec<_> = files.iter().map(|f| f.file_name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "Fondinnehav_2026Q1_2026-10-14 08.12.zip",
                "Fondinnehav_2026Q2_2026-08-20 09.00.zip",
                "Fondinnehav_2026Q2_2026-11-12 13.02.zip",
                LATEST,
            ]
        );
        let last = files.last().unwrap();
        assert_eq!((last.year, last.quarter), (2026, 3));
    }

    #[test]
    fn fund_xml_is_parsed() {
        let r = parse_fund_xml(FUND_XML.as_bytes(), false).unwrap();
        assert_eq!(r.quarter_end, NaiveDate::from_ymd_opt(2026, 9, 30));
        assert_eq!(r.company, "Testfonder AB");
        assert_eq!(r.isin.as_deref(), Some("SE0005993078"));
        assert_eq!(r.name, "Testfond Norden");
        assert_eq!(r.share_classes, vec!["TESTFOND NORDEN A", "TESTFOND NORDEN B"]);
        assert_eq!(r.benchmarks, vec!["OMXC25ESGGI"]);
        assert_eq!(r.net_assets, Some(1e9));
        assert_eq!(r.instruments.len(), 8);
        let a = &r.instruments[2];
        assert_eq!(a.name, "A&O TEST AB SER. B");
        assert_eq!(a.fx_rate, Some(1.0));
        let deriv = &r.instruments[5];
        assert_eq!(deriv.isin, None);
        assert_eq!(deriv.currency.as_deref(), Some("AUD"));
        assert_eq!(r.instruments[0].sector.as_deref(), Some("Material"));
    }

    #[test]
    fn header_only_stops_before_instruments() {
        let r = parse_fund_xml(FUND_XML.as_bytes(), true).unwrap();
        assert_eq!(r.name, "Testfond Norden");
        assert!(r.instruments.is_empty());
    }

    #[test]
    fn snapshot_weights_and_classes() {
        let r = parse_fund_xml(FUND_XML.as_bytes(), false).unwrap();
        assert_eq!(r.reporting_currency(), Currency::SEK);
        let s = r.to_snapshot(isin("SE0005993078")).unwrap();
        assert_eq!(s.source, SourceKind::Regulatory);
        assert_eq!(s.source_id, SOURCE_ID);
        assert_eq!(s.holdings.len(), 10); // 8 instruments + cash + other
        let w: Vec<f64> = s.holdings.iter().map(|h| h.weight).collect();
        let expected = [0.30, 0.20, 0.10, 0.15, 0.142, 0.001, 0.05, 0.05, 0.01, -0.003];
        for (got, want) in w.iter().zip(expected) {
            assert_relative_eq!(*got, want, epsilon = 1e-12);
        }
        assert_relative_eq!(s.disclosed_weight(), 1.0, epsilon = 1e-12);
        let classes: Vec<AssetClass> = s.holdings.iter().map(|h| h.asset_class).collect();
        use AssetClass::*;
        assert_eq!(
            classes,
            vec![Equity, Equity, Equity, Bond, Fund, Derivative, Bond, Equity, Cash, Cash]
        );
        assert_eq!(s.holdings[0].currency, Some("DKK".parse().unwrap()));
        assert_eq!(s.holdings[0].country, Some("DK".parse().unwrap()));
        assert_eq!(s.holdings[7].id, None); // invalid ISIN dropped
        assert_eq!(s.holdings[8].currency, Some(Currency::SEK));
    }

    fn write_zip(dir: &Path) -> PathBuf {
        let p = dir.join(LATEST);
        std::fs::write(&p, zip_bytes()).unwrap();
        p
    }

    #[test]
    fn index_finds_funds() {
        let dir = tempfile::tempdir().unwrap();
        let idx = FiIndex::build(&write_zip(dir.path())).unwrap();
        assert_eq!(idx.funds.len(), 2);
        assert_eq!(idx.quarter_end, NaiveDate::from_ymd_opt(2026, 9, 30));

        let by_isin = idx.find(&FundQuery::isin(isin("SE0005993078"))).unwrap();
        assert_eq!(by_isin.name, "Testfond Norden");

        // A share-class ISIN unknown to FI, matched by class name.
        let q = FundQuery::isin(isin("SE0000115446")).with_name("Testfond  norden b");
        assert_eq!(idx.find(&q).unwrap().name, "Testfond Norden");

        // Config key wins.
        let mut q = FundQuery::isin(isin("SE0000115446"));
        q.source_keys.insert(SOURCE_ID.into(), "SE0005993078".into());
        assert!(idx.find(&q).is_some());
        q.source_keys.insert(SOURCE_ID.into(), "Testfond Norden".into());
        assert!(idx.find(&q).is_some());

        // Inactive funds are never returned.
        assert!(idx.find(&FundQuery::default().with_name("Closed Fund")).is_none());

        let report = idx.read_report(by_isin).unwrap();
        assert_eq!(report.instruments.len(), 8);
    }

    #[tokio::test]
    async fn source_downloads_once_and_returns_holdings() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(LISTING_PATH))
            .respond_with(ResponseTemplate::new(200).set_body_string(LISTING_HTML))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(DOWNLOAD_PATH))
            .and(query_param("filnamn", LATEST))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(zip_bytes()))
            .expect(1)
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().unwrap();
        // An older quarter in the cache is cleaned up after the download.
        std::fs::create_dir_all(dir.path().join(SOURCE_ID)).unwrap();
        let old = dir
            .path()
            .join(SOURCE_ID)
            .join("Fondinnehav_2026Q2_2026-11-12 13.02.zip");
        std::fs::write(&old, b"old").unwrap();

        let mut cfg = FiSwedenConfig::new(dir.path());
        cfg.base_url = server.uri();
        let src = FiSwedenSource::new(crate::http::client("test").unwrap(), cfg);

        let q = FundQuery::isin(isin("SE0005993078"));
        let snap = src.holdings(&q).await.unwrap().unwrap();
        assert_eq!(snap.holdings.len(), 10);
        assert_eq!(snap.fund, isin("SE0005993078"));
        // Second call: no new listing fetch, no new download.
        assert!(src.holdings(&q).await.unwrap().is_some());
        assert!(
            src.holdings(&FundQuery::isin(isin("US0378331005")))
                .await
                .unwrap()
                .is_none()
        );
        assert!(dir.path().join(SOURCE_ID).join(LATEST).exists());
        assert!(!old.exists());
    }

    #[tokio::test]
    async fn previous_quarter_is_kept_when_a_new_one_fails_to_download() {
        let server = MockServer::start().await;
        // First the current listing, then one naming a newer quarter.
        Mock::given(method("GET"))
            .and(path(LISTING_PATH))
            .respond_with(ResponseTemplate::new(200).set_body_string(LISTING_HTML))
            .up_to_n_times(1)
            .with_priority(1)
            .mount(&server)
            .await;
        let newer = "Fondinnehav_2026Q4_2027-02-15 10.00.zip";
        let newer_listing = format!(
            "<a href=\"/FondInnehavLista/download?filnamn={}\">x</a>{LISTING_HTML}",
            newer.replace(' ', "%20")
        );
        Mock::given(method("GET"))
            .and(path(LISTING_PATH))
            .respond_with(ResponseTemplate::new(200).set_body_string(newer_listing))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(DOWNLOAD_PATH))
            .and(query_param("filnamn", LATEST))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(zip_bytes()))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(DOWNLOAD_PATH))
            .and(query_param("filnamn", newer))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().unwrap();
        let mut cfg = FiSwedenConfig::new(dir.path());
        cfg.base_url = server.uri();
        cfg.listing_ttl = Duration::ZERO;
        let src = FiSwedenSource::new(crate::http::client("test").unwrap(), cfg);
        let q = FundQuery::isin(isin("SE0005993078"));
        assert!(src.holdings(&q).await.unwrap().is_some());
        // The newer quarter cannot be downloaded: the previous one still answers.
        let snap = src.holdings(&q).await.unwrap().unwrap();
        assert_eq!(snap.holdings.len(), 10);
    }

    #[tokio::test]
    async fn non_zip_download_is_rejected() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(LISTING_PATH))
            .respond_with(ResponseTemplate::new(200).set_body_string(LISTING_HTML))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(DOWNLOAD_PATH))
            .respond_with(ResponseTemplate::new(200).set_body_string("<html>error</html>"))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = FiSwedenConfig::new(dir.path());
        cfg.base_url = server.uri();
        let src = FiSwedenSource::new(crate::http::client("test").unwrap(), cfg);
        let err = src.holdings(&FundQuery::isin(isin("SE0005993078"))).await.unwrap_err();
        assert!(matches!(err, DataError::Parse { .. }));
    }

    /// Against the real FI site. Run with `cargo test -p fondkoll-data -- --ignored`.
    #[tokio::test]
    #[ignore = "downloads ~7 MB from fi.se"]
    async fn live_fi_ap7() {
        let dir = std::env::temp_dir().join("fondkoll-live-test");
        let src = FiSwedenSource::new(
            crate::http::client(crate::http::BROWSER_USER_AGENT).unwrap(),
            FiSwedenConfig::new(&dir),
        );
        let snap = src
            .holdings(&FundQuery::isin(isin("SE0003299999")))
            .await
            .unwrap()
            .expect("AP7 Aktiefond is in FI's data");
        assert!(snap.holdings.len() > 500);
        assert!(
            (snap.disclosed_weight() - 1.0).abs() < 0.02,
            "weights sum to {}",
            snap.disclosed_weight()
        );
    }
}
