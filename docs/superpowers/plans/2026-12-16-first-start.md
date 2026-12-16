# First Start Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** With no funds, the window shows a large "Which fund do you own?" search; clicking a result adds and saves
the fund in one step. Add fund in the top bar opens the same search in a small window.

**Architecture:** A new module `crates/app/src/quick_add.rs` owns the search box, its results and the
add-and-save. It reuses `Lookup` (Avanza search and fund guide on a background thread) and writes through
`ConfigDocument::upsert_fund` + `save`, then `EngineHandle::reload`. `ui.rs` shows it in the central panel when the
config has no funds and in a window from the top bar, and acts on the event it returns.

**Tech Stack:** Rust, egui/eframe 0.38, Fluent (`t!`), `fondkoll_data::ConfigDocument`.

**Spec:** `docs/superpowers/specs/2026-12-16-first-start-design.md` (stage 3 of
`docs/superpowers/specs/2026-12-15-ui-redesign-design.md`).

## Global Constraints

* Code, comments and docs in English; every window text in `crates/app/i18n/en.ftl` and `sv.ftl` (a test fails
  otherwise). Ids are literals in `t!`.
* Adding a fund never shows the fund editor or a technical field.
* Network work stays on `Lookup`'s background thread; Avanza failures become a message, never a panic.
* While typing, only the latest query is sent, and only once the previous request is done.
* Colours and sizes from `theme.rs` (`TITLE` 19 px for the question, `SECONDARY` for help lines, `RED` for errors).
* Settings → Funds is unchanged apart from a new way to open it on the manual form.
* Test only with configs under `D:\Apps\fondkoll\target\demo\`; never the user's `%APPDATA%\fondkoll\fondkoll.toml`
  or the repo-root `fondkoll.toml`.
* Each task ends with `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and the tests passing.

## Review Focus

1. A true first install has no config file at all: adding the first fund must create it (Task 1 test
   `add_fund_creates_missing_file`).
2. The fund is already listed, with its ISIN in other letter case: select it, write nothing (Task 1 test
   `add_fund_finds_listed_fund_any_case`).
3. The user's config has comments and other settings: they survive the add (Task 1 test
   `add_fund_keeps_comments_and_settings`).
4. Typing on while a search is still running, or clearing the box: no request until the previous one is done, none
   for an empty box, none twice for the same text (Task 1 tests `due_query_*`).
5. Right after adding, the engine's snapshot does not list the fund yet: the window shows a waiting line, not a blank
   page (Task 2, checked in the demo in Task 3).

---

### Task 1: The add-and-save and the typing rule

**Files:**
- Create: `crates/app/src/quick_add.rs`
- Modify: `crates/app/src/main.rs` (add `mod quick_add;`)

**Interfaces:**
- Produces:
  - `pub(crate) const SEARCH_DELAY: f64 = 0.5;` (seconds after the last keystroke)
  - `pub(crate) fn due_query(query: &str, searched: &str, typed_at: Option<f64>, now: f64, busy: bool) -> Option<String>`
    — the trimmed query to send now, or `None` (empty, unchanged from `searched`, typed less than `SEARCH_DELAY`
    ago, or `busy`). `typed_at == None` (Enter pressed) means send at once if the other rules allow.
  - `pub(crate) enum Added { New(Config), AlreadyListed }`
  - `pub(crate) fn add_fund(path: &Path, entry: &FundEntry) -> Result<Added, String>` — opens the document
    (a missing file is an empty document), returns `AlreadyListed` without writing when a fund with that ISIN
    (any case) exists, else `upsert_fund(entry, None)` + `save()` and returns `New(config)`.

- [ ] **Step 1: Write the failing tests** in `quick_add.rs` `mod tests`:

```rust
#[test]
fn due_query_waits_for_the_pause() {
    assert_eq!(due_query("robur", "", Some(10.0), 10.3, false), None);
    assert_eq!(due_query("robur", "", Some(10.0), 10.5, false).as_deref(), Some("robur"));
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
    // tempdir; path = dir/fondkoll.toml does not exist
    // add_fund(&path, &entry("SE0000709123", "Ny Teknik")) is Added::New(cfg) with cfg.funds.len() == 1
    // and the file now exists and contains "SE0000709123"
}
#[test]
fn add_fund_finds_listed_fund_any_case() {
    // file with [[fund]] isin = "se0000709123"; add_fund with "SE0000709123" is Added::AlreadyListed
    // and the file text is unchanged
}
#[test]
fn add_fund_keeps_comments_and_settings() {
    // file "# mine\nrefresh_seconds = 45\n"; after add_fund: text contains "# mine" and "refresh_seconds = 45",
    // and Added::New(cfg) has cfg.refresh_seconds == 45
}
```

