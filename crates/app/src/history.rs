//! The History tab of the fund detail: NAV history over a chosen range,
//! trailing returns, comparison with other funds, and past days' intraday
//! estimates against the published NAV.
//!
//! History is too large to copy into every engine snapshot, so this view
//! reads the database itself through a read-only connection. Queries are
//! small and cached until the engine finishes its next update.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Datelike, NaiveDate, TimeDelta, Utc};
use eframe::egui::{self, Align2, Color32, RichText, Ui};
use egui_plot::{HLine, PlotPoint, Points, Text};
use fondkoll_core::series::{self, DatedSeries, Period};
use fondkoll_core::{Currency, Isin, NavPoint, Symbol};
use fondkoll_data::export::{export_csv, export_dir};
use fondkoll_data::yahoo::fx_symbol;
use fondkoll_data::{Interval, IntradayPoint, Store, TimeRange};
use fondkoll_engine::{FundView, Snapshot, ValuationWindow, daily_currency_key};

use crate::chart::{Series, Swatch, TimeChart, XAxis};
use crate::locale::{self, pct, share};
use crate::theme::{GREEN, MUTED, RED, TEXT};
use crate::ui::signed;

/// Ranges offered for the chart.
const RANGES: [Period; 8] = [
    Period::Months(1),
    Period::Months(3),
    Period::Months(6),
    Period::YearToDate,
    Period::Years(1),
    Period::Years(3),
    Period::Years(5),
    Period::Max,
];

/// Columns of the returns table.
const COLUMNS: [Period; 10] = [
    Period::Day,
    Period::Week,
    Period::Months(1),
    Period::Months(3),
    Period::Months(6),
    Period::YearToDate,
    Period::Years(1),
    Period::Years(3),
    Period::Years(5),
    Period::Max,
];

/// Line colours: the selected fund first, then compared funds.
const PALETTE: [Color32; 6] = [
    Color32::from_rgb(90, 170, 255),
    Color32::from_rgb(240, 160, 60),
    Color32::from_rgb(190, 120, 230),
    Color32::from_rgb(100, 210, 190),
    Color32::from_rgb(230, 110, 150),
    Color32::from_rgb(200, 200, 110),
];

const REOPEN_AFTER: Duration = Duration::from_secs(5);

#[derive(Debug)]
struct Reader {
    path: PathBuf,
    store: Store,
}

/// A benchmark's currency (once known) and daily closes.
type Benchmark = (Option<Currency>, Vec<(NaiveDate, f64)>);

/// One line of the chart and row of the returns table.
#[derive(Debug, Clone)]
struct Shown {
    name: String,
    /// Unknown for a benchmark whose prices are not stored yet.
    currency: Option<Currency>,
    series: Vec<(NaiveDate, f64)>,
    /// Asked for the base currency, but no FX history is stored yet.
    no_fx: bool,
    benchmark: bool,
}

impl Shown {
    fn label(&self) -> String {
        match self.currency {
            Some(c) => format!("{} ({c})", self.name),
            None => self.name.clone(),
        }
    }
}

#[derive(Debug)]
pub struct HistoryView {
    reader: Option<Reader>,
    reader_error: Option<(String, Instant)>,
    range: Period,
    /// Show every fund in the base currency instead of its NAV currency.
    in_base: bool,
    compare: BTreeSet<Isin>,
    /// Benchmark symbols shown next to the fund.
    benchmarks: BTreeSet<String>,
    /// Engine update the caches belong to.
    loaded_for: Option<DateTime<Utc>>,
    navs: HashMap<Isin, Vec<(NaiveDate, f64)>>,
    /// Daily US dollar rates per currency (units per USD).
    fx: HashMap<Currency, Vec<(NaiveDate, f64)>>,
    /// Daily closes per benchmark symbol, with their currency.
    bench: HashMap<String, Benchmark>,
    curves: HashMap<(Isin, NaiveDate), Vec<IntradayPoint>>,
    /// Selected past day per fund.
    day: HashMap<Isin, NaiveDate>,
    /// Outcome of the last CSV export: the folder, or what went wrong.
    exported: Option<Result<(PathBuf, String), String>>,
    /// The chart's lines and what they were built for.
    lines: Option<(LinesKey, Arc<Lines>)>,
}

