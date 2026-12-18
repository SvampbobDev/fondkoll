//! Editing `fondkoll.toml` from the settings window.
//!
//! Changes are made to the parsed document, so comments, layout and keys the
//! settings window does not manage (ticker overrides, proxy tables, …) stay
//! as they are. Every save is checked by parsing the result as a [`Config`]
//! before the file is replaced, and the file is replaced atomically.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fondkoll_core::{Currency, FxFixing, Isin, ValuationPoint};
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table, Value, value};

use crate::config::{CONFIG_VERSION, Config, FundConfig};
use crate::error::{DataError, Result};

/// The two credentials in `[api]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialKey {
    OpenFigi,
    SecUserAgent,
}

impl CredentialKey {
    pub const ALL: [CredentialKey; 2] = [CredentialKey::OpenFigi, CredentialKey::SecUserAgent];

    pub fn toml_key(self) -> &'static str {
        match self {
            CredentialKey::OpenFigi => "openfigi_key",
            CredentialKey::SecUserAgent => "sec_user_agent",
        }
    }

    /// Environment variable read when the config names none.
    pub fn default_env(self) -> &'static str {
        match self {
            CredentialKey::OpenFigi => "OPENFIGI_API_KEY",
            CredentialKey::SecUserAgent => "FONDKOLL_SEC_UA",
        }
    }
}

/// Sources taken out of Fondkoll: iShares holdings and EODHD NAVs (0.7.0).
/// Older files may still name them in source orders and `source_keys`.
const REMOVED_SOURCES: [&str; 2] = ["ishares", "eodhd"];

/// `[api]` keys of removed sources. Their Windows Credential Manager entries
/// are deleted too ([`crate::secrets::SystemStore::forget_removed`]).
pub const REMOVED_CREDENTIALS: [&str; 1] = ["eodhd_key"];

/// Drop what older files say about removed sources, so they still load: the
/// `[api]` keys, the entries in `holdings`/`nav` orders (an order left empty
/// is removed, so the default applies) and the `source_keys` entries.
/// Returns whether anything was dropped.
pub(crate) fn drop_removed_sources(doc: &mut DocumentMut) -> bool {
    let mut changed = false;
    if let Some(api) = doc.get_mut("api").and_then(Item::as_table_like_mut) {
        for key in REMOVED_CREDENTIALS {
            changed |= api.remove(key).is_some();
        }
    }
    if let Some(defaults) = doc.get_mut("defaults").and_then(Item::as_table_like_mut) {
        changed |= drop_removed_from_orders(defaults);
    }
    if let Some(funds) = doc.get_mut("fund").and_then(Item::as_array_of_tables_mut) {
        for fund in funds.iter_mut() {
            changed |= drop_removed_from_orders(fund);
            if let Some(keys) = fund.get_mut("source_keys").and_then(Item::as_table_like_mut) {
                for id in REMOVED_SOURCES {
                    changed |= keys.remove(id).is_some();
                }
            }
        }
    }
    changed
}

fn drop_removed_from_orders(table: &mut dyn toml_edit::TableLike) -> bool {
    let removed = |v: &Value| {
        v.as_str().is_some_and(|entry| {
            let id = entry.split_once(':').map_or(entry, |(id, _)| id);
            REMOVED_SOURCES.contains(&id.trim())
        })
    };
    let mut changed = false;
    for key in ["holdings", "nav"] {
        let Some(order) = table.get_mut(key).and_then(Item::as_array_mut) else {
            continue;
        };
        let before = order.len();
        order.retain(|v| !removed(v));
        if order.len() != before {
            changed = true;
            if order.is_empty() {
                table.remove(key);
            }
        }
    }
    changed
}

/// One credential as stored in the file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CredentialEntry {
    /// Environment variable name; empty means the default.
    pub env: String,
    /// Value kept in the file; empty means none.
    pub value: String,
}

/// A fund as the settings window edits it. Empty strings and `None` mean
/// "not set" (the default applies).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FundEntry {
    pub isin: String,
    pub name: String,
    pub nav_currency: String,
    pub valuation_point: String,
    pub calendar: String,
    /// FX fixing, e.g. `16:00 Europe/London`; empty: FX at the valuation point.
    pub fx_fixing: String,
    pub hedged: bool,
    /// Holdings sources in order; `None` uses `[defaults]`.
    pub holdings: Option<Vec<String>>,
    /// NAV sources in order; `None` uses `[defaults]`.
    pub nav: Option<Vec<String>>,
    pub proxies: Vec<String>,
    pub source_keys: BTreeMap<String, String>,
    /// How many units you own, as typed (see [`parse_units`]); empty: none.
    pub units: String,
    /// Overrides `[defaults] fresher_weights`; `None` uses the default.
    pub fresher_weights: Option<bool>,
}

