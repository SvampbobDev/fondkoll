//! The update notice in the top bar and the restart into a new version.

use eframe::egui::{self, RichText, Ui};
use fondkoll_data::update::Release;
use fondkoll_engine::{UpdateState, Updater};

use crate::locale::local;
use crate::theme::{AMBER, GREEN, MUTED, RED};

/// The notice shown while there is something to act on.
pub(crate) fn notice(ui: &mut Ui, updater: &Updater) {
    match updater.state() {
        UpdateState::Available { release, installable } => {
            ui.separator();
            ui.label(RichText::new(format!("Version {} available", release.version)).color(AMBER));
            if installable {
                if ui
                    .button("Update")
                    .on_hover_text(format!("Download, check and install it\n\n{}", notes(&release)))
                    .clicked()
                {
                    updater.install();
                }
            } else {
                ui.hyperlink_to("Download", &release.url)
                    .on_hover_text("This release cannot be installed from here; open its page");
            }
            ui.hyperlink_to("What's new", &release.url)
                .on_hover_text(notes(&release));
        }
        UpdateState::Downloading { version } => {
            ui.separator();
            ui.spinner();
            ui.label(format!("Downloading {version}"));
        }
        UpdateState::Ready { version } => {
            ui.separator();
            ui.label(RichText::new(format!("Version {version} installed")).color(GREEN));
            if ui
                .button("Restart")
                .on_hover_text("Start the new version now")
                .clicked()
            {
                restart(ui.ctx(), updater);
            }
        }
        UpdateState::Failed { message } => {
            ui.separator();
            ui.label(RichText::new("Update failed").color(RED))
                .on_hover_text(message);
        }
        UpdateState::Idle | UpdateState::Checking | UpdateState::UpToDate { .. } | UpdateState::CheckFailed { .. } => {}
    }
}

/// The running version; clicking it checks for a new one.
pub(crate) fn version_label(ui: &mut Ui, updater: &Updater) {
    let text = RichText::new(format!("v{}", updater.current())).small().color(MUTED);
    if !updater.enabled() {
        ui.label(text)
            .on_hover_text("Update checks are off ([update] check in fondkoll.toml)");
        return;
    }
    let hover = match updater.state() {
        UpdateState::Checking => "Checking for updates…".to_owned(),
        UpdateState::UpToDate { checked } => {
            format!(
                "Up to date (checked {}). Click to check again.",
                local(checked, "%H:%M")
            )
        }
        UpdateState::CheckFailed { message } => format!("Update check failed: {message}\nClick to try again."),
        _ => "Click to check for updates".to_owned(),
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
        return "No release notes".into();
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
