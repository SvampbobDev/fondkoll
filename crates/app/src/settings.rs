//! The settings window: funds, general options, default sources and API
//! credentials. Changes are written back into `fondkoll.toml` (keeping its
//! comments) and the engine restarts with them.

use std::collections::BTreeMap;
use std::path::PathBuf;

use eframe::egui::{self, Color32, RichText, Ui};
use fondkoll_core::{Candidate, Currency, Isin};
use fondkoll_data::secrets::{self, SecretStore};
use fondkoll_data::{Config, ConfigDocument, CredentialEntry, CredentialKey, FundEntry, parse_units};
use fondkoll_engine::EngineHandle;

use crate::i18n::{LANGUAGES, Language, language};
use crate::lookup::Lookup;
use crate::owned::{AmountKind, preview_in, to_units, units_text};

const MUTED: Color32 = Color32::from_gray(150);
const RED: Color32 = Color32::from_rgb(235, 90, 90);
const GREEN: Color32 = Color32::from_rgb(80, 200, 120);

const CURRENCIES: [&str; 10] = ["SEK", "EUR", "USD", "NOK", "DKK", "GBP", "CHF", "JPY", "CAD", "AUD"];

/// Holdings and official price sources, for the help text.
const HOLDINGS_SOURCES: &[&str] = &["fi_se", "sec_nport", "manual", "avanza", "proxy"];
const NAV_SOURCES: &[&str] = &["avanza", "yahoo", "manual"];

/// What a holdings source is, for the help text.
fn holdings_source_help(id: &str) -> String {
    match id {
        "fi_se" => t!("settings-src-fi-se"),
        "sec_nport" => t!("settings-src-sec-nport"),
        "manual" => t!("settings-src-manual-holdings"),
        "avanza" => t!("settings-src-avanza-holdings"),
        "proxy" => t!("settings-src-proxy"),
        _ => String::new(),
    }
}

