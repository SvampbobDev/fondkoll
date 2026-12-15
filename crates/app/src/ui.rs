//! The egui window: an overview of all funds and a detail view for the
//! selected one. The UI only reads engine snapshots; it never blocks on I/O.

use std::sync::Arc;

use chrono::{DateTime, Local, TimeZone, Utc};
use eframe::egui::{self, Color32, RichText, Ui};
use egui_plot::{
    Bar, BarChart, HLine, HoverPosition, Legend, Line, LineStyle, Plot, PlotPoints, Points, uniform_grid_spacer,
};
use fondkoll_core::valuation_fit::MIN_FIT_DAYS;
use fondkoll_core::{Bucket, Candidate, ConfidenceLevel, Isin, SignalStatus};
use fondkoll_data::Config;
use fondkoll_engine::{AccuracyView, EngineHandle, EstimateView, FundView, Snapshot, Updater};

use crate::history::HistoryView;
use crate::holdings::HoldingsTable;
use crate::settings::Settings;

pub(crate) const GREEN: Color32 = Color32::from_rgb(80, 200, 120);
pub(crate) const RED: Color32 = Color32::from_rgb(235, 90, 90);
pub(crate) const MUTED: Color32 = Color32::from_gray(150);
pub(crate) const AMBER: Color32 = Color32::from_rgb(230, 180, 60);

/// Window size and position and the UI state, kept in the data folder.
const WINDOW_STATE_FILE: &str = "window.ron";

/// egui's default fonts without the emoji fonts, with Hack (the bundled
/// monospace font) as a fallback for proportional text: Ubuntu-Light has no
/// arrows (↑ ↓ →), which would otherwise render as empty boxes.
fn fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        family.push("Hack".to_owned());
    }
    fonts
}

pub fn run(cfg: Config, note: String) -> Result<(), String> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Fondkoll")
        .with_inner_size([1200.0, 820.0])
        .with_min_inner_size([760.0, 480.0]);
    // The window's own icon (title bar, taskbar); the .exe's comes from build.rs.
    match eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icon/fondkoll-256.png")) {
        Ok(icon) => viewport = viewport.with_icon(icon),
        Err(e) => tracing::warn!("window icon: {e}"),
    }
    let options = eframe::NativeOptions {
        viewport,
        persistence_path: Some(cfg.data_dir().join(WINDOW_STATE_FILE)),
        ..Default::default()
    };
    eframe::run_native(
        "Fondkoll",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_theme(egui::Theme::Dark);
            cc.egui_ctx.set_fonts(fonts());
            let ctx = cc.egui_ctx.clone();
            let updater = start_updater(&cfg, &cc.egui_ctx);
            let kept: UiState = cc
                .storage
                .and_then(|s| eframe::get_value(s, eframe::APP_KEY))
                .unwrap_or_default();
            let engine = fondkoll_engine::start(
                cfg,
                Some(note),
                Arc::new(move || ctx.request_repaint()),
                Arc::new(show_alert),
            );
            Ok(Box::new(FondkollApp {
                engine,
                updater,
                selected: kept.selected,
                tab: kept.tab,
                settings: Settings::default(),
                history: HistoryView::default(),
                holdings: HoldingsTable::default(),
                show_sources: false,
                sort: kept.sort,
                fit_message: None,
            }))
        }),
    )
    .map_err(|e| e.to_string())
}

/// Show an alert as a desktop notification, on its own thread so a slow
/// notification service never holds up the engine.
fn show_alert(alert: fondkoll_engine::Alert) {
    tracing::info!(title = %alert.title, "alert");
    std::thread::spawn(move || {
        if let Err(e) = notify_rust::Notification::new()
            .appname("Fondkoll")
            .summary(&alert.title)
            .body(&alert.body)
            .show()
        {
            tracing::warn!("cannot show notification: {e}");
        }
    });
}

/// The update checker. Debug builds only notify: installing would replace
/// the program under `target/`.
fn start_updater(cfg: &Config, ctx: &egui::Context) -> Updater {
    let current = env!("CARGO_PKG_VERSION").parse().expect("valid package version");
    let exe = if cfg!(debug_assertions) {
        None
    } else {
        std::env::current_exe().ok()
    };
    let ctx = ctx.clone();
    Updater::start(&cfg.update, current, exe, Arc::new(move || ctx.request_repaint()))
}

/// What the window keeps between runs besides its size and position (eframe
/// stores both in `WINDOW_STATE_FILE`).
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct UiState {
    selected: Option<Isin>,
    tab: DetailTab,
    sort: Option<(Sort, bool)>,
}

/// Overview columns the funds can be sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Sort {
    Name,
    Estimate,
    NavCurrency,
    Fx,
    Coverage,
    Confidence,
    TypicalError,
}

