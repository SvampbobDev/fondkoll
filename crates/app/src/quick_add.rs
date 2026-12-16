//! The quick fund search: "Which fund do you own?". Shown in the middle of
//! the window while no funds are configured, and in a small window from Add
//! fund in the top bar. Picking a result adds the fund with the settings the
//! lookup suggests and saves the config in one step; Settings keeps the
//! detailed form.

use std::path::Path;

use eframe::egui::{self, RichText, Ui};
use fondkoll_core::Isin;
use fondkoll_data::{Config, ConfigDocument, FundEntry};
use fondkoll_engine::EngineHandle;

use crate::lookup::Lookup;
use crate::theme::{RED, SECONDARY, SMALL, TITLE};

/// Seconds after the last keystroke before the search runs.
pub(crate) const SEARCH_DELAY: f64 = 0.5;

/// The query to send now, if any: not empty, not the one already searched,
/// typed at least [`SEARCH_DELAY`] ago (`typed_at` is `None` after Enter),
/// and no request still running. Checked every frame, so the latest text is
/// sent once the previous request is done.
pub(crate) fn due_query(query: &str, searched: &str, typed_at: Option<f64>, now: f64, busy: bool) -> Option<String> {
    let query = query.trim();
    let paused = typed_at.is_none_or(|t| now - t >= SEARCH_DELAY);
    (!busy && paused && !query.is_empty() && query != searched).then(|| query.to_owned())
}

/// What became of adding a fund.
#[derive(Debug)]
pub(crate) enum Added {
    /// Saved; the engine should restart with this config.
    New(Box<Config>),
    /// A fund with this ISIN was already configured; nothing was written.
    AlreadyListed,
}

/// Add `entry` to the config at `path` (a missing file starts empty) and
/// save it, keeping the file's comments, unless a fund with the same ISIN
/// is already there.
pub(crate) fn add_fund(path: &Path, entry: &FundEntry) -> Result<Added, String> {
    let mut doc = ConfigDocument::open(path).map_err(|e| e.to_string())?;
    let listed = doc.config().map_err(|e| e.to_string())?;
    if listed
        .funds
        .iter()
        .any(|f| f.isin.as_str().eq_ignore_ascii_case(entry.isin.trim()))
    {
        return Ok(Added::AlreadyListed);
    }
    doc.upsert_fund(entry, None).map_err(|e| e.to_string())?;
    doc.save().map(|c| Added::New(Box::new(c))).map_err(|e| e.to_string())
}

/// What the window should do after the quick search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum QuickAddEvent {
    /// The fund was added and saved; select it.
    Added(Isin),
    /// The fund was already configured; select it.
    AlreadyListed(Isin),
    /// Open Settings on the manual fund form.
    ManualEntry,
}

/// The search box with its results and messages.
#[derive(Debug, Default)]
pub(crate) struct QuickAdd {
    /// The Add fund window is open.
    pub(crate) window_open: bool,
    query: String,
    /// The last query sent to Avanza.
    searched: String,
    /// When the query last changed; `None` after Enter.
    typed_at: Option<f64>,
    lookup: Lookup,
    /// The id of the result being added.
    adding: Option<String>,
    /// Why saving failed.
    message: Option<String>,
    /// A plain note, e.g. that the fund is already listed.
    note: Option<String>,
    /// Focus the box the next time it is drawn.
    focused: bool,
}

impl QuickAdd {
    /// The Add fund window, while open. Closes itself once a fund is added or
    /// the manual form is asked for; a fund already listed is selected
    /// behind it and the window stays open to say so.
    pub(crate) fn window(&mut self, ctx: &egui::Context, engine: &EngineHandle) -> Option<QuickAddEvent> {
        if !self.window_open {
            self.focused = false;
            return None;
        }
        let mut open = true;
        let mut event = None;
        egui::Window::new(t!("quick-add-window"))
            .id(egui::Id::unique("quick_add_window"))
            .open(&mut open)
            .default_width(460.0)
            .anchor(egui::Align2::CENTER_TOP, [0.0, 64.0])
            .collapsible(false)
            .show(ctx, |ui| event = self.show(ui, engine));
        if !open || matches!(event, Some(QuickAddEvent::Added(_) | QuickAddEvent::ManualEntry)) {
            self.close();
        }
        event
    }

    /// Close the window and start afresh next time. A pick still running
    /// finishes into the old lookup and is dropped, so a fund is never
    /// added later by a window the user already closed.
    pub(crate) fn close(&mut self) {
        *self = QuickAdd::default();
    }

    /// Put the cursor in the box the next time it is drawn.
    pub(crate) fn focus(&mut self) {
        self.focused = false;
    }

    /// The question, the box, the results and the help lines, centred.
    pub(crate) fn show(&mut self, ui: &mut Ui, engine: &EngineHandle) -> Option<QuickAddEvent> {
        let mut event = self.finish_pick(engine);
        let state = self.lookup.state.lock().expect("lookup lock");
        let busy = state.busy;
        let hits = state.hits.clone();
        let error = state.error.clone();
        drop(state);
        if !busy {
            self.adding = None;
        }

        ui.vertical_centered(|ui| {
            ui.label(crate::theme::semibold(
                RichText::new(t!("quick-add-question")).size(TITLE),
            ));
            ui.add_space(8.0);
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text(t!("quick-add-hint"))
                    .desired_width(420.0),
            );
            if !std::mem::replace(&mut self.focused, true) {
                field.request_focus();
            }
            let now = ui.input(|i| i.time);
            if field.changed() {
                self.typed_at = Some(now);
                self.message = None;
                self.note = None;
                if self.query.trim().is_empty() {
                    self.searched.clear();
                    let mut s = self.lookup.state.lock().expect("lookup lock");
                    s.hits.clear();
                    s.error = None;
                }
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(SEARCH_DELAY));
            }
            if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.typed_at = None;
                field.request_focus();
            }
            if let Some(q) = due_query(&self.query, &self.searched, self.typed_at, now, busy) {
                self.lookup.state.lock().expect("lookup lock").hits.clear();
                self.lookup.search(ui.ctx(), q.clone());
                self.searched = q;
            }