/// What an official price source is, for the help text.
fn nav_source_help(id: &str) -> String {
    match id {
        "avanza" => t!("settings-src-avanza-navs"),
        "yahoo" => t!("settings-src-yahoo"),
        "manual" => t!("settings-src-manual-navs"),
        _ => String::new(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Funds,
    General,
    Sources,
    Mappings,
    Keys,
}

/// The mapping tables in the Symbol mappings tab, by config key, in order.
const MAPPINGS: [&str; 3] = ["country_proxies", "alt_listings", "ticker_overrides"];

/// A mapping table's title, what its key is, what its value is, and what
/// the table does.
fn mapping_texts(table: &str) -> [String; 4] {
    match table {
        "country_proxies" => [
            t!("settings-map-proxies"),
            t!("settings-map-proxies-key"),
            t!("settings-map-proxies-value"),
            t!("settings-map-proxies-help"),
        ],
        "alt_listings" => [
            t!("settings-map-alt"),
            t!("settings-map-alt-key"),
            t!("settings-map-alt-value"),
            t!("settings-map-alt-help"),
        ],
        _ => [
            t!("settings-map-tickers"),
            t!("settings-map-tickers-key"),
            t!("settings-map-tickers-value"),
            t!("settings-map-tickers-help"),
        ],
    }
}

/// One row of a mapping table as edited: the value is a comma-separated
/// list for country proxies.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Mapping {
    key: String,
    value: String,
}

/// A fund being added or edited.
#[derive(Debug, Clone)]
struct FundEditor {
    entry: FundEntry,
    /// Index in the list when editing an existing fund.
    index: Option<usize>,
    default_holdings: bool,
    holdings: String,
    default_nav: bool,
    nav: String,
    proxies: String,
    source_keys: String,
    note: Option<String>,
    error: Option<String>,
    /// Whether the amount you own is typed as units or as money.
    units_kind: AmountKind,
    /// What one unit is worth in your currency (for an amount in money).
    unit_price: Option<f64>,
    /// Your currency (Show results in), for the amount.
    base: Currency,
}

impl FundEditor {
    fn new(mut entry: FundEntry, index: Option<usize>, note: Option<String>) -> Self {
        if let Ok(Some(u)) = parse_units(&entry.units) {
            entry.units = units_text(language(), u);
        }
        FundEditor {
            default_holdings: entry.holdings.is_none(),
            holdings: entry.holdings.as_deref().map(join).unwrap_or_default(),
            default_nav: entry.nav.is_none(),
            nav: entry.nav.as_deref().map(join).unwrap_or_default(),
            proxies: join(&entry.proxies),
            source_keys: entry
                .source_keys
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(", "),
            entry,
            index,
            note,
            error: None,
            units_kind: AmountKind::Units,
            unit_price: None,
            base: Currency::SEK,
        }
    }

    /// The entry with the text fields applied, or what is wrong.
    fn finish(&self) -> Result<FundEntry, String> {
        let mut e = self.entry.clone();
        e.holdings = (!self.default_holdings).then(|| split(&self.holdings));
        e.nav = (!self.default_nav).then(|| split(&self.nav));
        e.proxies = split(&self.proxies);
        let mut keys = BTreeMap::new();
        for pair in split(&self.source_keys) {
            let Some((k, v)) = pair.split_once('=') else {
                return Err(t!("settings-err-source-key", pair = pair.as_str()));
            };
            keys.insert(k.trim().to_owned(), v.trim().to_owned());
        }
        e.source_keys = keys;
        let units = to_units(&self.entry.units, self.units_kind, self.unit_price).map_err(|err| err.text())?;
        e.units = units.map(|u| u.to_string()).unwrap_or_default();
        e.check()?;
        Ok(e)
    }
}

/// Everything the window edits, loaded from the file when it opens.
#[derive(Debug)]
struct Draft {
    doc: ConfigDocument,
    base_currency: String,
    language: Language,
    refresh_seconds: u64,
    benchmarks: String,
    /// Alert thresholds in percent; `None` is off.
    alert_move: Option<f64>,
    alert_nav: Option<f64>,
    data_dir: String,
    holdings_dir: String,
    navs_dir: String,
    holdings_order: String,
    nav_order: String,
    /// Re-weight filings' largest holdings to Avanza's newer weights.
    fresher_weights: bool,
    credentials: Vec<(CredentialKey, CredentialEntry)>,
    /// Rows of each table in `MAPPINGS`, in the same order.
    mappings: [Vec<Mapping>; 3],
    /// Funds with the ISIN they had in the file (`None` for new ones).
    funds: Vec<(FundEntry, Option<String>)>,
    removed: Vec<String>,
    defaults: Config,
}

impl Draft {
    fn load(path: PathBuf) -> Result<Self, String> {
        Self::from_doc(ConfigDocument::open(&path).map_err(|e| e.to_string())?)
    }

    fn from_doc(doc: ConfigDocument) -> Result<Self, String> {
        let cfg = doc.config().map_err(|e| e.to_string())?;
        let dir = |p: &Option<PathBuf>| p.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        Ok(Draft {
            base_currency: cfg.base_currency.to_string(),
            language: cfg.language,
            refresh_seconds: cfg.refresh_seconds,
            benchmarks: cfg
                .benchmarks
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", "),
            alert_move: cfg.alerts.estimate_move,
            alert_nav: cfg.alerts.nav_difference,
            data_dir: dir(&cfg.data_dir),
            holdings_dir: dir(&cfg.holdings_dir),
            navs_dir: dir(&cfg.navs_dir),
            holdings_order: join(&cfg.defaults.holdings),
            nav_order: join(&cfg.defaults.nav),
            fresher_weights: cfg.defaults.fresher_weights,
            credentials: {
                // A value in the file wins (it is newer); else the stored one.
                let store = secrets::store_for(Some(doc.path()));
                CredentialKey::ALL
                    .iter()
                    .map(|k| {
                        let mut c = doc.credential(*k);
                        if c.value.trim().is_empty()
                            && let Some(v) = store.as_ref().and_then(|s| s.get(*k))
                        {
                            c.value = v;
                        }
                        (*k, c)
                    })
                    .collect()
            },
            mappings: [
                cfg.country_proxies
                    .iter()
                    .map(|(k, v)| Mapping {
                        key: k.clone(),
                        value: v.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "),
                    })
                    .collect(),
                rows(&cfg.alt_listings),
                rows(&cfg.ticker_overrides),
            ],
            funds: cfg
                .funds
                .iter()
                .map(|f| (FundEntry::from_config(f), Some(f.isin.to_string())))
                .collect(),
            removed: Vec::new(),
            defaults: cfg,
            doc,
        })
    }

    /// Take in a fund that something else (the quick search) saved to the
    /// file while this draft was open, keeping the draft's own edits.
    /// Saving the draft then keeps the fund.
    fn take_added(&mut self, isin: &Isin) -> Result<(), String> {
        let file = ConfigDocument::open(self.doc.path())
            .and_then(|d| d.config())
            .map_err(|e| e.to_string())?;
        let Some(f) = file.funds.iter().find(|f| f.isin == *isin) else {
            return Ok(());
        };
        let entry = FundEntry::from_config(f);
        self.doc.upsert_fund(&entry, None).map_err(|e| e.to_string())?;
        let listed = self
            .funds
            .iter()
            .any(|(e, _)| e.isin.trim().eq_ignore_ascii_case(isin.as_str()));
        if !listed {
            self.funds.push((entry, Some(isin.to_string())));
        }
        Ok(())
    }

    /// Take in an amount you own that something else (the fund's header)
    /// saved to the file while this draft was open, keeping the draft's own
    /// edits. Saving the draft then keeps it.
    fn take_units(&mut self, isin: &Isin, units: Option<f64>) {
        if let Err(e) = self.doc.set_units(isin, units) {
            tracing::warn!(error = %e, "could not take the new amount into the open settings");
        }
        let text = units.map(|u| u.to_string()).unwrap_or_default();
        for (entry, original) in &mut self.funds {
            if original
                .as_deref()
                .is_some_and(|o| o.eq_ignore_ascii_case(isin.as_str()))
            {
                entry.units = text.clone();
            }
        }
    }

    /// Apply what changed to a copy of the document and save it. Settings
    /// left as they were are not written, so the file stays as small as the
    /// user made it.
    fn save(&self) -> Result<Config, String> {
        let was = Draft::from_doc(self.doc.clone())?;
        let mut doc = self.doc.clone();
        if self.base_currency != was.base_currency {
            let base: Currency = self
                .base_currency
                .trim()
                .parse()
                .map_err(|e: fondkoll_core::CoreError| t!("settings-err-base-currency", error = e.to_string()))?;
            doc.set_base_currency(base);
        }
        if self.language != was.language {
            doc.set_language(self.language);
        }
        if self.refresh_seconds != was.refresh_seconds {
            doc.set_refresh_seconds(self.refresh_seconds);
        }
        if (self.alert_move, self.alert_nav) != (was.alert_move, was.alert_nav) {
            doc.set_alerts(self.alert_move, self.alert_nav);
        }
        if split(&self.benchmarks) != split(&was.benchmarks) {
            doc.set_benchmarks(&split(&self.benchmarks));
        }
        for (key, now, before) in [
            ("data_dir", &self.data_dir, &was.data_dir),
            ("holdings_dir", &self.holdings_dir, &was.holdings_dir),
            ("navs_dir", &self.navs_dir, &was.navs_dir),
        ] {
            if now != before {
                doc.set_dir(key, now);
            }
        }
        if split(&self.holdings_order) != split(&was.holdings_order) || split(&self.nav_order) != split(&was.nav_order)
        {
            doc.set_default_sources(&split(&self.holdings_order), &split(&self.nav_order));
        }
        if self.fresher_weights != was.fresher_weights {
            doc.set_fresher_weights(self.fresher_weights);
        }
        let store = secrets::store_for(Some(doc.path()));
        for ((k, c), (_, before)) in self.credentials.iter().zip(&was.credentials) {
            if c != before {
                doc.set_credential(*k, c);
                if let Some(s) = &store
                    && c.value.trim().is_empty()
                {
                    s.delete(*k).map_err(|e| e.to_string())?;
                }
            }
        }
        // Keys go to Windows Credential Manager, not into the file.
        if let Some(s) = &store {
            secrets::move_values_to_store(&mut doc, s).map_err(|e| e.to_string())?;
        }
        for (i, table) in MAPPINGS.iter().enumerate() {
            let list = *table == "country_proxies";
            let [title, ..] = mapping_texts(table);
            let now = mapping_entries(&self.mappings[i], list).map_err(|e| format!("{title}: {e}"))?;
            if now != mapping_entries(&was.mappings[i], list).unwrap_or_default() {
                doc.set_mapping(table, &now);
            }
        }
        for isin in &self.removed {
            doc.remove_fund(isin);
        }
        for (f, original) in &self.funds {
            let unchanged = was.funds.iter().any(|(w, o)| o.is_some() && o == original && w == f);
            if !unchanged {
                doc.upsert_fund(f, original.as_deref())
                    .map_err(|e| format!("{}: {e}", f.name))?;
            }
        }
        let order = |funds: &[(FundEntry, Option<String>)]| -> Vec<String> {
            funds.iter().map(|(f, _)| f.isin.trim().to_uppercase()).collect()
        };
        let wanted = order(&self.funds);
        let kept: Vec<String> = order(&was.funds).into_iter().filter(|i| wanted.contains(i)).collect();
        // New funds are appended; only a moved fund needs the order written.
        if !wanted.starts_with(&kept) {
            doc.order_funds(&wanted);
        }
        doc.save().map_err(|e| e.to_string())
    }
}