/// A fund on the chart: ISIN, name and NAV currency.
type LineFund = (Isin, String, Currency);

/// What the chart's lines are built from.
#[derive(Debug, PartialEq)]
struct LinesKey {
    funds: Vec<LineFund>,
    base: Currency,
    in_base: bool,
    picked: Vec<String>,
}

/// The chart's lines, and the picked benchmarks without stored prices.
#[derive(Debug)]
struct Lines {
    shown: Vec<Shown>,
    no_prices: Vec<String>,
}

impl Default for HistoryView {
    fn default() -> Self {
        HistoryView {
            reader: None,
            reader_error: None,
            range: Period::Years(1),
            in_base: false,
            compare: BTreeSet::new(),
            benchmarks: BTreeSet::new(),
            loaded_for: None,
            navs: HashMap::new(),
            fx: HashMap::new(),
            bench: HashMap::new(),
            curves: HashMap::new(),
            day: HashMap::new(),
            exported: None,
            lines: None,
        }
    }
}

impl HistoryView {
    pub fn show(&mut self, ui: &mut Ui, snap: &Snapshot, f: &FundView, db_path: PathBuf) {
        let db_dir = db_path.parent().map(PathBuf::from).unwrap_or_default();
        if snap.status.last_update != self.loaded_for {
            self.loaded_for = snap.status.last_update;
            self.clear_caches();
        }
        if let Err(e) = self.ensure_reader(db_path) {
            ui.label(RichText::new(t!("history-unavailable", error = e)).color(MUTED));
            return;
        }

        self.range_and_compare(ui, snap, f);
        let funds: Vec<LineFund> = std::iter::once(f)
            .chain(
                snap.funds
                    .iter()
                    .filter(|x| x.isin != f.isin && self.compare.contains(&x.isin)),
            )
            .map(|x| (x.isin, x.name.clone(), x.nav_currency))
            .collect();
        let picked: Vec<String> = Self::benchmark_choices(snap, f)
            .into_iter()
            .filter(|s| self.benchmarks.contains(s))
            .collect();
        let built = self.lines(funds, f.base_currency, picked);
        let (lines, no_prices) = (&built.shown, &built.no_prices);
        if lines[0].series.len() < 2 {
            ui.add_space(8.0);
            ui.label(RichText::new(t!("history-no-prices")).color(MUTED));
        } else {
            self.chart(ui, f.isin, lines);
            if !no_prices.is_empty() {
                ui.label(
                    RichText::new(t!("history-no-bench-prices", symbols = no_prices.join(", ")))
                        .small()
                        .color(MUTED),
                );
            }
            ui.add_space(8.0);
            self.returns_table(ui, f.isin, lines);
        }
        ui.add_space(14.0);
        self.past_days(ui, f);
        ui.add_space(14.0);
        self.export(ui, snap, &db_dir);
    }

