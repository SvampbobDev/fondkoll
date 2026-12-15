//! The egui window: an overview of all funds and a detail view for the
//! selected one. The UI only reads engine snapshots; it never blocks on I/O.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use eframe::egui::{self, RichText, Ui};
use egui_plot::{
    Bar, BarChart, HLine, HoverPosition, Legend, Line, LineStyle, Plot, PlotPoints, Points, uniform_grid_spacer,
};
use fondkoll_core::valuation_fit::MIN_FIT_DAYS;
use fondkoll_core::{Bucket, Candidate, ConfidenceLevel, Isin, SignalStatus};
use fondkoll_data::Config;
use fondkoll_engine::{AccuracyView, EngineHandle, EstimateView, FundView, Snapshot, Updater};

use crate::fund_list::{self, ListOrder};
use crate::history::HistoryView;
use crate::holdings::HoldingsTable;
use crate::locale::{self, ago, local, pct};
use crate::settings::Settings;

use crate::theme::{AMBER, GREEN, MUTED, RED};

/// Window size and position and the UI state, kept in the data folder.
const WINDOW_STATE_FILE: &str = "window.ron";

pub fn run(cfg: Config, note: String) -> Result<(), String> {
    crate::i18n::set_language(cfg.language);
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
            crate::theme::apply(&cc.egui_ctx);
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
                show_problems: false,
                order: kept.order,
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
pub(crate) struct UiState {
    pub(crate) selected: Option<Isin>,
    pub(crate) tab: DetailTab,
    pub(crate) order: ListOrder,
}

/// Sections of the fund detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub(crate) enum DetailTab {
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
    /// The Problems window is open.
    show_problems: bool,
    /// The fund list's order.
    order: ListOrder,
    /// What became of applying a suggested valuation point, per fund.
    fit_message: Option<(Isin, bool, String)>,
}

impl eframe::App for FondkollApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let state = UiState {
            selected: self.selected,
            tab: self.tab,
            order: self.order,
        };
        eframe::set_value(storage, eframe::APP_KEY, &state);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        // Settings can change the language; Save and apply switches it here.
        crate::i18n::set_language(self.engine.config().language);
        let snap = self.engine.snapshot();
        // Relative times ("updated 30 s ago") stay current without engine events.
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(5));

        egui::Panel::top("status").show(ui, |ui| self.top_bar(ui, &snap));
        let listed = fund_list::ordered(&snap.funds, self.order);
        egui::Panel::left("funds")
            .resizable(true)
            .default_size(320.0)
            .size_range(260.0..=480.0)
            .frame(egui::Frame::new().fill(crate::theme::BACKGROUND))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    let shown = fund_list::selected(&listed, self.selected).map(|f| f.isin);
                    if let Some(isin) = fund_list::show(ui, &listed, shown, &mut self.order) {
                        self.selected = Some(isin);
                    }
                });
            });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                if snap.funds.is_empty() {
                    ui.add_space(20.0);
                    ui.label(t!("empty-no-funds"));
                    if ui.button(t!("empty-add-fund")).clicked() {
                        self.settings.open_add_fund(&self.engine);
                    }
                    return;
                }
                if let Some(f) = fund_list::selected(&listed, self.selected) {
                    detail_header(ui, f);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        for (t, label) in [
                            (DetailTab::Today, t!("tab-today")),
                            (DetailTab::Holdings, t!("tab-owns")),
                            (DetailTab::History, t!("tab-history")),
                            (DetailTab::Accuracy, t!("tab-accuracy")),
                        ] {
                            let text = RichText::new(label);
                            let text = if self.tab == t {
                                text.color(crate::theme::ACCENT)
                            } else {
                                text
                            };
                            ui.selectable_value(&mut self.tab, t, text);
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
        problems_window(&ctx, &snap.status.errors, &mut self.show_problems);
    }
}

impl FondkollApp {
    /// Name, when the last update finished, and the buttons; problems and
    /// data sources as small marks.
    fn top_bar(&mut self, ui: &mut Ui, snap: &Snapshot) {
        let s = &snap.status;
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(crate::theme::semibold(
                RichText::new("Fondkoll").size(crate::theme::TITLE),
            ));
            ui.add_space(8.0);
            if s.activity.is_some() {
                ui.spinner();
            }
            let updated = match s.last_update {
                Some(t) => t!("top-updated", when = ago(t)),
                None => t!("top-not-updated"),
            };
            ui.label(RichText::new(updated).color(MUTED))
                .on_hover_text(updated_hover(s.activity.as_deref(), s.next_update, &s.open_markets));
            crate::update::notice(ui, &self.updater);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(t!("top-settings"))
                    .on_hover_text(t!("top-settings-hover"))
                    .clicked()
                {
                    self.settings.open(&self.engine);
                }
                if ui
                    .button(t!("top-refresh"))
                    .on_hover_text(t!("top-refresh-hover"))
                    .clicked()
                {
                    self.engine.refresh();
                }
                if ui.button(t!("top-add-fund")).clicked() {
                    self.settings.open_add_fund(&self.engine);
                }
                crate::update::version_label(ui, &self.updater);
                crate::sources::button(ui, &s.sources, &mut self.show_sources);
                if !s.errors.is_empty() {
                    let mark = RichText::new(format!("⚠ {}", s.errors.len())).color(AMBER);
                    if ui.button(mark).on_hover_text(t!("top-problems-hover")).clicked() {
                        self.show_problems = !self.show_problems;
                    }
                }
            });
        });
        ui.add_space(4.0);
    }
}