#[derive(Debug, Default)]
pub struct Settings {
    pub open: bool,
    tab: Option<Tab>,
    draft: Option<Draft>,
    load_error: Option<String>,
    editor: Option<FundEditor>,
    search: String,
    lookup: Lookup,
    show_secrets: bool,
    message: Option<(bool, String)>,
}

impl Settings {
    /// Open the window on the Funds tab with an empty fund form, for a fund
    /// the quick search cannot find.
    pub fn open_manual_entry(&mut self, engine: &EngineHandle) {
        self.open(engine);
        self.tab = Some(Tab::Funds);
        if self.draft.is_some() {
            self.editor = Some(FundEditor::new(FundEntry::default(), None, None));
        }
    }

    /// The quick search saved fund `isin`: show it here too, if the window
    /// is open, without dropping edits not yet saved.
    pub fn fund_added(&mut self, engine: &EngineHandle, isin: &Isin) {
        if !self.open {
            return;
        }
        let taken = self.draft.as_mut().map(|d| d.take_added(isin));
        if !matches!(taken, Some(Ok(()))) {
            if let Some(Err(e)) = taken {
                tracing::warn!(error = %e, "could not add the new fund to the open settings; reloading them");
            }
            self.open(engine);
        }
    }

    /// The fund's header saved how much of `isin` you own: take it in, if the
    /// window is open, without dropping edits not yet saved.
    pub fn units_saved(&mut self, isin: &Isin, units: Option<f64>) {
        if let Some(d) = self.draft.as_mut().filter(|_| self.open) {
            d.take_units(isin, units);
        }
    }

    /// Open the window, reading the config the engine runs with.
    pub fn open(&mut self, engine: &EngineHandle) {
        let path = engine
            .config()
            .path
            .clone()
            .unwrap_or_else(ConfigDocument::default_path);
        self.reload(path);
        self.open = true;
    }

    /// Write a valuation point and FX fixing into fund `isin`'s settings
    /// and restart the engine with them.
    pub fn apply_valuation(&mut self, engine: &EngineHandle, isin: &Isin, c: &Candidate) -> Result<(), String> {
        let path = engine
            .config()
            .path
            .clone()
            .unwrap_or_else(ConfigDocument::default_path);
        let mut doc = ConfigDocument::open(&path).map_err(|e| e.to_string())?;
        let cfg = doc.config().map_err(|e| e.to_string())?;
        let fund = cfg.funds.iter().find(|f| f.isin == *isin).ok_or_else(|| {
            t!(
                "settings-fund-gone",
                isin = isin.to_string(),
                path = path.display().to_string()
            )
        })?;
        let mut entry = FundEntry::from_config(fund);
        entry.valuation_point = c.valuation.to_string();
        entry.fx_fixing = c.fx_fixing.map(|f| f.to_string()).unwrap_or_default();
        doc.upsert_fund(&entry, Some(isin.as_str()))
            .map_err(|e| e.to_string())?;
        let cfg = doc.save().map_err(|e| e.to_string())?;
        engine.reload(cfg, Some(format!("Config: {}", path.display())));
        if self.open {
            self.reload(path);
        }
        Ok(())
    }

