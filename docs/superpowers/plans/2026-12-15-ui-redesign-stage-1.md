# Window redesign, stage 1 (look and layout) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give the window its new dark look (the website's colours, Bahnschrift) and its new layout (funds listed on
the left, the chosen fund on the right, a slimmer top bar), keeping today's wording.

**Architecture:** A new `app/src/theme.rs` owns every colour, size and the font, and applies them to egui's
`Style` and `Visuals` once at start. A new `app/src/fund_list.rs` owns the left panel (rows, order, selection).
`app/src/ui.rs` keeps `FondkollApp`, the top bar and the fund panel. The engine and its `Snapshot` do not change.

**Tech Stack:** Rust, eframe/egui 0.38 (`egui::Panel::left`/`top`, `CentralPanel`, `FontData`, `RichText::variation`),
egui_plot.

**Spec:** `docs/superpowers/specs/2026-12-15-ui-redesign-design.md` (stage 1: "Look", "Layout").

## Global Constraints

* Colours, exactly: background `#15212e`; raised surface (selected row, panels, popups) `#1f3042`; lines and borders
  `#2a3b4d`; text `#eef2f5`; secondary text `#9db0c3`; up `#50c878`; down `#f07a72`; warning `#e6b43c`; accent
  (selection mark, active tab, links) `#8fb8ec`.
* Font: Bahnschrift read at start from `%WINDIR%\Fonts\bahnschrift.ttf`; nothing added to the program. If it can't be
  read, egui's default font is used and one line is logged. Hack stays a fallback in the proportional family (arrows).
* Sizes: body 15 px, secondary 13 px, fund names in the list 15 px, the list's moves 19 px semibold, the fund's
  headline move 42 px semibold, fund title 19 px. Semibold = Bahnschrift's `wght` axis at 600 (egui's `.strong()`
  only changes colour).
* Wording stays as today in stage 1 (plain language is stage 2). Nothing shown today is removed: overview columns
  not in the list move into the fund panel's header.
* `CLAUDE.md` rules: the UI reads `Snapshot` only; only the History tab reads the database; code and docs in English.
* Every task ends with `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo test --workspace` passing. Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
* Manual runs use the demo config only: `--config D:\Apps\fondkoll\target\demo\fondkoll.toml`. Never the user's own
  config, and never stop the user's own Fondkoll process.

## Review Focus

1. **Bahnschrift missing** (stripped Windows image, font removed): the app starts with egui's default font and logs
   one line; no panic. Pinned by `fonts_without_bahnschrift_keep_egui_defaults` (Task 1).
2. **An old `window.ron`** saved by today's app, with a sort column that no longer exists (`NavCurrency`): the app
   starts with the default order and keeps the remembered fund and tab where it can; no panic. Pinned by
   `old_window_state_with_a_removed_sort_still_loads` (Task 2).
3. **The selected fund is removed in Settings**, or nothing is remembered: the first fund in the list's current order is
   shown and highlighted. Pinned by `selection_falls_back_to_the_first_listed_fund` (Task 2).
4. **A long fund name** in the ~300 px list at the minimum window size (760 × 480): the name wraps or is cut with
   "…", and the move stays fully visible at the right. Checked by hand in Task 5.
5. **No funds configured**: the list is empty and the fund panel shows today's "No funds configured." and an
   Add fund button; nothing panics. Checked by hand in Task 5 with a scratch config that has no funds.

---

### Task 1: Theme module (colours, sizes, font)

**Files:**
- Create: `crates/app/src/theme.rs`
- Modify: `crates/app/src/main.rs` (add `mod theme;`)
- Modify: `crates/app/src/ui.rs` (remove `GREEN`, `RED`, `MUTED`, `AMBER` and `fonts()`; call `theme::apply`)
- Modify: `crates/app/src/history.rs`, `holdings.rs`, `sources.rs`, `update.rs`, `settings.rs` (import colours from
  `crate::theme` instead of `crate::ui`)