`entry(isin, name)` is a test helper building `FundEntry { isin, name, nav_currency: "SEK", valuation_point:
"16:00 Europe/Stockholm", ..Default::default() }`.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p fondkoll quick_add`
Expected: compile errors (`due_query`, `add_fund`, `Added` not found).

- [ ] **Step 3: Implement `SEARCH_DELAY`, `due_query`, `Added` and `add_fund`** in `quick_add.rs`, with a module
  doc comment. The ISIN check reads `doc.config()?.funds`; errors become `String` with `to_string()`.

- [ ] **Step 4: Run them to see them pass**

Run: `cargo test -p fondkoll quick_add`
Expected: 6 passed. Clippy may flag the items as unused until Task 2: add
`#[expect(dead_code, reason = "used by the window in the next task")]` on `mod quick_add;` and remove it in Task 2.

- [ ] **Step 5: Commit**

```bash
git add crates/app/src/quick_add.rs crates/app/src/main.rs
git commit -m "Add a fund by ISIN in one step, and wait for a pause before searching"
```

### Task 2: The search box in the empty window and the Add fund window

**Files:**
- Modify: `crates/app/src/quick_add.rs`, `crates/app/src/ui.rs`, `crates/app/src/settings.rs`,
  `crates/app/src/main.rs`, `crates/app/i18n/en.ftl`, `crates/app/i18n/sv.ftl`

**Interfaces:**
- Consumes: `due_query`, `SEARCH_DELAY`, `add_fund`, `Added` (Task 1); `Lookup::{search, pick}` and
  `LookupState { busy, hits, picked, error, .. }` (`lookup.rs`).
