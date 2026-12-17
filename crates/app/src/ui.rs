//! The egui window: an overview of all funds and a detail view for the
//! selected one. The UI only reads engine snapshots; it never blocks on I/O.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use eframe::egui::{self, Align2, RichText, Ui};
use egui_plot::{HLine, PlotPoint, Points, Text, VLine};

use crate::chart::{Series, TimeChart, XAxis};
use fondkoll_core::{Bucket, ConfidenceLevel, Isin, SignalStatus};
use fondkoll_data::Config;
use fondkoll_engine::{EngineHandle, EstimateView, FundView, Region, Snapshot, Updater};

use crate::fund_list::{self, ListOrder};
use crate::history::HistoryView;
use crate::holdings::HoldingsTable;
use crate::locale::{self, ago, pct};
use crate::owned::AmountEdit;
use crate::quick_add::{QuickAdd, QuickAddEvent};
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
                quick_add: QuickAdd::default(),
                amount: AmountEdit::default(),
            }))
        }),
    )
    .map_err(|e| e.to_string())
}

/// Show an alert as a desktop notification, on its own thread so a slow
/// notification service never holds up the engine.
fn show_alert(alert: fondkoll_engine::Alert) {
    let (title, body) = alert_text_in(crate::i18n::language(), &alert);
    tracing::info!(?alert, "alert");
    std::thread::spawn(move || {
        if let Err(e) = notify_rust::Notification::new()
            .appname("Fondkoll")
            .summary(&title)
            .body(&body)
            .show()
        {
            tracing::warn!("cannot show notification: {e}");
        }
    });
}

/// An alert's title and body in `lang`.
fn alert_text_in(lang: crate::i18n::Language, alert: &fondkoll_engine::Alert) -> (String, String) {
    use fondkoll_engine::Alert;
    match alert {
        Alert::EstimateMove {
            fund,
            nav_return,
            coverage,
        } => (
            t_in!(
                lang,
                "alert-move-title",
                fund = fund,
                change = locale::pct_in(lang, *nav_return, 2)
            ),
            t_in!(lang, "alert-move-body", coverage = locale::share_in(lang, *coverage, 0)),
        ),
        Alert::NavDiffers {
            fund,
            nav_date,
            nav_return,
            estimated,
        } => (
            t_in!(
                lang,
                "alert-nav-title",
                fund = fund,
                change = locale::pct_in(lang, *nav_return, 2)
            ),
            t_in!(
                lang,
                "alert-nav-body",
                date = locale::weekday_date_in(lang, *nav_date),
                change = locale::pct_in(lang, *nav_return, 2),
                estimated = locale::pct_in(lang, *estimated, 2)
            ),
        ),
    }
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
    /// The fund search for the empty window and the Add fund window.
    quick_add: QuickAdd,
    /// The amount you own of the chosen fund, as edited in its header.
    amount: AmountEdit,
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
        // The config, not the snapshot: a starting engine has not listed its
        // funds yet, and the search must not flash up meanwhile.
        let no_funds = self.engine.config().funds.is_empty();
        let mut event = None;
        if !no_funds {
            egui::Panel::left("funds")
                .resizable(true)
                .default_size(320.0)
                .size_range(260.0..=480.0)
                .frame(egui::Frame::new().fill(crate::theme::BACKGROUND))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                        let shown = fund_list::selected(&listed, self.selected).map(|f| f.isin);
                        if let Some(isin) =
                            fund_list::show(ui, &listed, snap.portfolio.as_ref(), shown, &mut self.order)
                        {
                            self.selected = Some(isin);
                        }
                    });
                });
        }
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                if no_funds {
                    ui.add_space((ui.available_height() * 0.2).max(24.0));
                    event = self.quick_add.show(ui, &self.engine);
                    return;
                }
                if snap.funds.is_empty() {
                    ui.add_space(20.0);
                    ui.label(RichText::new(t!("quick-add-waiting")).color(MUTED));
                    return;
                }
                if let Some(f) = fund_list::selected(&listed, self.selected) {
                    if let Some(units) = crate::header::show(ui, f, &mut self.amount) {
                        match crate::owned::save_units(&self.engine, &f.isin, units) {
                            Ok(_) => {
                                self.amount.close();
                                self.settings.units_saved(&f.isin, units);
                            }
                            Err(e) => self.amount.fail(t!("owned-save-failed", error = e)),
                        }
                    }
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
                            crate::accuracy::opening(ui, f);
                            let message = self.fit_message.as_ref().filter(|m| m.0 == f.isin);
                            let message = message.map(|m| (m.1, m.2.as_str()));
                            if let Some(c) = crate::accuracy::valuation_fit(ui, f, message) {
                                self.fit_message =
                                    Some(match self.settings.apply_valuation(&self.engine, &f.isin, &c) {
                                        Ok(()) => (f.isin, true, t!("accuracy-saved", candidate = c.to_string())),
                                        Err(e) => (f.isin, false, t!("accuracy-save-failed", error = e.to_string())),
                                    });
                            }
                            if let Some(a) = &f.accuracy {
                                crate::accuracy::show(ui, f, a);
                            }
                        }
                    }
                }
            });
        });
        let ctx = ui.ctx().clone();
        // With no funds the search is already in the middle of the window:
        // Add fund puts the cursor there instead.
        if no_funds {
            if std::mem::take(&mut self.quick_add.window_open) {
                self.quick_add.focus();
            }
        } else if let Some(e) = self.quick_add.window(&ctx, &self.engine) {
            event = Some(e);
        }
        self.quick_added(event);
        self.settings.show(&ctx, &self.engine);
        crate::sources::window(&ctx, &snap.status.sources, &mut self.show_sources);
        problems_window(&ctx, &snap.status.errors, &mut self.show_problems);
    }
}