**Interfaces:**
- Produces (all `pub(crate)` in `theme.rs`):
  - Colours as `Color32` consts: `BACKGROUND`, `SURFACE`, `LINE`, `TEXT`, `SECONDARY`, `UP`, `DOWN`, `WARNING`,
    `ACCENT`, with the values in Global Constraints.
  - Compatibility names so existing call sites keep meaning: `GREEN = UP`, `RED = DOWN`, `AMBER = WARNING`,
    `MUTED = SECONDARY`.
  - Size consts (`f32`): `BODY = 15.0`, `SMALL = 13.0`, `LIST_NAME = 15.0`, `LIST_MOVE = 19.0`, `HEADLINE = 42.0`,
    `TITLE = 19.0`.
  - `fn semibold(text: RichText) -> RichText`: `text.variation("wght", 600.0)`.
  - `fn fonts(bahnschrift: Option<Vec<u8>>) -> egui::FontDefinitions`
  - `fn read_bahnschrift() -> Option<Vec<u8>>`: reads `%WINDIR%\Fonts\bahnschrift.ttf` (`WINDIR` env var, falling back
    to `C:\Windows`); `None` and one `tracing::warn!` if it can't be read.
  - `fn apply(ctx: &egui::Context)`: sets fonts (`fonts(read_bahnschrift())`), dark theme, and the dark style:
    text styles (`Body`/`Button` = `BODY`, `Small` = `SMALL`, `Heading` = `TITLE`, `Monospace` = `SMALL`), and
    `Visuals`: `panel_fill`/`window_fill` = `BACKGROUND`, `faint_bg_color`/`extreme_bg_color` = `SURFACE`,
    `override_text_color` = `TEXT`, `weak_text_color` = `SECONDARY`, `hyperlink_color` = `ACCENT`,
    `warn_fg_color` = `WARNING`, `window_stroke` 1 px `LINE`, `selection.bg_fill` = `SURFACE`,
    `selection.stroke` = `ACCENT`, widget strokes `LINE`. Use `ctx.style_mut_of(egui::Theme::Dark, …)`.

- [ ] **Step 1: Write the failing tests** (in `theme.rs`, `#[cfg(test)] mod tests`)

```rust
#[test]
fn fonts_put_bahnschrift_first_and_keep_hack_as_fallback() {
    let defs = fonts(Some(vec![0u8; 4]));
    let prop = &defs.families[&egui::FontFamily::Proportional];
    assert_eq!(prop.first().map(String::as_str), Some("Bahnschrift"));
    assert!(prop.iter().any(|f| f == "Hack"));
    assert!(defs.font_data.contains_key("Bahnschrift"));
}

#[test]
fn fonts_without_bahnschrift_keep_egui_defaults() {
    let defs = fonts(None);
    let prop = &defs.families[&egui::FontFamily::Proportional];
    assert!(!prop.iter().any(|f| f == "Bahnschrift"));
    assert_eq!(prop.first(), egui::FontDefinitions::default().families[&egui::FontFamily::Proportional].first());
    assert!(prop.iter().any(|f| f == "Hack"));
}

#[test]
fn colours_match_the_design() {
    assert_eq!(BACKGROUND, Color32::from_rgb(0x15, 0x21, 0x2e));
    assert_eq!(UP, Color32::from_rgb(0x50, 0xc8, 0x78));
    assert_eq!(DOWN, Color32::from_rgb(0xf0, 0x7a, 0x72));
    assert_eq!(ACCENT, Color32::from_rgb(0x8f, 0xb8, 0xec));
}
```

