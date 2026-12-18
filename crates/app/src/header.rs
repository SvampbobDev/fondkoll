//! The chosen fund's header: in plain words how much it has moved, how sure
//! the estimate is and when the official price comes, with every technical
//! figure behind "How is this worked out?".

use chrono::{DateTime, Datelike, Local, NaiveDate, Utc, Weekday};
use eframe::egui::{self, RichText, Ui};
use fondkoll_core::SourceKind;
use fondkoll_engine::FundView;

use crate::i18n::{Language, language};
use crate::locale::{self, num, share, share_in};
use crate::owned::AmountEdit;
use crate::theme::{AMBER, MUTED};
use crate::ui::{signed, stored_note, sure_text};

/// Which official price a move is counted from, as people say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SinceDay {
    Today,
    Yesterday,
    /// Two to six days back: "Monday's".
    Weekday(Weekday),
    /// A week or more back: "of 15 Dec".
    Date(NaiveDate),
}

/// `reference` (the valuation point the move is measured from) as seen
/// from `now`, both in local time.
pub(crate) fn since_day(reference: DateTime<Utc>, now: DateTime<Utc>) -> SinceDay {
    let r = reference.with_timezone(&Local).date_naive();
    let n = now.with_timezone(&Local).date_naive();
    match (n - r).num_days() {
        ..=0 => SinceDay::Today,
        1 => SinceDay::Yesterday,
        2..=6 => SinceDay::Weekday(r.weekday()),
        _ => SinceDay::Date(r),
    }
}

fn since_phrase_in(lang: Language, since: SinceDay) -> String {
    let day = match since {
        SinceDay::Today => "today",
        SinceDay::Yesterday => "yesterday",
        SinceDay::Weekday(w) => match w {
            Weekday::Mon => "mon",
            Weekday::Tue => "tue",
            Weekday::Wed => "wed",
            Weekday::Thu => "thu",
            Weekday::Fri => "fri",
            Weekday::Sat => "sat",
            Weekday::Sun => "sun",
        },
        SinceDay::Date(_) => "date",
    };
    let date = match since {
        SinceDay::Date(d) => locale::day_month_in(lang, d),
        _ => String::new(),
    };
    t_in!(lang, "header-since", day = day, date = date)
}

/// "Up since Monday's official price." and the like.
pub(crate) fn move_sentence_in(lang: Language, base_return: f64, since: SinceDay) -> String {
    let since = since_phrase_in(lang, since);
    if base_return.abs() < 0.000_05 {
        t_in!(lang, "header-unchanged", since = since)
    } else if base_return > 0.0 {
        t_in!(lang, "header-up", since = since)
    } else {
        t_in!(lang, "header-down", since = since)
    }
}

/// "On most days the official price ends up within 0.4% of this." The
/// error is rounded up to a tenth of a percent, so "within" stays true.
pub(crate) fn error_sentence_in(lang: Language, expected_error: Option<f64>) -> Option<String> {
    let x = expected_error?;
    // Hundredths of a percent first, so 0.30% does not become 0.4%.
    let hundredths = (x.abs() * 10_000.0).round();
    let tenths = (hundredths / 10.0).ceil().max(1.0);
    Some(t_in!(lang, "header-error", error = share_in(lang, tenths / 1000.0, 1)))
}

/// When the official price the estimate is for is set.
pub(crate) fn valuation_sentence_in(lang: Language, next: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let day = next.with_timezone(&Local).date_naive();
    if day == now.with_timezone(&Local).date_naive() {
        t_in!(lang, "header-valuation-today", time = locale::time(next))
    } else {
        t_in!(
            lang,
            "header-valuation-later",
            day = locale::weekday_date_in(lang, day),
            time = locale::time(next)
        )
    }
}

fn kind_name(k: SourceKind) -> String {
    match k {
        SourceKind::Regulatory => t!("header-kind-regulatory"),
        SourceKind::Issuer => t!("header-kind-issuer"),
        SourceKind::Aggregator => t!("header-kind-aggregator"),
        SourceKind::Manual => t!("header-kind-manual"),
        SourceKind::Proxy => t!("header-kind-proxy"),
    }
}

/// A line of the header after the headline.
fn line(text: impl Into<String>) -> RichText {
    RichText::new(text).size(crate::theme::SMALL)
}

/// A line inside "How is this worked out?".
fn detail(text: impl Into<String>) -> RichText {
    RichText::new(text).size(crate::theme::SMALL).color(MUTED)
}

