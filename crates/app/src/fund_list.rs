//! The fund list down the left of the window: one row per fund with today's
//! move, the order it is shown in, and which fund is selected.

use eframe::egui::{self, Align, Layout, RichText, Sense, Shape, Ui, UiBuilder, vec2};
use fondkoll_core::Isin;
use fondkoll_engine::FundView;

use crate::theme::{ACCENT, LIST_MOVE, LIST_NAME, SECONDARY, SMALL, SURFACE, semibold};
use crate::ui::{signed, stored_note, sure_text};

/// The order of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub(crate) enum ListOrder {
    /// The order in Settings.
    #[default]
    Yours,
    /// Today's move, highest first; funds without one last.
    Move,
    /// Name A–Z, ignoring case.
    Name,
}

impl ListOrder {
    const ALL: [ListOrder; 3] = [ListOrder::Yours, ListOrder::Move, ListOrder::Name];

    fn name(self) -> String {
        match self {
            ListOrder::Yours => t!("list-order-yours"),
            ListOrder::Move => t!("list-order-move"),
            ListOrder::Name => t!("list-order-name"),
        }
    }
}

/// Today's move: the live estimate, else the last stored one.
fn today_move(f: &FundView) -> Option<f64> {
    f.estimate
        .as_ref()
        .map(|e| e.base_return)
        .or_else(|| f.stored_estimate().map(|p| p.base_return))
}

/// The funds in list order. Ties keep the config order.
pub(crate) fn ordered(funds: &[FundView], order: ListOrder) -> Vec<&FundView> {
    let mut v: Vec<&FundView> = funds.iter().collect();
    match order {
        ListOrder::Yours => {}
        ListOrder::Name => v.sort_by_key(|f| f.name.to_lowercase()),
        ListOrder::Move => v.sort_by(|a, b| match (today_move(a), today_move(b)) {
            (Some(x), Some(y)) => y.total_cmp(&x),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }),
    }
    v
}

/// The remembered fund if it is listed, else the first listed.
pub(crate) fn selected<'a>(listed: &[&'a FundView], remembered: Option<Isin>) -> Option<&'a FundView> {
    remembered
        .and_then(|isin| listed.iter().find(|f| f.isin == isin))
        .or(listed.first())
        .copied()
}

/// The list: the order menu, then one row per fund. Returns a clicked fund.
pub(crate) fn show(ui: &mut Ui, listed: &[&FundView], selected: Option<Isin>, order: &mut ListOrder) -> Option<Isin> {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(18.0);
        ui.label(RichText::new(t!("list-sort")).size(SMALL).color(SECONDARY));
        egui::ComboBox::from_id_salt("list_order")
            .selected_text(order.name())
            .show_ui(ui, |ui| {
                for o in ListOrder::ALL {
                    ui.selectable_value(order, o, o.name());
                }
            });
    });
    ui.add_space(6.0);
    let mut clicked = None;
    for f in listed {
        if row(ui, f, selected == Some(f.isin)) {
            clicked = Some(f.isin);
        }
    }
    clicked
}

/// One fund's row; true when clicked.
fn row(ui: &mut Ui, f: &FundView, is_selected: bool) -> bool {
    let background = ui.painter().add(Shape::Noop);
    let response = ui
        .scope_builder(UiBuilder::new().sense(Sense::click()), |ui| {
            // Selectable text would take the click from the row.
            ui.style_mut().interaction.selectable_labels = false;
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(18, 12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    row_content(ui, f);
                });
        })
        .response;
    let rect = response.rect;
    if is_selected || response.hovered() {
        let fill = if is_selected {
            SURFACE
        } else {
            SURFACE.gamma_multiply(0.5)
        };
        ui.painter().set(background, Shape::rect_filled(rect, 0.0, fill));
    }
    if is_selected {
        let bar = egui::Rect::from_min_size(rect.min, vec2(3.0, rect.height()));
        ui.painter().rect_filled(bar, 0.0, ACCENT);
    }
    response.clicked()
}