impl Sort {
    /// The value sorted on; funds without one go last.
    fn key(self, f: &FundView) -> Option<f64> {
        let e = f.estimate.as_ref();
        let stored = f.stored_estimate();
        match self {
            Sort::Name => None,
            Sort::Estimate => e.map(|e| e.base_return).or(stored.map(|p| p.base_return)),
            Sort::NavCurrency => e.map(|e| e.nav_return).or(stored.map(|p| p.nav_return)),
            Sort::Fx => e.map(|e| e.fx_contribution).or(stored.map(|p| p.fx_return)),
            Sort::Coverage => e.map(|e| e.coverage).or(stored.map(|p| p.coverage)),
            Sort::Confidence => e.map(|e| e.confidence.score),
            Sort::TypicalError => f.accuracy.as_ref().and_then(|a| a.tuning.tracking_error),
        }
    }
}

/// The funds in display order: the config's, or by `sort` (ascending if the
/// flag is set). Ties keep the config order.
fn sorted_funds(funds: &[FundView], sort: Option<(Sort, bool)>) -> Vec<&FundView> {
    let mut v: Vec<&FundView> = funds.iter().collect();
    let Some((column, ascending)) = sort else { return v };
    v.sort_by(|a, b| {
        if column == Sort::Name {
            let o = a.name.to_lowercase().cmp(&b.name.to_lowercase());
            return if ascending { o } else { o.reverse() };
        }
        order_keys(column.key(a), column.key(b), ascending)
    });
    v
}

/// Compare two optional values; missing ones go last either way.
fn order_keys(a: Option<f64>, b: Option<f64>, ascending: bool) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (Some(x), Some(y)) => {
            let o = x.total_cmp(&y);
            if ascending { o } else { o.reverse() }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// Sections of the fund detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
enum DetailTab {
    #[default]
    Today,
    Holdings,
    History,
    Accuracy,
}

struct FondkollApp {
    engine: EngineHandle,
    updater: Updater,
    selected: Option<Isin>,
    tab: DetailTab,
    settings: Settings,
    history: HistoryView,
    holdings: HoldingsTable,
    /// The Sources window is open.
    show_sources: bool,
    /// Overview order: a column and ascending, or the config's order.
    sort: Option<(Sort, bool)>,
    /// What became of applying a suggested valuation point, per fund.
    fit_message: Option<(Isin, bool, String)>,
}

impl eframe::App for FondkollApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let state = UiState {
            selected: self.selected,
            tab: self.tab,
            sort: self.sort,
        };
        eframe::set_value(storage, eframe::APP_KEY, &state);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let snap = self.engine.snapshot();
        // Relative times ("updated 30 s ago") stay current without engine events.
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(5));

        egui::Panel::top("status").show(ui, |ui| self.status_bar(ui, &snap));
        if !snap.status.errors.is_empty() {
            egui::Panel::bottom("errors").resizable(true).show(ui, |ui| {
                egui::CollapsingHeader::new(
                    RichText::new(format!("Problems ({})", snap.status.errors.len())).color(AMBER),
                )
                .default_open(false)
                .show(ui, |ui| {
                    for e in snap.status.errors.iter().rev() {
                        ui.label(RichText::new(e).small());
                    }
                });
            });
        }
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                if snap.funds.is_empty() {
                    ui.add_space(20.0);
                    ui.label("No funds configured.");
                    if ui.button("Add a fund…").clicked() {
                        self.settings.open(&self.engine);
                    }
                    return;
                }
                self.overview(ui, &snap);
                ui.add_space(12.0);
                ui.separator();
                let selected = self
                    .selected
                    .and_then(|i| snap.funds.iter().find(|f| f.isin == i))
                    .or(snap.funds.first());
                if let Some(f) = selected {
                    detail_header(ui, f);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        for (t, label) in [
                            (DetailTab::Today, "Today"),
                            (DetailTab::Holdings, "Holdings"),
                            (DetailTab::History, "History"),
                            (DetailTab::Accuracy, "Accuracy"),
                        ] {
                            ui.selectable_value(&mut self.tab, t, label);
                        }
                    });
                    ui.separator();
                    match self.tab {
                        DetailTab::Today => today(ui, f),
                        DetailTab::Holdings => self.holdings.show(ui, f),
                        DetailTab::History => {
                            let db = self.engine.config().database_path();
                            self.history.show(ui, &snap, f, db);
                        }
                        DetailTab::Accuracy => {
                            let message = self.fit_message.as_ref().filter(|m| m.0 == f.isin);
                            if let Some(c) = valuation_fit(ui, f, message.map(|m| (m.1, m.2.as_str()))) {
                                self.fit_message =
                                    Some(match self.settings.apply_valuation(&self.engine, &f.isin, &c) {
                                        Ok(()) => {
                                            (f.isin, true, format!("Saved. Past days are being replayed with {c}."))
                                        }
                                        Err(e) => (f.isin, false, format!("Could not save it: {e}")),
                                    });
                            }
                            match &f.accuracy {
                                Some(a) => accuracy(ui, f, a),
                                None => {
                                    ui.label(
                                        RichText::new(
                                            "No final estimates yet: they are recorded at each valuation point.",
                                        )
                                        .color(MUTED),
                                    );
                                }
                            }
                        }
                    }
                }
            });
        });
        let ctx = ui.ctx().clone();
        self.settings.show(&ctx, &self.engine);
        crate::sources::window(&ctx, &snap.status.sources, &mut self.show_sources);
    }
}