/// A number of units as typed. Spaces (also no-break spaces) are ignored.
/// One comma or point is the decimal sign (`13,657` and `13.657` are both
/// 13.657, as banks write units). With both marks, the last one is the
/// decimal sign and the other separates thousands (`1,234.5`, `1.234,5`); the
/// same mark more than once separates thousands (`1,234,567`). Empty or zero
/// means none.
pub fn parse_units(s: &str) -> std::result::Result<Option<f64>, String> {
    let not_a_number = || format!("'{}' is not a number", s.trim());
    let cleaned: String = s
        .trim()
        .chars()
        .filter(|c| !matches!(c, ' ' | '\u{a0}' | '\u{202f}'))
        .collect();
    if cleaned.is_empty() {
        return Ok(None);
    }
    let n: f64 = plain_number(&cleaned)
        .ok_or_else(not_a_number)?
        .parse()
        .map_err(|_| not_a_number())?;
    if !n.is_finite() || n < 0.0 {
        return Err(format!("'{}' is not a positive number", s.trim()));
    }
    Ok((n > 0.0).then_some(n))
}

/// `s` with its thousands marks removed and a point as the decimal sign, or
/// `None` when its marks cannot be read (see [`parse_units`]).
fn plain_number(s: &str) -> Option<String> {
    let marks = |m: char| s.matches(m).count();
    let (commas, points) = (marks(','), marks('.'));
    let last = s.rfind([',', '.']).map(|i| s[i..].chars().next().unwrap_or('.'));
    let (decimal, thousands) = match (commas, points) {
        (0, 0) => (None, None),
        (1, 0) => (Some(','), None),
        (0, 1) => (Some('.'), None),
        (_, 0) => (None, Some(',')),
        (0, _) => (None, Some('.')),
        _ => match last {
            Some(',') if commas == 1 => (Some(','), Some('.')),
            Some('.') if points == 1 => (Some('.'), Some(',')),
            _ => return None,
        },
    };
    let (int, frac) = match decimal {
        Some(d) => s.split_once(d)?,
        None => (s, ""),
    };
    let int = match thousands {
        Some(t) => {
            let groups: Vec<&str> = int.split(t).collect();
            let first = groups.first()?.len();
            if !(1..=3).contains(&first) || groups[1..].iter().any(|g| g.len() != 3) {
                return None;
            }
            groups.concat()
        }
        None => int.to_owned(),
    };
    Some(if decimal.is_some() {
        format!("{int}.{frac}")
    } else {
        int
    })
}

impl FundEntry {
    pub fn from_config(f: &FundConfig) -> Self {
        FundEntry {
            isin: f.isin.to_string(),
            name: f.name.clone(),
            nav_currency: f.nav_currency.map(|c| c.to_string()).unwrap_or_default(),
            valuation_point: f.valuation_point.map(|v| v.to_string()).unwrap_or_default(),
            calendar: f.calendar.clone().unwrap_or_default(),
            fx_fixing: f.fx_fixing.map(|x| x.to_string()).unwrap_or_default(),
            hedged: f.hedged,
            holdings: f.holdings.clone(),
            nav: f.nav.clone(),
            proxies: f.proxies.iter().map(ToString::to_string).collect(),
            source_keys: f.source_keys.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            units: f.units.map(|u| u.to_string()).unwrap_or_default(),
            fresher_weights: f.fresher_weights,
        }
    }

    /// The first problem with this entry, if any.
    pub fn check(&self) -> std::result::Result<(), String> {
        self.isin.trim().parse::<Isin>().map_err(|e| format!("ISIN: {e}"))?;
        if self.name.trim().is_empty() {
            return Err("the fund needs a name".into());
        }
        if !self.nav_currency.trim().is_empty() {
            self.nav_currency
                .trim()
                .parse::<Currency>()
                .map_err(|e| format!("NAV currency: {e}"))?;
        }
        if !self.valuation_point.trim().is_empty() {
            self.valuation_point
                .trim()
                .parse::<ValuationPoint>()
                .map_err(|e| format!("valuation point: {e}"))?;
        }
        if !self.fx_fixing.trim().is_empty() {
            self.fx_fixing
                .trim()
                .parse::<FxFixing>()
                .map_err(|e| format!("FX fixing: {e}"))?;
        }
        parse_units(&self.units).map_err(|e| format!("units: {e}"))?;
        Ok(())
    }

