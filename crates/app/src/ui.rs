//! The egui window: an overview of all funds and a detail view for the
//! selected one. The UI only reads engine snapshots; it never blocks on I/O.

use std::sync::Arc;

use chrono::{DateTime, Local, TimeZone, Utc};
use eframe::egui::{self, Color32, RichText, Ui};
use egui_plot::{HLine, HoverPosition, Line, LineStyle, Plot, PlotPoints};
use fondkoll_core::{Bucket, ConfidenceLevel, Isin, SignalStatus};
use fondkoll_data::Config;
use fondkoll_engine::{EngineHandle, EstimateView, FundView, Snapshot};

const GREEN: Color32 = Color32::from_rgb(80, 200, 120);
const RED: Color32 = Color32::from_rgb(235, 90, 90);
const MUTED: Color32 = Color32::from_gray(150);
const AMBER: Color32 = Color32::from_rgb(230, 180, 60);

pub fn run(cfg: Config, note: String) -> Result<(), String> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Fondkoll")
            .with_inner_size([1200.0, 820.0])
            .with_min_inner_size([760.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Fondkoll",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_theme(egui::Theme::Dark);
            let ctx = cc.egui_ctx.clone();
            let engine = fondkoll_engine::start(cfg, Some(note), Arc::new(move || ctx.request_repaint()));
            Ok(Box::new(FondkollApp { engine, selected: None }))
        }),
    )
    .map_err(|e| e.to_string())
}

struct FondkollApp {
    engine: EngineHandle,
    selected: Option<Isin>,
}

impl eframe::App for FondkollApp {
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
                    if let Some(n) = &snap.status.config_note {
                        ui.label(RichText::new(n).color(MUTED));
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
                    detail(ui, f);
                }
            });
        });
    }
}

impl FondkollApp {
    fn status_bar(&self, ui: &mut Ui, snap: &Snapshot) {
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
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Refresh").on_hover_text("Update now").clicked() {
                    self.engine.refresh();
                }
                if let Some(n) = &s.config_note {
                    ui.label(RichText::new(n).small().color(MUTED));
                }
            });
        });
    }

    fn overview(&mut self, ui: &mut Ui, snap: &Snapshot) {
        egui::Grid::new("overview")
            .striped(true)
            .num_columns(8)
            .spacing([18.0, 6.0])
            .show(ui, |ui| {
                for h in [
                    "Fund",
                    "Estimate",
                    "In NAV ccy",
                    "FX",
                    "Coverage",
                    "Confidence",
                    "Holdings",
                    "Updated",
                ] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for f in &snap.funds {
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
                        None => {
                            let text = f.problem.as_deref().unwrap_or("waiting for data…");
                            ui.label(RichText::new("–").color(MUTED)).on_hover_text(text);
                            for _ in 0..4 {
                                ui.label("");
                            }
                        }
                    }
                    match &f.holdings {
                        Some(h) => ui.label(format!("{} {}", h.source_id, h.as_of)),
                        None => ui.label(RichText::new("none").color(MUTED)),
                    };
                    match &f.estimate {
                        Some(e) => ui.label(local(e.at, "%H:%M")),
                        None => ui.label(""),
                    };
                    ui.end_row();
                }
            });
    }
}

fn detail(ui: &mut Ui, f: &FundView) {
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
                    });
                });
            });
        }
        None => {
            ui.label(RichText::new("No estimate yet").size(20.0).color(MUTED));
        }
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

    ui.add_space(8.0);
    chart(ui, f);
    ui.add_space(8.0);

    let Some(e) = &f.estimate else { return };
    ui.columns(2, |cols| {
        contributors(&mut cols[0], e);
        breakdowns(&mut cols[1], f, e);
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
            for c in &e.contributors {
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

fn status_text(s: SignalStatus) -> RichText {
    let color = match s {
        SignalStatus::Live | SignalStatus::Cash => GREEN,
        SignalStatus::AltListing | SignalStatus::Proxy => AMBER,
        SignalStatus::Stale => MUTED,
        SignalStatus::Untracked => RED,
    };
    RichText::new(s.label()).small().color(color)
}

fn pct(x: f64, digits: usize) -> String {
    format!("{:+.*}%", digits, x * 100.0)
}

fn signed(x: f64, digits: usize) -> RichText {
    let color = if x > 0.0 {
        GREEN
    } else if x < 0.0 {
        RED
    } else {
        MUTED
    };
    RichText::new(pct(x, digits)).color(color)
}

fn local(t: DateTime<Utc>, fmt: &str) -> String {
    t.with_timezone(&Local).format(fmt).to_string()
}

fn local_ts(secs: f64, fmt: &str) -> String {
    Local
        .timestamp_opt(secs as i64, 0)
        .single()
        .map(|t| t.format(fmt).to_string())
        .unwrap_or_default()
}

fn ago(t: DateTime<Utc>) -> String {
    let s = (Utc::now() - t).num_seconds().max(0);
    match s {
        0..=59 => format!("{s} s ago"),
        60..=3599 => format!("{} min ago", s / 60),
        _ => format!("at {}", local(t, "%H:%M")),
    }
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_owned()
    } else {
        s.chars().take(n - 1).chain(std::iter::once('…')).collect()
    }
}