(Everything else about the font families stays as today's `ui::fonts()` sets it up.)

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p fondkoll theme`
Expected: compile error, `theme` module and functions not found.

- [ ] **Step 3: Implement `theme.rs`** with the interfaces above. `fonts()` starts from today's `ui::fonts()` (egui
  defaults with Hack pushed onto Proportional) and, given bytes, inserts `FontData::from_owned(bytes)` as
  `"Bahnschrift"` at index 0 of Proportional.

- [ ] **Step 4: Run them to see them pass**

Run: `cargo test -p fondkoll theme`
Expected: 3 passed.

- [ ] **Step 5: Wire it in.** `main.rs`: `mod theme;`. `ui::run`: replace `set_theme(Dark)` + `set_fonts(fonts())`
  with `crate::theme::apply(&cc.egui_ctx)`. Delete `ui::fonts()` and the four colour consts from `ui.rs`; change
  every `use crate::ui::{AMBER, GREEN, MUTED, RED, …}` to take the colours from `crate::theme` (helpers like `signed`,
  `pct`, `local` stay in `ui`).

- [ ] **Step 6: Full checks**

Run: `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace`
Expected: no warnings; all tests pass (app 8 + 3 new).

- [ ] **Step 7: Commit**

```bash
git add crates/app/src
git commit -m "Give the window the website's dark colours and Bahnschrift"
```

---

### Task 2: Fund list (left panel), its order and the selection

**Files:**
- Create: `crates/app/src/fund_list.rs`
- Modify: `crates/app/src/main.rs` (`mod fund_list;`), `crates/app/src/ui.rs` (remove `Sort`, `sorted_funds`,
  `order_keys`, `overview`, `overview_header` and their test; `UiState.sort` becomes `order`)

**Interfaces:**
- Consumes: `theme::{SURFACE, ACCENT, UP, DOWN, SECONDARY, LIST_NAME, LIST_MOVE, semibold}` (Task 1);
  `ui::signed(x, digits) -> RichText` and `ui::stored_note(at) -> String` (existing; make `stored_note`
  `pub(crate)`); today's `confidence_label` text ("High/Medium/Low confidence") as a `pub(crate) fn
  confidence_text(e: &EstimateView) -> RichText` in `ui.rs`.
- Produces:
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)] pub(crate) enum ListOrder
    { #[default] Yours, Move, Name }`: the config's order; today's move, highest first, funds without one last;
    name A–Z, case-insensitive.
  - `pub(crate) fn ordered(funds: &[FundView], order: ListOrder) -> Vec<&FundView>` (stable: ties keep config order).
  - `pub(crate) fn selected<'a>(listed: &[&'a FundView], remembered: Option<Isin>) -> Option<&'a FundView>`: the
    remembered fund if listed, else the first listed.
  - `pub(crate) fn show(ui: &mut Ui, listed: &[&FundView], selected: Option<Isin>, order: &mut ListOrder)
    -> Option<Isin>`: draws the panel's content; returns a clicked fund.
  - `UiState { selected: Option<Isin>, tab: DetailTab, order: ListOrder }`, still `#[serde(default)]`.

- [ ] **Step 1: Write the failing tests** (in `fund_list.rs`; build `FundView`s with the helper the existing
  `missing_values_sort_last_both_ways` test in `ui.rs` uses, moved here)

```rust
#[test]
fn move_order_puts_the_highest_first_and_missing_last() {
    // funds with base_return 0.01, none, 0.03 in config order a, b, c
    assert_eq!(names(ordered(&funds, ListOrder::Move)), ["c", "a", "b"]);
}

#[test]
fn name_order_ignores_case() {
    // "beta", "Alpha", "gamma"
    assert_eq!(names(ordered(&funds, ListOrder::Name)), ["Alpha", "beta", "gamma"]);
}

#[test]
fn selection_falls_back_to_the_first_listed_fund() {
    let listed = ordered(&funds, ListOrder::Move);
    assert_eq!(selected(&listed, Some(removed_isin)).map(|f| f.isin), Some(listed[0].isin));
    assert_eq!(selected(&listed, None).map(|f| f.isin), Some(listed[0].isin));
    assert_eq!(selected(&listed, Some(funds[1].isin)).map(|f| f.isin), Some(funds[1].isin));
    assert!(selected(&[], None).is_none());
}

#[test]
fn old_window_state_with_a_removed_sort_still_loads() {
    // As today's app writes it (eframe stores RON).
    let old = r#"(selected: Some("SE0000709123"), tab: History, sort: Some((NavCurrency, false)))"#;
    let state: UiState = ron::from_str(old).unwrap_or_default();
    assert_eq!(state.order, ListOrder::Yours);
}
```

(If `ron` is not already a dependency of the app crate, add it as a dev-dependency at the version eframe uses, from
`Cargo.lock`. If deserializing the old text fails as a whole, `unwrap_or_default()` gives defaults, which is
acceptable: the test pins "no panic, default order". If serde keeps `selected` and `tab`, assert those too.)

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p fondkoll fund_list`
Expected: compile errors, items not found.

- [ ] **Step 3: Implement `ordered` and `selected`**, then `show`:
  - Above the rows, a small `ComboBox` "Sort" with "Your order", "Today's move", "Name".
  - Each row is one clickable area (`ui.interact` over the row rect, `Sense::click()`), full width, 12/18 px
    padding: line 1 the name (`LIST_NAME`, wraps within the space left of the move) and the move right-aligned
    (`semibold(signed(base_return, 2))` at `LIST_MOVE`); line 2 `confidence_text` at `SMALL`. The selected row is
    painted `SURFACE` with a 3 px `ACCENT` bar on its left edge. Hovered rows get a faint `SURFACE` fill.
  - No live estimate: the stored estimate in `SECONDARY` with `stored_note` on hover, as the overview does today;
    neither: "–" in `SECONDARY` with the problem (or "waiting for data…") on hover.

- [ ] **Step 4: Use it in `FondkollApp::ui`**: `egui::Panel::left("funds").resizable(true).default_size(320.0)
  .size_range(260.0..=480.0)` with its own `ScrollArea::vertical()`; `listed = ordered(&snap.funds, self.order)`;
  a click sets `self.selected`. Remove the old overview grid from the central panel. Rename the stored field
  (`sort` → `order`) in `UiState`, `save` and `run`.

- [ ] **Step 5: Run the tests**

Run: `cargo test -p fondkoll`
Expected: all pass, including the 4 new ones.

- [ ] **Step 6: Full checks and commit**

Run: `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace`

```bash
git add crates/app
git commit -m "List the funds down the left of the window"
```

---

### Task 3: Fund panel (right side)

**Files:**
- Modify: `crates/app/src/ui.rs` (`FondkollApp::ui` central panel, `detail_header`)

**Interfaces:**
- Consumes: `fund_list::selected` (Task 2); `theme::{HEADLINE, TITLE, SECONDARY, ACCENT, semibold}` (Task 1).
- Produces: nothing new for later tasks.

- [ ] **Step 1: Central panel layout.** `egui::CentralPanel` holds one `ScrollArea::vertical().auto_shrink(false)` with
  `detail_header`, the tab row and the tab's content, for `fund_list::selected(&listed, self.selected)`. With no funds:
  today's "No funds configured." and an "Add a fund…" button (Task 4 points it at `Settings::open_add_fund`).

- [ ] **Step 2: Header.** Fund name at `TITLE`; ISIN and "hedged" as now. The headline move at `HEADLINE` with
  `semibold`, in `UP`/`DOWN` (stored estimate: `SECONDARY`, as now). The lines under it keep today's text and add what
  the overview showed and the list no longer does: the estimate's time ("Updated 16:13", or the stored estimate's
  time with `stored_note`) and the tracking error from the accuracy history ("typical error ±0.37% over recent
  days") next to today's expected error. Secondary lines use `SECONDARY` at `SMALL`.

- [ ] **Step 3: Tabs.** Keep `selectable_value` for Today, Holdings, History, Accuracy, styled through `Visuals`
  (Task 1): the active tab's text in `ACCENT`. A 1 px `LINE` separator under the row.

- [ ] **Step 4: Charts fill the panel.** Check `chart`, `accuracy` and `history.rs` plots size from
  `ui.available_width()` and not a fixed width; fix any that do not.

- [ ] **Step 5: Full checks and commit**

Run: `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace`

```bash
git add crates/app/src/ui.rs crates/app/src/history.rs
git commit -m "Show the chosen fund beside the list, with what the old table showed"
```

---

### Task 4: Top bar

**Files:**
- Modify: `crates/app/src/ui.rs` (`status_bar` → `top_bar`; the bottom "Problems" panel goes)
- Modify: `crates/app/src/sources.rs` (`button` → a dot)
- Modify: `crates/app/src/settings.rs` (add `open_add_fund`)

**Interfaces:**
- Consumes: `theme::*` (Task 1).
- Produces:
  - `Settings::open_add_fund(&mut self, engine: &EngineHandle)`: as `open`, with the Funds tab selected and the
    fund search field focused (request focus on its `TextEdit` id once).
  - `sources::button(ui, sources, open)` keeps its signature; draws a 10 px dot: `UP` when every source is healthy,
    `WARNING` when some fail, with today's hover text plus "(N failing)" when any fail.

- [ ] **Step 1: Write the failing test** (in `ui.rs`; a pure helper for the hover text)

```rust
#[test]
fn updated_hover_lists_activity_next_update_and_markets() {
    let text = updated_hover(Some("Fetching prices"), Some(next), &["XSTO".into(), "XNAS".into()]);
    assert!(text.contains("Fetching prices"));
    assert!(text.contains(&format!("Next update {}", local(next, "%H:%M:%S"))));
    assert!(text.contains("Open: XSTO, XNAS"));
    assert!(updated_hover(None, None, &[]).contains("All relevant markets closed"));
}
```

- [ ] **Step 2: Run it to see it fail**

Run: `cargo test -p fondkoll updated_hover`
Expected: compile error, `updated_hover` not found.

- [ ] **Step 3: Implement `fn updated_hover(activity: Option<&str>, next: Option<DateTime<Utc>>, open: &[String])
  -> String`** (one line each, in that order; today's texts) and the top bar, left to right: "Fondkoll" at `TITLE`
  semibold; "Updated 30 s ago" (today's `ago`) with a spinner before it while `activity` is set, `updated_hover` on
  hover; the update notice (`update::notice`). Right to left: Settings, Refresh, "Add fund" (`open_add_fund`), the
  version label (`update::version_label`), the sources dot, and, only when `snap.status.errors` is not empty, a
  `WARNING` "⚠ N" button that toggles a "Problems" `egui::Window` listing the errors newest first (today's panel
  content). Remove the bottom panel.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p fondkoll`
Expected: all pass.

- [ ] **Step 5: Full checks and commit**

Run: `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace`

```bash
git add crates/app/src
git commit -m "Slim the top bar: problems and sources become small marks"
```

---

### Task 5: Check it in the app, docs and website screenshot

**Files:**
- Modify: `docs/USER_GUIDE.md` (sections "Status bar (top)", "Problems (bottom)", "Overview (one row per fund)",
  "Fund detail → Header")
- Modify: `docs/ARCHITECTURE.md` (section "UI": `theme.rs`, `fund_list.rs`, the layout)
- Modify: `docs/ROADMAP.md` (Portfolio: after the redesign, its last stage; "A friendlier UI": stage 1 done, pointing
  to the design doc)
- Modify: `site/screenshot.png` (keep 1202 × 852, as `site/index.html` declares)

- [ ] **Step 1: Build and run the demo**

Run: `cargo build --release --bin fondkoll`, then start
`target\release\fondkoll.exe --config D:\Apps\fondkoll\target\demo\fondkoll.toml` and note its PID.
Expected: the window opens in the new look; the log in `target\demo\logs` has no `window icon` or font warning.

- [ ] **Step 2: Check by hand** (capture the demo window by its own handle with `PrintWindow`, as done for the icon
  check, so the user's screen is not driven):
  - default size: list left with three funds, the selected one marked; fund panel right; top bar as in the design;
  - minimum size 760 × 480: a long fund name wraps or ends in "…" and its move stays visible (Review Focus 4);
  - click another fund, switch tabs, change the Sort menu, close and reopen: selection, tab and order are remembered;
  - the Problems mark appears only while the demo reports errors, and opens the list; if the demo run reports none,
    say in the report that this was checked by reading the code only;
  - a scratch config with no funds (copy of the demo config with the `[[fund]]` entries removed, in the scratchpad):
    empty list, "No funds configured." and Add fund opens Settings on the search (Review Focus 5).
  Stop only the PIDs started here.

- [ ] **Step 3: Website screenshot.** Resize the demo window so its client area is 1202 × 852, capture it with
  `PrintWindow`, save over `site/screenshot.png`.

- [ ] **Step 4: Docs.** Update the sections listed above to describe the new places (list on the left and its Sort
  menu, the top bar's marks, the Problems window, the header's added lines); ARCHITECTURE's UI section names
  `theme.rs` (all colours, sizes, the font) and `fund_list.rs`; ROADMAP as listed.

- [ ] **Step 5: Full checks and commit**

Run: `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace`

```bash
git add docs site/screenshot.png
git commit -m "Document the new window layout and update the screenshot"
```
