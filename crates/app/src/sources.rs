//! The Sources window: each data source's last success and failure, so a
//! broken or rate-limited source is easy to spot.

use eframe::egui::{self, RichText, Ui};
use fondkoll_engine::SourceHealth;

use crate::theme::{AMBER, GREEN, MUTED, RED};
use crate::ui::{ago, truncate};

/// The status bar button: plain while every source answers, amber with a
/// count when some are failing.
pub fn button(ui: &mut Ui, sources: &[SourceHealth], open: &mut bool) {
    let failing = sources.iter().filter(|s| !s.is_healthy()).count();
    let text = if failing == 0 {
        RichText::new("Sources")
    } else {
        RichText::new(format!("Sources ({failing} failing)")).color(AMBER)
    };
    if ui
        .button(text)
        .on_hover_text("When each data source last answered and last failed")
        .clicked()
    {
        *open = !*open;
    }
}

pub fn window(ctx: &egui::Context, sources: &[SourceHealth], open: &mut bool) {
    egui::Window::new("Sources")
        .open(open)
        .resizable(true)
        .default_width(760.0)
        .show(ctx, |ui| {
            if let Some(dir) = crate::logging::dir()
                && ui
                    .button("Open log folder")
                    .on_hover_text(format!("Everything the app did, one file a day: {}", dir.display()))
                    .clicked()
            {
                crate::logging::open_folder(dir);
            }
            if sources.is_empty() {
                ui.label(RichText::new("No source has been asked yet.").color(MUTED));
                return;
            }
            ui.label(
                RichText::new("Since the program started. \"Not covered\" and \"not found\" count as answers.")
                    .small()
                    .color(MUTED),
            );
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
                "Used for",
                "Source",
                "State",
                "Last answer",
                "Calls",
                "Failed",
                "Last failure",
            ] {
                ui.label(RichText::new(h).small().color(MUTED));
            }
            ui.end_row();
            for s in sources {
                ui.label(s.role.label());
                ui.label(&s.id);
                let (state, color) = if s.is_healthy() {
                    ("OK", GREEN)
                } else if s.rate_limited {
                    ("rate limited", AMBER)
                } else {
                    ("failing", RED)
                };
                ui.label(RichText::new(state).color(color));
                ui.label(s.last_ok.map_or_else(|| "never".to_owned(), ago));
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