    fn reload(&mut self, path: PathBuf) {
        self.editor = None;
        self.message = None;
        match Draft::load(path) {
            Ok(d) => {
                self.draft = Some(d);
                self.load_error = None;
            }
            Err(e) => {
                self.draft = None;
                self.load_error = Some(e);
            }
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, engine: &EngineHandle) {
        if !self.open {
            return;
        }
        let mut open = true;
        egui::Window::new(t!("settings-title"))
            .id(egui::Id::unique("settings_window"))
            .open(&mut open)
            .default_size([760.0, 580.0])
            .collapsible(false)
            .show(ctx, |ui| self.body(ui, engine));
        self.open &= open;
    }

    fn body(&mut self, ui: &mut Ui, engine: &EngineHandle) {
        if let Some(e) = &self.load_error {
            ui.label(RichText::new(t!("settings-cannot-edit", error = e.as_str())).color(RED));
            ui.label(t!("settings-fix-file"));
            return;
        }
        let Some(draft) = self.draft.as_mut() else { return };
        let tab = self.tab.get_or_insert(Tab::Funds);
        ui.horizontal(|ui| {
            for (t, label) in [
                (Tab::Funds, t!("settings-tab-funds")),
                (Tab::General, t!("settings-tab-general")),
                (Tab::Sources, t!("settings-tab-sources")),
                (Tab::Mappings, t!("settings-tab-mappings")),
                (Tab::Keys, t!("settings-tab-keys")),
            ] {
                ui.selectable_value(tab, t, label);
            }
        });
        ui.separator();
        let tab = *tab;
        if let Some(ed) = self.editor.as_mut() {
            let isin = ed.entry.isin.trim().to_owned();
            ed.unit_price = engine
                .snapshot()
                .funds
                .iter()
                .find(|f| f.isin.as_str().eq_ignore_ascii_case(&isin))
                .and_then(|f| f.unit_price);
            ed.base = engine.config().base_currency;
        }
        egui::ScrollArea::vertical()
            .max_height(ui.available_height() - 70.0)
            .auto_shrink([false, true])
            .show(ui, |ui| match tab {
                Tab::Funds => funds_tab(
                    ui,
                    draft,
                    &mut self.editor,
                    &mut self.search,
                    &self.lookup,
                    &mut self.message,
                ),
                Tab::General => general_tab(ui, draft),
                Tab::Sources => sources_tab(ui, draft),
                Tab::Mappings => mappings_tab(ui, draft),
                Tab::Keys => keys_tab(ui, draft, &mut self.show_secrets),
            });
        ui.separator();
        let path = draft.doc.path().to_owned();
        let editing = self.editor.is_some();
        let (mut save, mut discard) = (false, false);
        ui.horizontal(|ui| {
            save = ui
                .add_enabled(!editing, egui::Button::new(t!("settings-save")))
                .on_disabled_hover_text(t!("settings-save-disabled"))
                .clicked();
            discard = ui.button(t!("settings-discard")).clicked();
            if ui
                .button(t!("settings-show-file"))
                .on_hover_text(t!("settings-show-file-hover"))
                .clicked()
            {
                reveal(&path);
            }
        });
        if save {
            match draft.save() {
                Ok(cfg) => {
                    // Word the note below in the language just saved.
                    crate::i18n::set_language(cfg.language);
                    engine.reload(cfg, Some(format!("Config: {}", path.display())));
                    self.reload(path.clone());
                    self.message = Some((true, t!("settings-saved", path = path.display().to_string())));
                }
                Err(e) => self.message = Some((false, e)),
            }
        } else if discard {
            self.reload(path.clone());
        }
        match &self.message {
            Some((true, m)) => ui.label(RichText::new(m).color(GREEN)),
            Some((false, m)) => ui.label(RichText::new(m).color(RED)),
            None => ui.label(RichText::new(path.display().to_string()).small().color(MUTED)),
        };
    }
}

fn funds_tab(
    ui: &mut Ui,
    draft: &mut Draft,
    editor: &mut Option<FundEditor>,
    search: &mut String,
    lookup: &Lookup,
    message: &mut Option<(bool, String)>,
) {
    // A fund picked from the search opens in the editor.
    if let Some(picked) = {
        let mut s = lookup.state.lock().expect("lookup lock");
        s.picked.take().map(|p| (p, s.note.take()))
    } {
        let (entry, note) = picked;
        if draft
            .funds
            .iter()
            .any(|(f, _)| f.isin.eq_ignore_ascii_case(&entry.isin))
        {
            *message = Some((false, t!("settings-already-listed", name = entry.name.as_str())));
        } else {
            *editor = Some(FundEditor::new(entry, None, note));
        }
    }

    if let Some(ed) = editor.as_mut() {
        let done = fund_editor(ui, ed);
        match done {
            Some(true) => match ed.finish() {
                Ok(entry) => {
                    match ed.index {
                        Some(i) => draft.funds[i].0 = entry,
                        None => {
                            draft.funds.push((entry, None));
                            search.clear();
                            lookup.state.lock().expect("lookup lock").hits.clear();
                        }
                    }
                    *editor = None;
                    *message = Some((true, t!("settings-click-save")));
                }
                Err(e) => ed.error = Some(e),
            },
            Some(false) => *editor = None,
            None => {}
        }
        return;
    }

    ui.label(RichText::new(t!("settings-your-funds")).strong());
    if draft.funds.is_empty() {
        ui.label(RichText::new(t!("settings-no-funds")).color(MUTED));
    }
    let mut edit = None;
    let mut remove = None;
    let mut swap = None;
    let count = draft.funds.len();
    egui::Grid::new("settings_funds")
        .striped(true)
        .spacing([14.0, 4.0])
        .show(ui, |ui| {
            for h in [
                t!("settings-col-fund"),
                "ISIN".to_owned(),
                t!("settings-col-currency"),
                t!("settings-valuation"),
                String::new(),
            ] {
                ui.label(RichText::new(h).small().color(MUTED));
            }
            ui.end_row();
            for (i, (f, _)) in draft.funds.iter().enumerate() {
                ui.label(&f.name);
                ui.label(&f.isin);
                ui.label(if f.nav_currency.is_empty() {
                    draft.base_currency.clone()
                } else {
                    f.nav_currency.clone()
                });
                ui.label(if f.valuation_point.is_empty() {
                    t!("settings-default-valuation")
                } else {
                    f.valuation_point.clone()
                });
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(i > 0, egui::Button::new("↑").small())
                        .on_hover_text(t!("settings-move-up"))
                        .clicked()
                    {
                        swap = Some((i - 1, i));
                    }
                    if ui
                        .add_enabled(i + 1 < count, egui::Button::new("↓").small())
                        .on_hover_text(t!("settings-move-down"))
                        .clicked()
                    {
                        swap = Some((i, i + 1));
                    }
                    if ui.small_button(t!("settings-edit")).clicked() {
                        edit = Some(i);
                    }
                    if ui.small_button(t!("settings-remove")).clicked() {
                        remove = Some(i);
                    }
                });
                ui.end_row();
            }
        });
    if let Some((a, b)) = swap {
        draft.funds.swap(a, b);
    }
    if let Some(i) = edit {
        *editor = Some(FundEditor::new(draft.funds[i].0.clone(), Some(i), None));
    }
    if let Some(i) = remove {
        let (f, original) = draft.funds.remove(i);
        if let Some(isin) = original {
            draft.removed.push(isin);
        }
        *message = Some((true, t!("settings-removed", name = f.name.as_str())));
    }

    ui.add_space(12.0);
    ui.label(RichText::new(t!("settings-add-fund")).strong());
    ui.label(RichText::new(t!("settings-add-fund-help")).color(MUTED));
    let state = lookup.state.lock().expect("lookup lock");
    let busy = state.busy;
    let hits = state.hits.clone();
    let error = state.error.clone();
    drop(state);
    ui.horizontal(|ui| {
        let field = ui.add(
            egui::TextEdit::singleline(search)
                .hint_text(t!("settings-search-hint"))
                .desired_width(320.0),
        );
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if (ui
            .add_enabled(!busy, egui::Button::new(t!("settings-search")))
            .clicked()
            || enter)
            && !search.trim().is_empty()
        {
            lookup.state.lock().expect("lookup lock").hits.clear();
            lookup.search(ui.ctx(), search.trim().to_owned());
        }
        if ui.button(t!("settings-enter-manually")).clicked() {
            *editor = Some(FundEditor::new(FundEntry::default(), None, None));
        }
        if busy {
            ui.spinner();
        }
    });
    if let Some(e) = error {
        ui.label(RichText::new(e).color(RED));
    }
    for hit in hits {
        if ui
            .add_enabled(!busy, egui::Button::new(&hit.name))
            .on_hover_text(t!("settings-pick-hover"))
            .clicked()
        {
            lookup.pick(ui.ctx(), hit);
        }
    }
}