    /// Write this entry into a `[[fund]]` table, keeping keys it does not
    /// manage (such as `ticker_overrides`).
    fn write_to(&self, t: &mut Table) {
        let set_str = |t: &mut Table, key: &str, v: &str| {
            let v = v.trim();
            if v.is_empty() {
                t.remove(key);
            } else {
                t[key] = value(v);
            }
        };
        set_str(t, "isin", &self.isin.trim().to_uppercase());
        set_str(t, "name", &self.name);
        set_str(t, "nav_currency", &self.nav_currency.trim().to_uppercase());
        set_str(t, "valuation_point", &self.valuation_point);
        set_str(t, "calendar", &self.calendar.trim().to_uppercase());
        set_str(t, "fx_fixing", &self.fx_fixing);
        if self.hedged {
            t["hedged"] = value(true);
        } else {
            t.remove("hedged");
        }
        match self.fresher_weights {
            Some(on) => t["fresher_weights"] = value(on),
            None => {
                t.remove("fresher_weights");
            }
        }
        let set_list = |t: &mut Table, key: &str, list: Option<&[String]>| match list {
            Some(l) => t[key] = value(array(l)),
            None => {
                t.remove(key);
            }
        };
        set_list(t, "holdings", self.holdings.as_deref());
        set_list(t, "nav", self.nav.as_deref());
        set_list(t, "proxies", (!self.proxies.is_empty()).then_some(&self.proxies[..]));
        if self.source_keys.is_empty() {
            t.remove("source_keys");
        } else {
            let mut keys = InlineTable::new();
            for (k, v) in &self.source_keys {
                keys.insert(k.trim(), Value::from(v.trim()));
            }
            t["source_keys"] = value(keys);
        }
        match parse_units(&self.units).ok().flatten() {
            Some(u) => t["units"] = value(u),
            None => {
                t.remove("units");
            }
        }
    }
}

fn set_position_deep(t: &mut Table, position: isize) {
    t.set_position(Some(position));
    for (_, item) in t.iter_mut() {
        if let Some(sub) = item.as_table_mut() {
            set_position_deep(sub, position);
        }
    }
}

fn array(items: &[String]) -> Array {
    items.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect()
}

/// `fondkoll.toml` opened for editing.
#[derive(Debug, Clone)]
pub struct ConfigDocument {
    doc: DocumentMut,
    path: PathBuf,
}

impl ConfigDocument {
    /// Open `path`, or start an empty document if it does not exist yet.
    /// Settings for removed sources are left out, so the next save drops them.
    pub fn open(path: &Path) -> Result<Self> {
        let mut doc = match std::fs::read_to_string(path) {
            Ok(text) => text
                .parse::<DocumentMut>()
                .map_err(|e| DataError::Config(format!("{}: {e}", path.display())))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => DocumentMut::new(),
            Err(e) => return Err(DataError::Config(format!("cannot read {}: {e}", path.display()))),
        };
        drop_removed_sources(&mut doc);
        Ok(ConfigDocument {
            doc,
            path: path.to_owned(),
        })
    }

