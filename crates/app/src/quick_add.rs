//! The quick fund search: "Which fund do you own?". Shown in the middle of
//! the window while no funds are configured, and in a small window from Add
//! fund in the top bar. Picking a result adds the fund with the settings the
//! lookup suggests and saves the config in one step; Settings keeps the
//! detailed form.

use std::path::Path;

use fondkoll_data::{Config, ConfigDocument, FundEntry};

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
