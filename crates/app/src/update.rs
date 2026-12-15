//! The update notice in the top bar and the restart into a new version.

use eframe::egui::{self, RichText, Ui};
use fondkoll_data::update::Release;
use fondkoll_engine::{UpdateState, Updater};

use crate::locale::time;
use crate::theme::{AMBER, GREEN, MUTED, RED};

/// The notice shown while there is something to act on.
pub(crate) fn notice(ui: &mut Ui, updater: &Updater) {
    match updater.state() {
        UpdateState::Available { release, installable } => {
            ui.separator();
            ui.label(RichText::new(t!("update-available", version = release.version.to_string())).color(AMBER));
            if installable {
                if ui
                    .button(t!("update-install"))
                    .on_hover_text(format!("{}\n\n{}", t!("update-install-hover"), notes(&release)))
                    .clicked()
                {
                    updater.install();
                }
            } else {
                ui.hyperlink_to(t!("update-download"), &release.url)
                    .on_hover_text(t!("update-download-hover"));
            }
            ui.hyperlink_to(t!("update-whats-new"), &release.url)
                .on_hover_text(notes(&release));
        }
        UpdateState::Downloading { version } => {
            ui.separator();
            ui.spinner();
            ui.label(t!("update-downloading", version = version.to_string()));
        }
        UpdateState::Ready { version } => {
            ui.separator();
            ui.label(RichText::new(t!("update-installed", version = version.to_string())).color(GREEN));
            if ui
                .button(t!("update-restart"))
                .on_hover_text(t!("update-restart-hover"))
                .clicked()
            {
                restart(ui.ctx(), updater);
            }
        }
        UpdateState::Failed { message } => {
            ui.separator();
            ui.label(RichText::new(t!("update-failed")).color(RED))
                .on_hover_text(message);
        }
        UpdateState::Idle | UpdateState::Checking | UpdateState::UpToDate { .. } | UpdateState::CheckFailed { .. } => {}
    }
}

/// The running version; clicking it checks for a new one.
pub(crate) fn version_label(ui: &mut Ui, updater: &Updater) {
    let text = RichText::new(format!("v{}", updater.current())).small().color(MUTED);
    if !updater.enabled() {
        ui.label(text).on_hover_text(t!("update-checks-off"));
        return;
    }
    let hover = match updater.state() {
        UpdateState::Checking => t!("update-checking"),
        UpdateState::UpToDate { checked } => t!("update-up-to-date", time = time(checked)),
        UpdateState::CheckFailed { message } => {
            format!(
                "{}\n{}",
                t!("update-check-failed", error = message),
                t!("update-click-to-retry")
            )
        }
        _ => t!("update-click-to-check"),
    };
    if ui
        .add(egui::Label::new(text).sense(egui::Sense::click()))
        .on_hover_text(hover)
        .clicked()
    {
        updater.check();
    }
}

fn notes(r: &Release) -> String {
    const MAX: usize = 800;
    let notes = r.notes.trim();
    if notes.is_empty() {
        return t!("update-no-notes");
    }
    match notes.char_indices().nth(MAX) {
        Some((i, _)) => format!("{}…", &notes[..i]),
        None => notes.to_owned(),
    }
}

/// Start the (now replaced) program with the same arguments and close this one.
fn restart(ctx: &egui::Context, updater: &Updater) {
    let exe = updater
        .exe()
        .map(ToOwned::to_owned)
        .map_or_else(std::env::current_exe, Ok);
    let started = exe.and_then(|exe| {
        std::process::Command::new(exe)
            .args(std::env::args_os().skip(1))
            .spawn()
    });
    match started {
        Ok(_) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        Err(e) => tracing::error!("could not restart: {e}"),
    }
}