impl FondkollApp {
    fn status_bar(&mut self, ui: &mut Ui, snap: &Snapshot) {
        let s = &snap.status;
        ui.horizontal(|ui| {
            ui.heading("Fondkoll");
            ui.separator();
            if let Some(a) = &s.activity {
                ui.spinner();
                ui.label(a);
                ui.separator();
            }
            if let Some(t) = s.last_update {
                ui.label(format!("Updated {}", ago(t)));
            }
            if let Some(t) = s.next_update {
                ui.label(RichText::new(format!("next {}", local(t, "%H:%M:%S"))).color(MUTED));
            }
            ui.separator();
            if s.open_markets.is_empty() {
                ui.label(RichText::new("All relevant markets closed").color(MUTED));
            } else {
                ui.label(format!("Open: {}", s.open_markets.join(", ")));
            }
            crate::update::notice(ui, &self.updater);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("Settings")
                    .on_hover_text("Funds, sources, API keys")
                    .clicked()
                {
                    self.settings.open(&self.engine);
                }
                if ui.button("Refresh").on_hover_text("Update now").clicked() {
                    self.engine.refresh();
                }
                crate::sources::button(ui, &s.sources, &mut self.show_sources);
                crate::update::version_label(ui, &self.updater);
            });
        });
    }

    /// A column title; a sortable one cycles through sorted, reversed and
    /// the config's order on click.
    fn overview_header(&mut self, ui: &mut Ui, title: &str, column: Option<Sort>) {
        let Some(column) = column else {
            ui.label(RichText::new(title).strong());
            return;
        };
        let current = self.sort.filter(|(c, _)| *c == column);
        let text = match current {
            Some((_, true)) => format!("{title} ↑"),
            Some((_, false)) => format!("{title} ↓"),
            None => title.to_owned(),
        };
        let hint = "Sort; click again to reverse, a third time for the order in Settings";
        if ui
            .add(egui::Label::new(RichText::new(text).strong()).sense(egui::Sense::click()))
            .on_hover_text(hint)
            .clicked()
        {
            // Names A–Z first; numbers largest first.
            let first = column == Sort::Name;
            self.sort = match current {
                None => Some((column, first)),
                Some((_, a)) if a == first => Some((column, !first)),
                Some(_) => None,
            };
        }
    }

    fn overview(&mut self, ui: &mut Ui, snap: &Snapshot) {
        egui::Grid::new("overview")
            .striped(true)
            .num_columns(9)
            .spacing([18.0, 6.0])
            .show(ui, |ui| {
                for (h, column) in [
                    ("Fund", Some(Sort::Name)),
                    ("Estimate", Some(Sort::Estimate)),
                    ("In NAV ccy", Some(Sort::NavCurrency)),
                    ("FX", Some(Sort::Fx)),
                    ("Coverage", Some(Sort::Coverage)),
                    ("Confidence", Some(Sort::Confidence)),
                    ("Typical error", Some(Sort::TypicalError)),
                    ("Holdings", None),
                    ("Updated", None),
                ] {
                    self.overview_header(ui, h, column);
                }
                ui.end_row();
                for f in sorted_funds(&snap.funds, self.sort) {
                    let is_sel = self
                        .selected
                        .map_or(snap.funds.first().map(|x| x.isin) == Some(f.isin), |s| s == f.isin);
                    if ui.selectable_label(is_sel, &f.name).clicked() {
                        self.selected = Some(f.isin);
                    }
                    match &f.estimate {
                        Some(e) => {
                            ui.label(signed(e.base_return, 2).strong())
                                .on_hover_text(format!("in {}", f.base_currency));
                            ui.label(signed(e.nav_return, 2))
                                .on_hover_text(format!("in {}", f.nav_currency));
                            ui.label(signed(e.fx_contribution, 2));
                            ui.label(format!("{:.0}%", e.coverage * 100.0));
                            confidence_label(ui, e);
                        }
                        None => match f.stored_estimate() {
                            Some(p) => {
                                let hover = stored_note(p.ts);
                                ui.label(signed(p.base_return, 2).color(MUTED)).on_hover_text(&hover);
                                ui.label(signed(p.nav_return, 2).color(MUTED)).on_hover_text(&hover);
                                ui.label(signed(p.fx_return, 2).color(MUTED)).on_hover_text(&hover);
                                ui.label(RichText::new(format!("{:.0}%", p.coverage * 100.0)).color(MUTED));
                                ui.label("");
                            }
                            None => {
                                let text = f.problem.as_deref().unwrap_or("waiting for data…");
                                ui.label(RichText::new("–").color(MUTED)).on_hover_text(text);
                                for _ in 0..4 {
                                    ui.label("");
                                }
                            }
                        },
                    }
                    match f.accuracy.as_ref().and_then(|a| a.tuning.tracking_error) {
                        Some(te) => ui
                            .label(format!("±{:.2}%", te * 100.0))
                            .on_hover_text("Recent root-mean-square error of final estimates against published NAVs"),
                        None => ui.label(RichText::new("–").color(MUTED)),
                    };
                    match &f.holdings {
                        Some(h) => ui.label(format!("{} {}", h.source_id, h.as_of)),
                        None => ui.label(RichText::new("none").color(MUTED)),
                    };
                    match (&f.estimate, f.stored_estimate()) {
                        (Some(e), _) => ui.label(local(e.at, "%H:%M")),
                        (None, Some(p)) => ui
                            .label(RichText::new(local(p.ts, "%H:%M")).color(MUTED))
                            .on_hover_text(stored_note(p.ts)),
                        (None, None) => ui.label(""),
                    };
                    ui.end_row();
                }
            });
    }
}