/// The fund editor. `Some(true)` when done, `Some(false)` when cancelled.
fn fund_editor(ui: &mut Ui, ed: &mut FundEditor) -> Option<bool> {
    let title = if ed.index.is_some() {
        t!("settings-edit-fund")
    } else {
        t!("settings-new-fund")
    };
    ui.label(RichText::new(title).strong());
    egui::Grid::new("fund_editor")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("ISIN");
            ui.add(egui::TextEdit::singleline(&mut ed.entry.isin).desired_width(200.0));
            ui.end_row();
            ui.label(t!("settings-name"));
            ui.add(egui::TextEdit::singleline(&mut ed.entry.name).desired_width(360.0));
            ui.end_row();
            ui.label(t!("settings-fund-currency"));
            currency_combo(ui, "fund_ccy", &mut ed.entry.nav_currency, true);
            ui.end_row();
            ui.label(t!("settings-valuation"));
            ui.vertical(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut ed.entry.valuation_point)
                        .hint_text("16:00 Europe/Stockholm")
                        .desired_width(260.0),
                );
                ui.horizontal(|ui| {
                    // Offer both kinds in the fund's own time zone.
                    let tz = ed
                        .entry
                        .valuation_point
                        .split_whitespace()
                        .last()
                        .filter(|z| z.contains('/'))
                        .unwrap_or("Europe/Stockholm")
                        .to_owned();
                    for vp in [format!("16:00 {tz}"), format!("close 23:00 {tz}")] {
                        if ui.small_button(&vp).clicked() {
                            ed.entry.valuation_point = vp;
                        }
                    }
                });
                ui.label(RichText::new(t!("settings-valuation-help")).small().color(MUTED));
            });
            ui.end_row();
            ui.label(t!("settings-hedged"));
            ui.checkbox(&mut ed.entry.hedged, t!("settings-hedged-check"));
            ui.end_row();
            ui.label(t!("settings-fund-units"));
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut ed.entry.units).desired_width(110.0));
                ui.selectable_value(&mut ed.units_kind, AmountKind::Units, t!("owned-kind-units"));
                let base = crate::locale::currency_word(ed.base);
                let money = ui.add_enabled(
                    ed.unit_price.is_some(),
                    egui::Button::selectable(ed.units_kind == AmountKind::Money, base),
                );
                if money.clicked() {
                    ed.units_kind = AmountKind::Money;
                }
                money.on_disabled_hover_text(t!("owned-no-price"));
                if let Some(p) = preview_in(language(), &ed.entry.units, ed.units_kind, ed.unit_price, ed.base) {
                    ui.label(RichText::new(p).color(MUTED));
                }
            });
            ui.end_row();
        });
    if let Some(n) = &ed.note {
        ui.label(RichText::new(n).small().color(MUTED));
    }
    egui::CollapsingHeader::new(t!("settings-advanced"))
        .id_salt("fund_editor_advanced")
        .show(ui, |ui| {
            egui::Grid::new("fund_editor_adv")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.label(t!("settings-calendar"));
                    ui.add(
                        egui::TextEdit::singleline(&mut ed.entry.calendar)
                            .hint_text(t!("settings-calendar-hint"))
                            .desired_width(200.0),
                    );
                    ui.end_row();
                    ui.label(t!("settings-fx-fixing"));
                    ui.add(
                        egui::TextEdit::singleline(&mut ed.entry.fx_fixing)
                            .hint_text(t!("settings-fx-fixing-hint"))
                            .desired_width(260.0),
                    )
                    .on_hover_text(t!("settings-fx-fixing-hover"));
                    ui.end_row();
                    ui.label(t!("settings-holdings-sources"));
                    order_field(ui, &mut ed.default_holdings, &mut ed.holdings);
                    ui.end_row();
                    ui.label(t!("settings-fund-fresher-weights"));
                    ui.horizontal(|ui| {
                        for (value, text) in [
                            (None, t!("settings-default")),
                            (Some(true), t!("settings-on")),
                            (Some(false), t!("settings-off")),
                        ] {
                            ui.radio_value(&mut ed.entry.fresher_weights, value, text);
                        }
                    });
                    ui.end_row();
                    ui.label(t!("settings-nav-sources"));
                    order_field(ui, &mut ed.default_nav, &mut ed.nav);
                    ui.end_row();
                    ui.label(t!("settings-proxies"));
                    ui.add(
                        egui::TextEdit::singleline(&mut ed.proxies)
                            .hint_text(t!("settings-proxies-hint"))
                            .desired_width(260.0),
                    );
                    ui.end_row();
                    ui.label(t!("settings-source-keys"));
                    ui.add(
                        egui::TextEdit::singleline(&mut ed.source_keys)
                            .hint_text(t!("settings-source-keys-hint"))
                            .desired_width(360.0),
                    );
                    ui.end_row();
                });
        });
    if let Some(e) = &ed.error {
        ui.label(RichText::new(e).color(RED));
    }
    let mut out = None;
    ui.horizontal(|ui| {
        if ui.button(t!("settings-done")).clicked() {
            out = Some(true);
        }
        if ui.button(t!("settings-cancel")).clicked() {
            out = Some(false);
        }
    });
    out
}