/// The latest update's problems, newest first.
fn problems_window(ctx: &egui::Context, errors: &[String], open: &mut bool) {
    if errors.is_empty() {
        *open = false;
        return;
    }
    egui::Window::new(t!("problems-title"))
        .id(egui::Id::unique("problems_window"))
        .open(open)
        .resizable(true)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                for e in errors.iter().rev() {
                    ui.label(RichText::new(e).small());
                }
            });
        });
}

/// The hover text of "Updated …": what is running, the next update and
/// the open markets.
fn updated_hover(activity: Option<&str>, next: Option<DateTime<Utc>>, open: &[String]) -> String {
    let mut lines = Vec::new();
    if let Some(a) = activity {
        lines.push(a.to_owned());
    }
    if let Some(t) = next {
        lines.push(t!("top-next-update", time = locale::time_secs(t)));
    }
    if open.is_empty() {
        lines.push(t!("top-markets-closed"));
    } else {
        lines.push(t!("top-markets-open", markets = open.join(", ")));
    }
    lines.join("\n")
}

/// Says that an estimate is the last stored one, not live.
pub(crate) fn stored_note(at: DateTime<Utc>) -> String {
    t!("header-stored", time = locale::day_time(at))
}

/// A secondary line of the fund header.
fn secondary(text: impl Into<String>) -> RichText {
    RichText::new(text).size(crate::theme::SMALL).color(MUTED)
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
                ui.label(crate::theme::semibold(signed(e.base_return, 2).size(crate::theme::HEADLINE)));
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
                    ui.label(
                        crate::theme::semibold(signed(p.base_return, 2).size(crate::theme::HEADLINE)).color(MUTED),
                    );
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
            ui.label(secondary(format!("Measured from {}", local(r, "%a %d %b %H:%M"))));
        }
        if let Some(n) = f.next_valuation {
            ui.label(secondary(format!(
                "· estimate for the NAV of {}",
                local(n, "%a %d %b %H:%M")
            )));
        }
        // Columns of the old overview table that the fund list does not show.
        match (&f.estimate, f.stored_estimate()) {
            (Some(e), _) => {
                ui.label(secondary(format!("· updated {}", local(e.at, "%H:%M"))));
            }
            (None, Some(p)) => {
                ui.label(secondary(format!("· updated {}", local(p.ts, "%H:%M"))))
                    .on_hover_text(stored_note(p.ts));
            }
            (None, None) => {}
        }
        if let Some(te) = f.accuracy.as_ref().and_then(|a| a.tuning.tracking_error) {
            ui.label(secondary(format!("· tracking error ±{:.2}%", te * 100.0)))
                .on_hover_text("Recent root-mean-square error of final estimates against published NAVs");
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
        ui.label(secondary(text));
    }
    if let Some(n) = &f.last_nav {
        let mut text = format!("Last NAV: {:.4} {} on {}", n.value, n.currency, n.date);
        if let Some(c) = n.change {
            text.push_str(&format!(" ({})", pct(c, 2)));
        }
        if let Some(s) = &n.source_id {
            text.push_str(&format!(" · from {s}"));
        }
        ui.label(secondary(text));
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
        ui.label(secondary(format!(
            "Proxy model: {} · R² {:.2} over {} days · {use_note}",
            terms.join(", "),
            m.r_squared,
            m.n_obs
        )));
    }
}

/// Today's intraday chart, contributors and breakdowns.
fn today(ui: &mut Ui, f: &FundView) {
    chart(ui, f);
    ui.add_space(8.0);
    if let Some(e) = &f.estimate {
        // Side by side only where both tables fit; beside the fund list they
        // would overlap, so they stack.
        if ui.available_width() >= 1100.0 {
            ui.columns(2, |cols| {
                contributors(&mut cols[0], e);
                breakdowns(&mut cols[1], f, e);
            });
        } else {
            contributors(ui, e);
            ui.add_space(12.0);
            breakdowns(ui, f, e);
        }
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
        .x_axis_formatter(|mark, _| locale::day_time_ts(mark.value))
        .y_axis_formatter(|mark, _| format!("{:+.2}%", mark.value))
        .label_formatter(|pos| {
            let p = match pos {
                HoverPosition::NearDataPoint { position, .. } | HoverPosition::Elsewhere { position } => position,
            };
            Some(format!("{}\n{:+.2}%", locale::day_time_ts(p.x), p.y))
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

/// How sure an estimate is, in plain words and its colour.
pub(crate) fn sure_text(level: ConfidenceLevel) -> RichText {
    match level {
        ConfidenceLevel::High => RichText::new(t!("sure-high")).color(GREEN),
        ConfidenceLevel::Medium => RichText::new(t!("sure-medium")).color(AMBER),
        ConfidenceLevel::Low => RichText::new(t!("sure-low")).color(RED),
    }
}

fn confidence_label(ui: &mut Ui, e: &EstimateView) {
    ui.label(sure_text(e.confidence.level))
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
    use chrono::TimeZone;

    #[test]
    fn updated_hover_lists_activity_next_update_and_markets() {
        let next = Utc.with_ymd_and_hms(2026, 12, 15, 16, 30, 0).unwrap();
        let text = updated_hover(Some("Fetching prices"), Some(next), &["XSTO".into(), "XNAS".into()]);
        assert!(text.contains("Fetching prices"));
        assert!(text.contains(&format!("Next update at {}", locale::time_secs(next))));
        assert!(text.contains("Markets open now: XSTO, XNAS"));
        assert!(updated_hover(None, None, &[]).contains("No markets the funds trade on are open"));
    }

    #[test]
    fn sure_words() {
        assert_eq!(sure_text(ConfidenceLevel::High).text(), "Quite sure");
        assert_eq!(sure_text(ConfidenceLevel::Medium).text(), "Fairly sure");
        assert_eq!(sure_text(ConfidenceLevel::Low).text(), "Unsure");
    }
}