/// Says that an estimate is the last stored one, not live.
fn stored_note(at: DateTime<Utc>) -> String {
    format!("Last stored estimate, from {}. Updating…", local(at, "%a %H:%M"))
}

/// Name, headline estimate and the facts behind it.
fn detail_header(ui: &mut Ui, f: &FundView) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.heading(&f.name);
        ui.label(RichText::new(f.isin.to_string()).color(MUTED));
        if f.hedged {
            ui.label(RichText::new("hedged").color(AMBER));
        }
    });
    if let Some(p) = &f.problem {
        ui.label(RichText::new(p).color(AMBER));
    }

    match &f.estimate {
        Some(e) => {
            ui.horizontal(|ui| {
                ui.label(signed(e.base_return, 2).size(32.0).strong());
                ui.vertical(|ui| {
                    ui.label(format!(
                        "in {} · {} in {} · FX {}",
                        f.base_currency,
                        pct(e.nav_return, 2),
                        f.nav_currency,
                        pct(e.fx_contribution, 2)
                    ));
                    ui.horizontal(|ui| {
                        ui.label(format!("Coverage {:.1}%", e.coverage * 100.0));
                        ui.label("·");
                        confidence_label(ui, e);
                        if let Some(x) = e.expected_error {
                            ui.label("·");
                            ui.label(format!("typical error ±{:.2}%", x * 100.0)).on_hover_text(
                                "Recent error of final estimates against published NAVs, scaled by how complete today's data is",
                            );
                        }
                    });
                });
            });
        }
        None => match f.stored_estimate() {
            Some(p) => {
                ui.horizontal(|ui| {
                    ui.label(signed(p.base_return, 2).size(32.0).strong().color(MUTED));
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "in {} · {} in {} · FX {}",
                                f.base_currency,
                                pct(p.nav_return, 2),
                                f.nav_currency,
                                pct(p.fx_return, 2)
                            ))
                            .color(MUTED),
                        );
                        ui.label(RichText::new(stored_note(p.ts)).color(AMBER));
                    });
                });
            }
            None => {
                ui.label(RichText::new("No estimate yet").size(20.0).color(MUTED));
            }
        },
    }

    ui.horizontal_wrapped(|ui| {
        if let Some(r) = f.reference {
            ui.label(RichText::new(format!("Measured from {}", local(r, "%a %d %b %H:%M"))).color(MUTED));
        }
        if let Some(n) = f.next_valuation {
            ui.label(RichText::new(format!("· estimate for the NAV of {}", local(n, "%a %d %b %H:%M"))).color(MUTED));
        }
    });
    if let Some(h) = &f.holdings {
        let mut text = format!(
            "Holdings: {} ({}) as of {} · {} positions · {:.1}% disclosed · {:.1}% mapped to symbols",
            h.source_kind_label(),
            h.source_id,
            h.as_of,
            h.count,
            h.disclosed_weight * 100.0,
            h.resolved_weight * 100.0
        );
        if h.unresolved_pending > 0 {
            text.push_str(&format!(" · {} still to look up", h.unresolved_pending));
        }
        ui.label(RichText::new(text).color(MUTED));
    }
    if let Some(n) = &f.last_nav {
        let mut text = format!("Last NAV: {:.4} {} on {}", n.value, n.currency, n.date);
        if let Some(c) = n.change {
            text.push_str(&format!(" ({})", pct(c, 2)));
        }
        if let Some(s) = &n.source_id {
            text.push_str(&format!(" · from {s}"));
        }
        ui.label(RichText::new(text).color(MUTED));
    }
    if let Some(m) = &f.model {
        let terms: Vec<String> = m
            .symbols
            .iter()
            .zip(&m.betas)
            .map(|(s, b)| format!("{s} β {b:.2}"))
            .collect();
        let use_note = if m.used {
            "used for the modelled part"
        } else {
            "fit too weak to use"
        };
        ui.label(
            RichText::new(format!(
                "Proxy model: {} · R² {:.2} over {} days · {use_note}",
                terms.join(", "),
                m.r_squared,
                m.n_obs
            ))
            .color(MUTED),
        );
    }
}