- Produces:
  - `pub(crate) enum QuickAddEvent { Added(Isin), AlreadyListed(Isin), ManualEntry }`
  - `#[derive(Default)] pub(crate) struct QuickAdd { pub(crate) window_open: bool, .. }` with private fields
    `query: String`, `searched: String`, `typed_at: Option<f64>`, `lookup: Lookup`, `adding: Option<String>`
    (the clicked hit's id), `message: Option<String>`.
  - `pub(crate) fn show(&mut self, ui: &mut Ui, engine: &EngineHandle) -> Option<QuickAddEvent>` — draws the
    question, box, results and help lines, centred, and handles typing, Enter, clicks and a finished pick.
  - `pub(crate) fn window(&mut self, ctx: &egui::Context, engine: &EngineHandle) -> Option<QuickAddEvent>` —
    `show` inside an `egui::Window` titled `quick-add-window`, `default_width(460.0)`, closable, not collapsible,
    id `egui::Id::unique("quick_add_window")`; closes itself on `Added`/`AlreadyListed`/`ManualEntry`.
  - `Settings::open_manual_entry(&mut self, engine: &EngineHandle)` — `open`, then tab Funds and an empty
    `FundEditor` (set after `open`, which clears the editor).
  - `Settings::reload_if_open(&mut self, engine: &EngineHandle)` — re-reads the config when the window is open.

Behaviour of `show` (the spec, in order):
* Question `quick-add-question` at `TITLE` size; single-line box, hint `quick-add-hint`, width 420, focused when
  first shown. On change: `typed_at = Some(now)`, and when the box is empty, clear hits and message. Enter:
  `typed_at = None`. Each frame `due_query(...)`; when `Some(q)`: clear hits, `searched = q`, `lookup.search`.
  After a keystroke, `ctx.request_repaint_after(SEARCH_DELAY)`.
* Results: one button per hit with the fund's name, disabled while busy; the clicked one (`adding`) shows a
  spinner beside it. Click: `adding = Some(hit.id)`, `lookup.pick`.
* When `state.picked` is `Some(entry)`: take it, path = `engine.config().path` or `ConfigDocument::default_path()`,
  `add_fund`. `New(cfg)` → `engine.reload(cfg, Some(format!("Config: {}", path.display())))`, reset the box, event
  `Added(isin)`. `AlreadyListed` → message `quick-add-already` (`name`), event `AlreadyListed(isin)`. `Err(e)` →
  message `quick-add-save-failed` (`error`). The ISIN is parsed with `entry.isin.parse::<Isin>()`; a parse error is
  a `quick-add-save-failed` message.
* Lookup errors and the message: one `RED` line under the box.
* Under the results, in `SECONDARY`: `quick-add-help`, then a link `quick-add-manual` → event `ManualEntry`.

`ui.rs`:
* `FondkollApp` gets `quick_add: QuickAdd`.
* `let no_funds = self.engine.config().funds.is_empty();` — the config, not the snapshot, so a starting engine never
  flashes the search. When `no_funds`, the left `funds` panel is not shown and the central panel shows
  `self.quick_add.show(...)` with some top space; it replaces the `empty-no-funds` / `empty-add-fund` block.
* When the config has funds but the snapshot lists none yet: a `SECONDARY` line `quick-add-waiting`.
* Top bar Add fund sets `self.quick_add.window_open = true` (no longer opens Settings); call
  `self.quick_add.window(ctx, &self.engine)` where the other windows are drawn.
* Events from either place: `Added(isin)` → `selected = Some(isin)`, `tab = Today`,
  `settings.reload_if_open(engine)`; `AlreadyListed(isin)` → `selected = Some(isin)`, `tab = Today`;
  `ManualEntry` → `settings.open_manual_entry(engine)`.
* `Settings::open_add_fund` loses its last caller: remove it and its `focus_search` field if nothing else uses them.

Texts (remove `empty-no-funds` and `empty-add-fund` from both files):

| id | en | sv |
|---|---|---|
| `quick-add-question` | Which fund do you own? | Vilken fond äger du? |
| `quick-add-hint` | e.g. Robur Technology | t.ex. Robur Technology |
| `quick-add-help` | We work out where its holdings and price come from. You can change that later in Settings. | Vi tar reda på var dess innehav och kurs hämtas. Du kan ändra det senare i Inställningar. |
| `quick-add-manual` | Not on Avanza? Add it by ISIN in Settings. | Finns den inte hos Avanza? Lägg till den med ISIN i Inställningar. |
| `quick-add-already` | { $name } is already in your list. | { $name } finns redan i din lista. |
| `quick-add-save-failed` | Could not save the fund: { $error } | Kunde inte spara fonden: { $error } |
| `quick-add-waiting` | Getting your fund ready… | Gör i ordning din fond… |
| `quick-add-window` | Add a fund | Lägg till en fond |

- [ ] **Step 1: Add the new texts to both `.ftl` files and remove the two `empty-*` ids, then run the text tests**

Run: `cargo test -p fondkoll i18n`
Expected: FAIL in the test that checks every id used in the code exists (`ui.rs` still uses `empty-no-funds` and
`empty-add-fund`). It goes green once Step 2 replaces that block.

- [ ] **Step 2: Implement `QuickAddEvent`, `QuickAdd::{show, window}`, the two `Settings` methods and the `ui.rs`
  wiring** as described above; remove the `#[expect(dead_code)]` from Task 1.

- [ ] **Step 3: Run the checks**

Run: `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace`
Expected: clippy clean, all tests pass (including the i18n id and variable checks).

- [ ] **Step 4: Commit**

```bash
git add crates/app
git commit -m "Ask which fund you own on first start, and add it in one click"
```

### Task 3: Check it in the demo, and the docs

**Files:**
- Create (not committed): `target\demo\first-start\fondkoll.toml` with its own `data_dir` under
  `target\demo\first-start\data`, `language = "en"`, no funds.
- Modify: `docs/USER_GUIDE.md`, `docs/ARCHITECTURE.md`, `docs/ROADMAP.md`

- [ ] **Step 1: Run the window with the empty config** (`target\release\fondkoll.exe --config
  D:\Apps\fondkoll\target\demo\first-start\fondkoll.toml`, started and stopped by PID) and check, with screenshots:
  * the question and box are centred and the fund list is hidden;
  * typing "robur tech" searches after the pause and lists results; clearing the box clears them;
  * clicking a result shows the spinner, then the list appears with the fund selected and the waiting line or its
    first estimate; the file now holds the fund;
  * Add fund in the top bar opens the window; picking the same fund selects it and says it is already listed;
  * the manual link opens Settings → Funds on the empty form;
  * the same in Swedish (`language = "sv"`).
  Expected: all of the above as described; anything else is fixed in Task 2's files and re-checked.

- [ ] **Step 2: Update the docs**
  * `USER_GUIDE.md`: getting started describes *Which fund do you own?* and Add fund's window; Settings → Funds
    stays for details and manual entry.
  * `ARCHITECTURE.md`: a bullet for `quick_add.rs` (empty window and Add fund window, `add_fund`, the typing rule).
  * `ROADMAP.md`: First start marked done.
  The website screenshot shows the Today tab with funds, which this stage does not change: it stays.

- [ ] **Step 3: Run the checks and commit**

Run: `cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace`
Expected: clean and all pass.

```bash
git add docs/USER_GUIDE.md docs/ARCHITECTURE.md docs/ROADMAP.md
git commit -m "Document the first start"
```