fn order_field(ui: &mut Ui, use_default: &mut bool, text: &mut String) {
    ui.horizontal(|ui| {
        ui.checkbox(use_default, t!("settings-default"));
        ui.add_enabled(
            !*use_default,
            egui::TextEdit::singleline(text)
                .hint_text(t!("settings-order-hint"))
                .desired_width(280.0),
        );
    });
}

fn currency_combo(ui: &mut Ui, id: &str, value: &mut String, allow_default: bool) {
    let shown = if value.is_empty() {
        t!("settings-your-currency")
    } else {
        value.clone()
    };
    egui::ComboBox::from_id_salt(id).selected_text(shown).show_ui(ui, |ui| {
        if allow_default {
            ui.selectable_value(value, String::new(), t!("settings-your-currency"));
        }
        for c in CURRENCIES {
            ui.selectable_value(value, c.to_owned(), c);
        }
    });
}

/// A language as it names itself, in every language.
fn language_name(l: Language) -> &'static str {
    LANGUAGES.iter().find(|(x, _)| *x == l).map_or("English", |(_, n)| n)
}

fn general_tab(ui: &mut Ui, d: &mut Draft) {
    let default_data = d.defaults.data_dir().display().to_string();
    egui::Grid::new("general")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .show(ui, |ui| {
            ui.label(t!("settings-language"));
            egui::ComboBox::from_id_salt("language")
                .selected_text(language_name(d.language))
                .show_ui(ui, |ui| {
                    for (l, name) in LANGUAGES {
                        ui.selectable_value(&mut d.language, l, name);
                    }
                });
            ui.end_row();
            ui.label(t!("settings-show-results-in"));
            currency_combo(ui, "base_ccy", &mut d.base_currency, false);
            ui.end_row();
            ui.label(t!("settings-update-every"));
            ui.add(
                egui::DragValue::new(&mut d.refresh_seconds)
                    .range(10..=3600)
                    .suffix(" s"),
            )
            .on_hover_text(t!("settings-update-every-hover"));
            ui.end_row();
            ui.label(t!("settings-benchmarks"));
            ui.add(
                egui::TextEdit::singleline(&mut d.benchmarks)
                    .hint_text("^OMX, ^GSPC")
                    .desired_width(420.0),
            )
            .on_hover_text(t!("settings-benchmarks-hover"));
            ui.end_row();
            for (label, value, default, hint) in [
                (
                    t!("settings-alert-move"),
                    &mut d.alert_move,
                    2.0,
                    t!("settings-alert-move-hover"),
                ),
                (
                    t!("settings-alert-nav"),
                    &mut d.alert_nav,
                    1.0,
                    t!("settings-alert-nav-hover"),
                ),
            ] {
                ui.label(label);
                ui.horizontal(|ui| {
                    let mut on = value.is_some();
                    if ui.checkbox(&mut on, "").on_hover_text(hint).changed() {
                        *value = on.then_some(default);
                    }
                    if let Some(v) = value {
                        ui.add(egui::DragValue::new(v).range(0.1..=20.0).speed(0.05).suffix(" %"));
                    } else {
                        ui.label(RichText::new(t!("settings-off")).color(MUTED));
                    }
                });
                ui.end_row();
            }
            for (label, value, hint) in [
                (t!("settings-data-folder"), &mut d.data_dir, default_data.clone()),
                (
                    t!("settings-holdings-files"),
                    &mut d.holdings_dir,
                    format!("{default_data}/holdings"),
                ),
                (
                    t!("settings-nav-files"),
                    &mut d.navs_dir,
                    format!("{default_data}/navs"),
                ),
            ] {
                ui.label(label);
                ui.add(egui::TextEdit::singleline(value).hint_text(hint).desired_width(420.0));
                ui.end_row();
            }
        });
    ui.add_space(6.0);
    ui.label(RichText::new(t!("settings-folders-help")).small().color(MUTED));
}

fn sources_tab(ui: &mut Ui, d: &mut Draft) {
    ui.label(RichText::new(t!("settings-source-order")).strong());
    ui.label(RichText::new(t!("settings-source-order-help")).color(MUTED));
    ui.add_space(6.0);
    for (holdings, title, text) in [
        (true, t!("settings-sources-holdings"), &mut d.holdings_order),
        (false, t!("settings-sources-navs"), &mut d.nav_order),
    ] {
        ui.label(title);
        ui.add(egui::TextEdit::singleline(text).desired_width(520.0));
        if holdings {
            ui.checkbox(&mut d.fresher_weights, t!("settings-fresher-weights"));
            ui.label(RichText::new(t!("settings-fresher-weights-help")).small().color(MUTED));
        }
        let ids = if holdings { HOLDINGS_SOURCES } else { NAV_SOURCES };
        for id in ids {
            let help = if holdings {
                holdings_source_help(id)
            } else {
                nav_source_help(id)
            };
            ui.label(RichText::new(format!("{id}: {help}")).small().color(MUTED));
        }
        ui.add_space(8.0);
    }
}