/// Today's intraday chart, contributors and breakdowns.
fn today(ui: &mut Ui, f: &FundView) {
    chart(ui, f);
    ui.add_space(8.0);
    if let Some(e) = &f.estimate {
        ui.columns(2, |cols| {
            contributors(&mut cols[0], e);
            breakdowns(&mut cols[1], f, e);
        });
    }
}

/// Final estimates against published NAVs, and what was tuned from them.
/// Valuation points tested against the published NAVs, with a suggestion
/// when another one fits clearly better. Returns the one to switch to when
/// the user asks for it.
fn valuation_fit(ui: &mut Ui, f: &FundView, message: Option<(bool, &str)>) -> Option<Candidate> {
    let v = f.valuation_fit.as_ref()?;
    let mut chosen = None;
    let current = v.fit.get(&v.current);
    let suggestion = v.fit.suggestion(&v.current);
    let days = v.fit.scores.first().map_or(0, |s| s.days);
    match suggestion {
        Some(best) => {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{} fits this fund's NAVs better than the current setting",
                        best.candidate
                    ))
                    .color(AMBER),
                );
                ui.label(
                    RichText::new(format!(
                        "(R² {:.2} against {:.2}, over {} days).",
                        best.r_squared,
                        current.map_or(0.0, |c| c.r_squared),
                        best.days
                    ))
                    .color(MUTED),
                );
                if ui
                    .button("Use it")
                    .on_hover_text(
                        "Saves it in the fund's settings. The fund's estimates so far are deleted \
                         and its past days replayed with the new setting.",
                    )
                    .clicked()
                {
                    chosen = Some(best.candidate);
                }
            });
        }
        None if days < MIN_FIT_DAYS => {
            ui.label(
                RichText::new(format!(
                    "Valuation point: {days} days to test settings on so far; {MIN_FIT_DAYS} are needed."
                ))
                .color(MUTED),
            );
        }
        None => {
            ui.label(
                RichText::new(format!(
                    "Valuation point: no tested setting fits clearly better than the current one \
                     (R² {:.2} over {days} days).",
                    current.map_or(0.0, |c| c.r_squared)
                ))
                .color(MUTED),
            );
        }
    }
    match message {
        Some((true, m)) => {
            ui.label(RichText::new(m).color(GREEN));
        }
        Some((false, m)) => {
            ui.label(RichText::new(m).color(RED));
        }
        None => {}
    }
    egui::CollapsingHeader::new(format!(
        "Valuation points tested on {}",
        v.fit.scored_on.format("%d %b")
    ))
    .id_salt(("valuation_fit", f.isin.to_string()))
    .show(ui, |ui| {
        ui.label(
            RichText::new(
                "Each setting replays the fund's past days from 15-minute bars, without tuning. \
                 R² says how much of the published NAV moves its estimates follow (1 is all); \
                 RMSE is their typical miss.",
            )
            .small()
            .color(MUTED),
        );
        egui::Grid::new(("valuation_fit_grid", f.isin.to_string()))
            .striped(true)
            .spacing([14.0, 3.0])
            .show(ui, |ui| {
                for h in ["Valuation point", "FX", "R²", "RMSE", ""] {
                    ui.label(RichText::new(h).small().color(MUTED));
                }
                ui.end_row();
                for s in &v.fit.scores {
                    ui.label(s.candidate.valuation.to_string());
                    ui.label(
                        s.candidate
                            .fx_fixing
                            .map_or("at the valuation point".to_owned(), |x| x.to_string()),
                    );
                    ui.label(format!("{:.2}", s.r_squared));
                    ui.label(format!("{:.2}%", s.rmse * 100.0));
                    let note = if s.candidate == v.current {
                        "current"
                    } else if suggestion.is_some_and(|b| b.candidate == s.candidate) {
                        "suggested"
                    } else {
                        ""
                    };
                    ui.label(RichText::new(note).small().color(MUTED));
                    ui.end_row();
                }
            });
    });
    ui.add_space(6.0);
    chosen
}

