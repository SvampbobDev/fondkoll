//! The Holdings tab: every holding in today's estimate, with its signal and
//! move, filtered and sorted so unmapped or stale positions are easy to find.

use eframe::egui::{self, RichText, Ui};
use fondkoll_core::SignalStatus;
use fondkoll_engine::{EstimateView, FundView, HoldingView};

use crate::theme::{AMBER, MUTED};
use crate::ui::{signed, status_text, truncate};

/// Statuses in the order the filter lists them.
const STATUSES: [SignalStatus; 7] = [
    SignalStatus::Live,
    SignalStatus::AltListing,
    SignalStatus::Proxy,
    SignalStatus::Cash,
    SignalStatus::Closed,
    SignalStatus::Stale,
    SignalStatus::Untracked,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Show {
    #[default]
    All,
    /// Holdings without a price signal: stale or untracked.
    Attention,
    Status(SignalStatus),
}

impl Show {
    fn label(self) -> String {
        match self {
            Show::All => "All signals".into(),
            Show::Attention => "Stale or untracked".into(),
            Show::Status(s) => capitalize(s.label()),
        }
    }

    fn admits(self, s: SignalStatus) -> bool {
        match self {
            Show::All => true,
            Show::Attention => matches!(s, SignalStatus::Stale | SignalStatus::Untracked),
            Show::Status(x) => x == s,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Column {
    Name,
    #[default]
    Weight,
    Price,
    Contribution,
    Signal,
}

#[derive(Default)]
pub struct HoldingsTable {
    filter: String,
    show: Show,
    sort: Column,
    ascending: bool,
}

impl HoldingsTable {
    pub fn show(&mut self, ui: &mut Ui, f: &FundView) {
        let Some(e) = &f.estimate else {
            ui.label(RichText::new("No estimate yet: holdings appear with the first one.").color(MUTED));
            return;
        };
        self.controls(ui, e);
        ui.add_space(6.0);
        let shown = rows(&e.holdings, &self.filter, self.show, self.sort, self.ascending);
        let weight: f64 = shown.iter().map(|h| h.weight).sum();
        ui.label(
            RichText::new(format!(
                "{} of {} holdings, {:.1}% of the fund. Price and FX are moves since the last NAV; \
                 the contribution is before tuning.",
                shown.len(),
                e.holdings.len(),
                weight * 100.0
            ))
            .small()
            .color(MUTED),
        );
        ui.add_space(4.0);
        self.table(ui, &shown);
    }

    fn controls(&mut self, ui: &mut Ui, e: &EstimateView) {
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text("Filter by name, symbol or ISIN")
                    .desired_width(240.0),
            );
            let weight_of = |show: Show| -> f64 {
                e.holdings
                    .iter()
                    .filter(|h| show.admits(h.status))
                    .map(|h| h.weight)
                    .sum()
            };
            let choice = |show: Show| format!("{} ({:.1}%)", show.label(), weight_of(show) * 100.0);
            egui::ComboBox::from_id_salt("holdings_show")
                .selected_text(choice(self.show))
                .width(200.0)
                .show_ui(ui, |ui| {
                    for show in [Show::All, Show::Attention]
                        .into_iter()
                        .chain(STATUSES.into_iter().map(Show::Status))
                    {
                        if show == Show::All
                            || show == Show::Attention
                            || e.holdings.iter().any(|h| show.admits(h.status))
                        {
                            ui.selectable_value(&mut self.show, show, choice(show));
                        }
                    }
                });
            if (!self.filter.is_empty() || self.show != Show::All) && ui.button("Clear").clicked() {
                self.filter.clear();
                self.show = Show::All;
            }
        });
    }

    fn table(&mut self, ui: &mut Ui, shown: &[&HoldingView]) {
        egui::Grid::new("holdings_table")
            .striped(true)
            .spacing([12.0, 3.0])
            .show(ui, |ui| {
                self.header(ui, "Holding", Some(Column::Name));
                self.header(ui, "Symbol", None);
                self.header(ui, "Ccy", None);
                self.header(ui, "Weight", Some(Column::Weight));
                self.header(ui, "Price", Some(Column::Price));
                self.header(ui, "FX", None);
                self.header(ui, "Contrib.", Some(Column::Contribution));
                self.header(ui, "Signal", Some(Column::Signal));
                ui.end_row();
                for h in shown {
                    let name = ui.label(truncate(&h.name, 40));
                    let mut hover = h.name.clone();
                    if let Some(id) = &h.id {
                        hover.push_str(&format!("\n{id}"));
                    }
                    if let Some(c) = h.country {
                        hover.push_str(&format!("\nCountry: {c}"));
                    }
                    name.on_hover_text(hover);
                    match &h.symbol {
                        Some(s) => ui.label(s),
                        None => ui.label(RichText::new("–").color(MUTED)),
                    };
                    ui.label(h.currency.map_or_else(String::new, |c| c.to_string()));
                    ui.label(format!("{:.2}%", h.weight * 100.0));
                    if has_price(h.status) {
                        ui.label(signed(h.price_return, 2));
                    } else {
                        ui.label(RichText::new("–").color(MUTED));
                    }
                    ui.label(signed(h.fx_return, 2));
                    ui.label(signed(h.contribution, 3));
                    ui.label(status_text(h.status)).on_hover_text(explain(h.status));
                    ui.end_row();
                }
            });
    }

    /// A column title; a sortable one sorts on click and shows the direction.
    fn header(&mut self, ui: &mut Ui, title: &str, column: Option<Column>) {
        let Some(column) = column else {
            ui.label(RichText::new(title).small().color(MUTED));
            return;
        };
        let text = if self.sort == column {
            format!("{title} {}", if self.ascending { "↑" } else { "↓" })
        } else {
            title.to_owned()
        };
        let label = RichText::new(text)
            .small()
            .color(if self.sort == column { AMBER } else { MUTED });
        if ui
            .add(egui::Label::new(label).sense(egui::Sense::click()))
            .on_hover_text("Sort")
            .clicked()
        {
            if self.sort == column {
                self.ascending = !self.ascending;
            } else {
                self.sort = column;
                // Names read best A–Z; numbers largest first.
                self.ascending = matches!(column, Column::Name | Column::Signal);
            }
        }
    }
}

/// The holdings that match `filter` (name, symbol or identifier, any case)
/// and `show`, sorted by `sort`.
pub(crate) fn rows<'a>(
    holdings: &'a [HoldingView],
    filter: &str,
    show: Show,
    sort: Column,
    ascending: bool,
) -> Vec<&'a HoldingView> {
    let needle = filter.trim().to_lowercase();
    let matches = |h: &HoldingView| {
        needle.is_empty()
            || h.name.to_lowercase().contains(&needle)
            || h.symbol.as_ref().is_some_and(|s| s.to_lowercase().contains(&needle))
            || h.id.as_ref().is_some_and(|s| s.to_lowercase().contains(&needle))
    };
    let mut v: Vec<&HoldingView> = holdings
        .iter()
        .filter(|h| show.admits(h.status) && matches(h))
        .collect();
    v.sort_by(|a, b| {
        let o = match sort {
            Column::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            Column::Weight => a.weight.total_cmp(&b.weight),
            Column::Price => a.price_return.total_cmp(&b.price_return),
            Column::Contribution => a.contribution.total_cmp(&b.contribution),
            Column::Signal => a.status.cmp(&b.status),
        };
        let o = if ascending { o } else { o.reverse() };
        // Ties: largest weight first.
        o.then_with(|| b.weight.total_cmp(&a.weight))
    });
    v
}