    /// Export every fund's stored NAVs, intraday estimates and finals as CSV
    /// into a new folder under Downloads (or next to the database).
    fn export(&mut self, ui: &mut Ui, snap: &Snapshot, db_dir: &std::path::Path) {
        ui.horizontal(|ui| {
            if ui
                .button(t!("history-export"))
                .on_hover_text(t!("history-export-hover"))
                .clicked()
            {
                let parent = dirs::download_dir().unwrap_or_else(|| db_dir.to_path_buf());
                let dir = export_dir(&parent, chrono::Local::now());
                let funds: Vec<(Isin, String)> = snap.funds.iter().map(|f| (f.isin, f.name.clone())).collect();
                self.exported = Some(
                    export_csv(self.store(), &funds, &dir)
                        .map(|s| {
                            let note = t!(
                                "history-exported",
                                navs = s.navs,
                                intraday = s.intraday,
                                finals = s.finals,
                                path = dir.display().to_string()
                            );
                            (dir, note)
                        })
                        .map_err(|e| e.to_string()),
                );
            }
            match &self.exported {
                Some(Ok((dir, note))) => {
                    ui.label(RichText::new(note).small().color(MUTED));
                    #[cfg(windows)]
                    if ui.small_button(t!("history-open-folder")).clicked() {
                        let _ = std::process::Command::new("explorer").arg(dir).spawn();
                    }
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(t!("history-export-failed", error = e)).small().color(RED));
                }
                None => {}
            }
        });
    }

    fn ensure_reader(&mut self, path: PathBuf) -> Result<(), String> {
        if self.reader.as_ref().is_some_and(|r| r.path == path) {
            return Ok(());
        }
        if let Some((e, at)) = &self.reader_error
            && at.elapsed() < REOPEN_AFTER
        {
            return Err(e.clone());
        }
        match Store::open_reader(&path) {
            Ok(store) => {
                self.reader = Some(Reader { path, store });
                self.reader_error = None;
                self.clear_caches();
                Ok(())
            }
            Err(e) => {
                self.reader = None;
                self.reader_error = Some((e.to_string(), Instant::now()));
                Err(e.to_string())
            }
        }
    }

    fn clear_caches(&mut self) {
        self.navs.clear();
        self.fx.clear();
        self.bench.clear();
        self.curves.clear();
        self.lines = None;
    }

    /// The chart's lines: `funds` (the shown fund first, then the compared
    /// ones), then the `picked` benchmarks, in their own currencies or in
    /// `base`. Built again only when what is asked for changes or the caches
    /// are cleared, not on every frame.
    fn lines(&mut self, funds: Vec<LineFund>, base: Currency, picked: Vec<String>) -> Arc<Lines> {
        let key = LinesKey {
            funds,
            base,
            in_base: self.in_base,
            picked,
        };
        if let Some((k, lines)) = &self.lines
            && *k == key
        {
            return lines.clone();
        }
        let mut shown = Vec::new();
        for (isin, name, currency) in &key.funds {
            self.load_navs(*isin);
            let navs = self.navs[isin].clone();
            shown.push(self.shown(name, &navs, Some(*currency), base, false));
        }
        let mut no_prices = Vec::new();
        for s in &key.picked {
            self.load_benchmark(s);
            let (currency, closes) = self.bench[s].clone();
            if closes.len() < 2 {
                no_prices.push(s.clone());
                continue;
            }
            shown.push(self.shown(s, &closes, currency, base, true));
        }
        let lines = Arc::new(Lines { shown, no_prices });
        self.lines = Some((key, lines.clone()));
        lines
    }

    fn store(&self) -> &Store {
        &self.reader.as_ref().expect("reader opened in show()").store
    }

    fn load_navs(&mut self, isin: Isin) {
        if self.navs.contains_key(&isin) {
            return;
        }
        let since = NaiveDate::from_ymd_opt(1970, 1, 1).expect("valid date");
        let series = self
            .store()
            .navs(&isin, since)
            .unwrap_or_else(|e| {
                tracing::warn!("history: {e}");
                Vec::new()
            })
            .into_iter()
            .map(|NavPoint { date, value, .. }| (date, value))
            .collect();
        self.navs.insert(isin, series);
    }

    /// Daily US dollar rates for `c` (`None` for the dollar itself).
    fn usd_rates(&mut self, c: Currency) -> Option<&[(NaiveDate, f64)]> {
        if c == Currency::USD {
            return None;
        }
        if !self.fx.contains_key(&c) {
            let symbol: Symbol = fx_symbol(Currency::USD, c);
            let all = TimeRange {
                start: DateTime::<Utc>::UNIX_EPOCH,
                end: Utc::now(),
            };
            let closes = match self.store().bars(&symbol, Interval::D1, all) {
                Ok(h) => h.daily_closes(),
                Err(e) => {
                    tracing::warn!("history: {e}");
                    Vec::new()
                }
            };
            self.fx.insert(c, closes);
        }
        Some(&self.fx[&c])
    }

    /// A series as shown: in its own currency, or converted to `base` at each
    /// day's rate when the base currency is chosen.
    fn shown(
        &mut self,
        name: &str,
        levels: &[(NaiveDate, f64)],
        currency: Option<Currency>,
        base: Currency,
        benchmark: bool,
    ) -> Shown {
        let own = |no_fx| Shown {
            name: name.to_owned(),
            currency,
            series: levels.to_vec(),
            no_fx,
            benchmark,
        };
        let Some(from) = currency.filter(|c| self.in_base && *c != base) else {
            return own(false);
        };
        let from = self.usd_rates(from).map(<[_]>::to_vec);
        let to = self.usd_rates(base).map(<[_]>::to_vec);
        if from.as_ref().is_some_and(Vec::is_empty) || to.as_ref().is_some_and(Vec::is_empty) {
            return own(true);
        }
        let rate = series::cross_rate(from.as_deref(), to.as_deref());
        Shown {
            name: name.to_owned(),
            currency: Some(base),
            series: series::convert(levels, &rate),
            no_fx: false,
            benchmark,
        }
    }

    /// A benchmark's stored daily closes and their currency.
    fn load_benchmark(&mut self, symbol: &str) {
        if self.bench.contains_key(symbol) {
            return;
        }
        let s = Symbol::new(symbol);
        let all = TimeRange {
            start: DateTime::<Utc>::UNIX_EPOCH,
            end: Utc::now(),
        };
        let closes = self
            .store()
            .bars(&s, Interval::D1, all)
            .map(|h| h.daily_closes())
            .unwrap_or_else(|e| {
                tracing::warn!("history: {e}");
                Vec::new()
            });
        let currency = self
            .store()
            .meta(&daily_currency_key(&s))
            .ok()
            .flatten()
            .and_then(|c| c.parse().ok());
        self.bench.insert(symbol.to_owned(), (currency, closes));
    }

    /// Benchmarks offered for this fund: its proxies, then the configured ones.
    fn benchmark_choices(snap: &Snapshot, f: &FundView) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for s in f.model.iter().flat_map(|m| m.symbols.iter()).chain(&snap.benchmarks) {
            if !out.contains(s) {
                out.push(s.clone());
            }
        }
        out
    }

    fn range_and_compare(&mut self, ui: &mut Ui, snap: &Snapshot, f: &FundView) {
        ui.horizontal_wrapped(|ui| {
            for r in RANGES {
                ui.selectable_value(&mut self.range, r, period_name(r));
            }
            if snap.funds.iter().any(|x| x.nav_currency != x.base_currency) || !self.benchmarks.is_empty() {
                ui.separator();
                ui.selectable_value(&mut self.in_base, false, t!("history-fund-currency"))
                    .on_hover_text(t!("history-fund-currency-hover"));
                ui.selectable_value(&mut self.in_base, true, f.base_currency.to_string())
                    .on_hover_text(t!("history-base-currency-hover"));
            }
            let others: Vec<&FundView> = snap.funds.iter().filter(|x| x.isin != f.isin).collect();
            if !others.is_empty() {
                ui.separator();
                ui.label(RichText::new(t!("history-compare")).color(MUTED));
                for x in others {
                    let on = self.compare.contains(&x.isin);
                    if ui.selectable_label(on, &x.name).clicked() {
                        if on {
                            self.compare.remove(&x.isin);
                        } else {
                            self.compare.insert(x.isin);
                        }
                    }
                }
            }
        });
        let choices = Self::benchmark_choices(snap, f);
        if !choices.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(t!("history-benchmark")).color(MUTED))
                    .on_hover_text(t!("history-benchmark-hover"));
                for s in choices {
                    let on = self.benchmarks.contains(&s);
                    if ui.selectable_label(on, &s).clicked() {
                        if on {
                            self.benchmarks.remove(&s);
                        } else {
                            self.benchmarks.insert(s);
                        }
                    }
                }
            });
        }
    }

    /// The range's start for the selected fund's latest NAV.
    fn range_start(&self, main: &DatedSeries) -> Option<NaiveDate> {
        let (first, last) = (main.first()?.0, main.last()?.0);
        Some(self.range.start(last).unwrap_or(first))
    }

    fn chart(&self, ui: &mut Ui, id: Isin, shown: &[Shown]) {
        let Some(start) = self.range_start(&shown[0].series) else {
            return;
        };
        let lines: Vec<Series> = shown
            .iter()
            .enumerate()
            .map(|(k, x)| {
                let pts = series::rebase(&x.series, start)
                    .into_iter()
                    .map(|(d, r)| [day_x(d), r * 100.0])
                    .collect();
                Series {
                    dashed: x.benchmark,
                    ..Series::line(
                        x.label(),
                        pts,
                        PALETTE[k % PALETTE.len()],
                        if k == 0 { 2.0 } else { 1.5 },
                    )
                }
            })
            .collect();
        let last = lines
            .iter()
            .filter_map(|s| s.points.last().map(|p| p[0]))
            .fold(day_x(start), f64::max);
        // The range in the id: a range button starts unzoomed.
        let chart_id = ("history", id.to_string(), format!("{:?}", self.range));
        TimeChart::new(chart_id, 280.0, XAxis::Date, (day_x(start), last), 7.0).show(ui, &lines, |p, _| {
            p.hline(HLine::new("", 0.0).color(MUTED).width(0.5));
        });
        let date = locale::long_date(start);
        let change = if self.in_base {
            t!(
                "history-change-in",
                date = date,
                currency = shown[0].currency.map_or_else(String::new, |c| c.to_string())
            )
        } else if shown.iter().any(|x| x.benchmark) {
            t!("history-change-own-bench", date = date)
        } else {
            t!("history-change-own", date = date)
        };
        ui.label(RichText::new(change).small().color(MUTED));
        let missing: Vec<&str> = shown.iter().filter(|x| x.no_fx).map(|x| x.name.as_str()).collect();
        if !missing.is_empty() {
            ui.label(
                RichText::new(t!("history-no-fx", names = missing.join(", ")))
                    .small()
                    .color(MUTED),
            );
        }
    }

    fn returns_table(&self, ui: &mut Ui, id: Isin, shown: &[Shown]) {
        let start = self.range_start(&shown[0].series);
        // Wider than a narrow window: it scrolls sideways.
        egui::ScrollArea::horizontal()
            .id_salt(("history_returns_scroll", id.to_string()))
            .show(ui, |ui| self.returns_grid(ui, id, shown, start));
    }

    fn returns_grid(&self, ui: &mut Ui, id: Isin, shown: &[Shown], start: Option<NaiveDate>) {
        egui::Grid::new(("history_returns", id.to_string()))
            .striped(true)
            .spacing([14.0, 4.0])
            .show(ui, |ui| {
                ui.label("");
                for c in COLUMNS {
                    let head = match c {
                        Period::Years(y) if y > 1 => t!("history-period-years-pa", n = y),
                        c => period_name(c),
                    };
                    ui.label(RichText::new(head).small().color(MUTED));
                }
                let range = period_name(self.range);
                ui.label(
                    RichText::new(t!("history-volatility", range = range.as_str()))
                        .small()
                        .color(MUTED),
                )
                .on_hover_text(t!("history-volatility-hover"));
                ui.label(
                    RichText::new(t!("history-drawdown", range = range.as_str()))
                        .small()
                        .color(MUTED),
                )
                .on_hover_text(t!("history-drawdown-hover"));
                ui.end_row();

                for (k, x) in shown.iter().enumerate() {
                    let s = &x.series;
                    ui.label(RichText::new(&x.name).color(PALETTE[k % PALETTE.len()]));
                    for c in COLUMNS {
                        match series::period_return(s, c) {
                            Some(r) => {
                                let shown = match c {
                                    Period::Years(y) if y > 1 => r.annualised.unwrap_or(r.total),
                                    _ => r.total,
                                };
                                let (total, from, to) =
                                    (pct(r.total, 2), locale::long_date(r.from), locale::long_date(r.to));
                                let hover = match r.annualised {
                                    Some(a) => t!(
                                        "history-return-hover-annual",
                                        total = total,
                                        from = from,
                                        to = to,
                                        annual = pct(a, 2)
                                    ),
                                    None => t!("history-return-hover", total = total, from = from, to = to),
                                };
                                ui.label(signed(shown, 2)).on_hover_text(hover);
                            }
                            None => {
                                ui.label(RichText::new("–").color(MUTED))
                                    .on_hover_text(t!("history-too-short"));
                            }
                        }
                    }
                    let in_range: Vec<(NaiveDate, f64)> = match start {
                        Some(st) => {
                            let base = series::level_on_or_before(s, st).map(|(d, _)| d);
                            s.iter()
                                .copied()
                                .filter(|(d, _)| base.map_or(*d >= st, |b| *d >= b))
                                .collect()
                        }
                        None => Vec::new(),
                    };
                    match series::stats(&in_range) {
                        Some(st) => {
                            ui.label(st.volatility.map_or("–".into(), |v| share(v, 1)));
                            ui.label(RichText::new(pct(st.max_drawdown, 1)).color(if st.max_drawdown < 0.0 {
                                RED
                            } else {
                                MUTED
                            }));
                        }
                        None => {
                            ui.label("–");
                            ui.label("–");
                        }
                    }
                    ui.end_row();
                }
            });
    }

    /// A past day's intraday estimates against the NAV that was published.
    fn past_days(&mut self, ui: &mut Ui, f: &FundView) {
        ui.label(RichText::new(t!("history-past-days")).strong());
        let Some(acc) = &f.accuracy else {
            ui.label(RichText::new(t!("history-no-past-days")).color(MUTED));
            return;
        };
        // Newest first.
        let days: Vec<(usize, &ValuationWindow)> = acc.windows.iter().enumerate().rev().collect();
        let Some(&(_, newest)) = days.first() else {
            ui.label(RichText::new(t!("history-no-past-days")).color(MUTED));
            return;
        };
        let selected = *self.day.entry(f.isin).or_insert(newest.nav_date);
        let pos = days.iter().position(|(_, w)| w.nav_date == selected).unwrap_or(0);

        let mut pick = None;
        ui.horizontal(|ui| {
            if ui.add_enabled(pos + 1 < days.len(), egui::Button::new(" < ")).clicked() {
                pick = Some(days[pos + 1].1.nav_date);
            }
            egui::ComboBox::from_id_salt(("past_day", f.isin.to_string()))
                .selected_text(day_label(selected))
                .height(300.0)
                .show_ui(ui, |ui| {
                    for (_, w) in &days {
                        if ui
                            .selectable_label(w.nav_date == selected, day_label(w.nav_date))
                            .clicked()
                        {
                            pick = Some(w.nav_date);
                        }
                    }
                });
            if ui.add_enabled(pos > 0, egui::Button::new(" > ")).clicked() {
                pick = Some(days[pos - 1].1.nav_date);
            }
        });
        if let Some(d) = pick {
            self.day.insert(f.isin, d);
        }

        let (k, w) = days[pos];
        let fin = &acc.days[k];
        let key = (f.isin, w.nav_date);
        if !self.curves.contains_key(&key) {
            let points = self
                .store()
                .intraday(
                    &f.isin,
                    TimeRange {
                        start: w.start + TimeDelta::seconds(1),
                        end: w.end,
                    },
                )
                .unwrap_or_default();
            self.curves.insert(key, points);
        }
        let curve = &self.curves[&key];

        ui.horizontal_wrapped(|ui| {
            ui.label(t!(
                "history-window",
                start = locale::day_time(w.start),
                end = locale::day_time(w.end)
            ));
            ui.label(RichText::new("·").color(MUTED));
            ui.label(t!("history-estimate-at-valuation"));
            ui.label(signed(fin.estimated, 2));
            ui.label(RichText::new("·").color(MUTED));
            match fin.actual {
                Some(a) => {
                    ui.label(t!("history-official-price"));
                    ui.label(signed(a, 2));
                    ui.label(RichText::new("·").color(MUTED));
                    ui.label(t!("history-difference", difference = pct(fin.estimated - a, 2)));
                }
                None if fin.no_nav => {
                    ui.label(RichText::new(t!("history-none-published")).color(MUTED));
                }
                None => {
                    ui.label(RichText::new(t!("history-not-yet")).color(MUTED));
                }
            }
            if fin.replayed {
                ui.label(RichText::new(t!("history-replayed")).color(MUTED));
            }
        });

        if curve.is_empty() {
            ui.label(RichText::new(t!("history-no-intraday")).color(MUTED));
            return;
        }
        let pts: Vec<[f64; 2]> = curve
            .iter()
            .map(|p| [p.ts.timestamp() as f64, p.nav_return * 100.0])
            .collect();
        let color = if fin.estimated < 0.0 { RED } else { GREEN };
        let estimate = [Series::line(
            t!("today-estimate", currency = f.nav_currency.to_string()),
            pts,
            color,
            2.0,
        )];
        let official_name = t!("accuracy-official-price");
        let (start, end) = (w.start.timestamp() as f64, w.end.timestamp() as f64);
        let final_y = fin.estimated * 100.0;
        let mut chart = TimeChart::new(
            ("past_day_chart", f.isin.to_string(), w.nav_date),
            220.0,
            XAxis::Time,
            (start, end),
            1800.0,
        )
        .include_y(final_y)
        .legend(t!("history-final-estimate"), color, Swatch::Dot);
        if let Some(a) = fin.actual {
            chart = chart
                .include_y(a * 100.0)
                .legend(official_name.as_str(), TEXT, Swatch::Line);
        }
        let actual = fin.actual;
        chart.show(ui, &estimate, |p, view| {
            p.hline(HLine::new("", 0.0).color(MUTED).width(0.5));
            p.points(Points::new("", vec![[end, final_y]]).radius(4.0).color(color));
            if let Some(a) = actual {
                p.hline(HLine::new("", a * 100.0).color(TEXT).width(1.0));
                // Named at its right end, inside the chart.
                let label = format!("{official_name} {}", pct(a, 2));
                p.text(
                    Text::new(
                        "",
                        PlotPoint::new(view.x.1, a * 100.0),
                        RichText::new(label).small().color(TEXT),
                    )
                    .anchor(Align2::RIGHT_BOTTOM),
                );
            }
        });
    }
}