fn accuracy(ui: &mut Ui, f: &FundView, a: &AccuracyView) {
    let t = &a.tuning;
    let replayed = a.days.iter().filter(|d| d.replayed).count();
    let mut text = match &t.stats {
        Some(s) => format!(
            "{} days with a published NAV · mean abs. error {:.3}% · RMSE {:.3}% · bias {:+.3}% · direction right {} · correlation {}",
            s.n,
            s.mean_abs_error * 100.0,
            s.rmse * 100.0,
            s.mean_error * 100.0,
            s.direction_hit_rate
                .map_or("–".into(), |h| format!("{:.0}%", h * 100.0)),
            s.correlation.map_or("–".into(), |c| format!("{c:.2}")),
        ),
        None => format!("{} final estimates, none with a published NAV yet", a.days.len()),
    };
    if t.outliers > 0 {
        text.push_str(&format!(" · {} outlier days left out", t.outliers));
    }
    ui.label(RichText::new(text).color(MUTED));
    let mut notes = Vec::new();
    if replayed > 0 {
        notes.push(format!(
            "{replayed} of {} days replayed from 15-minute or hourly bars with today's holdings",
            a.days.len()
        ));
    }
    if let Some(te) = t.tracking_error {
        let relative = match (t.relative_error(), t.daily_volatility) {
            (Some(r), Some(v)) => format!(
                ", {:.0}% of a typical day's move (±{:.2}%), feeds the confidence score",
                r * 100.0,
                v * 100.0
            ),
            _ => String::new(),
        };
        notes.push(format!("tracking error ±{:.3}%{relative}", te * 100.0));
    }
    if t.scale != 1.0 {
        notes.push(format!("whole estimate tuned ×{:.2}", t.scale));
    }
    if t.residual_beta != 1.0 {
        notes.push(format!("modelled part tuned ×{:.2}", t.residual_beta));
    }
    if !notes.is_empty() {
        ui.label(RichText::new(notes.join(" · ")).color(MUTED));
    }

    let days: Vec<_> = a.days.iter().filter(|d| d.actual.is_some()).collect();
    if days.is_empty() {
        return;
    }
    // Valuation days side by side, labelled by date.
    let dates: Vec<String> = days.iter().map(|d| d.nav_date.format("%d %b").to_string()).collect();
    let label = move |x: f64| {
        let i = x.round();
        if (x - i).abs() < 0.01 && i >= 0.0 {
            dates.get(i as usize).cloned().unwrap_or_default()
        } else {
            String::new()
        }
    };
    let label2 = label.clone();
    let est: Vec<[f64; 2]> = days
        .iter()
        .enumerate()
        .map(|(i, d)| [i as f64, d.estimated * 100.0])
        .collect();
    let act: Vec<[f64; 2]> = days
        .iter()
        .enumerate()
        .filter_map(|(i, d)| Some([i as f64, d.actual? * 100.0]))
        .collect();
    // Whole percents at both ends so the axis gets labels.
    let span = est
        .iter()
        .chain(&act)
        .fold(0.0_f64, |m, p| m.max(p[1].abs()))
        .ceil()
        .max(1.0);
    Plot::new(("accuracy", f.isin.to_string()))
        .height(200.0)
        .include_y(span)
        .include_y(-span)
        // Grid at 0.5/1/2 percent, so a few percent get labels.
        .y_grid_spacer(uniform_grid_spacer(|_| [0.5, 1.0, 2.0]))
        .allow_scroll(false)
        .allow_zoom(false)
        .allow_drag(false)
        .legend(Legend::default())
        .x_axis_formatter(move |m, _| label(m.value))
        .y_axis_formatter(|m, _| format!("{:+.1}%", m.value))
        .show(ui, |p| {
            p.hline(HLine::new("", 0.0).color(MUTED).width(0.5));
            p.line(
                Line::new("Published NAV", PlotPoints::from(act.clone()))
                    .color(MUTED)
                    .width(1.5),
            );
            p.points(
                Points::new("Published NAV", PlotPoints::from(act))
                    .color(MUTED)
                    .radius(2.5),
            );
            p.line(
                Line::new("Final estimate", PlotPoints::from(est.clone()))
                    .color(GREEN)
                    .width(1.5),
            );
            p.points(
                Points::new("Final estimate", PlotPoints::from(est))
                    .color(GREEN)
                    .radius(2.5),
            );
        });
    let bars: Vec<Bar> = days
        .iter()
        .enumerate()
        .filter_map(|(i, d)| {
            let e = (d.estimated - d.actual?) * 100.0;
            let fill = if d.replayed { AMBER.gamma_multiply(0.6) } else { AMBER };
            Some(Bar::new(i as f64, e).width(0.6).fill(fill).name(d.nav_date.to_string()))
        })
        .collect();
    let te = t.tracking_error.map(|x| x * 100.0);
    Plot::new(("errors", f.isin.to_string()))
        .height(120.0)
        .allow_scroll(false)
        .allow_zoom(false)
        .allow_drag(false)
        .include_y(0.0)
        .x_axis_formatter(move |m, _| label2(m.value))
        .y_axis_formatter(|m, _| format!("{:+.2}%", m.value))
        .show(ui, |p| {
            p.bar_chart(BarChart::new("Error (estimate − NAV)", bars).color(AMBER));
            if let Some(te) = te {
                for y in [te, -te] {
                    p.hline(
                        HLine::new("Tracking error", y)
                            .color(MUTED)
                            .style(LineStyle::dashed_loose()),
                    );
                }
            }
        });

    egui::Grid::new(("accuracy_days", f.isin.to_string()))
        .striped(true)
        .spacing([14.0, 3.0])
        .show(ui, |ui| {
            for h in ["Day", "Estimate", "NAV", "Error", "Confidence", ""] {
                ui.label(RichText::new(h).small().color(MUTED));
            }
            ui.end_row();
            for (i, d) in a.days.iter().enumerate().rev().take(10) {
                // Days without a NAV before this one, folded into it.
                let folded: Vec<String> = a.days[..i]
                    .iter()
                    .rev()
                    .take_while(|x| x.no_nav)
                    .map(|x| x.nav_date.format("%d %b").to_string())
                    .collect();
                let day = ui.label(d.nav_date.format("%a %d %b").to_string());
                if !folded.is_empty() {
                    day.on_hover_text(format!(
                        "The fund published no NAV on {}; this NAV covers it, and the estimate is both days compounded",
                        folded.join(", ")
                    ));
                }
                ui.label(signed(d.estimated, 2));
                match d.actual {
                    Some(x) => {
                        ui.label(signed(x, 2));
                        ui.label(pct(d.estimated - x, 3));
                    }
                    None if d.no_nav => {
                        ui.label(RichText::new("no NAV").color(MUTED))
                            .on_hover_text("The fund published no NAV this day; the estimate counts in the next day's");
                        ui.label("");
                    }
                    None => {
                        ui.label(RichText::new("pending").color(MUTED));
                        ui.label("");
                    }
                }
                ui.label(format!("{:.0}%", d.confidence * 100.0));
                let mut note: Vec<String> = Vec::new();
                if !folded.is_empty() {
                    note.push(format!("incl. {}", folded.join(", ")));
                }
                if d.replayed {
                    note.push("replayed".into());
                }
                ui.label(RichText::new(note.join(" · ")).small().color(MUTED));
                ui.end_row();
            }
        });
}