fn keys_tab(ui: &mut Ui, d: &mut Draft, show: &mut bool) {
    let note = if secrets::store_for(Some(d.doc.path())).is_some() {
        t!("settings-keys-note-store")
    } else {
        t!("settings-keys-note-file")
    };
    ui.label(RichText::new(note).color(MUTED));
    ui.checkbox(show, t!("settings-show-values"));
    ui.add_space(6.0);
    for (key, c) in &mut d.credentials {
        let (title, what) = match key {
            CredentialKey::OpenFigi => (t!("settings-key-openfigi"), t!("settings-key-openfigi-help")),
            CredentialKey::SecUserAgent => (t!("settings-key-sec"), t!("settings-key-sec-help")),
        };
        ui.label(RichText::new(title).strong());
        ui.label(RichText::new(what).small().color(MUTED));
        let env_name = if c.env.trim().is_empty() {
            key.default_env().to_owned()
        } else {
            c.env.trim().to_owned()
        };
        egui::Grid::new(("cred", key.toml_key()))
            .num_columns(2)
            .spacing([12.0, 4.0])
            .show(ui, |ui| {
                ui.label(t!("settings-value"));
                ui.add(
                    egui::TextEdit::singleline(&mut c.value)
                        .password(!*show)
                        .desired_width(360.0),
                );
                ui.end_row();
                ui.label(t!("settings-env-var"));
                ui.add(
                    egui::TextEdit::singleline(&mut c.env)
                        .hint_text(key.default_env())
                        .desired_width(200.0),
                );
                ui.end_row();
            });
        let from_env = std::env::var(&env_name).is_ok_and(|v| !v.trim().is_empty());
        let status = if from_env {
            t!("settings-in-use-env", name = env_name.as_str())
        } else if !c.value.trim().is_empty() {
            t!("settings-in-use-value")
        } else {
            t!("settings-not-set")
        };
        ui.label(RichText::new(status).small().color(MUTED));
        ui.add_space(10.0);
    }
}

/// Show the file in the system's file manager.
fn reveal(path: &std::path::Path) {
    // Explorer ignores a path written with `/` and opens Documents instead.
    let path = &std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let result = if cfg!(windows) {
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg("-R").arg(path).spawn()
    } else {
        std::process::Command::new("xdg-open")
            .arg(path.parent().unwrap_or(path))
            .spawn()
    };
    if let Err(e) = result {
        tracing::warn!("cannot show {}: {e}", path.display());
    }
}

fn mappings_tab(ui: &mut Ui, d: &mut Draft) {
    for (i, table) in MAPPINGS.iter().enumerate() {
        let [title, key_hint, value_hint, help] = mapping_texts(table);
        ui.label(RichText::new(title).strong());
        ui.label(RichText::new(help).small().color(MUTED));
        ui.add_space(4.0);
        let rows = &mut d.mappings[i];
        let mut remove = None;
        // Rows, not a Grid: a Grid sizes its columns from the previous frame,
        // which leaves new text fields at their minimum width.
        for (r, row) in rows.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut row.key)
                        .hint_text(key_hint.as_str())
                        .desired_width(190.0),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut row.value)
                        .hint_text(value_hint.as_str())
                        .desired_width(260.0),
                );
                if ui.small_button(t!("settings-remove")).clicked() {
                    remove = Some(r);
                }
            });
        }
        if let Some(r) = remove {
            rows.remove(r);
        }
        if ui.button(t!("settings-add")).clicked() {
            rows.push(Mapping::default());
        }
        ui.add_space(12.0);
    }
    ui.label(RichText::new(t!("settings-mappings-note")).small().color(MUTED));
}

fn rows(map: &std::collections::BTreeMap<String, fondkoll_core::Symbol>) -> Vec<Mapping> {
    map.iter()
        .map(|(k, v)| Mapping {
            key: k.clone(),
            value: v.to_string(),
        })
        .collect()
}

/// The rows as config entries: keys in upper case (`default` stays as is),
/// symbols split on commas, blank rows dropped.
/// `list`: several symbols are allowed (country proxies).
fn mapping_entries(rows: &[Mapping], list: bool) -> Result<Vec<(String, Vec<String>)>, String> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for row in rows {
        let key = row.key.trim();
        let symbols = split(&row.value);
        match (key.is_empty(), symbols.is_empty()) {
            (true, true) => continue,
            (true, false) => return Err(t!("settings-err-no-key", value = row.value.trim())),
            (false, true) => return Err(t!("settings-err-no-symbol", key = key)),
            (false, false) if !list && symbols.len() > 1 => return Err(t!("settings-err-one-symbol", key = key)),
            (false, false) => {}
        }
        let key = if key.eq_ignore_ascii_case("default") {
            "default".to_owned()
        } else {
            key.to_uppercase()
        };
        if out.iter().any(|(k, _)| *k == key) {
            return Err(t!("settings-err-twice", key = key.as_str()));
        }
        out.push((key, symbols));
    }
    Ok(out)
}

fn join(items: &[String]) -> String {
    items.join(", ")
}