/// Name and move on the first line, how sure on the second.
fn row_content(ui: &mut Ui, f: &FundView) {
    const MOVE_WIDTH: f32 = 84.0;
    let (move_text, hover, second) = match (&f.estimate, f.stored_estimate()) {
        (Some(e), _) => (
            semibold(signed(e.base_return, 2)),
            None,
            Some(sure_text(e.confidence.level)),
        ),
        (None, Some(p)) => (
            semibold(signed(p.base_return, 2)).color(SECONDARY),
            Some(stored_note(p.ts)),
            Some(RichText::new(t!("list-updating")).color(SECONDARY)),
        ),
        (None, None) => (
            RichText::new("–").color(SECONDARY),
            Some(f.problem.clone().unwrap_or_else(|| t!("list-waiting"))),
            None,
        ),
    };
    ui.horizontal_top(|ui| {
        let name_width = (ui.available_width() - MOVE_WIDTH).max(60.0);
        ui.allocate_ui_with_layout(vec2(name_width, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.add(egui::Label::new(RichText::new(&f.name).size(LIST_NAME)).wrap());
        });
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            let r = ui.label(move_text.size(LIST_MOVE));
            if let Some(h) = hover {
                r.on_hover_text(h);
            }
        });
    });
    if let Some(s) = second {
        ui.label(s.size(SMALL));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};
    use fondkoll_core::{Currency, Isin};
    use fondkoll_data::IntradayPoint;
    use fondkoll_engine::FundView;

    const ISINS: [&str; 4] = ["SE0000709123", "SE0000538944", "US4642872000", "IE00B4L5Y983"];

    /// A fund whose only figure is a stored move (none: no estimate yet).
    fn fund(i: usize, name: &str, base_return: Option<f64>) -> FundView {
        FundView {
            isin: ISINS[i].parse().unwrap(),
            name: name.to_owned(),
            nav_currency: Currency::SEK,
            base_currency: Currency::SEK,
            hedged: false,
            holdings: None,
            reference: None,
            next_valuation: None,
            estimate: None,
            series: base_return
                .map(|r| IntradayPoint {
                    ts: Utc.with_ymd_and_hms(2026, 12, 15, 10, 0, 0).unwrap(),
                    nav_return: r,
                    base_return: r,
                    fx_return: 0.0,
                    coverage: 1.0,
                    confidence: 0.5,
                    backfilled: false,
                    residual: Default::default(),
                    scale: 1.0,
                })
                .into_iter()
                .collect(),
            problem: None,
            last_nav: None,
            model: None,
            accuracy: None,
            valuation_fit: None,
            owned: None,
            unit_price: None,
        }
    }

    fn names(listed: Vec<&FundView>) -> Vec<&str> {
        listed.iter().map(|f| f.name.as_str()).collect()
    }

    #[test]
    fn your_order_is_the_config_order() {
        let funds = [fund(0, "a", Some(0.01)), fund(1, "b", None), fund(2, "c", Some(0.03))];
        assert_eq!(names(ordered(&funds, ListOrder::Yours)), ["a", "b", "c"]);
    }

    #[test]
    fn move_order_puts_the_highest_first_and_missing_last() {
        let funds = [fund(0, "a", Some(0.01)), fund(1, "b", None), fund(2, "c", Some(0.03))];
        assert_eq!(names(ordered(&funds, ListOrder::Move)), ["c", "a", "b"]);
    }

    #[test]
    fn name_order_ignores_case() {
        let funds = [fund(0, "beta", None), fund(1, "Alpha", None), fund(2, "gamma", None)];
        assert_eq!(names(ordered(&funds, ListOrder::Name)), ["Alpha", "beta", "gamma"]);
    }

    #[test]
    fn selection_falls_back_to_the_first_listed_fund() {
        let funds = [fund(0, "a", Some(0.01)), fund(1, "b", None), fund(2, "c", Some(0.03))];
        let listed = ordered(&funds, ListOrder::Move);
        let removed: Isin = ISINS[3].parse().unwrap();
        assert_eq!(selected(&listed, Some(removed)).map(|f| f.isin), Some(listed[0].isin));
        assert_eq!(selected(&listed, None).map(|f| f.isin), Some(listed[0].isin));
        assert_eq!(
            selected(&listed, Some(funds[1].isin)).map(|f| f.isin),
            Some(funds[1].isin)
        );
        assert!(selected(&[], None).is_none());
    }

    #[test]
    fn old_window_state_with_a_removed_sort_still_loads() {
        // As today's app writes it: eframe stores the state as RON.
        let old = r#"(selected: Some("SE0000709123"), tab: History, sort: Some((NavCurrency, false)))"#;
        let state: crate::ui::UiState = ron::from_str(old).unwrap_or_default();
        assert_eq!(state.order, ListOrder::Yours);
        assert_eq!(state.tab, crate::ui::DetailTab::History);
        assert_eq!(state.selected, Some(ISINS[0].parse().unwrap()));
    }

    /// Runs one frame of the list and returns the fund it reports clicked.
    fn list_frame(ctx: &egui::Context, funds: &[FundView], events: Vec<egui::Event>) -> Option<Isin> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(320.0, 400.0))),
            events,
            ..Default::default()
        };
        let mut clicked = None;
        let listed: Vec<&FundView> = funds.iter().collect();
        let mut out = ctx.run_ui(input, |ui| {
            let mut order = ListOrder::Yours;
            clicked = show(ui, &listed, None, &mut order);
        });
        out.textures_delta.clear();
        clicked
    }

    #[test]
    fn clicking_a_fund_name_selects_the_fund() {
        let funds = vec![fund(0, "Alpha", Some(0.01)), fund(1, "Beta", Some(-0.02))];
        let ctx = egui::Context::default();
        let pos = text_position(&ctx, &funds, "Beta");
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        list_frame(&ctx, &funds, vec![egui::Event::PointerMoved(pos), press(true)]);
        let clicked = list_frame(&ctx, &funds, vec![press(false)]);
        assert_eq!(clicked, Some(funds[1].isin));
    }

    /// The centre of the first text shape that reads `text`.
    fn text_position(ctx: &egui::Context, funds: &[FundView], text: &str) -> egui::Pos2 {
        let listed: Vec<&FundView> = funds.iter().collect();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(320.0, 400.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let mut order = ListOrder::Yours;
            show(ui, &listed, None, &mut order);
        });
        out.textures_delta.clear();
        out.shapes
            .iter()
            .find_map(|c| match &c.shape {
                Shape::Text(t) if t.galley.text() == text => Some(t.pos + t.galley.rect.center().to_vec2()),
                _ => None,
            })
            .expect("text drawn")
    }
}