impl FondkollApp {
    /// Act on what the quick fund search did.
    fn quick_added(&mut self, event: Option<QuickAddEvent>) {
        match event {
            Some(QuickAddEvent::Added(isin)) => {
                self.selected = Some(isin);
                self.tab = DetailTab::Today;
                self.settings.fund_added(&self.engine, &isin);
            }
            Some(QuickAddEvent::AlreadyListed(isin)) => {
                self.selected = Some(isin);
                self.tab = DetailTab::Today;
            }
            Some(QuickAddEvent::ManualEntry) => self.settings.open_manual_entry(&self.engine),
            None => {}
        }
    }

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
                    self.quick_add.window_open = true;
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

/// Today's intraday chart, contributors and breakdowns.
fn today(ui: &mut Ui, f: &FundView) {
    // A fund just added has no points until its first update; the header
    // already says "No estimate yet", and an empty chart draws odd axes.
    if !f.series.is_empty() {
        chart(ui, f);
        ui.add_space(8.0);
    }
    if let Some(e) = &f.estimate {
        // Side by side only where both fit; beside the fund list they would
        // overlap, so they stack.
        if ui.available_width() >= 1100.0 {
            ui.columns(2, |cols| {
                contributors(&mut cols[0], e);
                how_today(&mut cols[1], f, e);
            });
        } else {
            contributors(ui, e);
            ui.add_space(12.0);
            how_today(ui, f, e);
        }
    }
}

/// Today's breakdowns, behind the disclosure.
fn how_today(ui: &mut Ui, f: &FundView, e: &EstimateView) {
    egui::CollapsingHeader::new(t!("today-breakdown-title"))
        .id_salt("how-today")
        .show(ui, |ui| breakdowns(ui, f, e));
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
    let last = f
        .series
        .last()
        .map(|p| [p.ts.timestamp() as f64, p.base_return * 100.0]);
    let color = match last {
        Some([_, y]) if y < 0.0 => RED,
        _ => GREEN,
    };
    // The window from the valuation point to the next one; without them, the
    // points, or the last hour.
    let secs = |t: Option<chrono::DateTime<chrono::Utc>>| t.map(|t| t.timestamp() as f64);
    let first = f.series.first().map(|p| p.ts.timestamp() as f64);
    let now = chrono::Utc::now().timestamp() as f64;
    let start = secs(f.reference).or(first).unwrap_or(now - 3600.0);
    let end = secs(f.next_valuation)
        .or(last.map(|[x, _]| x))
        .unwrap_or(now)
        .max(start);

    // The filled-in parts share the estimate's name, so the hover popup shows
    // one value, with a note saying how it was made.
    let name = t!("today-estimate", currency = f.base_currency.to_string());
    let series: Vec<Series> = runs
        .into_iter()
        .map(|(backfilled, pts)| {
            if backfilled {
                Series {
                    in_legend: false,
                    note: Some(t!("today-filled-in")),
                    ..Series::line(name.as_str(), pts, color.gamma_multiply(0.55), 2.0)
                }
            } else {
                Series::line(name.as_str(), pts, color, 2.0)
            }
        })
        .collect();

    let next = f.next_valuation;
    TimeChart::new(
        ("intraday", f.isin.to_string(), f.reference),
        240.0,
        XAxis::Time,
        (start, end),
        1800.0,
    )
    .show(ui, &series, |p, view| {
        p.hline(HLine::new("", 0.0).color(MUTED).width(0.5));
        if let Some(n) = next {
            let x = n.timestamp() as f64;
            p.vline(VLine::new("", x).color(MUTED.gamma_multiply(0.5)).width(1.0));
            let text = t!("today-price-set", time = locale::time(n));
            p.text(
                Text::new(
                    "",
                    PlotPoint::new(x, view.y.1),
                    RichText::new(text).small().color(MUTED),
                )
                .anchor(Align2::RIGHT_TOP),
            );
        }
        // The latest point, with its value beside it.
        if let Some([x, y]) = last {
            p.points(Points::new("", vec![[x, y]]).radius(4.0).color(color));
            let left_half = x < view.x.0 + 0.8 * (view.x.1 - view.x.0);
            let anchor = if left_half {
                Align2::LEFT_BOTTOM
            } else {
                Align2::RIGHT_BOTTOM
            };
            p.text(
                Text::new(
                    "",
                    PlotPoint::new(x, y),
                    RichText::new(format!(" {} ", pct(y / 100.0, 2))).color(color),
                )
                .anchor(anchor),
            );
        }
    });
}

fn contributors(ui: &mut Ui, e: &EstimateView) {
    ui.label(RichText::new(t!("today-moved-most")).strong());
    egui::Grid::new("contributors")
        .striped(true)
        .spacing([10.0, 4.0])
        .show(ui, |ui| {
            for h in [
                t!("today-col-holding"),
                t!("today-col-share"),
                t!("today-col-price"),
                t!("today-col-currency"),
                t!("today-col-effect"),
                String::new(),
            ] {
                ui.label(RichText::new(h).small().color(MUTED));
            }
            ui.end_row();
            for c in e.top_contributors(15) {
                let name = ui.label(truncate(&c.name, 28));
                if let Some(s) = &c.symbol {
                    name.on_hover_text(s);
                }
                ui.label(locale::share(c.weight, 2));
                ui.label(signed(c.price_return, 2));
                ui.label(signed(c.fx_return, 2));
                ui.label(signed(c.contribution, 3).strong());
                ui.label(status_text(c.status));
                ui.end_row();
            }
        });
}

fn breakdowns(ui: &mut Ui, f: &FundView, e: &EstimateView) {
    ui.label(RichText::new(t!("today-currency-effect")).strong());
    egui::Grid::new("fx").spacing([10.0, 4.0]).show(ui, |ui| {
        ui.label(t!("today-local-return"));
        ui.label(signed(e.local_return, 2));
        ui.end_row();
        ui.label(t!("today-fx-contribution"));
        ui.label(signed(e.fx_contribution, 2));
        ui.end_row();
        if f.nav_currency != f.base_currency {
            ui.label(t!(
                "today-fund-currency",
                fund = f.nav_currency.to_string(),
                base = f.base_currency.to_string()
            ));
            ui.label(signed(e.nav_to_base_fx, 2));
            ui.end_row();
        }
        if !e.missing_fx.is_empty() {
            let list: Vec<String> = e.missing_fx.iter().map(ToString::to_string).collect();
            ui.label(RichText::new(t!("today-no-rate")).color(AMBER));
            ui.label(RichText::new(list.join(", ")).color(AMBER));
            ui.end_row();
        }
    });
    ui.add_space(8.0);

    if let Some(r) = &e.residual
        && r.weight > 1e-6
    {
        ui.label(RichText::new(t!("today-estimated-part")).strong());
        egui::Grid::new("residual").spacing([10.0, 4.0]).show(ui, |ui| {
            ui.label(t!("today-share-of-fund"));
            ui.label(locale::share(r.weight, 1));
            ui.end_row();
            ui.label(t!("today-estimated-move"));
            ui.label(signed(r.nav_return, 2));
            ui.end_row();
            ui.label(t!("today-effect"));
            ui.label(signed(r.contribution, 3));
            ui.end_row();
            ui.label(t!("today-method"));
            ui.label(t!(
                "today-method-quality",
                method = r.method.as_str(),
                quality = locale::num(r.quality, 2)
            ));
            ui.end_row();
        });
        ui.add_space(8.0);
    }

    bucket_table(
        ui,
        "price_source",
        &t!("today-price-source"),
        e.by_status
            .iter()
            .filter(|(_, b)| b.weight.abs() > 1e-6)
            .map(|(s, b)| (status_name(*s), *b)),
    );
    ui.add_space(8.0);
    bucket_table(
        ui,
        "region",
        &t!("today-region"),
        e.by_region.iter().map(|(r, b)| (region_name(*r), *b)),
    );
    ui.add_space(8.0);
    bucket_table(
        ui,
        "currency",
        &t!("today-currency"),
        e.by_currency
            .iter()
            .take(8)
            .map(|(c, b)| (c.map_or_else(|| t!("today-unknown"), |c| c.to_string()), *b)),
    );
}

fn bucket_table(ui: &mut Ui, id: &str, title: &str, rows: impl Iterator<Item = (String, Bucket)>) {
    ui.label(RichText::new(title).strong());
    egui::Grid::new(id).striped(true).spacing([10.0, 3.0]).show(ui, |ui| {
        for h in [String::new(), t!("today-col-share"), t!("today-col-effect")] {
            ui.label(RichText::new(h).small().color(MUTED));
        }
        ui.end_row();
        for (label, b) in rows {
            ui.label(label);
            ui.label(locale::share(b.weight, 1));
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

/// Where a holding's price comes from, in a word or two.
pub(crate) fn status_name(s: SignalStatus) -> String {
    match s {
        SignalStatus::Live => t!("status-live"),
        SignalStatus::AltListing => t!("status-alt-listing"),
        SignalStatus::Proxy => t!("status-proxy"),
        SignalStatus::Cash => t!("status-cash"),
        SignalStatus::Closed => t!("status-closed"),
        SignalStatus::Stale => t!("status-stale"),
        SignalStatus::Untracked => t!("status-untracked"),
    }
}

fn region_name(r: Region) -> String {
    match r {
        Region::Sweden => t!("region-sweden"),
        Region::Nordics => t!("region-nordics"),
        Region::Europe => t!("region-europe"),
        Region::NorthAmerica => t!("region-north-america"),
        Region::Japan => t!("region-japan"),
        Region::AsiaPacific => t!("region-asia-pacific"),
        Region::Emerging => t!("region-emerging"),
        Region::Unknown => t!("region-unknown"),
    }
}

pub(crate) fn status_text(s: SignalStatus) -> RichText {
    let color = match s {
        SignalStatus::Live | SignalStatus::Cash | SignalStatus::Closed => GREEN,
        SignalStatus::AltListing | SignalStatus::Proxy => AMBER,
        SignalStatus::Stale => MUTED,
        SignalStatus::Untracked => RED,
    };
    RichText::new(status_name(s)).small().color(color)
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

    #[test]
    fn alert_text_in_both_languages() {
        use crate::i18n::Language;
        use fondkoll_engine::Alert;
        let moved = Alert::EstimateMove {
            fund: "Fund A".into(),
            nav_return: 0.025,
            coverage: 0.93,
        };
        assert_eq!(
            alert_text_in(Language::En, &moved),
            (
                "Fund A +2.50%".to_owned(),
                "Estimated move since the last official price, 93% priced live.".to_owned()
            )
        );
        assert_eq!(alert_text_in(Language::Sv, &moved).0, "Fund A +2,50\u{a0}%");

        let date = chrono::NaiveDate::from_ymd_opt(2025, 12, 15).unwrap();
        let differs = Alert::NavDiffers {
            fund: "Fund A".into(),
            nav_date: date,
            nav_return: 0.012,
            estimated: 0.004,
        };
        let (title, body) = alert_text_in(Language::En, &differs);
        assert_eq!(title, "Fund A: official price +1.20%");
        assert!(body.contains(&locale::weekday_date_in(Language::En, date)), "{body}");
        assert!(body.contains("+0.40%"), "{body}");
        let (_, body) = alert_text_in(Language::Sv, &differs);
        assert!(body.contains(&locale::weekday_date_in(Language::Sv, date)), "{body}");
    }
}
