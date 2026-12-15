//! The Sources window: each data source's last success and failure, so a
//! broken or rate-limited source is easy to spot.

use eframe::egui::{self, RichText, Ui};
use fondkoll_engine::{SourceHealth, SourceRole};

use crate::locale::ago;
use crate::theme::{AMBER, GREEN, MUTED, RED};
use crate::ui::truncate;

/// The top bar's mark for the data sources: a green dot while every source
/// answers, amber when some are failing. Click for the Sources window.
pub fn button(ui: &mut Ui, sources: &[SourceHealth], open: &mut bool) {
    let failing = sources.iter().filter(|s| !s.is_healthy()).count();
    let color = if failing == 0 { GREEN } else { AMBER };
    let hover = t!("sources-dot-hover", failing = failing);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
    ui.painter().circle_filled(rect.center(), 5.0, color);
    if response.on_hover_text(hover).clicked() {
        *open = !*open;
    }
}

pub fn window(ctx: &egui::Context, sources: &[SourceHealth], open: &mut bool) {
    egui::Window::new(t!("sources-title"))
        .id(egui::Id::unique("sources_window"))
        .open(open)
        .resizable(true)
        .default_width(760.0)
        .show(ctx, |ui| {
            if let Some(dir) = crate::logging::dir()
                && ui
                    .button(t!("sources-open-logs"))
                    .on_hover_text(t!("sources-open-logs-hover", path = dir.display().to_string()))
                    .clicked()
            {
                crate::logging::open_folder(dir);
            }
            if sources.is_empty() {
                ui.label(RichText::new(t!("sources-none")).color(MUTED));
                return;
            }
            ui.label(RichText::new(t!("sources-note")).small().color(MUTED));
            ui.add_space(4.0);
            egui::ScrollArea::vertical().show(ui, |ui| table(ui, sources));
        });
}

fn table(ui: &mut Ui, sources: &[SourceHealth]) {
    egui::Grid::new("sources_table")
        .striped(true)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            for h in [
                t!("sources-col-role"),
                t!("sources-col-source"),
                t!("sources-col-state"),
                t!("sources-col-last-answer"),
                t!("sources-col-calls"),
                t!("sources-col-failed"),
                t!("sources-col-last-failure"),
            ] {
                ui.label(RichText::new(h).small().color(MUTED));
            }
            ui.end_row();
            for s in sources {
                ui.label(role_name(s.role));
                ui.label(&s.id);
                let (state, color) = if s.is_healthy() {
                    (t!("sources-ok"), GREEN)
                } else if s.rate_limited {
                    (t!("sources-rate-limited"), AMBER)
                } else {
                    (t!("sources-failing"), RED)
                };
                ui.label(RichText::new(state).color(color));
                ui.label(s.last_ok.map_or_else(|| t!("sources-never"), ago));
                ui.label(s.calls.to_string());
                ui.label(s.failures.to_string());
                match &s.last_failure {
                    Some((at, why)) => {
                        ui.label(RichText::new(format!("{}: {}", ago(*at), truncate(why, 60))).small())
                            .on_hover_text(why);
                    }
                    None => {
                        ui.label("");
                    }
                }
                ui.end_row();
            }
        });
}

/// What a source is used for, in the window's language.
fn role_name(r: SourceRole) -> String {
    match r {
        SourceRole::Holdings => t!("role-holdings"),
        SourceRole::Navs => t!("role-navs"),
        SourceRole::Symbols => t!("role-symbols"),
        SourceRole::Prices => t!("role-prices"),
        SourceRole::Fx => t!("role-fx"),
    }
}