fn chart(ui: &mut Ui, f: &FundView) {
    // Runs of live and backfilled points; each run also takes the first point
    // of the next one so the line stays continuous.
    let mut runs: Vec<(bool, Vec<[f64; 2]>)> = Vec::new();
    for p in &f.series {
        let xy = [p.ts.timestamp() as f64, p.base_return * 100.0];
        match runs.last_mut() {
            Some((b, pts)) if *b == p.backfilled => pts.push(xy),
            Some((_, pts)) => {
                pts.push(xy);
                runs.push((p.backfilled, vec![xy]));
            }
            None => runs.push((p.backfilled, vec![xy])),
        }
    }
    let color = match f.series.last() {
        Some(p) if p.base_return < 0.0 => RED,
        _ => GREEN,
    };
    let mut plot = Plot::new(("intraday", f.isin.to_string()))
        .height(240.0)
        .allow_scroll(false)
        .allow_zoom(false)
        .allow_drag(false)
        .include_y(0.0)
        .x_axis_formatter(|mark, _| local_ts(mark.value, "%a %H:%M"))
        .y_axis_formatter(|mark, _| format!("{:+.2}%", mark.value))
        .label_formatter(|pos| {
            let p = match pos {
                HoverPosition::NearDataPoint { position, .. } | HoverPosition::Elsewhere { position } => position,
            };
            Some(format!("{}\n{:+.2}%", local_ts(p.x, "%a %H:%M"), p.y))
        });
    if let Some(r) = f.reference {
        plot = plot.include_x(r.timestamp() as f64);
    }
    if let Some(n) = f.next_valuation {
        plot = plot.include_x(n.timestamp() as f64);
    }
    plot.show(ui, |p| {
        p.hline(HLine::new("zero", 0.0).color(MUTED).width(0.5));
        for (backfilled, pts) in runs {
            let line = if backfilled {
                Line::new("Backfilled from history", PlotPoints::from(pts))
                    .color(color.gamma_multiply(0.6))
                    .style(LineStyle::dashed_loose())
                    .width(1.5)
            } else {
                Line::new(format!("Estimate ({})", f.base_currency), PlotPoints::from(pts))
                    .color(color)
                    .width(2.0)
            };
            p.line(line);
        }
    });
}

fn contributors(ui: &mut Ui, e: &EstimateView) {
    ui.label(RichText::new("Top contributors").strong());
    egui::Grid::new("contributors")
        .striped(true)
        .spacing([10.0, 4.0])
        .show(ui, |ui| {
            for h in ["Holding", "Weight", "Price", "FX", "Contrib.", ""] {
                ui.label(RichText::new(h).small().color(MUTED));
            }
            ui.end_row();
            for c in e.top_contributors(15) {
                let name = ui.label(truncate(&c.name, 28));
                if let Some(s) = &c.symbol {
                    name.on_hover_text(s);
                }
                ui.label(format!("{:.2}%", c.weight * 100.0));
                ui.label(signed(c.price_return, 2));
                ui.label(signed(c.fx_return, 2));
                ui.label(signed(c.contribution, 3).strong());
                ui.label(status_text(c.status));
                ui.end_row();
            }
        });
}