/// Name, headline move and the plain sentences, then the details.
/// Returns the units to save when the amount you own was changed.
pub(crate) fn show(ui: &mut Ui, f: &FundView, amount: &mut AmountEdit) -> Option<Option<f64>> {
    let lang = language();
    let now = Utc::now();
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.heading(&f.name);
        if f.hedged {
            ui.label(RichText::new(t!("header-hedged")).color(AMBER));
        }
    });
    if let Some(p) = &f.problem {
        ui.label(RichText::new(p).color(AMBER));
    }

    let since = f.reference.map(|r| since_day(r, now));
    match (&f.estimate, f.stored_estimate()) {
        (Some(e), _) => {
            ui.horizontal(|ui| {
                ui.label(crate::theme::semibold(
                    signed(e.base_return, 2).size(crate::theme::HEADLINE),
                ));
                ui.vertical(|ui| {
                    if let Some(s) = since {
                        ui.label(move_sentence_in(lang, e.base_return, s));
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(sure_text(e.confidence.level));
                        if let Some(s) = error_sentence_in(lang, e.expected_error) {
                            ui.label(s);
                        }
                    });
                    if let Some(n) = f.next_valuation {
                        ui.label(line(valuation_sentence_in(lang, n, now)));
                    }
                });
            });
        }
        (None, Some(p)) => {
            ui.horizontal(|ui| {
                ui.label(crate::theme::semibold(signed(p.base_return, 2).size(crate::theme::HEADLINE)).color(MUTED));
                ui.vertical(|ui| {
                    if let Some(s) = since {
                        ui.label(RichText::new(move_sentence_in(lang, p.base_return, s)).color(MUTED));
                    }
                    ui.label(RichText::new(stored_note(p.ts)).color(AMBER));
                });
            });
        }
        (None, None) => {
            ui.label(RichText::new(t!("header-no-estimate")).size(20.0).color(MUTED));
        }
    }
    let save = amount.show(ui, f);

    if f.nav_currency != f.base_currency {
        let moves = match (&f.estimate, f.stored_estimate()) {
            (Some(e), _) => Some((e.nav_return, e.nav_to_base_fx)),
            (None, Some(p)) => Some((p.nav_return, (1.0 + p.base_return) / (1.0 + p.nav_return) - 1.0)),
            (None, None) => None,
        };
        if let Some((nav, fx)) = moves {
            ui.label(line(t!(
                "header-fx",
                currency = f.nav_currency.to_string(),
                change = locale::pct(nav, 2),
                fx = locale::pct(fx, 2)
            )));
        }
    }
    if let Some(n) = &f.last_nav {
        let price = num(n.value, 2);
        let date = locale::weekday_date(n.date);
        let text = match n.change {
            Some(c) => t!(
                "header-last-price",
                price = price,
                currency = n.currency.to_string(),
                date = date,
                change = locale::pct(c, 2)
            ),
            None => t!(
                "header-last-price-no-change",
                price = price,
                currency = n.currency.to_string(),
                date = date
            ),
        };
        ui.label(line(text));
    }

    egui::CollapsingHeader::new(t!("how-title"))
        .id_salt("how-header")
        .show(ui, |ui| details(ui, f));
    save
}

/// Everything else the header knows, each with what it means.
fn details(ui: &mut Ui, f: &FundView) {
    if let Some(r) = f.reference {
        ui.label(detail(t!("header-measured-from", time = locale::date_time(r))));
    }
    if let Some(n) = f.next_valuation {
        ui.label(detail(t!("header-estimate-for", time = locale::date_time(n))));
    }
    match (&f.estimate, f.stored_estimate()) {
        (Some(e), _) => {
            ui.label(detail(t!("header-updated-at", time = locale::time(e.at))));
            ui.label(detail(t!("header-coverage", share = share(e.coverage, 1))));
            ui.label(detail(t!("header-score", score = num(e.confidence.score, 2))));
            if let Some(x) = e.expected_error {
                ui.label(detail(t!("header-typical-error", error = share(x, 2))));
            }
        }
        (None, Some(p)) => {
            ui.label(detail(t!("header-updated-at", time = locale::time(p.ts))));
        }
        (None, None) => {}
    }
    if let Some(te) = f.accuracy.as_ref().and_then(|a| a.tuning.tracking_error) {
        ui.label(detail(t!("header-tracking-error", error = share(te, 2))));
    }
    if let Some(h) = &f.holdings {
        let mut text = t!(
            "header-holdings",
            kind = kind_name(h.source_kind),
            source = &h.source_id,
            // Holdings are often from the previous quarter, so with the year.
            date = locale::long_date(h.as_of),
            positions = h.count,
            disclosed = share(h.disclosed_weight, 1),
            mapped = share(h.resolved_weight, 1)
        );
        if let Some((source, as_of)) = &h.reweighted {
            text.push_str(&t!(
                "header-holdings-reweighted",
                source = source,
                date = locale::long_date(*as_of)
            ));
        }
        if h.unresolved_pending > 0 {
            text.push_str(&t!("header-holdings-pending", n = h.unresolved_pending));
        }
        ui.label(detail(text));
    }
    if let Some(n) = &f.last_nav {
        let price = num(n.value, 4);
        let date = locale::weekday_date(n.date);
        let text = match &n.source_id {
            Some(s) => t!(
                "header-exact-price",
                price = price,
                currency = n.currency.to_string(),
                date = date,
                source = s
            ),
            None => t!(
                "header-exact-price-no-source",
                price = price,
                currency = n.currency.to_string(),
                date = date
            ),
        };
        ui.label(detail(text));
    }
    if let Some(m) = &f.model {
        let terms: Vec<String> = m
            .symbols
            .iter()
            .zip(&m.betas)
            .map(|(s, b)| format!("{s} β {}", num(*b, 2)))
            .collect();
        let used = if m.used {
            t!("header-model-used")
        } else {
            t!("header-model-weak")
        };
        ui.label(detail(t!(
            "header-model",
            terms = terms.join(", "),
            r2 = num(m.r_squared, 2),
            days = m.n_obs,
            used = used
        )));
    }
    ui.label(detail(t!("header-isin", isin = f.isin.to_string())));
}

