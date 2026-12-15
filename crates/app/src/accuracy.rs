//! The How accurate tab: one plain sentence on how close the estimates came
//! to the official prices, a suggested valuation point when another fits
//! better, the last days side by side, and the statistics behind "How is
//! this worked out?".

use eframe::egui::{self, RichText, Ui};
use egui_plot::{Bar, BarChart, HLine, Legend, Line, LineStyle, Plot, PlotPoints, Points, uniform_grid_spacer};
use fondkoll_core::valuation_fit::MIN_FIT_DAYS;
use fondkoll_core::{Candidate, ConfidenceLevel};
use fondkoll_engine::{AccuracyView, FundView};

use crate::i18n::{Language, language};
use crate::locale::{self, num, pct, share, share_in};
use crate::theme::{AMBER, GREEN, MUTED, RED};
use crate::ui::{signed, sure_text};

/// "Over the last 64 days the estimate was within 0.34% of the official
/// price on a typical day, and got the direction right 95% of the time."
pub(crate) fn accuracy_sentence_in(lang: Language, days: usize, mean_abs_error: f64, direction: Option<f64>) -> String {
    let error = share_in(lang, mean_abs_error, 2);
    match direction {
        Some(hit) => t_in!(
            lang,
            "accuracy-sentence",
            days = days,
            error = error,
            hit = share_in(lang, hit, 0)
        ),
        None => t_in!(lang, "accuracy-sentence-no-direction", days = days, error = error),
    }
}

/// The tab's first line: the sentence, or why there is none yet.
pub(crate) fn opening(ui: &mut Ui, f: &FundView) {
    let stats = f.accuracy.as_ref().and_then(|a| a.tuning.stats.as_ref());
    let text = match stats {
        Some(s) => accuracy_sentence_in(language(), s.n, s.mean_abs_error, s.direction_hit_rate),
        None => t!("accuracy-none-yet"),
    };
    ui.add_space(4.0);
    ui.label(RichText::new(text).size(crate::theme::SMALL + 2.0));
    ui.add_space(4.0);
}

/// A better valuation point, when one fits clearly better, with a button to
/// use it. Returns the one to switch to when the user asks for it.
pub(crate) fn valuation_fit(ui: &mut Ui, f: &FundView, message: Option<(bool, &str)>) -> Option<Candidate> {
    let v = f.valuation_fit.as_ref()?;
    let mut chosen = None;
    if let Some(best) = v.fit.suggestion(&v.current) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(t!("accuracy-suggestion", candidate = best.candidate.to_string())).color(AMBER));
            if ui
                .button(t!("accuracy-use-it"))
                .on_hover_text(t!("accuracy-use-it-hover"))
                .clicked()
            {
                chosen = Some(best.candidate);
            }
        });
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
    chosen
}

/// The charts and the last ten days, then the details.
pub(crate) fn show(ui: &mut Ui, f: &FundView, a: &AccuracyView) {
    charts(ui, f, a);
    days_table(ui, f, a);
    ui.add_space(6.0);
    egui::CollapsingHeader::new(t!("how-title"))
        .id_salt("how-accuracy")
        .show(ui, |ui| details(ui, f, a));
}