    /// Where settings are saved when no config file was found:
    /// `%APPDATA%\fondkoll\fondkoll.toml` on Windows.
    pub fn default_path() -> PathBuf {
        Config::default_path()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The document as it would be saved.
    pub fn text(&self) -> String {
        self.doc.to_string()
    }

    /// The document as a [`Config`], or why it is not valid.
    pub fn config(&self) -> Result<Config> {
        let mut cfg = Config::from_toml(&self.text())?;
        cfg.path = Some(self.path.clone());
        Ok(cfg)
    }

    pub fn set_base_currency(&mut self, c: Currency) {
        self.doc["base_currency"] = value(c.to_string());
    }

    pub fn set_language(&mut self, l: crate::Language) {
        self.doc["language"] = value(l.code());
    }

    pub fn set_refresh_seconds(&mut self, s: u64) {
        self.doc["refresh_seconds"] = value(i64::try_from(s).unwrap_or(i64::MAX));
    }

    /// Set the alert thresholds (percent); `None` turns one off.
    pub fn set_alerts(&mut self, estimate_move: Option<f64>, nav_difference: Option<f64>) {
        let t = self.table_mut("alerts");
        for (key, v) in [("estimate_move", estimate_move), ("nav_difference", nav_difference)] {
            match v {
                Some(v) => t[key] = value(v),
                None => {
                    t.remove(key);
                }
            }
        }
    }

    /// Set the History tab's benchmark symbols; none removes the key.
    pub fn set_benchmarks(&mut self, symbols: &[String]) {
        if symbols.is_empty() {
            self.doc.remove("benchmarks");
        } else {
            self.doc["benchmarks"] = value(array(symbols));
        }
    }

    /// Replace the entries of a top-level mapping table: `country_proxies`
    /// (several symbols per key), `alt_listings` or `ticker_overrides` (one
    /// symbol each). The table and the comments around it stay; with no
    /// entries and no table, nothing is added.
    pub fn set_mapping(&mut self, table: &str, entries: &[(String, Vec<String>)]) {
        if entries.is_empty() && !self.doc.contains_key(table) {
            return;
        }
        let list = table == "country_proxies";
        let t = self.table_mut(table);
        let keys: Vec<String> = t.iter().map(|(k, _)| k.to_owned()).collect();
        for k in keys {
            t.remove(&k);
        }
        for (k, symbols) in entries {
            t[k.as_str()] = if list {
                value(array(symbols))
            } else {
                value(symbols.first().map_or("", String::as_str))
            };
        }
    }

    /// Set `data_dir`, `holdings_dir` or `navs_dir`; empty removes it.
    pub fn set_dir(&mut self, key: &str, dir: &str) {
        let dir = dir.trim();
        if dir.is_empty() {
            self.doc.remove(key);
        } else {
            self.doc[key] = value(dir.replace('\\', "/"));
        }
    }

    pub fn credential(&self, key: CredentialKey) -> CredentialEntry {
        let item = self.doc.get("api").and_then(|a| a.get(key.toml_key()));
        let get = |k: &str| {
            item.and_then(|i| i.get(k))
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_owned()
        };
        CredentialEntry {
            env: get("env"),
            value: get("value"),
        }
    }

    pub fn set_credential(&mut self, key: CredentialKey, c: &CredentialEntry) {
        let api = self.table_mut("api");
        let (env, val) = (c.env.trim(), c.value.trim());
        if env.is_empty() && val.is_empty() {
            api.remove(key.toml_key());
            return;
        }
        let mut t = InlineTable::new();
        if !env.is_empty() {
            t.insert("env", Value::from(env));
        }
        if !val.is_empty() {
            t.insert("value", Value::from(val));
        }
        api[key.toml_key()] = value(t);
    }

    /// Set the default source order for holdings and NAVs.
    pub fn set_default_sources(&mut self, holdings: &[String], nav: &[String]) {
        let d = self.table_mut("defaults");
        d["holdings"] = value(array(holdings));
        d["nav"] = value(array(nav));
    }

    /// Set whether filings' largest holdings take Avanza's newer weights.
    pub fn set_fresher_weights(&mut self, on: bool) {
        self.table_mut("defaults")["fresher_weights"] = value(on);
    }

    /// Add a fund, or update the one with the same ISIN (or `previous_isin`,
    /// when the ISIN itself was edited).
    pub fn upsert_fund(&mut self, f: &FundEntry, previous_isin: Option<&str>) -> Result<()> {
        f.check().map_err(DataError::Config)?;
        let funds = self.funds_mut();
        let wanted = |t: &Table, isin: &str| {
            t.get("isin")
                .and_then(|i| i.as_str())
                .is_some_and(|i| i.eq_ignore_ascii_case(isin.trim()))
        };
        let at = previous_isin
            .and_then(|p| funds.iter().position(|t| wanted(t, p)))
            .or_else(|| funds.iter().position(|t| wanted(t, &f.isin)));
        match at.and_then(|i| funds.get_mut(i)) {
            Some(t) => f.write_to(t),
            None => {
                let mut t = Table::new();
                f.write_to(&mut t);
                funds.push(t);
            }
        }
        Ok(())
    }

    /// Put the funds in this ISIN order (the overview shows them so). Funds
    /// not listed keep their order after the listed ones. Each fund keeps
    /// its comments and sub-tables.
    pub fn order_funds(&mut self, isins: &[String]) {
        let funds = self.funds_mut();
        let rank = |t: &Table| {
            let isin = t.get("isin").and_then(Item::as_str).unwrap_or_default();
            isins
                .iter()
                .position(|i| i.trim().eq_ignore_ascii_case(isin))
                .unwrap_or(usize::MAX)
        };
        let mut tables: Vec<Table> = funds.iter().cloned().collect();
        tables.sort_by_key(rank);
        // Tables are written in order of their position in the file, all
        // tables of the document together, nested ones included. One shared
        // position for the funds and their sub-tables keeps each sub-table
        // under its fund, in the new order.
        let base = tables.iter().filter_map(Table::position).min();
        funds.clear();
        for mut t in tables {
            if let Some(p) = base {
                set_position_deep(&mut t, p);
            }
            funds.push(t);
        }
    }

    /// Set or remove how many units of fund `isin` you own.
    pub fn set_units(&mut self, isin: &Isin, units: Option<f64>) -> Result<()> {
        let t = self
            .funds_mut()
            .iter_mut()
            .find(|t| {
                t.get("isin")
                    .and_then(Item::as_str)
                    .is_some_and(|i| i.trim().eq_ignore_ascii_case(isin.as_str()))
            })
            .ok_or_else(|| DataError::Config(format!("fund {isin} is not in the file")))?;
        match units {
            Some(u) => t["units"] = value(u),
            None => {
                t.remove("units");
            }
        }
        Ok(())
    }

    /// Remove the fund with this ISIN; false if there was none.
    pub fn remove_fund(&mut self, isin: &str) -> bool {
        let funds = self.funds_mut();
        let at = funds.iter().position(|t| {
            t.get("isin")
                .and_then(|i| i.as_str())
                .is_some_and(|i| i.eq_ignore_ascii_case(isin))
        });
        match at {
            Some(i) => {
                funds.remove(i);
                true
            }
            None => false,
        }
    }

    /// Check the document and write it to its path (atomically, creating
    /// the folder if needed). Returns the saved config.
    pub fn save(&self) -> Result<Config> {
        let mut this = self.clone();
        if !this.doc.contains_key("version") {
            this.doc.insert("version", value(i64::from(CONFIG_VERSION)));
        }
        this.save_as_is()
    }

    fn save_as_is(&self) -> Result<Config> {
        let cfg = self.config()?;
        if let Some(dir) = self.path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)
                .map_err(|e| DataError::Config(format!("cannot create {}: {e}", dir.display())))?;
        }
        let tmp = self.path.with_extension("toml.tmp");
        std::fs::write(&tmp, self.text())
            .map_err(|e| DataError::Config(format!("cannot write {}: {e}", tmp.display())))?;
        std::fs::rename(&tmp, &self.path)
            .map_err(|e| DataError::Config(format!("cannot replace {}: {e}", self.path.display())))?;
        Ok(cfg)
    }

    fn table_mut(&mut self, key: &str) -> &mut Table {
        if !self.doc.get(key).is_some_and(Item::is_table) {
            self.doc[key] = Item::Table(Table::new());
        }
        self.doc[key].as_table_mut().expect("just made a table")
    }

    fn funds_mut(&mut self) -> &mut ArrayOfTables {
        if !self.doc.get("fund").is_some_and(Item::is_array_of_tables) {
            self.doc["fund"] = Item::ArrayOfTables(ArrayOfTables::new());
        }
        self.doc["fund"]
            .as_array_of_tables_mut()
            .expect("just made an array of tables")
    }
}