fn breakdowns(ui: &mut Ui, f: &FundView, e: &EstimateView) {
    ui.label(RichText::new("Currency effect").strong());
    egui::Grid::new("fx").spacing([10.0, 4.0]).show(ui, |ui| {
        ui.label("Return in local prices");
        ui.label(signed(e.local_return, 2));
        ui.end_row();
        ui.label("FX contribution");
        ui.label(signed(e.fx_contribution, 2));
        ui.end_row();
        if f.nav_currency != f.base_currency {
            ui.label(format!("{} vs {}", f.nav_currency, f.base_currency));
            ui.label(signed(e.nav_to_base_fx, 2));
            ui.end_row();
        }
        if !e.missing_fx.is_empty() {
            let list: Vec<String> = e.missing_fx.iter().map(ToString::to_string).collect();
            ui.label(RichText::new("No FX rate for").color(AMBER));
            ui.label(RichText::new(list.join(", ")).color(AMBER));
            ui.end_row();
        }
    });
    ui.add_space(8.0);

    if let Some(r) = &e.residual
        && r.weight > 1e-6
    {
        ui.label(RichText::new("Modelled part").strong());
        egui::Grid::new("residual").spacing([10.0, 4.0]).show(ui, |ui| {
            ui.label("Weight");
            ui.label(format!("{:.1}%", r.weight * 100.0));
            ui.end_row();
            ui.label("Modelled return");
            ui.label(signed(r.nav_return, 2));
            ui.end_row();
            ui.label("Contribution");
            ui.label(signed(r.contribution, 3));
            ui.end_row();
            ui.label("Method");
            ui.label(format!("{} (quality {:.2})", r.method, r.quality));
            ui.end_row();
        });
        ui.add_space(8.0);
    }

    bucket_table(
        ui,
        "Price source",
        e.by_status
            .iter()
            .filter(|(_, b)| b.weight.abs() > 1e-6)
            .map(|(s, b)| (status_text(*s).text().to_owned(), *b)),
    );
    ui.add_space(8.0);
    bucket_table(
        ui,
        "Region",
        e.by_region.iter().map(|(r, b)| (r.label().to_owned(), *b)),
    );
    ui.add_space(8.0);
    bucket_table(
        ui,
        "Currency",
        e.by_currency
            .iter()
            .take(8)
            .map(|(c, b)| (c.map_or("unknown".to_owned(), |c| c.to_string()), *b)),
    );
}

fn bucket_table(ui: &mut Ui, title: &str, rows: impl Iterator<Item = (String, Bucket)>) {
    ui.label(RichText::new(title).strong());
    egui::Grid::new(title)
        .striped(true)
        .spacing([10.0, 3.0])
        .show(ui, |ui| {
            for h in ["", "Weight", "Contrib."] {
                ui.label(RichText::new(h).small().color(MUTED));
            }
            ui.end_row();
            for (label, b) in rows {
                ui.label(label);
                ui.label(format!("{:.1}%", b.weight * 100.0));
                ui.label(signed(b.contribution, 3));
                ui.end_row();
            }
        });
}

fn confidence_label(ui: &mut Ui, e: &EstimateView) {
    let (text, color) = match e.confidence.level {
        ConfidenceLevel::High => ("High", GREEN),
        ConfidenceLevel::Medium => ("Medium", AMBER),
        ConfidenceLevel::Low => ("Low", RED),
    };
    ui.label(RichText::new(format!("{text} confidence")).color(color))
        .on_hover_text(format!("Score {:.2}", e.confidence.score));
}

pub(crate) fn status_text(s: SignalStatus) -> RichText {
    let color = match s {
        SignalStatus::Live | SignalStatus::Cash | SignalStatus::Closed => GREEN,
        SignalStatus::AltListing | SignalStatus::Proxy => AMBER,
        SignalStatus::Stale => MUTED,
        SignalStatus::Untracked => RED,
    };
    RichText::new(s.label()).small().color(color)
}

pub(crate) fn pct(x: f64, digits: usize) -> String {
    format!("{:+.*}%", digits, x * 100.0)
}

pub(crate) fn signed(x: f64, digits: usize) -> RichText {
    let color = if x > 0.0 {
        GREEN
    } else if x < 0.0 {
        RED
    } else {
        MUTED
    };
    RichText::new(pct(x, digits)).color(color)
}

pub(crate) fn local(t: DateTime<Utc>, fmt: &str) -> String {
    t.with_timezone(&Local).format(fmt).to_string()
}

pub(crate) fn local_ts(secs: f64, fmt: &str) -> String {
    Local
        .timestamp_opt(secs as i64, 0)
        .single()
        .map(|t| t.format(fmt).to_string())
        .unwrap_or_default()
}

pub(crate) fn ago(t: DateTime<Utc>) -> String {
    let s = (Utc::now() - t).num_seconds().max(0);
    match s {
        0..=59 => format!("{s} s ago"),
        60..=3599 => format!("{} min ago", s / 60),
        _ => format!("at {}", local(t, "%H:%M")),
    }
}

pub(crate) fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_owned()
    } else {
        s.chars().take(n - 1).chain(std::iter::once('…')).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_values_sort_last_both_ways() {
        let keys = [Some(0.01), None, Some(-0.02), Some(0.03)];
        for (ascending, want) in [(true, [2, 0, 3, 1]), (false, [3, 0, 2, 1])] {
            let mut idx = [0, 1, 2, 3];
            idx.sort_by(|&a, &b| order_keys(keys[a], keys[b], ascending));
            assert_eq!(idx, want);
        }
    }
}
