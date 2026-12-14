//! The History tab of the fund detail: NAV history over a chosen range,
//! trailing returns, comparison with other funds, and past days' intraday
//! estimates against the published NAV.
//!
//! History is too large to copy into every engine snapshot, so this view
//! reads the database itself through a read-only connection. Queries are
//! small and cached until the engine finishes its next update.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::{DateTime, Datelike, NaiveDate, TimeDelta, Utc};
use eframe::egui::{self, Color32, RichText, Ui};
use egui_plot::{Corner, HLine, HoverPosition, Legend, Line, Plot, PlotPoints, Points};
use fondkoll_core::series::{self, DatedSeries, Period};
use fondkoll_core::{Currency, Isin, NavPoint, Symbol};
use fondkoll_data::yahoo::fx_symbol;
use fondkoll_data::{Interval, IntradayPoint, Store, TimeRange};
use fondkoll_engine::{FundView, Snapshot, ValuationWindow};

use crate::ui::{GREEN, MUTED, RED, local, local_ts, pct, signed};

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

/// One line of the chart and row of the returns table.
#[derive(Debug, Clone)]
struct Shown {
    name: String,
    currency: Currency,
    series: Vec<(NaiveDate, f64)>,
    /// Asked for the base currency, but no FX history is stored yet.
    no_fx: bool,
}

#[derive(Debug)]
pub struct HistoryView {
    reader: Option<Reader>,
    reader_error: Option<(String, Instant)>,
    range: Period,
    /// Show every fund in the base currency instead of its NAV currency.
    in_base: bool,
    compare: BTreeSet<Isin>,
    /// Engine update the caches belong to.
    loaded_for: Option<DateTime<Utc>>,
    navs: HashMap<Isin, Vec<(NaiveDate, f64)>>,
    /// Daily US dollar rates per currency (units per USD).
    fx: HashMap<Currency, Vec<(NaiveDate, f64)>>,
    curves: HashMap<(Isin, NaiveDate), Vec<IntradayPoint>>,
    /// Selected past day per fund.
    day: HashMap<Isin, NaiveDate>,
}

impl Default for HistoryView {
    fn default() -> Self {
        HistoryView {
            reader: None,
            reader_error: None,
            range: Period::Years(1),
            in_base: false,
            compare: BTreeSet::new(),
            loaded_for: None,
            navs: HashMap::new(),
            fx: HashMap::new(),
            curves: HashMap::new(),
            day: HashMap::new(),
        }
    }
}