#[cfg(test)]
mod tests {
    use chrono::{TimeDelta, TimeZone};

    use super::*;

    /// Local time on 15 Dec 2025 (a Monday) plus `days`.
    fn at(days: i64, hour: u32) -> DateTime<Utc> {
        Local
            .with_ymd_and_hms(2025, 12, 15, hour, 0, 0)
            .single()
            .unwrap()
            .with_timezone(&Utc)
            + TimeDelta::days(days)
    }

    #[test]
    fn since_day_covers_today_yesterday_weekdays_and_dates() {
        let now = at(0, 12);
        assert_eq!(since_day(at(0, 9), now), SinceDay::Today);
        assert_eq!(since_day(at(-1, 16), now), SinceDay::Yesterday);
        assert_eq!(since_day(at(-3, 16), now), SinceDay::Weekday(Weekday::Fri));
        assert_eq!(
            since_day(at(-8, 16), now),
            SinceDay::Date(NaiveDate::from_ymd_opt(2025, 12, 7).unwrap())
        );
    }

    #[test]
    fn move_sentence_says_up_down_or_unchanged() {
        let mon = SinceDay::Weekday(Weekday::Mon);
        assert_eq!(
            move_sentence_in(Language::En, 0.0069, mon),
            "Up since Monday's official price."
        );
        assert_eq!(
            move_sentence_in(Language::En, -0.0069, mon),
            "Down since Monday's official price."
        );
        assert_eq!(
            move_sentence_in(Language::En, 0.00001, mon),
            "Unchanged since Monday's official price."
        );
        assert_eq!(
            move_sentence_in(Language::Sv, -0.0069, SinceDay::Yesterday),
            "Ned sedan gårdagens fondkurs."
        );
        let old = SinceDay::Date(NaiveDate::from_ymd_opt(2025, 12, 7).unwrap());
        assert_eq!(
            move_sentence_in(Language::En, 0.01, old),
            "Up since the official price of 7 Dec."
        );
    }

    #[test]
    fn error_sentence_rounds_up_to_a_tenth() {
        let en = |x| error_sentence_in(Language::En, Some(x)).unwrap();
        assert_eq!(
            en(0.0039),
            "On most days the official price ends up within 0.4% of this."
        );
        assert!(en(0.003).contains("within 0.3%"));
        assert!(en(0.00301).contains("within 0.3%"));
        assert!(en(0.0001).contains("within 0.1%"));
        assert_eq!(error_sentence_in(Language::En, None), None);
        assert!(
            error_sentence_in(Language::Sv, Some(0.0039))
                .unwrap()
                .contains("0,4\u{a0}%")
        );
    }

    #[test]
    fn valuation_sentence_names_the_day_unless_it_is_today() {
        let now = at(0, 10);
        let today = valuation_sentence_in(Language::En, at(0, 16), now);
        assert!(today.starts_with("Today's official price is set at 16:00"), "{today}");
        let later = valuation_sentence_in(Language::En, at(1, 16), now);
        assert!(
            later.starts_with("The next official price is set on Tue 16 Dec at 16:00"),
            "{later}"
        );
        assert!(!later.contains("Today's"));
    }
}