/// A config file moved by [`move_legacy_config`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovedConfig {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// Older versions also read `fondkoll.toml` from the folder they were started
/// in, normally the program's own. Move such a file to `to` (normally
/// [`ConfigDocument::default_path`]) once, when `to` does not exist yet:
///
/// * folders given relative to `base`, the folder the program ran in, are
///   made absolute, since that is what they meant;
/// * a `markets.toml` beside it is copied along;
/// * the old file is renamed to `fondkoll.toml.moved`, so it is clearly no
///   longer read.
///
/// Returns `None` when there was nothing to move.
pub fn move_legacy_config(from: &Path, to: &Path, base: &Path) -> Result<Option<MovedConfig>> {
    if to.exists() || !from.is_file() {
        return Ok(None);
    }
    let mut doc = ConfigDocument::open(from)?;
    for key in ["data_dir", "holdings_dir", "navs_dir"] {
        let dir = doc.doc.get(key).and_then(Item::as_str).map(PathBuf::from);
        if let Some(dir) = dir.filter(|d| d.is_relative()) {
            doc.set_dir(key, &base.join(dir).to_string_lossy());
        }
    }
    doc.path = to.to_owned();
    doc.save()?;
    let markets = from.with_file_name("markets.toml");
    let markets_to = to.with_file_name("markets.toml");
    if markets.is_file() && !markets_to.exists() {
        std::fs::copy(&markets, &markets_to)
            .map_err(|e| DataError::Config(format!("cannot copy {}: {e}", markets.display())))?;
    }
    let renamed = from.with_extension("toml.moved");
    if let Err(e) = std::fs::rename(from, &renamed) {
        tracing::warn!("cannot rename {} after moving it: {e}", from.display());
    }
    Ok(Some(MovedConfig {
        from: from.to_owned(),
        to: to.to_owned(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::FILE_NAME;

    #[test]
    fn a_config_next_to_the_program_is_moved_once() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("program");
        let appdata = dir.path().join("appdata").join("fondkoll");
        std::fs::create_dir_all(&program).unwrap();
        let from = program.join(FILE_NAME);
        let to = appdata.join(FILE_NAME);
        std::fs::write(
            &from,
            "# kept\ndata_dir = \".data\"\nnavs_dir = \"C:/navs\"\n\n[[fund]]\nisin = \"SE0000709123\"\nname = \"Tech\"\n",
        )
        .unwrap();
        std::fs::write(program.join("markets.toml"), "# markets\n").unwrap();

        let moved = move_legacy_config(&from, &to, &program).unwrap().expect("moved");
        assert_eq!(moved.to, to);
        let text = std::fs::read_to_string(&to).unwrap();
        assert!(text.contains("# kept"), "comments survive: {text}");
        let cfg = Config::load(&to).unwrap();
        assert_eq!(
            cfg.data_dir(),
            program.join(".data"),
            "relative to where the program ran"
        );
        assert_eq!(cfg.navs_dir(), PathBuf::from("C:/navs"), "absolute paths are kept");
        assert_eq!(cfg.funds.len(), 1);
        assert!(appdata.join("markets.toml").is_file());
        assert!(!from.exists());
        assert!(program.join("fondkoll.toml.moved").is_file());

        // Once: a config already in place is never replaced.
        std::fs::write(&from, "base_currency = \"USD\"\n").unwrap();
        assert_eq!(move_legacy_config(&from, &to, &program).unwrap(), None);
        assert!(from.exists());
        assert_eq!(std::fs::read_to_string(&to).unwrap(), text);
    }

    #[test]
    fn saving_writes_the_format_version_and_a_newer_one_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::fs::write(&path, "# mine\nbase_currency = \"SEK\"\n").unwrap();
        let cfg = ConfigDocument::open(&path).unwrap().save().unwrap();
        assert_eq!(cfg.version, Some(CONFIG_VERSION));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# mine") && text.contains("version = 1"), "{text}");

        let newer = format!("version = {}\n", CONFIG_VERSION + 1);
        let err = Config::from_toml(&newer).unwrap_err().to_string();
        assert!(err.contains("newer Fondkoll"), "{err}");
    }

    #[test]
    fn nothing_to_move() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join(FILE_NAME);
        assert_eq!(
            move_legacy_config(&from, &dir.path().join("to.toml"), dir.path()).unwrap(),
            None
        );
    }

    const START: &str = r#"# My funds.
base_currency = "SEK"

# Keys stay local.
[api]
openfigi_key = { env = "OPENFIGI_API_KEY" }   # raises limits

[[fund]]
isin = "SE0000709123"
name = "Ny Teknik"
valuation_point = "close 23:00 Europe/Stockholm"
[fund.ticker_overrides]
"TW0002330008" = "TSM"   # keep this
"#;

    #[test]
    fn parse_units_accepts_both_separators_and_refuses_the_rest() {
        assert_eq!(parse_units("12,4").unwrap(), Some(12.4));
        assert_eq!(parse_units(" 12.4 ").unwrap(), Some(12.4));
        assert_eq!(parse_units("1 000").unwrap(), Some(1000.0));
        assert_eq!(parse_units("1\u{a0}000,5").unwrap(), Some(1000.5));
        assert_eq!(parse_units("").unwrap(), None);
        assert_eq!(parse_units("0").unwrap(), None);
        assert!(parse_units("-5").is_err());
        assert!(parse_units("abc").is_err());
        assert!(parse_units("inf").is_err());
    }

    #[test]
    fn parse_units_reads_thousands_marks_when_they_cannot_be_decimals() {
        // Both marks: the last one is the decimal sign.
        assert_eq!(parse_units("1,234.5").unwrap(), Some(1234.5));
        assert_eq!(parse_units("1.234,5").unwrap(), Some(1234.5));
        assert_eq!(parse_units("22.315,13").unwrap(), Some(22315.13));
        // The same mark more than once: thousands.
        assert_eq!(parse_units("1,234,567").unwrap(), Some(1_234_567.0));
        assert_eq!(parse_units("1.234.567").unwrap(), Some(1_234_567.0));
        // One mark is still a decimal sign, as today.
        assert_eq!(parse_units("13,657").unwrap(), Some(13.657));
        assert_eq!(parse_units("13.657").unwrap(), Some(13.657));
        // Thousands groups must have three digits; a decimal sign comes last.
        assert!(parse_units("1,23,456").is_err());
        assert!(parse_units("1.234.5").is_err());
        assert!(parse_units("1,234.5,6").is_err());
        assert!(parse_units("1.234,567.8").is_err());
    }

    #[test]
    fn units_round_trip_through_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = doc(&dir);
        let isin: Isin = "SE0000709123".parse().unwrap();
        d.set_units(&isin, Some(12.4)).unwrap();
        let cfg = d.save().unwrap();
        assert_eq!(cfg.funds[0].units, Some(12.4));
        assert_eq!(FundEntry::from_config(&cfg.funds[0]).units, "12.4");
        let text = std::fs::read_to_string(d.path()).unwrap();
        assert!(text.contains("units = 12.4"), "{text}");
        assert!(text.contains("# keep this"));
        d.set_units(&isin, None).unwrap();
        let cfg = d.save().unwrap();
        assert_eq!(cfg.funds[0].units, None);
        assert!(!std::fs::read_to_string(d.path()).unwrap().contains("units"));
    }

    #[test]
    fn set_units_on_a_missing_fund_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = doc(&dir);
        assert!(d.set_units(&"SE0000538944".parse().unwrap(), Some(1.0)).is_err());
    }

    #[test]
    fn units_in_the_fund_form_are_checked_and_written() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = doc(&dir);
        let mut f = FundEntry::from_config(&d.config().unwrap().funds[0]);
        f.units = "abc".into();
        assert!(f.check().unwrap_err().starts_with("units: "));
        f.units = "3,5".into();
        d.upsert_fund(&f, None).unwrap();
        assert_eq!(d.save().unwrap().funds[0].units, Some(3.5));
    }

    fn doc(dir: &tempfile::TempDir) -> ConfigDocument {
        let path = dir.path().join("fondkoll.toml");
        std::fs::write(&path, START).unwrap();
        ConfigDocument::open(&path).unwrap()
    }

    #[test]
    fn edits_keep_comments_and_unmanaged_keys() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = doc(&dir);
        d.set_refresh_seconds(30);
        let mut f = FundEntry::from_config(&d.config().unwrap().funds[0]);
        f.name = "Swedbank Robur Ny Teknik A".into();
        f.nav = Some(vec!["avanza".into()]);
        d.upsert_fund(&f, None).unwrap();
        d.upsert_fund(
            &FundEntry {
                isin: "se0000538944".into(),
                name: "Swedbank Robur Technology A".into(),
                nav_currency: "sek".into(),
                ..FundEntry::default()
            },
            None,
        )
        .unwrap();
        let cfg = d.save().unwrap();

        let text = std::fs::read_to_string(d.path()).unwrap();
        for kept in ["# My funds.", "# Keys stay local.", "# raises limits", "# keep this"] {
            assert!(text.contains(kept), "lost {kept:?} in\n{text}");
        }
        assert_eq!(cfg.refresh_seconds, 30);
        assert_eq!(cfg.funds.len(), 2);
        assert_eq!(cfg.funds[0].name, "Swedbank Robur Ny Teknik A");
        assert_eq!(cfg.funds[0].nav.as_deref(), Some(&["avanza".to_string()][..]));
        assert_eq!(cfg.funds[0].ticker_overrides.len(), 1);
        assert_eq!(cfg.funds[1].isin.as_str(), "SE0000538944");
        assert_eq!(cfg.funds[1].nav_currency, Some(Currency::SEK));
        assert_eq!(cfg.path.as_deref(), Some(d.path()));
    }

    #[test]
    fn set_language_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = doc(&dir);
        d.set_language(crate::Language::Sv);
        let cfg = d.save().unwrap();
        assert_eq!(cfg.language, crate::Language::Sv);
        let text = std::fs::read_to_string(d.path()).unwrap();
        assert!(text.contains("language = \"sv\""), "{text}");
        assert_eq!(
            ConfigDocument::open(d.path()).unwrap().config().unwrap().language,
            crate::Language::Sv
        );
    }

    #[test]
    fn alerts_are_set_and_turned_off() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = doc(&dir);
        d.set_alerts(Some(2.0), None);
        let cfg = d.save().unwrap();
        assert_eq!(cfg.alerts.estimate_move, Some(2.0));
        assert_eq!(cfg.alerts.nav_difference, None);
        d.set_alerts(None, Some(1.5));
        let cfg = d.config().unwrap();
        assert_eq!((cfg.alerts.estimate_move, cfg.alerts.nav_difference), (None, Some(1.5)));
    }

    #[test]
    fn mappings_replace_entries_and_keep_comments() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fondkoll.toml");
        std::fs::write(
            &path,
            "# Proxies per country.\n[country_proxies]\nSE = [\"^OMX\"]\n\n# ADRs.\n[alt_listings]\n# \"JP3633400001\" = \"TM\"\n",
        )
        .unwrap();
        let mut d = ConfigDocument::open(&path).unwrap();
        let entry = |k: &str, v: &[&str]| (k.to_owned(), v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
        d.set_mapping(
            "country_proxies",
            &[entry("JP", &["NIY=F", "EWJ"]), entry("default", &["ACWI"])],
        );
        d.set_mapping("alt_listings", &[entry("JP3633400001", &["TM"])]);
        d.set_mapping("ticker_overrides", &[]);
        let cfg = d.save().unwrap();
        assert_eq!(cfg.country_proxies.len(), 2);
        assert!(!cfg.country_proxies.contains_key("SE"));
        assert_eq!(cfg.country_proxies["JP"].len(), 2);
        assert_eq!(cfg.alt_listings["JP3633400001"].as_str(), "TM");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("# Proxies per country.") && text.contains("# ADRs."),
            "{text}"
        );
        assert!(!text.contains("ticker_overrides"), "{text}");
    }

    #[test]
    fn funds_are_reordered_with_their_sub_tables() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fondkoll.toml");
        let text = "base_currency = \"SEK\"\n\n# The tech fund.\n[[fund]]\nisin = \"SE0000538944\"\nname = \"Tech\"\n\n[fund.ticker_overrides]\n\"TW0002330008\" = \"TSM\"\n\n[[fund]]\nisin = \"SE0000709123\"\nname = \"Ny Teknik\"\n\n[[fund]]\nisin = \"US4642872000\"\nname = \"IVV\"\n\n[alerts]\nestimate_move = 2.0\n";
        std::fs::write(&path, text).unwrap();
        let mut d = ConfigDocument::open(&path).unwrap();
        d.order_funds(&["SE0000709123".into(), "SE0000538944".into()]);
        let cfg = d.save().unwrap();
        let order: Vec<String> = cfg.funds.iter().map(|f| f.name.clone()).collect();
        assert_eq!(order, ["Ny Teknik", "Tech", "IVV"]);
        assert_eq!(cfg.funds[1].ticker_overrides.len(), 1);
        assert!(cfg.funds[0].ticker_overrides.is_empty());
        assert_eq!(cfg.alerts.estimate_move, Some(2.0));
        let out = std::fs::read_to_string(&path).unwrap();
        assert!(
            out.contains("# The tech fund.\n[[fund]]\nisin = \"SE0000538944\""),
            "{out}"
        );
    }

    #[test]
    fn benchmarks_are_set_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = doc(&dir);
        d.set_benchmarks(&["^OMX".into(), "ACWI".into()]);
        let cfg = d.save().unwrap();
        let shown: Vec<String> = cfg.benchmarks.iter().map(ToString::to_string).collect();
        assert_eq!(shown, ["^OMX", "ACWI"]);
        // Still a top-level key, not inside the last table.
        assert!(cfg.funds[0].ticker_overrides.len() == 1);
        d.set_benchmarks(&[]);
        assert!(d.config().unwrap().benchmarks.is_empty());
        assert!(!d.text().contains("benchmarks"));
    }

    #[test]
    fn credentials_and_removal() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = doc(&dir);
        assert_eq!(d.credential(CredentialKey::OpenFigi).env, "OPENFIGI_API_KEY");
        d.set_credential(
            CredentialKey::SecUserAgent,
            &CredentialEntry {
                env: String::new(),
                value: "Test User test@example.org".into(),
            },
        );
        d.set_credential(CredentialKey::OpenFigi, &CredentialEntry::default());
        assert!(d.remove_fund("SE0000709123"));
        assert!(!d.remove_fund("SE0000709123"));
        let cfg = d.config().unwrap();
        assert!(cfg.funds.is_empty());
        assert_eq!(
            cfg.api.sec_user_agent.value.as_deref(),
            Some("Test User test@example.org")
        );
        assert!(cfg.api.openfigi_key.env.is_none());
    }

    #[test]
    fn invalid_entries_are_refused_and_nothing_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = doc(&dir);
        let bad = FundEntry {
            isin: "SE0000000001".into(),
            name: "Bad".into(),
            ..FundEntry::default()
        };
        assert!(d.upsert_fund(&bad, None).is_err());
        let bad_vp = FundEntry {
            isin: "SE0000538944".into(),
            name: "Tech".into(),
            valuation_point: "noon".into(),
            ..FundEntry::default()
        };
        assert!(bad_vp.check().unwrap_err().contains("valuation point"));
        d.set_refresh_seconds(5); // below the minimum
        assert!(d.save().is_err());
        assert_eq!(std::fs::read_to_string(d.path()).unwrap(), START);
    }

    #[test]
    fn new_file_in_new_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("fondkoll.toml");
        let mut d = ConfigDocument::open(&path).unwrap();
        d.set_base_currency(Currency::EUR);
        d.upsert_fund(
            &FundEntry {
                isin: "SE0000538944".into(),
                name: "Tech".into(),
                ..FundEntry::default()
            },
            None,
        )
        .unwrap();
        let cfg = d.save().unwrap();
        assert_eq!(cfg.base_currency, Currency::EUR);
        assert!(path.is_file());
    }

    #[test]
    fn fresher_weights_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = doc(&dir);
        d.set_fresher_weights(false);
        let mut entry = FundEntry::from_config(&d.config().unwrap().funds[0]);
        entry.fresher_weights = Some(true);
        d.upsert_fund(&entry, None).unwrap();
        let cfg = d.save().unwrap();
        assert!(!cfg.defaults.fresher_weights);
        assert_eq!(cfg.funds[0].fresher_weights, Some(true));
        assert_eq!(FundEntry::from_config(&cfg.funds[0]).fresher_weights, Some(true));
        assert!(std::fs::read_to_string(d.path()).unwrap().contains("# keep this"));

        entry.fresher_weights = None;
        d.upsert_fund(&entry, None).unwrap();
        let cfg = d.save().unwrap();
        assert_eq!(cfg.funds[0].fresher_weights, None);
        let text = std::fs::read_to_string(d.path()).unwrap();
        assert_eq!(
            text.matches("fresher_weights").count(),
            1,
            "only the default is left: {text}"
        );
    }
}