fn split(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapping_rows_become_entries() {
        let row = |k: &str, v: &str| Mapping {
            key: k.into(),
            value: v.into(),
        };
        let rows = [row(" se ", "^OMX, EWD"), row("", ""), row("Default", "ACWI")];
        let entries = mapping_entries(&rows, true).unwrap();
        assert_eq!(
            entries,
            [
                ("SE".to_owned(), vec!["^OMX".to_owned(), "EWD".to_owned()]),
                ("default".to_owned(), vec!["ACWI".to_owned()])
            ]
        );
        assert!(mapping_entries(&[row("jp3633400001", "TM, 7203.T")], false).is_err());
        assert!(mapping_entries(&[row("SE", "")], true).is_err());
        assert!(mapping_entries(&[row("SE", "A"), row("se", "B")], true).is_err());
    }

    #[test]
    fn editor_parses_lists_and_keys() {
        let mut ed = FundEditor::new(
            FundEntry {
                isin: "SE0000538944".into(),
                name: "Tech".into(),
                ..FundEntry::default()
            },
            None,
            None,
        );
        assert!(ed.default_holdings && ed.default_nav);
        ed.default_nav = false;
        ed.nav = "avanza, yahoo:0P0000.ST ,".into();
        ed.proxies = "QQQ".into();
        ed.source_keys = "avanza=363".into();
        let e = ed.finish().unwrap();
        assert_eq!(e.holdings, None);
        assert_eq!(e.nav.unwrap(), ["avanza", "yahoo:0P0000.ST"]);
        assert_eq!(e.proxies, ["QQQ"]);
        assert_eq!(e.source_keys["avanza"], "363");
        ed.source_keys = "avanza".into();
        assert!(ed.finish().unwrap_err().contains("source=key"));
    }

    #[test]
    fn draft_round_trip_saves_and_removes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fondkoll.toml");
        std::fs::write(
            &path,
            "# mine\n[[fund]]\nisin = \"SE0000709123\"\nname = \"Ny Teknik\"\n",
        )
        .unwrap();
        let mut d = Draft::load(path.clone()).unwrap();
        d.funds[0].0.name = "Ny Teknik A".into();
        d.funds.push((
            FundEntry {
                isin: "SE0000538944".into(),
                name: "Tech".into(),
                ..FundEntry::default()
            },
            None,
        ));
        d.refresh_seconds = 45;
        let cfg = d.save().unwrap();
        assert_eq!(cfg.funds.len(), 2);
        assert_eq!(cfg.refresh_seconds, 45);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# mine\n[[fund]]"), "{text}");
        // Unchanged settings are not written out.
        assert!(
            !text.contains("base_currency") && !text.contains("[defaults]"),
            "{text}"
        );

        let mut d = Draft::load(path.clone()).unwrap();
        let (_, isin) = d.funds.remove(0);
        d.removed.push(isin.unwrap());
        let cfg = d.save().unwrap();
        assert_eq!(cfg.funds.len(), 1);
        assert_eq!(cfg.funds[0].name, "Tech");
    }

    #[test]
    fn a_fund_added_elsewhere_joins_the_draft_and_keeps_its_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fondkoll.toml");
        std::fs::write(
            &path,
            "# mine\n[[fund]]\nisin = \"SE0000709123\"\nname = \"Ny Teknik\"\n",
        )
        .unwrap();
        let mut d = Draft::load(path.clone()).unwrap();
        d.refresh_seconds = 45;
        // The quick search saves a fund while Settings is open.
        let added = FundEntry {
            isin: "SE0000538944".into(),
            name: "Tech".into(),
            ..FundEntry::default()
        };
        let mut doc = ConfigDocument::open(&path).unwrap();
        doc.upsert_fund(&added, None).unwrap();
        doc.save().unwrap();

        d.take_added(&"SE0000538944".parse().unwrap()).unwrap();
        assert_eq!(d.refresh_seconds, 45);
        assert_eq!(d.funds.len(), 2);
        let cfg = d.save().unwrap();
        assert_eq!(cfg.refresh_seconds, 45);
        assert_eq!(cfg.funds.len(), 2, "the added fund is kept");
        assert!(std::fs::read_to_string(&path).unwrap().contains("# mine"));
    }

    #[test]
    fn units_saved_elsewhere_join_the_draft() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fondkoll.toml");
        std::fs::write(
            &path,
            "# mine\n[[fund]]\nisin = \"SE0000709123\"\nname = \"Ny Teknik\"\n",
        )
        .unwrap();
        let mut d = Draft::load(path.clone()).unwrap();
        d.refresh_seconds = 45;
        // The fund's header saves an amount while Settings is open.
        let isin: Isin = "SE0000709123".parse().unwrap();
        crate::owned::write_units(&path, &isin, Some(12.4)).unwrap();

        d.take_units(&isin, Some(12.4));
        assert_eq!(d.funds[0].0.units, "12.4");
        let cfg = d.save().unwrap();
        assert_eq!(cfg.refresh_seconds, 45);
        assert_eq!(cfg.funds[0].units, Some(12.4), "the amount is kept");
    }

    #[test]
    fn the_fund_form_turns_kr_into_units() {
        let entry = FundEntry {
            isin: "SE0000709123".into(),
            name: "Ny Teknik".into(),
            units: "2500".into(),
            ..FundEntry::default()
        };
        let mut ed = FundEditor::new(entry, None, None);
        ed.units_kind = AmountKind::Money;
        assert_eq!(ed.finish().unwrap_err(), t!("owned-no-price"));
        ed.unit_price = Some(1000.0);
        assert_eq!(ed.finish().unwrap().units, "2.5");
        ed.units_kind = AmountKind::Units;
        ed.entry.units = "x".into();
        assert_eq!(ed.finish().unwrap_err(), t!("owned-invalid"));
    }

    #[test]
    fn draft_saves_language() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fondkoll.toml");
        std::fs::write(&path, "# mine\n").unwrap();
        let mut d = Draft::load(path.clone()).unwrap();
        assert_eq!(d.language, Language::En);
        d.save().unwrap();
        assert!(!std::fs::read_to_string(&path).unwrap().contains("language"));
        d.language = Language::Sv;
        assert_eq!(d.save().unwrap().language, Language::Sv);
        assert_eq!(Draft::load(path).unwrap().language, Language::Sv);
    }

    #[test]
    fn draft_saves_fresher_weights() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fondkoll.toml");
        std::fs::write(&path, "# mine\n[[fund]]\nisin = \"SE0000709123\"\nname = \"Tech\"\n").unwrap();
        let mut d = Draft::load(path.clone()).unwrap();
        assert!(d.fresher_weights, "on by default");
        d.save().unwrap();
        assert!(
            !std::fs::read_to_string(&path).unwrap().contains("fresher_weights"),
            "unchanged is not written"
        );
        d.fresher_weights = false;
        d.funds[0].0.fresher_weights = Some(true);
        let cfg = d.save().unwrap();
        assert!(!cfg.defaults.fresher_weights);
        assert_eq!(cfg.funds[0].fresher_weights, Some(true));
        let d = Draft::load(path).unwrap();
        assert!(!d.fresher_weights);
        assert_eq!(d.funds[0].0.fresher_weights, Some(true));
    }
}