            if let Some(e) = error.or_else(|| self.message.clone()) {
                ui.label(RichText::new(e).color(RED));
            }
            if let Some(n) = &self.note {
                ui.label(RichText::new(n).color(SECONDARY));
            }
            ui.add_space(4.0);
            for hit in hits {
                if ui
                    .add_enabled(!busy, egui::Button::new(&hit.name).frame(false))
                    .clicked()
                {
                    self.adding = Some(hit.id.clone());
                    self.lookup.pick(ui.ctx(), hit.clone());
                }
                // Under the row, so the column stays centred.
                if self.adding.as_deref() == Some(hit.id.as_str()) {
                    ui.spinner();
                }
            }
            if busy && self.adding.is_none() {
                ui.spinner();
            }
            ui.add_space(12.0);
            ui.label(RichText::new(t!("quick-add-help")).size(SMALL).color(SECONDARY));
            if ui.link(RichText::new(t!("quick-add-manual")).size(SMALL)).clicked() {
                event = Some(QuickAddEvent::ManualEntry);
            }
        });
        event
    }

    /// Save the fund the lookup finished reading, if any.
    fn finish_pick(&mut self, engine: &EngineHandle) -> Option<QuickAddEvent> {
        let entry = self.lookup.state.lock().expect("lookup lock").picked.take()?;
        let isin = match entry.isin.trim().parse::<Isin>() {
            Ok(i) => i,
            Err(e) => {
                self.message = Some(t!("quick-add-save-failed", error = e.to_string()));
                return None;
            }
        };
        let path = engine
            .config()
            .path
            .clone()
            .unwrap_or_else(ConfigDocument::default_path);
        match add_fund(&path, &entry) {
            Ok(Added::New(cfg)) => {
                tracing::info!(isin = %isin, path = %path.display(), "fund added");
                engine.reload(*cfg, Some(format!("Config: {}", path.display())));
                *self = QuickAdd {
                    window_open: self.window_open,
                    ..QuickAdd::default()
                };
                Some(QuickAddEvent::Added(isin))
            }
            Ok(Added::AlreadyListed) => {
                self.note = Some(t!("quick-add-already", name = entry.name.as_str()));
                Some(QuickAddEvent::AlreadyListed(isin))
            }
            Err(e) => {
                self.message = Some(t!("quick-add-save-failed", error = e.as_str()));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(isin: &str, name: &str) -> FundEntry {
        FundEntry {
            isin: isin.into(),
            name: name.into(),
            nav_currency: "SEK".into(),
            valuation_point: "16:00 Europe/Stockholm".into(),
            ..FundEntry::default()
        }
    }

    #[test]
    fn closing_forgets_a_pick_still_running() {
        let mut q = QuickAdd {
            window_open: true,
            query: "robur".into(),
            ..QuickAdd::default()
        };
        let running = q.lookup.state.clone();
        q.close();
        // The pick finishes after the window was closed.
        running.lock().unwrap().picked = Some(entry("SE0000709123", "Ny Teknik"));
        assert!(!q.window_open);
        assert!(q.query.is_empty());
        assert!(q.lookup.state.lock().unwrap().picked.is_none());
    }

    #[test]
    fn due_query_waits_for_the_pause() {
        assert_eq!(due_query("robur", "", Some(10.0), 10.3, false), None);
        assert_eq!(
            due_query("robur", "", Some(10.0), 10.5, false).as_deref(),
            Some("robur")
        );
    }

    #[test]
    fn due_query_enter_sends_at_once() {
        assert_eq!(due_query(" robur ", "", None, 0.0, false).as_deref(), Some("robur"));
    }

    #[test]
    fn due_query_skips_empty_same_and_busy() {
        assert_eq!(due_query("  ", "", Some(0.0), 9.0, false), None);
        assert_eq!(due_query("robur", "robur", Some(0.0), 9.0, false), None);
        assert_eq!(due_query("robur t", "robur", Some(0.0), 9.0, true), None);
    }

    #[test]
    fn add_fund_creates_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fondkoll.toml");
        match add_fund(&path, &entry("SE0000709123", "Ny Teknik")).unwrap() {
            Added::New(cfg) => assert_eq!(cfg.funds.len(), 1),
            Added::AlreadyListed => panic!("expected a new fund"),
        }
        assert!(std::fs::read_to_string(&path).unwrap().contains("SE0000709123"));
    }

    #[test]
    fn add_fund_finds_listed_fund_any_case() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fondkoll.toml");
        let text = "[[fund]]\nisin = \"se0000709123\"\nname = \"Ny Teknik\"\n";
        std::fs::write(&path, text).unwrap();
        assert!(matches!(
            add_fund(&path, &entry("SE0000709123", "Ny Teknik A")).unwrap(),
            Added::AlreadyListed
        ));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }

    #[test]
    fn add_fund_keeps_comments_and_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fondkoll.toml");
        std::fs::write(&path, "# mine\nrefresh_seconds = 45\n").unwrap();
        match add_fund(&path, &entry("SE0000709123", "Ny Teknik")).unwrap() {
            Added::New(cfg) => assert_eq!(cfg.refresh_seconds, 45),
            Added::AlreadyListed => panic!("expected a new fund"),
        }
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("# mine") && text.contains("refresh_seconds = 45"),
            "{text}"
        );
    }
}