fn charts(ui: &mut Ui, f: &FundView, a: &AccuracyView) {
    let t = &a.tuning;
    let days: Vec<_> = a.days.iter().filter(|d| d.actual.is_some()).collect();
    if days.is_empty() {
        return;
    }
    // Valuation days side by side, labelled by date.
    let dates: Vec<String> = days.iter().map(|d| locale::day_month(d.nav_date)).collect();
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
    let official = t!("accuracy-official-price");
    let estimate = t!("accuracy-estimate");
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
        .y_axis_formatter(|m, _| pct(m.value / 100.0, 1))
        .show(ui, |p| {
            p.hline(HLine::new("", 0.0).color(MUTED).width(0.5));
            p.line(
                Line::new(official.as_str(), PlotPoints::from(act.clone()))
                    .color(MUTED)
                    .width(1.5),
            );
            p.points(
                Points::new(official.as_str(), PlotPoints::from(act))
                    .color(MUTED)
                    .radius(2.5),
            );
            p.line(
                Line::new(estimate.as_str(), PlotPoints::from(est.clone()))
                    .color(GREEN)
                    .width(1.5),
            );
            p.points(
                Points::new(estimate.as_str(), PlotPoints::from(est))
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
            Some(
                Bar::new(i as f64, e)
                    .width(0.6)
                    .fill(fill)
                    .name(locale::day_month(d.nav_date)),
            )
        })
        .collect();
    let te = t.tracking_error.map(|x| x * 100.0);
    let difference = t!("accuracy-difference");
    let typical = t!("accuracy-typical-error");
    Plot::new(("errors", f.isin.to_string()))
        .height(120.0)
        .allow_scroll(false)
        .allow_zoom(false)
        .allow_drag(false)
        .include_y(0.0)
        .legend(Legend::default())
        .x_axis_formatter(move |m, _| label2(m.value))
        .y_axis_formatter(|m, _| pct(m.value / 100.0, 2))
        .show(ui, |p| {
            p.bar_chart(BarChart::new(difference.as_str(), bars).color(AMBER));
            if let Some(te) = te {
                for y in [te, -te] {
                    p.hline(
                        HLine::new(typical.as_str(), y)
                            .color(MUTED)
                            .style(LineStyle::dashed_loose()),
                    );
                }
            }
        });
}

/// The last ten days: estimate, official price, difference and how sure.
fn days_table(ui: &mut Ui, f: &FundView, a: &AccuracyView) {
    if a.days.is_empty() {
        return;
    }
    egui::Grid::new(("accuracy_days", f.isin.to_string()))
        .striped(true)
        .spacing([14.0, 3.0])
        .show(ui, |ui| {
            for h in [
                t!("accuracy-col-day"),
                t!("accuracy-col-estimate"),
                t!("accuracy-col-official"),
                t!("accuracy-col-difference"),
                t!("accuracy-col-sure"),
                String::new(),
            ] {
                ui.label(RichText::new(h).small().color(MUTED));
            }
            ui.end_row();
            for (i, d) in a.days.iter().enumerate().rev().take(10) {
                // Days without an official price before this one, folded into it.
                let folded: Vec<String> = a.days[..i]
                    .iter()
                    .rev()
                    .take_while(|x| x.no_nav)
                    .map(|x| locale::day_month(x.nav_date))
                    .collect();
                let day = ui.label(locale::weekday_date(d.nav_date));
                if !folded.is_empty() {
                    day.on_hover_text(t!("accuracy-folded-hover", days = folded.join(", ")));
                }
                ui.label(signed(d.estimated, 2));
                match d.actual {
                    Some(x) => {
                        ui.label(signed(x, 2));
                        ui.label(pct(d.estimated - x, 3));
                    }
                    None if d.no_nav => {
                        ui.label(RichText::new(t!("accuracy-none-published")).color(MUTED))
                            .on_hover_text(t!("accuracy-none-published-hover"));
                        ui.label("");
                    }
                    None => {
                        ui.label(RichText::new(t!("accuracy-waiting")).color(MUTED));
                        ui.label("");
                    }
                }
                ui.label(sure_text(ConfidenceLevel::of(d.confidence)).small())
                    .on_hover_text(t!("accuracy-score-hover", score = num(d.confidence, 2)));
                let mut note: Vec<String> = Vec::new();
                if !folded.is_empty() {
                    note.push(t!("accuracy-includes", days = folded.join(", ")));
                }
                if d.replayed {
                    note.push(t!("accuracy-replayed"));
                }
                ui.label(RichText::new(note.join(" · ")).small().color(MUTED));
                ui.end_row();
            }
        });
}

/// The statistics, how the estimate was tuned, and the valuation point test.
fn details(ui: &mut Ui, f: &FundView, a: &AccuracyView) {
    let t = &a.tuning;
    let small = |text: String| RichText::new(text).small().color(MUTED);
    match &t.stats {
        Some(s) => {
            ui.label(small(t!(
                "accuracy-stats",
                days = s.n,
                mae = share(s.mean_abs_error, 3),
                rmse = share(s.rmse, 3),
                bias = pct(s.mean_error, 3),
                direction = s.direction_hit_rate.map_or_else(|| "–".to_owned(), |h| share(h, 0)),
                correlation = s.correlation.map_or_else(|| "–".to_owned(), |c| num(c, 2))
            )));
        }
        None => {
            ui.label(small(t!("accuracy-stats-none", days = a.days.len())));
        }
    }
    if t.outliers > 0 {
        ui.label(small(t!("accuracy-outliers", n = t.outliers)));
    }
    let replayed = a.days.iter().filter(|d| d.replayed).count();
    if replayed > 0 {
        ui.label(small(t!("accuracy-replayed-days", n = replayed, days = a.days.len())));
    }
    if let Some(te) = t.tracking_error {
        let text = match (t.relative_error(), t.daily_volatility) {
            (Some(r), Some(v)) => t!(
                "accuracy-tracking-relative",
                error = share(te, 3),
                relative = share(r, 0),
                volatility = share(v, 2)
            ),
            _ => t!("accuracy-tracking", error = share(te, 3)),
        };
        ui.label(small(text));
    }
    if t.scale != 1.0 {
        ui.label(small(t!("accuracy-scale", factor = num(t.scale, 2))));
    }
    if t.residual_beta != 1.0 {
        ui.label(small(t!("accuracy-residual-beta", factor = num(t.residual_beta, 2))));
    }
    valuation_test(ui, f);
}

/// Every valuation point tested against the official prices.
fn valuation_test(ui: &mut Ui, f: &FundView) {
    let Some(v) = &f.valuation_fit else {
        return;
    };
    let current = v.fit.get(&v.current);
    let suggestion = v.fit.suggestion(&v.current);
    let days = v.fit.scores.first().map_or(0, |s| s.days);
    ui.add_space(6.0);
    ui.label(
        RichText::new(t!(
            "accuracy-valuation-title",
            date = locale::day_month(v.fit.scored_on)
        ))
        .strong(),
    );
    let status = match suggestion {
        Some(best) => t!(
            "accuracy-valuation-better",
            best = num(best.r_squared, 2),
            current = num(current.map_or(0.0, |c| c.r_squared), 2),
            days = best.days
        ),
        None if days < MIN_FIT_DAYS => t!("accuracy-valuation-too-few", days = days, needed = MIN_FIT_DAYS),
        None => t!(
            "accuracy-valuation-none-better",
            r2 = num(current.map_or(0.0, |c| c.r_squared), 2),
            days = days
        ),
    };
    ui.label(RichText::new(status).small().color(MUTED));
    ui.label(RichText::new(t!("accuracy-valuation-explained")).small().color(MUTED));
    egui::Grid::new(("valuation_fit_grid", f.isin.to_string()))
        .striped(true)
        .spacing([14.0, 3.0])
        .show(ui, |ui| {
            for h in [
                t!("accuracy-col-valuation"),
                t!("accuracy-col-fx"),
                "R²".to_owned(),
                "RMSE".to_owned(),
                String::new(),
            ] {
                ui.label(RichText::new(h).small().color(MUTED));
            }
            ui.end_row();
            for s in &v.fit.scores {
                ui.label(s.candidate.valuation.to_string());
                ui.label(
                    s.candidate
                        .fx_fixing
                        .map_or_else(|| t!("accuracy-fx-at-valuation"), |x| x.to_string()),
                );
                ui.label(num(s.r_squared, 2));
                ui.label(share(s.rmse, 2));
                let note = if s.candidate == v.current {
                    t!("accuracy-current")
                } else if suggestion.is_some_and(|b| b.candidate == s.candidate) {
                    t!("accuracy-suggested")
                } else {
                    String::new()
                };
                ui.label(RichText::new(note).small().color(MUTED));
                ui.end_row();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accuracy_sentence_with_direction() {
        assert_eq!(
            accuracy_sentence_in(Language::En, 64, 0.0034, Some(0.95)),
            "Over the last 64 days the estimate was within 0.34% of the official price on a typical day, \
             and got the direction right 95% of the time."
        );
    }

    #[test]
    fn accuracy_sentence_without_direction() {
        let s = accuracy_sentence_in(Language::En, 64, 0.0034, None);
        assert!(s.ends_with("on a typical day."), "{s}");
        assert!(!s.contains("direction"), "{s}");
    }

    #[test]
    fn accuracy_sentence_one_day_in_swedish() {
        let s = accuracy_sentence_in(Language::Sv, 1, 0.0034, Some(1.0));
        assert!(s.contains("den senaste dagen"), "{s}");
        assert!(!s.contains("1 dagar"), "{s}");
        assert!(s.contains("0,34\u{a0}%"), "{s}");
    }
}