fn day_x(d: NaiveDate) -> f64 {
    f64::from(d.num_days_from_ce())
}

fn day_label(d: NaiveDate) -> String {
    locale::long_date(d)
}

/// A period's short name, as on the range buttons and table columns.
fn period_name(p: Period) -> String {
    match p {
        Period::Day => t!("history-period-day"),
        Period::Week => t!("history-period-week"),
        Period::Months(m) => t!("history-period-months", n = m),
        Period::YearToDate => t!("history-period-ytd"),
        Period::Years(y) => t!("history-period-years", n = y),
        Period::Max => t!("history-period-max"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_built_again_only_when_something_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fondkoll.db");
        let isin: Isin = "SE0000538944".parse().unwrap();
        let nav = |date: &str, value| NavPoint {
            date: date.parse().unwrap(),
            value,
            currency: Currency::SEK,
        };
        Store::open(&path)
            .unwrap()
            .put_navs(&isin, "test", &[nav("2026-12-10", 100.0), nav("2026-12-11", 101.0)])
            .unwrap();
        let mut v = HistoryView::default();
        v.ensure_reader(path).unwrap();
        let funds = || vec![(isin, "Tech".to_owned(), Currency::SEK)];

        let a = v.lines(funds(), Currency::SEK, Vec::new());
        assert_eq!(a.shown[0].series.len(), 2);
        let b = v.lines(funds(), Currency::SEK, Vec::new());
        assert!(Arc::ptr_eq(&a, &b), "the same frame again reuses the lines");
        v.in_base = true;
        let c = v.lines(funds(), Currency::SEK, Vec::new());
        assert!(!Arc::ptr_eq(&b, &c));
        let d = v.lines(funds(), Currency::SEK, vec!["SPY".into()]);
        assert!(!Arc::ptr_eq(&c, &d));
        assert_eq!(d.no_prices, ["SPY"]);
        // A finished engine update clears the caches.
        v.clear_caches();
        let e = v.lines(funds(), Currency::SEK, vec!["SPY".into()]);
        assert!(!Arc::ptr_eq(&d, &e));
    }
}
