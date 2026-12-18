//! `fondkoll.toml`: base currency, funds, source order and API credentials.
//!
//! API keys are never part of the code. Each one is read from an environment
//! variable (name configurable) or, failing that, from the config file.
//!
//! Lookup order for the file: `--config <path>`, then `FONDKOLL_CONFIG`,
//! then `./fondkoll.toml`, then the platform config directory
//! (`%APPDATA%\fondkoll\fondkoll.toml` on Windows).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};

use fondkoll_core::{CountryCode, Currency, FundSpec, FxFixing, Isin, SecurityId, Symbol, ValuationPoint};
use serde::Deserialize;

use crate::error::{DataError, Result};
use crate::types::FundQuery;

pub const FILE_NAME: &str = "fondkoll.toml";
pub const CONFIG_ENV: &str = "FONDKOLL_CONFIG";
/// The version of the config format this program reads and writes.
pub const CONFIG_VERSION: u32 = 1;

/// A credential. `Debug` never prints the value.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: String) -> Self {
        Secret(value)
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

/// One credential: the environment variable to read, with an optional
/// value in the file as fallback.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialConfig {
    /// Environment variable holding the value.
    pub env: Option<String>,
    /// Value stored in the config file (the environment variable wins).
    pub value: Option<String>,
}

impl CredentialConfig {
    /// The environment variable (read with `get_env`, normally
    /// `std::env::var`; `default_env` when no name is configured), else a
    /// value in the file (newer than the stored one: values are moved out of
    /// the file into the store), else the value in the credential store.
    fn resolve(
        &self,
        default_env: &str,
        get_env: &dyn Fn(&str) -> Option<String>,
        stored: Option<String>,
    ) -> Option<Secret> {
        let var = self.env.as_deref().unwrap_or(default_env);
        get_env(var)
            .filter(|v| !v.trim().is_empty())
            .or_else(|| self.value.clone().filter(|v| !v.trim().is_empty()))
            .or(stored)
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .map(Secret)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiConfig {
    /// Optional; raises OpenFIGI rate limits. Default variable `OPENFIGI_API_KEY`.
    #[serde(default)]
    pub openfigi_key: CredentialConfig,
    /// SEC EDGAR requires a User-Agent with contact details, e.g.
    /// `"Name name@example.com"`. Default variable `FONDKOLL_SEC_UA`.
    #[serde(default)]
    pub sec_user_agent: CredentialConfig,
}

/// Credentials after reading the environment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Credentials {
    pub openfigi_key: Option<Secret>,
    pub sec_user_agent: Option<Secret>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Defaults {
    /// Holdings sources tried in order.
    #[serde(default = "default_holdings")]
    pub holdings: Vec<String>,
    /// NAV sources tried in order.
    #[serde(default = "default_nav")]
    pub nav: Vec<String>,
    /// Re-weight a filing's largest holdings to Avanza's newer weights.
    #[serde(default = "yes")]
    pub fresher_weights: bool,
}

fn default_holdings() -> Vec<String> {
    ["fi_se", "sec_nport", "manual", "avanza", "proxy"]
        .map(String::from)
        .to_vec()
}

fn default_nav() -> Vec<String> {
    ["avanza", "yahoo", "manual"].map(String::from).to_vec()
}

impl Default for Defaults {
    fn default() -> Self {
        Defaults {
            holdings: default_holdings(),
            nav: default_nav(),
            fresher_weights: true,
        }
    }
}

/// Where new versions are published (GitHub `owner/name`).
pub const DEFAULT_UPDATE_REPO: &str = "SvampbobDev/fondkoll";

/// Checking for new versions.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateConfig {
    /// Look for a new release at start and once a day.
    #[serde(default = "yes")]
    pub check: bool,
    /// GitHub repository whose releases are checked.
    #[serde(default = "default_update_repo")]
    pub repo: String,
}

/// Desktop notifications. Thresholds are in percent; unset means off.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertConfig {
    /// A fund's estimate for the day moves at least this much (e.g. 2.0).
    pub estimate_move: Option<f64>,
    /// A published NAV differs at least this much from the final estimate.
    pub nav_difference: Option<f64>,
}

fn yes() -> bool {
    true
}

fn default_update_repo() -> String {
    DEFAULT_UPDATE_REPO.to_owned()
}