/// Whether the status comes with a price move of its own.
fn has_price(s: SignalStatus) -> bool {
    matches!(
        s,
        SignalStatus::Live | SignalStatus::AltListing | SignalStatus::Proxy | SignalStatus::Closed
    )
}

fn explain(s: SignalStatus) -> &'static str {
    match s {
        SignalStatus::Live => "Priced from its own listing",
        SignalStatus::AltListing => "Priced from another listing (ADR or secondary exchange), FX-converted",
        SignalStatus::Proxy => "Its market is closed: moved with a country proxy",
        SignalStatus::Cash => "Cash: only FX moves",
        SignalStatus::Closed => "Its market has not opened since the last NAV: price unchanged",
        SignalStatus::Stale => "Its market has traded, but there is no newer price: assumed unchanged",
        SignalStatus::Untracked => "No listing found: modelled with the rest of the fund",
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(name: &str, symbol: Option<&str>, weight: f64, price: f64, status: SignalStatus) -> HoldingView {
        HoldingView {
            name: name.into(),
            id: Some(format!("SE000{name}")),
            symbol: symbol.map(Into::into),
            currency: None,
            country: None,
            weight,
            status,
            price_return: price,
            fx_return: 0.0,
            contribution: weight * price,
        }
    }

    fn names(v: &[&HoldingView]) -> Vec<String> {
        v.iter().map(|h| h.name.clone()).collect()
    }

    fn sample() -> Vec<HoldingView> {
        vec![
            h("Apple", Some("AAPL"), 0.10, 0.01, SignalStatus::Live),
            h("Volvo", Some("VOLV-B.ST"), 0.05, -0.02, SignalStatus::Stale),
            h("Private Co", None, 0.02, 0.0, SignalStatus::Untracked),
            h("Toyota", Some("TM"), 0.08, 0.005, SignalStatus::AltListing),
        ]
    }

    #[test]
    fn filters_by_text_and_status() {
        let all = sample();
        let by_weight = rows(&all, "", Show::All, Column::Weight, false);
        assert_eq!(names(&by_weight), ["Apple", "Toyota", "Volvo", "Private Co"]);
        let attention = rows(&all, "", Show::Attention, Column::Weight, false);
        assert_eq!(names(&attention), ["Volvo", "Private Co"]);
        assert_eq!(names(&rows(&all, "volv", Show::All, Column::Weight, false)), ["Volvo"]);
        assert_eq!(names(&rows(&all, "tm", Show::All, Column::Weight, false)), ["Toyota"]);
        assert_eq!(
            names(&rows(&all, "SE000Apple", Show::All, Column::Weight, false)),
            ["Apple"]
        );
        assert!(rows(&all, "apple", Show::Status(SignalStatus::Stale), Column::Weight, false).is_empty());
    }

    #[test]
    fn sorts_both_ways() {
        let all = sample();
        assert_eq!(
            names(&rows(&all, "", Show::All, Column::Name, true)),
            ["Apple", "Private Co", "Toyota", "Volvo"]
        );
        assert_eq!(
            names(&rows(&all, "", Show::All, Column::Price, true)),
            ["Volvo", "Private Co", "Toyota", "Apple"]
        );
        assert_eq!(
            names(&rows(&all, "", Show::All, Column::Signal, true)),
            ["Apple", "Toyota", "Volvo", "Private Co"]
        );
    }
}