impl HistoryView {
    pub fn show(&mut self, ui: &mut Ui, snap: &Snapshot, f: &FundView, db_path: PathBuf) {
        if snap.status.last_update != self.loaded_for {
            self.loaded_for = snap.status.last_update;
            self.navs.clear();
            self.fx.clear();
            self.curves.clear();
        }
        if let Err(e) = self.ensure_reader(db_path) {
            ui.label(RichText::new(format!("History is not available yet: {e}")).color(MUTED));
            return;
        }

        self.range_and_compare(ui, snap, f);
        let funds: Vec<&FundView> = std::iter::once(f)
            .chain(
                snap.funds
                    .iter()
                    .filter(|x| x.isin != f.isin && self.compare.contains(&x.isin)),
            )
            .collect();
        for x in &funds {
            self.load_navs(x.isin);
        }
        let lines: Vec<Shown> = funds.iter().map(|x| self.shown(x)).collect();
        if lines[0].series.len() < 2 {
            ui.add_space(8.0);
            ui.label(RichText::new("No NAV history stored for this fund yet.").color(MUTED));
        } else {
            self.chart(ui, f.isin, &lines);
            ui.add_space(8.0);
            self.returns_table(ui, f.isin, &lines);
        }
        ui.add_space(14.0);
        self.past_days(ui, f);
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
                self.navs.clear();
                self.fx.clear();
                self.curves.clear();
                Ok(())
            }
            Err(e) => {
                self.reader = None;
                self.reader_error = Some((e.to_string(), Instant::now()));
                Err(e.to_string())
            }
        }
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

    /// The fund's NAV series as shown: in its own currency, or converted to
    /// the base currency at each day's rate when that is chosen.
    fn shown(&mut self, x: &FundView) -> Shown {
        let navs = self.navs[&x.isin].clone();
        let own = |no_fx| Shown {
            name: x.name.clone(),
            currency: x.nav_currency,
            series: navs.clone(),
            no_fx,
        };
        if !self.in_base || x.nav_currency == x.base_currency {
            return own(false);
        }
        let from = self.usd_rates(x.nav_currency).map(<[_]>::to_vec);
        let to = self.usd_rates(x.base_currency).map(<[_]>::to_vec);
        if from.as_ref().is_some_and(Vec::is_empty) || to.as_ref().is_some_and(Vec::is_empty) {
            return own(true);
        }
        let rate = series::cross_rate(from.as_deref(), to.as_deref());
        Shown {
            name: x.name.clone(),
            currency: x.base_currency,
            series: series::convert(&navs, &rate),
            no_fx: false,
        }
    }

    fn range_and_compare(&mut self, ui: &mut Ui, snap: &Snapshot, f: &FundView) {
        ui.horizontal_wrapped(|ui| {
            for r in RANGES {
                ui.selectable_value(&mut self.range, r, r.label());
            }
            if snap.funds.iter().any(|x| x.nav_currency != x.base_currency) {
                ui.separator();
                ui.selectable_value(&mut self.in_base, false, "NAV currency")
                    .on_hover_text("Each fund in the currency its NAV is published in");
                ui.selectable_value(&mut self.in_base, true, f.base_currency.to_string())
                    .on_hover_text("Every fund converted at each day's exchange rate, so funds in different currencies compare fairly");
            }
            let others: Vec<&FundView> = snap.funds.iter().filter(|x| x.isin != f.isin).collect();
            if !others.is_empty() {
                ui.separator();
                ui.label(RichText::new("Compare").color(MUTED));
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
        let lines: Vec<(String, Vec<[f64; 2]>)> = shown
            .iter()
            .map(|x| {
                let pts = series::rebase(&x.series, start)
                    .into_iter()
                    .map(|(d, r)| [day_x(d), r * 100.0])
                    .collect();
                (format!("{} ({})", x.name, x.currency), pts)
            })
            .collect();
        Plot::new(("history", id.to_string()))
            .height(280.0)
            .legend(Legend::default().position(Corner::LeftTop))
            .allow_scroll(false)
            .allow_zoom(false)
            .allow_drag(false)
            .include_y(0.0)
            .x_axis_formatter(|mark, _| x_day(mark.value).map_or(String::new(), |d| d.format("%Y-%m-%d").to_string()))
            .y_axis_formatter(|mark, _| format!("{:+.0}%", mark.value))
            .label_formatter(|pos| {
                let (name, p) = match pos {
                    HoverPosition::NearDataPoint {
                        plot_name, position, ..
                    } => (*plot_name, position),
                    HoverPosition::Elsewhere { position } => ("", position),
                };
                let day = x_day(p.x).map_or(String::new(), |d| d.format("%a %Y-%m-%d").to_string());
                Some(format!("{name}\n{day}\n{:+.2}%", p.y))
            })
            .show(ui, |p| {
                p.hline(HLine::new("", 0.0).color(MUTED).width(0.5));
                for (k, (name, pts)) in lines.into_iter().enumerate() {
                    p.line(
                        Line::new(name, PlotPoints::from(pts))
                            .color(PALETTE[k % PALETTE.len()])
                            .width(if k == 0 { 2.0 } else { 1.5 }),
                    );
                }
            });
        let currency = if self.in_base {
            format!("in {}", shown[0].currency)
        } else {
            "in each fund's NAV currency".to_owned()
        };
        ui.label(
            RichText::new(format!(
                "Change since {start} {currency}. Data from the NAV sources; dividends paid out are not added back."
            ))
            .small()
            .color(MUTED),
        );
        let missing: Vec<&str> = shown.iter().filter(|x| x.no_fx).map(|x| x.name.as_str()).collect();
        if !missing.is_empty() {
            ui.label(
                RichText::new(format!(
                    "No exchange-rate history stored yet for {}: shown in its NAV currency. It is fetched in the background.",
                    missing.join(", ")
                ))
                .small()
                .color(MUTED),
            );
        }
    }

    fn returns_table(&self, ui: &mut Ui, id: Isin, shown: &[Shown]) {
        let start = self.range_start(&shown[0].series);
        egui::Grid::new(("history_returns", id.to_string()))
            .striped(true)
            .spacing([14.0, 4.0])
            .show(ui, |ui| {
                ui.label("");
                for c in COLUMNS {
                    let head = match c {
                        Period::Years(y) if y > 1 => format!("{y}Y p.a."),
                        c => c.label(),
                    };
                    ui.label(RichText::new(head).small().color(MUTED));
                }
                let range = self.range.label();
                ui.label(RichText::new(format!("Volatility {range}")).small().color(MUTED))
                    .on_hover_text("Standard deviation of returns over the chart's range, annualised");
                ui.label(RichText::new(format!("Max drawdown {range}")).small().color(MUTED))
                    .on_hover_text("Largest fall from a peak within the chart's range");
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
                                let mut hover = format!("{} from {} to {}", pct(r.total, 2), r.from, r.to);
                                if let Some(a) = r.annualised {
                                    hover.push_str(&format!(" · {} per year", pct(a, 2)));
                                }
                                ui.label(signed(shown, 2)).on_hover_text(hover);
                            }
                            None => {
                                ui.label(RichText::new("–").color(MUTED))
                                    .on_hover_text("The stored history does not reach back this far");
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
                            ui.label(st.volatility.map_or("–".into(), |v| format!("{:.1}%", v * 100.0)));
                            ui.label(
                                RichText::new(format!("{:.1}%", st.max_drawdown * 100.0))
                                    .color(if st.max_drawdown < 0.0 { RED } else { MUTED }),
                            );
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
        ui.label(RichText::new("Past days").strong());
        let Some(acc) = &f.accuracy else {
            ui.label(RichText::new("No past valuation days recorded yet.").color(MUTED));
            return;
        };
        // Newest first.
        let days: Vec<(usize, &ValuationWindow)> = acc.windows.iter().enumerate().rev().collect();
        let Some(&(_, newest)) = days.first() else {
            ui.label(RichText::new("No past valuation days recorded yet.").color(MUTED));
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
            ui.label(format!(
                "{} to {}",
                local(w.start, "%a %d %b %H:%M"),
                local(w.end, "%a %d %b %H:%M")
            ));
            ui.label(RichText::new("·").color(MUTED));
            ui.label("Estimate at valuation");
            ui.label(signed(fin.estimated, 2));
            ui.label(RichText::new("·").color(MUTED));
            match fin.actual {
                Some(a) => {
                    ui.label("published NAV");
                    ui.label(signed(a, 2));
                    ui.label(RichText::new("·").color(MUTED));
                    ui.label(format!("error {:+.2} pp", (fin.estimated - a) * 100.0));
                }
                None if fin.no_nav => {
                    ui.label(RichText::new("no NAV published; counted in the next day").color(MUTED));
                }
                None => {
                    ui.label(RichText::new("NAV not published yet").color(MUTED));
                }
            }
            if fin.replayed {
                ui.label(RichText::new("· replayed from price history").color(MUTED));
            }
        });

        if curve.is_empty() {
            ui.label(RichText::new("No intraday estimates stored for this day.").color(MUTED));
            return;
        }
        let pts: Vec<[f64; 2]> = curve
            .iter()
            .map(|p| [p.ts.timestamp() as f64, p.nav_return * 100.0])
            .collect();
        let color = if fin.estimated < 0.0 { RED } else { GREEN };
        Plot::new(("past_day_chart", f.isin.to_string()))
            .height(220.0)
            .legend(Legend::default())
            .allow_scroll(false)
            .allow_zoom(false)
            .allow_drag(false)
            .include_y(0.0)
            .include_x(w.start.timestamp() as f64)
            .include_x(w.end.timestamp() as f64)
            .x_axis_formatter(|mark, _| local_ts(mark.value, "%a %H:%M"))
            .y_axis_formatter(|mark, _| format!("{:+.2}%", mark.value))
            .label_formatter(|pos| {
                let p = match pos {
                    HoverPosition::NearDataPoint { position, .. } | HoverPosition::Elsewhere { position } => position,
                };
                Some(format!("{}\n{:+.2}%", local_ts(p.x, "%a %H:%M"), p.y))
            })
            .show(ui, |p| {
                p.hline(HLine::new("", 0.0).color(MUTED).width(0.5));
                p.line(
                    Line::new(format!("Estimate ({})", f.nav_currency), PlotPoints::from(pts))
                        .color(color)
                        .width(2.0),
                );
                p.points(
                    Points::new(
                        "Final estimate",
                        vec![[w.end.timestamp() as f64, fin.estimated * 100.0]],
                    )
                    .radius(4.0)
                    .color(color),
                );
                if let Some(a) = fin.actual {
                    p.hline(HLine::new("Published NAV", a * 100.0).color(Color32::WHITE).width(1.0));
                }
            });
    }
}

fn day_x(d: NaiveDate) -> f64 {
    f64::from(d.num_days_from_ce())
}

fn x_day(x: f64) -> Option<NaiveDate> {
    NaiveDate::from_num_days_from_ce_opt(x.round() as i32)
}

fn day_label(d: NaiveDate) -> String {
    d.format("%a %d %b %Y").to_string()
}