impl Default for UpdateConfig {
    fn default() -> Self {
        UpdateConfig {
            check: true,
            repo: default_update_repo(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FundConfig {
    pub isin: Isin,
    pub name: String,
    /// Currency of the published NAV; defaults to the base currency.
    pub nav_currency: Option<Currency>,
    #[serde(default)]
    pub hedged: bool,
    /// See [`ValuationPoint`]; default `"16:00 Europe/Stockholm"`.
    pub valuation_point: Option<ValuationPoint>,
    /// FX fixing the fund converts foreign holdings at, e.g.
    /// `"16:00 Europe/London"`; default: FX at the valuation instant.
    pub fx_fixing: Option<FxFixing>,
    /// Exchange (MIC) whose trading days are the fund's valuation days.
    /// Default: the exchange in the valuation point's time zone, e.g. XSTO
    /// for Europe/Stockholm; plain weekdays if there is none.
    pub calendar: Option<String>,
    /// Overrides `[defaults] holdings` for this fund.
    pub holdings: Option<Vec<String>>,
    /// Overrides `[defaults] nav`; `"yahoo:0P0000XXXX.ST"` pins a symbol.
    pub nav: Option<Vec<String>>,
    /// Proxy symbols for the regression fallback, e.g. `["ACWI", "USDSEK=X"]`.
    #[serde(default)]
    pub proxies: Vec<Symbol>,
    /// Per-source fund keys, e.g. `fi_se = "SE0005993078"`.
    #[serde(default)]
    pub source_keys: HashMap<String, String>,
    /// Identifier → symbol overrides for this fund's holdings.
    #[serde(default)]
    pub ticker_overrides: BTreeMap<String, Symbol>,
    /// How many units of the fund you own; the window shows its value and
    /// today's gain from it.
    pub units: Option<f64>,
    /// Overrides `[defaults] fresher_weights` for this fund.
    pub fresher_weights: Option<bool>,
}

fn default_valuation() -> ValuationPoint {
    "16:00 Europe/Stockholm".parse().expect("valid default valuation point")
}

impl FundConfig {
    pub fn spec(&self, base: Currency) -> FundSpec {
        FundSpec {
            isin: self.isin,
            name: self.name.clone(),
            nav_currency: self.nav_currency.unwrap_or(base),
            hedged: self.hedged,
            valuation: self.valuation_point.unwrap_or_else(default_valuation),
        }
    }

    pub fn query(&self) -> FundQuery {
        FundQuery {
            isin: Some(self.isin),
            name: Some(self.name.clone()),
            source_keys: self.source_keys.clone(),
            nav_currency: self.nav_currency,
        }
    }
}

/// Language of the window (`language` in the config).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    En,
    Sv,
}

impl Language {
    /// The value written in the config file.
    pub fn code(self) -> &'static str {
        match self {
            Language::En => "en",
            Language::Sv => "sv",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The file format's version ([`CONFIG_VERSION`]), written by the Settings
    /// window. A file from a newer Fondkoll is refused rather than misread;
    /// an older one is migrated when it is read, once a format change needs it.
    #[serde(default)]
    pub version: Option<u32>,
    #[serde(default = "default_base")]
    pub base_currency: Currency,
    /// Language of the window; missing means English.
    #[serde(default)]
    pub language: Language,
    /// Database, downloads and caches. Default: the platform data directory.
    pub data_dir: Option<PathBuf>,
    /// Folder with manual holdings files (`<ISIN>.toml`). Default: `<data_dir>/holdings`.
    pub holdings_dir: Option<PathBuf>,
    /// Folder with manual NAV files (`<ISIN>.csv`). Default: `<data_dir>/navs`.
    pub navs_dir: Option<PathBuf>,
    /// Proxy symbols per country (ISO code), tried in order, replacing the
    /// bundled defaults for that country. Used for holdings whose market is
    /// closed and for the undisclosed part of a fund.
    #[serde(default)]
    pub country_proxies: BTreeMap<String, Vec<Symbol>>,
    /// Share ISIN → alternative listing (ADR/GDR) symbol, added to or
    /// replacing the bundled table. Used while the home market is closed.
    #[serde(default)]
    pub alt_listings: BTreeMap<String, Symbol>,
    /// Seconds between live updates while a relevant market is open.
    #[serde(default = "default_refresh")]
    pub refresh_seconds: u64,
    /// Yahoo symbols offered as benchmarks in the History tab, besides each
    /// fund's proxies.
    #[serde(default)]
    pub benchmarks: Vec<Symbol>,
    #[serde(default)]
    pub api: ApiConfig,
    #[serde(default)]
    pub defaults: Defaults,
    #[serde(default)]
    pub update: UpdateConfig,
    #[serde(default)]
    pub alerts: AlertConfig,
    /// Identifier → symbol overrides for all funds.
    #[serde(default)]
    pub ticker_overrides: BTreeMap<String, Symbol>,
    #[serde(default, rename = "fund")]
    pub funds: Vec<FundConfig>,
    /// Where the file was read from (set by [`Config::load`]).
    #[serde(skip)]
    pub path: Option<PathBuf>,
}

const BUNDLED_PROXIES: &str = include_str!("../../../config/proxies.toml");
const BUNDLED_ALT_LISTINGS: &str = include_str!("../../../config/alt_listings.toml");

/// Key in `country_proxies` for holdings with an unknown country.
pub const DEFAULT_PROXY_KEY: &str = "default";

/// Proxy symbols per country, most preferred first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CountryProxies {
    pub by_country: HashMap<CountryCode, Vec<Symbol>>,
    pub default: Vec<Symbol>,
}

impl CountryProxies {
    pub fn for_country(&self, c: Option<CountryCode>) -> &[Symbol] {
        c.and_then(|c| self.by_country.get(&c)).unwrap_or(&self.default)
    }

    /// Every symbol in the table.
    pub fn all_symbols(&self) -> impl Iterator<Item = &Symbol> {
        self.by_country.values().flatten().chain(&self.default)
    }
}

fn default_base() -> Currency {
    Currency::SEK
}

fn default_refresh() -> u64 {
    60
}

impl Default for Config {
    fn default() -> Self {
        Config::from_toml("").expect("empty config is valid")
    }
}

impl Config {
    /// The same config apart from how many units of each fund you own: the
    /// engine can then take the new units without starting over. The file
    /// format's version is ignored too: saving adds it to a file without
    /// one, and it changes nothing the engine does.
    pub fn same_except_units(&self, other: &Config) -> bool {
        let without = |c: &Config| {
            let mut c = c.clone();
            c.version = None;
            for f in &mut c.funds {
                f.units = None;
            }
            c
        };
        without(self) == without(other)
    }

    pub fn from_toml(text: &str) -> Result<Self> {
        // Rewritten only when an older file names removed sources, so error
        // positions otherwise point into the file as written.
        let cleaned = text
            .parse::<toml_edit::DocumentMut>()
            .ok()
            .and_then(|mut doc| crate::config_doc::drop_removed_sources(&mut doc).then(|| doc.to_string()));
        let cfg: Config =
            toml::from_str(cleaned.as_deref().unwrap_or(text)).map_err(|e| DataError::Config(e.to_string()))?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| DataError::Config(format!("cannot read {}: {e}", path.display())))?;
        let mut cfg = Self::from_toml(&text).map_err(|e| match e {
            DataError::Config(m) => DataError::Config(format!("{}: {m}", path.display())),
            other => other,
        })?;
        cfg.path = Some(path.to_owned());
        Ok(cfg)
    }

    /// The config file to use: `explicit` (`--config`), else `FONDKOLL_CONFIG`
    /// (both for development and tests), else [`Config::default_path`].
    /// Returns it if it exists. Older versions also looked in the current
    /// folder; [`crate::move_legacy_config`] moves such a file once.
    pub fn locate(explicit: Option<&Path>) -> Option<PathBuf> {
        let path = explicit
            .map(Path::to_path_buf)
            .or_else(|| std::env::var_os(CONFIG_ENV).map(PathBuf::from))
            .unwrap_or_else(Self::default_path);
        path.is_file().then_some(path)
    }

    /// The config's one place: `%APPDATA%\fondkoll\fondkoll.toml` on Windows.
    pub fn default_path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("fondkoll")
            .join(FILE_NAME)
    }

    fn validate(&self) -> Result<()> {
        if let Some(v) = self.version.filter(|v| *v > CONFIG_VERSION) {
            return Err(DataError::Config(format!(
                "the file is version {v}, from a newer Fondkoll; this one reads up to version {CONFIG_VERSION}. \
                 Update Fondkoll."
            )));
        }
        let mut seen = HashSet::new();
        for f in &self.funds {
            if !seen.insert(f.isin) {
                return Err(DataError::Config(format!("fund {} is listed twice", f.isin)));
            }
            if f.name.trim().is_empty() {
                return Err(DataError::Config(format!("fund {} needs a name", f.isin)));
            }
            if f.units.is_some_and(|u| !u.is_finite() || u <= 0.0) {
                return Err(DataError::Config(format!(
                    "fund {}: units must be a positive number",
                    f.isin
                )));
            }
            for key in f.ticker_overrides.keys() {
                parse_override_key(key)?;
            }
        }
        for key in self.ticker_overrides.keys() {
            parse_override_key(key)?;
        }
        for key in self.country_proxies.keys() {
            if key != DEFAULT_PROXY_KEY && key.parse::<CountryCode>().is_err() {
                return Err(DataError::Config(format!(
                    "country_proxies: '{key}' is not an ISO country code or 'default'"
                )));
            }
        }
        for key in self.alt_listings.keys() {
            if key.parse::<Isin>().is_err() {
                return Err(DataError::Config(format!("alt_listings: '{key}' is not an ISIN")));
            }
        }
        for (name, v) in [
            ("estimate_move", self.alerts.estimate_move),
            ("nav_difference", self.alerts.nav_difference),
        ] {
            if v.is_some_and(|v| !(v.is_finite() && v > 0.0)) {
                return Err(DataError::Config(format!(
                    "alerts.{name} must be a positive percentage"
                )));
            }
        }
        if self.refresh_seconds < 10 {
            return Err(DataError::Config("refresh_seconds must be at least 10".into()));
        }
        Ok(())
    }

    pub fn data_dir(&self) -> PathBuf {
        self.data_dir.clone().unwrap_or_else(|| {
            dirs::data_local_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("fondkoll")
        })
    }

    pub fn holdings_dir(&self) -> PathBuf {
        self.holdings_dir
            .clone()
            .unwrap_or_else(|| self.data_dir().join("holdings"))
    }

    /// Country proxies: the bundled table with this config's entries
    /// replacing whole countries. Unknown countries use [`DEFAULT_PROXY_KEY`].
    pub fn country_proxies(&self) -> CountryProxies {
        #[derive(Deserialize)]
        struct File {
            country: BTreeMap<String, Vec<Symbol>>,
        }
        let bundled: File = toml::from_str(BUNDLED_PROXIES).expect("bundled proxies.toml is valid");
        let mut out = CountryProxies::default();
        for (key, symbols) in bundled.country.into_iter().chain(self.country_proxies.clone()) {
            if key == DEFAULT_PROXY_KEY {
                out.default = symbols;
            } else if let Ok(c) = key.parse::<CountryCode>() {
                out.by_country.insert(c, symbols);
            }
        }
        out
    }

    /// Alternative listings: the bundled table with the user's entries on top.
    pub fn alt_listings(&self) -> HashMap<Isin, Symbol> {
        #[derive(Deserialize)]
        struct File {
            listing: BTreeMap<String, Symbol>,
        }
        let bundled: File = toml::from_str(BUNDLED_ALT_LISTINGS).expect("bundled alt_listings.toml is valid");
        bundled
            .listing
            .into_iter()
            .chain(self.alt_listings.clone())
            .filter_map(|(k, s)| Some((k.parse().ok()?, s)))
            .collect()
    }

    pub fn navs_dir(&self) -> PathBuf {
        self.navs_dir.clone().unwrap_or_else(|| self.data_dir().join("navs"))
    }

    pub fn database_path(&self) -> PathBuf {
        self.data_dir().join("fondkoll.sqlite")
    }

    /// A user `markets.toml` next to the config file, if there is one.
    pub fn markets_file(&self) -> Option<PathBuf> {
        let p = self.path.as_deref()?.parent()?.join("markets.toml");
        p.is_file().then_some(p)
    }

    pub fn fund(&self, isin: &Isin) -> Option<&FundConfig> {
        self.funds.iter().find(|f| f.isin == *isin)
    }

    /// Whether the fund's largest holdings take Avanza's newer weights.
    pub fn fresher_weights(&self, fund: &FundConfig) -> bool {
        fund.fresher_weights.unwrap_or(self.defaults.fresher_weights)
    }

    pub fn holdings_order<'a>(&'a self, fund: &'a FundConfig) -> &'a [String] {
        fund.holdings.as_deref().unwrap_or(&self.defaults.holdings)
    }

    pub fn nav_order<'a>(&'a self, fund: &'a FundConfig) -> &'a [String] {
        fund.nav.as_deref().unwrap_or(&self.defaults.nav)
    }

    /// Global overrides, with the fund's own on top when `fund` is given.
    pub fn overrides(&self, fund: Option<&FundConfig>) -> HashMap<SecurityId, Symbol> {
        self.ticker_overrides
            .iter()
            .chain(fund.into_iter().flat_map(|f| f.ticker_overrides.iter()))
            .filter_map(|(k, v)| Some((parse_override_key(k).ok()?, v.clone())))
            .collect()
    }

    /// The API keys: environment, then the file, then Windows Credential
    /// Manager (for the config in its normal place, see `secrets.rs`).
    pub fn credentials(&self) -> Credentials {
        let store = crate::secrets::store_for(self.path.as_deref());
        let store = store.as_ref().map(|s| s as &dyn crate::secrets::SecretStore);
        self.credentials_with(&|k| std::env::var(k).ok(), store)
    }

    fn credentials_with(
        &self,
        get_env: &dyn Fn(&str) -> Option<String>,
        store: Option<&dyn crate::secrets::SecretStore>,
    ) -> Credentials {
        use crate::config_doc::CredentialKey as K;
        let stored = |k| store.and_then(|s| s.get(k));
        Credentials {
            openfigi_key: self
                .api
                .openfigi_key
                .resolve("OPENFIGI_API_KEY", get_env, stored(K::OpenFigi)),
            sec_user_agent: self
                .api
                .sec_user_agent
                .resolve("FONDKOLL_SEC_UA", get_env, stored(K::SecUserAgent)),
        }
    }
}

/// Override keys are ISIN, CUSIP, SEDOL or FIGI identifiers.
fn parse_override_key(key: &str) -> Result<SecurityId> {
    match SecurityId::detect(key) {
        Some(SecurityId::Symbol(_)) | None => Err(DataError::Config(format!(
            "ticker override key `{key}` is not an ISIN, CUSIP, SEDOL or FIGI"
        ))),
        Some(id) => Ok(id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = include_str!("../../../config/fondkoll.example.toml");

    #[test]
    fn same_except_units_ignores_only_units() {
        let base = "[[fund]]\nisin = \"SE0000709123\"\nname = \"Tech\"\n";
        let a = Config::from_toml(base).unwrap();
        let b = Config::from_toml(&format!("{base}units = 12.4\n")).unwrap();
        assert!(a.same_except_units(&b));
        assert!(b.same_except_units(&a));
        let renamed = Config::from_toml(&base.replace("Tech", "Teknik")).unwrap();
        assert!(!a.same_except_units(&renamed));
        let faster = Config::from_toml(&format!("refresh_seconds = 30\n{base}")).unwrap();
        assert!(!a.same_except_units(&faster));
    }

    #[test]
    fn same_except_units_ignores_the_version_saving_adds() {
        let base = "[[fund]]\nisin = \"SE0000709123\"\nname = \"Tech\"\n";
        let old = Config::from_toml(base).unwrap();
        let saved = Config::from_toml(&format!("version = 1\n{base}units = 2\n")).unwrap();
        assert!(old.same_except_units(&saved));
    }

    #[test]
    fn negative_units_in_the_file_are_refused() {
        let e = Config::from_toml("[[fund]]\nisin = \"SE0000709123\"\nname = \"Tech\"\nunits = -1\n").unwrap_err();
        assert!(e.to_string().contains("SE0000709123"), "{e}");
    }

    #[test]
    fn example_config_parses() {
        let cfg = Config::from_toml(EXAMPLE).unwrap();
        assert_eq!(cfg.base_currency, Currency::SEK);
        assert!(!cfg.funds.is_empty());
        let ap7 = cfg.fund(&"SE0003299999".parse().unwrap()).unwrap();
        let spec = ap7.spec(cfg.base_currency);
        assert_eq!(spec.nav_currency, Currency::SEK);
        assert_eq!(spec.valuation.to_string(), "16:00 Europe/Stockholm");
        assert_eq!(cfg.holdings_order(ap7)[0], "fi_se");
    }

    #[test]
    fn defaults_and_overrides() {
        let cfg = Config::from_toml(
            r#"
            base_currency = "EUR"
            [ticker_overrides]
            "TW0002330008" = "2330.TW"
            [[fund]]
            isin = "LU0099574567"
            name = "Fidelity Global Technology"
            nav_currency = "EUR"
            valuation_point = "close 23:00 Europe/Luxembourg"
            nav = ["avanza"]
            source_keys = { avanza = "12345" }
            [fund.ticker_overrides]
            "TW0002330008" = "TSM"
            "US0378331005" = "AAPL"
            "#,
        )
        .unwrap();
        assert_eq!(cfg.refresh_seconds, 60);
        let f = &cfg.funds[0];
        assert_eq!(cfg.holdings_order(f), default_holdings());
        assert_eq!(cfg.nav_order(f), ["avanza"]);
        assert_eq!(f.query().key_for("avanza"), Some("12345"));
        assert!(matches!(
            f.spec(cfg.base_currency).valuation,
            ValuationPoint::MarketCloses { .. }
        ));

        let tsmc = SecurityId::detect("TW0002330008").unwrap();
        assert_eq!(cfg.overrides(None)[&tsmc].as_str(), "2330.TW");
        let o = cfg.overrides(Some(f));
        assert_eq!(o[&tsmc].as_str(), "TSM"); // fund-level wins
        assert_eq!(o.len(), 2);
    }

    #[test]
    fn language_defaults_to_english_and_reads_sv() {
        assert_eq!(Config::from_toml("").unwrap().language, Language::En);
        assert_eq!(Config::from_toml("language = \"sv\"").unwrap().language, Language::Sv);
    }

    #[test]
    fn unknown_language_is_an_error() {
        let e = Config::from_toml("language = \"de\"").unwrap_err().to_string();
        assert!(e.contains("en") && e.contains("sv"), "{e}");
        assert!(Config::from_toml("language = \"SV\"").is_err());
    }

    #[test]
    fn rejects_bad_config() {
        for bad in [
            "base_currency = \"kronor\"",
            "[[fund]]\nisin = \"SE0000000001\"\nname = \"x\"", // check digit
            "[[fund]]\nisin = \"SE0003299999\"\nname = \"a\"\n[[fund]]\nisin = \"SE0003299999\"\nname = \"b\"",
            "[[fund]]\nisin = \"SE0003299999\"\nname = \" \"",
            "[[fund]]\nisin = \"SE0003299999\"\nname = \"a\"\nvaluation_point = \"4pm\"",
            "[ticker_overrides]\n\"ES=F\" = \"ES=F\"",
            "refresh_seconds = 1",
            "base_currencyy = \"SEK\"",
        ] {
            assert!(Config::from_toml(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn credentials_prefer_environment_and_hide_values() {
        let cfg = Config::from_toml(
            r#"
            [api]
            openfigi_key = { value = "from-file" }
            sec_user_agent = { env = "MY_SEC_UA", value = "file ua" }
            "#,
        )
        .unwrap();
        let env = |k: &str| match k {
            "OPENFIGI_API_KEY" => Some("from-env".to_owned()),
            "MY_SEC_UA" | "FONDKOLL_SEC_UA" => Some("  ".to_owned()),
            _ => None,
        };
        let c = cfg.credentials_with(&env, None);
        assert_eq!(c.openfigi_key.as_ref().unwrap().expose(), "from-env");
        // A blank variable counts as unset, so the file's value is used.
        assert_eq!(c.sec_user_agent.as_ref().unwrap().expose(), "file ua");
        assert!(!format!("{c:?}").contains("from-env"));
        let bare = Config::from_toml("").unwrap();
        assert!(bare.credentials_with(&env, None).sec_user_agent.is_none());

        // The credential store comes last: a value in the file is newer.
        let store = crate::secrets::tests::MemoryStore::default();
        use crate::secrets::SecretStore;
        store.set(crate::CredentialKey::SecUserAgent, "stored ua").unwrap();
        store.set(crate::CredentialKey::OpenFigi, "stored key").unwrap();
        let c = cfg.credentials_with(&env, Some(&store));
        assert_eq!(c.openfigi_key.as_ref().unwrap().expose(), "from-env");
        assert_eq!(c.sec_user_agent.as_ref().unwrap().expose(), "file ua");
        assert_eq!(
            bare.credentials_with(&env, Some(&store))
                .sec_user_agent
                .unwrap()
                .expose(),
            "stored ua",
            "blank env, no file value"
        );
    }

    #[test]
    fn files_naming_removed_sources_still_load() {
        let cfg = Config::from_toml(
            r#"
            [api]
            eodhd_key = { env = "EODHD_API_KEY" }
            [defaults]
            holdings = ["fi_se", "ishares", "avanza"]
            nav = ["avanza", "eodhd:LU0099574567.EUFUND"]
            [[fund]]
            isin = "US4642872000"
            name = "iShares Core S&P 500 ETF"
            holdings = ["ishares"]
            nav = ["yahoo:IVV"]
            source_keys = { ishares = "https://www.ishares.com/us/products/239726", yahoo = "IVV" }
            "#,
        )
        .unwrap();
        assert_eq!(cfg.defaults.holdings, ["fi_se", "avanza"]);
        assert_eq!(cfg.defaults.nav, ["avanza"]);
        let f = &cfg.funds[0];
        assert_eq!(f.holdings, None, "an emptied order falls back to the default");
        assert_eq!(cfg.holdings_order(f), ["fi_se", "avanza"]);
        assert_eq!(f.nav.as_deref(), Some(&["yahoo:IVV".to_owned()][..]));
        assert_eq!(f.source_keys.len(), 1);
        assert_eq!(f.source_keys["yahoo"], "IVV");
    }

    #[test]
    fn country_proxies_merge_bundled_and_user() {
        let cfg = Config::from_toml(
            r#"
            [country_proxies]
            SE = ["XACT-OMXS30.ST"]
            default = ["VT"]
            "#,
        )
        .unwrap();
        let p = cfg.country_proxies();
        let se: CountryCode = "SE".parse().unwrap();
        let jp: CountryCode = "JP".parse().unwrap();
        assert_eq!(p.for_country(Some(se)), [Symbol::new("XACT-OMXS30.ST")]);
        assert_eq!(p.for_country(Some(jp))[0], Symbol::new("^N225"));
        assert_eq!(p.for_country(None), [Symbol::new("VT")]);
        assert!(Config::from_toml("[country_proxies]\nXYZ = [\"A\"]").is_err());
    }

    #[test]
    fn alt_listings_merge_bundled_and_user() {
        let cfg = Config::from_toml(
            r#"
            [alt_listings]
            JP3633400001 = "TOYOF"
            US0378331005 = "AAPL.MX"
            "#,
        )
        .unwrap();
        let alt = cfg.alt_listings();
        let isin = |s: &str| s.parse::<Isin>().unwrap();
        assert_eq!(alt[&isin("TW0002330008")], Symbol::new("TSM"));
        assert_eq!(alt[&isin("JP3633400001")], Symbol::new("TOYOF"));
        assert_eq!(alt[&isin("US0378331005")], Symbol::new("AAPL.MX"));
        assert!(Config::from_toml("[alt_listings]\nXYZ = \"A\"").is_err());
    }

    #[test]
    fn load_reports_path() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("fondkoll.toml");
        std::fs::write(&p, "refresh_seconds = 5").unwrap();
        let err = Config::load(&p).unwrap_err().to_string();
        assert!(err.contains("fondkoll.toml"), "{err}");
        std::fs::write(&p, "refresh_seconds = 30").unwrap();
        let cfg = Config::load(&p).unwrap();
        assert_eq!(cfg.path.as_deref(), Some(p.as_path()));
        assert_eq!(Config::locate(Some(&p)), Some(p.clone()));
        assert_eq!(cfg.database_path().file_name().unwrap(), "fondkoll.sqlite");
    }

    #[test]
    fn fresher_weights_default_on_and_per_fund() {
        let fund = "[[fund]]\nisin = \"SE0000709123\"\nname = \"Tech\"\n";
        let on = Config::from_toml(fund).unwrap();
        assert!(on.fresher_weights(&on.funds[0]));
        let off = Config::from_toml(&format!("[defaults]\nfresher_weights = false\n{fund}")).unwrap();
        assert!(!off.fresher_weights(&off.funds[0]));
        let fund_on = Config::from_toml(&format!(
            "[defaults]\nfresher_weights = false\n{fund}fresher_weights = true\n"
        ))
        .unwrap();
        assert!(fund_on.fresher_weights(&fund_on.funds[0]));
    }
}
