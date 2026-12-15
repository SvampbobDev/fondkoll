# Window redesign, stage 2 (plain language and Swedish) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Say what the window shows in plain words (how much, how sure, when the official price is out), keep every
technical figure behind a "How is this worked out?" disclosure, and offer the whole window in English or Swedish.

**Architecture:** Every text the window shows moves into two Fluent files, `crates/app/i18n/en.ftl` and `sv.ftl`,
embedded in the program. A new `app/src/i18n.rs` holds both bundles, the current language (an atomic, so the engine
thread can format alerts) and the `t!` macro. A new `app/src/locale.rs` formats numbers and dates per language. The
language is a top-level config setting (`language = "en" | "sv"`) the UI reads from `engine.config()` every frame, so
Save and apply switches it at once. The fund header moves to a new `app/src/header.rs` and the How accurate tab to
`app/src/accuracy.rs`, which shrinks `ui.rs`. Alerts become data in the engine and are worded by the app.

**Tech Stack:** Rust, eframe/egui 0.38 (`CollapsingHeader`), egui_plot, `fluent-bundle` 0.16 (its `concurrent`
bundle), `unic-langid` 0.9, chrono.

**Spec:** `docs/superpowers/specs/2026-12-15-ui-redesign-design.md` (stage 2: "Plain language", "Languages").

## Global Constraints

* The rule from the spec: the first thing on screen answers "how much, how sure, when is the official price out";
  everything else sits behind a **"How is this worked out?"** disclosure (an `egui::CollapsingHeader`, closed by
  default) in the place it belongs. Nothing shown today is removed: every figure is either on screen or in a
  disclosure.
* Wording the spec fixes (English):
  * Move: "Up since Monday's official price." / "Down since Monday's official price." (the spec's "so far today" is
    dropped: a move can span a weekend or a holiday, so "today" would be wrong).
  * Confidence: High → "Quite sure", Medium → "Fairly sure", Low → "Unsure"; the score goes behind the disclosure.
  * Typical error: "On most days the official price ends up within 0.4% of this."
  * Valuation: "Today's official price is set at 16:00 and usually comes out in the evening." Never a publication time.
  * Fund's currency differs from yours: "In USD: -0.31%; the exchange rate adds +0.03%." Otherwise nothing.
  * "Last official price: 1,280.04 SEK on Mon 15 Dec (+0.85%)."
  * Hedged → the plain tag "Currency-hedged"; the ISIN goes behind the disclosure.
  * "NAV" → "official price" everywhere on screen. Inside a disclosure "(NAV)" may follow it once for experts.
  * Tabs: **Today**, **What it owns**, **History**, **How accurate**. Today's contributors table is titled
    **"What moved it most"**.
  * How accurate opens with: "Over the last 64 days the estimate was within 0.34% of the official price on a typical
    day, and got the direction right 95% of the time."
* Settings, Sources and the History tab's controls get plain titles and one-line explanations but keep their
  structure.
* Languages: `language = "en"` or `"sv"` at the top level of `fondkoll.toml`, next to `base_currency`; missing means
  English; any other value is a config error that names the two allowed values. Settings → General gets a Language
  choice (shown as "English" and "Svenska", each in its own language); Save and apply switches the window at once,
  without a restart. `config/fondkoll.example.toml` documents it.
* Numbers per language: English `+0.69%`, `1,280.04`; Swedish `+0,69 %`, `1 280,04` with a no-break space (U+00A0)
  before `%` and between thousands. The sign stays an ASCII `+`/`-` as today (my call: unchanged, no font risk).
  Times are 24-hour in both. Swedish day and month names (`mån 15 dec 16:00`).
* Not translated: fund names, ISINs, symbols, source ids, currency codes, exchange codes. Console output (`--once`,
  `--export`) and logs stay English.
* Engine sentences that reach the UI finished (status problems, activity, `FundView::problem`, a residual's
  `method`, holdings source labels) stay English in stage 2, as the spec allows; Task 9 lists them as left over.
  Enum labels from `core`/`engine` (`SignalStatus`, `Region`, `SourceRole`, `Period`, `SourceKind`) are cheap: the app
  maps each variant to its own message and stops calling `.label()`.
* Desktop alert notifications are translated (spec).
* Message ids are kebab-case, grouped by area with a prefix (`top-`, `list-`, `header-`, `today-`, `owns-`,
  `history-`, `accuracy-`, `settings-`, `sources-`, `update-`, `alert-`, `locale-`). In code an id is only ever written
  as a literal inside `t!("…")`, never built at run time, so a test can find every id the code uses.
* Fluent's Unicode isolation marks are off (`set_use_isolating(false)`): egui would draw them as boxes.
* Swedish wording uses this glossary throughout: official price → *fondkurs*; estimate → *uppskattning*; holdings →
  *innehav*; Today → *Idag*; What it owns → *Innehav*; History → *Historik*; How accurate → *Träffsäkerhet*;
  Quite sure / Fairly sure / Unsure → *Säker* / *Ganska säker* / *Osäker*; How is this worked out? → *Hur räknas det
  ut?*; exchange rate → *växelkurs*; valuation point → *värderingstidpunkt*; Settings → *Inställningar*; Add fund →
  *Lägg till fond*; Refresh → *Uppdatera*; Problems → *Problem*; data sources → *datakällor*.
* `CLAUDE.md` rules: the UI reads `Snapshot` only (new data through `engine/src/view.rs`); `core` stays free of I/O;
  config changes keep `fondkoll.example.toml` in step; code and docs in English.
* No test changes the global language: language-specific tests call the `_in(lang, …)` variants, so parallel tests
  never see each other's language.
* Every task ends with `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo test --workspace` passing. Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
* Manual runs use the demo config only: `--config D:\Apps\fondkoll\target\demo\fondkoll.toml`. Never the user's own
  config, and never stop the user's own Fondkoll process.

## Review Focus

1. **Isolation marks.** Fluent wraps every variable in U+2068/U+2069 by default; egui shows them as boxes around every
   number. Pinned by `messages_have_no_isolation_marks` (Task 1).
2. **A missing or mistyped translation.** A message in one file and not the other, a variable named differently, or
   an id in code that no file has, would show a raw id or an English line in a Swedish window. Pinned by
   `both_files_have_the_same_messages_and_variables` and `every_id_used_in_the_code_is_in_the_files` (Task 1).
3. **A bad `language` value** (`"de"`, `"SV"`, `"svenska"`): a config error naming `"en"` and `"sv"`, handled like a
   bad `base_currency` today. Pinned by `unknown_language_is_an_error` (Task 1).
4. **The next official price is not today's** (after today's valuation point, on a Friday evening, before a holiday),
   or the last one is more than a week old: the sentences must not say "Today's" or "Monday's" wrongly. Pinned by
   `valuation_sentence_names_the_day_unless_it_is_today` and `since_day_covers_today_yesterday_weekdays_and_dates`
   (Task 3).
5. **Missing figures** (no typical error yet, no published prices yet, no direction hit rate): the plain sentence drops
   that clause or is left out, never shows "–" or "0.0%". Pinned by `error_sentence_rounds_up_to_a_tenth` (None case)
   and `accuracy_sentence_without_direction` (Task 5).

---

### Task 1: Language setting and translation machinery

**Files:**
- Modify: `Cargo.toml` (workspace deps `fluent-bundle = "0.16.0"`, `unic-langid = "0.9.6"`), `crates/app/Cargo.toml`
- Modify: `crates/data/src/config.rs` (`Language`, `Config::language`), `crates/data/src/config_doc.rs`
  (`set_language`), `crates/data/src/lib.rs` (re-export `Language`), `config/fondkoll.example.toml`
- Create: `crates/app/src/i18n.rs`, `crates/app/src/locale.rs`, `crates/app/i18n/en.ftl`, `crates/app/i18n/sv.ftl`
- Modify: `crates/app/src/main.rs` (`mod i18n; mod locale;`), `crates/app/src/ui.rs` (set the language each frame; move
  `pct`, `local`, `local_ts`, `ago` into `locale.rs`, keeping `signed` in `ui.rs` on top of `locale::pct`),
  `crates/app/src/settings.rs` (General tab: Language), and the imports in `fund_list.rs`, `history.rs`, `holdings.rs`, `sources.rs`, `update.rs`

**Interfaces:**
- Produces in `fondkoll_data`: `#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
  #[serde(rename_all = "lowercase")] pub enum Language { #[default] En, Sv }`; `Config::language: Language`
  (`#[serde(default)]`); `ConfigDocument::set_language(&mut self, l: Language)` writing `"en"`/`"sv"`.
- Produces in `app/src/i18n.rs` (all `pub(crate)`):
  - `fn set_language(l: Language)`, `fn language() -> Language` (an `AtomicU8`).
  - `enum Arg { Text(String), Count(i64) }` with `From<&str>`, `From<String>`, `From<usize>`, `From<u32>`,
    `From<i64>`. Counts that choose a plural form are `Count`; numbers already formatted by `locale` are `Text`.
  - `fn tr_in(lang: Language, id: &str, args: &[(&str, Arg)]) -> String`: the message in `lang`; if missing, the
    English one; if that is missing too, the id itself (and a `tracing::warn!` once per id).
  - `fn tr(id: &str, args: &[(&str, Arg)]) -> String` = `tr_in(language(), …)`.
  - `macro_rules! t`: `t!("id")` and `t!("id", name = expr, …)` → `tr("id", &[("name", Arg::from(expr)), …])`;
    `t_in!(lang, "id", …)` the same for `tr_in`. Exported with `#[macro_use]` on `mod i18n` in `main.rs`.
  - `const LANGUAGES: [(Language, &str); 2] = [(En, "English"), (Sv, "Svenska")]`.
  - Bundles: two `fluent_bundle::concurrent::FluentBundle<FluentResource>` in a `LazyLock`, built from
    `include_str!("../i18n/en.ftl")` / `sv.ftl`, isolation off. A resource with a syntax error is a panic at first use
    (it is embedded, so the tests catch it).
- Produces in `app/src/locale.rs` (each with an `_in(lang, …)` variant; the plain one uses `i18n::language()`):
  - `fn pct(x: f64, digits: usize) -> String` (x is a fraction: `0.0069` → `+0.69%` / `+0,69 %`).
  - `fn num(x: f64, digits: usize) -> String` (grouped: `1,280.04` / `1 280,04`).
  - `fn time(t: DateTime<Utc>) -> String` (`16:00`), `fn time_secs(t)` (`16:00:05`),
    `fn day_time(t)` (`Mon 16:00` / `mån 16:00`), `fn date_time(t)` (`Mon 15 Dec 16:00` / `mån 15 dec 16:00`),
    `fn day_month(d: NaiveDate)` (`15 Dec` / `15 dec`), `fn weekday_date(d: NaiveDate)` (`Mon 15 Dec` / `mån 15 dec`),
    `fn long_date(d: NaiveDate)` (`Mon 15 Dec 2026`), `fn day_time_ts(secs: f64)` (replaces `local_ts` for chart axes).
    Day and month names come from `locale-day-mon` … `locale-day-sun` and `locale-month-1` … `locale-month-12`,
    each written as a literal `t!` in a `match`.
  - `fn ago(t: DateTime<Utc>) -> String`: "30 seconds ago", "1 minute ago", "12 minutes ago", "at 14:05" (Swedish
    "för 30 sekunder sedan", "för 1 minut sedan", "kl. 14:05").

- [ ] **Step 1: Write the failing data tests** in `crates/data/src/config.rs`:
  `language_defaults_to_english_and_reads_sv` (no key → `Language::En`; `language = "sv"` → `Sv`) and
  `unknown_language_is_an_error` (`language = "de"` fails and the message contains `en` and `sv`); in
  `config_doc.rs`: `set_language_round_trips` (set `Sv`, save, read back `Sv`, the file has `language = "sv"`).
- [ ] **Step 2: Run** `cargo test -p fondkoll-data language` — Expected: FAIL (no `Language`).
- [ ] **Step 3: Implement** `Language`, the field and `set_language`; document the key in the example config under
  `base_currency` (`# Language of the window: "en" (English, the default) or "sv" (Swedish).`).
- [ ] **Step 4: Run** `cargo test -p fondkoll-data` — Expected: PASS.
- [ ] **Step 5: Write the failing app tests** in `i18n.rs`:
  - `both_files_have_the_same_messages_and_variables`: parse both files with `fluent_syntax::parser` (a dependency
    of `fluent-bundle`; add it as a dev-dependency at the version `fluent-bundle` already pulls in, per `Cargo.lock`) and compare the sets of message ids and,
    per message, the sets of variable names (walk the pattern, select expressions included).
  - `every_id_used_in_the_code_is_in_the_files`: read every `src/**/*.rs` under `CARGO_MANIFEST_DIR`, collect the
    literal after each `t!("` and `t_in!(…, "`, and assert each is a message in `en.ftl`.
  - `messages_have_no_isolation_marks`: `tr_in(En, "locale-test-args", &[("n", 3.into())])` contains no `\u{2068}`/`\u{2069}`
    (add a `locale-test-args = { $n } items` message to both files for this).
  - `swedish_plurals`: a `locale-days` message (`{ $n -> [one] 1 day *[other] { $n } days }`, Swedish `dag`/`dagar`):
    `t_in!(Sv, "locale-days", n = 1)` is `"1 dag"`, `n = 3` is `"3 dagar"`; English `"1 day"`, `"3 days"`.
  - `unknown_id_falls_back_to_the_id`: `tr_in(Sv, "no-such-id", &[])` is `"no-such-id"`.
  And in `locale.rs`: `percent_per_language` (`pct_in(En, 0.0069, 2)` `"+0.69%"`, `pct_in(Sv, -0.012, 2)`
  `"-1,20\u{a0}%"`), `numbers_group_thousands` (`num_in(En, 1280.04, 2)` `"1,280.04"`, `num_in(Sv, 1280.04, 2)`
  `"1\u{a0}280,04"`, `num_in(Sv, 12.5, 1)` `"12,5"`, `num_in(En, -1234567.0, 0)` `"-1,234,567"`), `dates_use_the_language`
  (a Monday 15 Dec 16:00 local time: `date_time_in(Sv, …)` `"mån 15 dec 16:00"`, `date_time_in(En, …)`
  `"Mon 15 Dec 16:00"`) and `ago_counts_seconds_and_minutes` (En: 1 s → "1 second ago", 30 s, 1 min, 12 min; Sv
  "för 30 sekunder sedan").
- [ ] **Step 6: Run** `cargo test -p fondkoll` — Expected: FAIL to compile (modules missing).
- [ ] **Step 7: Implement** `i18n.rs`, `locale.rs` and both `.ftl` files with the `locale-` messages; move `pct`, `local`,
  `local_ts`, `ago` callers to `locale` (output in English is unchanged except `ago`, which now says "seconds"/"minutes").
- [ ] **Step 8: Wire the setting.** In `FondkollApp::ui`, first line: `i18n::set_language(self.engine.config().language)`.
  Also call it once in `run` before the window opens. Settings → General: a "Language" row with a `ComboBox` over
  `LANGUAGES`; `Draft::language`, saved with `set_language` only when changed (as `base_currency`). Add
  `draft_saves_language` next to `draft_round_trip_saves_and_removes` (change it, save, the reloaded draft has `Sv`).
- [ ] **Step 9: Run** `cargo test --workspace`, fmt and clippy — Expected: PASS, clean.
- [ ] **Step 10: Commit** "Add the language setting and translation files".

### Task 2: Top bar, fund list, Problems and Sources in plain words

**Files:**
- Modify: `crates/app/src/ui.rs` (top bar, `updated_hover`, `problems_window`, the empty screen, tab titles),
  `crates/app/src/fund_list.rs`, `crates/app/src/sources.rs`, `crates/app/src/update.rs`, both `.ftl` files

**Interfaces:**
- Consumes: `t!`, `locale::*` (Task 1).
- Produces in `ui.rs`: `pub(crate) fn sure_text(level: ConfidenceLevel) -> RichText` (the word in its colour:
  Quite sure green, Fairly sure amber, Unsure red), replacing `confidence_text`; `fn role_name(r: SourceRole) -> String`
  in `sources.rs`; `ListOrder::name(self) -> String` replacing `label()` in `fund_list.rs`.

- [ ] **Step 1: Write the failing tests:** in `ui.rs` change `updated_hover_lists_activity_next_update_and_markets` to
  expect "Next update at {time}" and "Markets open now: XSTO, XNAS" / "No markets the funds trade on are open";
  add `sure_words` (`sure_text(High).text() == "Quite sure"`, Medium "Fairly sure", Low "Unsure"). In
  `fund_list.rs` update the row tests that look for "High confidence"-style text to the new words.
- [ ] **Step 2: Run** `cargo test -p fondkoll` — Expected: FAIL on the changed expectations.
- [ ] **Step 3: Implement.** Wording (English, Swedish alongside in `sv.ftl`): top bar "Updated 30 seconds ago" /
  "Not updated yet", buttons Add fund, Refresh ("Update now"), Settings ("Funds, data sources and keys"); the ⚠ mark's
  hover "Problems in the last updates"; the Problems window title "Problems"; the sources dot hover "Data sources:
  when each last answered and last failed" (+ "{ $n } failing", plural); Sources window titles and roles
  (Holdings, Official prices, Symbols, Prices, Exchange rates) via `role_name`; the empty screen "No funds yet." and
  "Add a fund…"; tab titles Today, What it owns, History, How accurate; Sort menu "Your order", "Today's move",
  "Name"; the list's stored-estimate hover from `header-stored` (Task 3 reuses it: "Last saved estimate, from Mon 14:05.
  Updating…"); the update notice and version texts in `update.rs`.
- [ ] **Step 4: Run** `cargo test --workspace`, fmt, clippy — Expected: PASS, clean.
- [ ] **Step 5: Commit** "Word the top bar, fund list and small windows plainly, in both languages".

### Task 3: The fund header in plain words

**Files:**
- Create: `crates/app/src/header.rs` (`detail_header` moves here from `ui.rs`, with its sentence helpers)
- Modify: `crates/app/src/ui.rs`, `crates/app/src/main.rs` (`mod header;`), both `.ftl` files

**Interfaces:**
- Consumes: `sure_text` (Task 2), `locale::*`, `t!`.
- Produces in `header.rs`:
  - `pub(crate) fn show(ui: &mut Ui, f: &FundView)` (was `detail_header`).
  - `enum SinceDay { Today, Yesterday, Weekday(chrono::Weekday), Date(NaiveDate) }` and
    `fn since_day(reference: DateTime<Utc>, now: DateTime<Utc>) -> SinceDay` (local dates; `Weekday` for 2–6 days
    back, `Date` for 7 or more).
  - `fn move_sentence_in(lang, base_return: f64, since: SinceDay) -> String`: "Up since …", "Down since …",
    "Unchanged since …" when `|x| < 0.00005`. The day phrase is one message with a select on `$day`
    (`today`, `yesterday`, `mon` … `sun`, `date` with `$date`): English "today's official price", "yesterday's
    official price", "Monday's official price", "the official price of 15 Dec"; Swedish "dagens fondkurs",
    "gårdagens fondkurs", "måndagens fondkurs", "fondkursen den 15 dec".
  - `fn error_sentence_in(lang, expected_error: Option<f64>) -> Option<String>`: rounds up to a tenth of a percent
    honestly: `h = (x * 10000).round()` (hundredths of a percent), tenths `= max(1, ceil(h / 10))`.
  - `fn valuation_sentence_in(lang, next: DateTime<Utc>, now: DateTime<Utc>) -> String`: same local day → "Today's
    official price is set at 16:00 and usually comes out in the evening."; otherwise "The next official price is set
    on Tue 16 Dec at 16:00 and usually comes out that evening."

- [ ] **Step 1: Write the failing tests** in `header.rs`:
  - `since_day_covers_today_yesterday_weekdays_and_dates` (reference earlier today → `Today`; yesterday →
    `Yesterday`; 3 days back → `Weekday`; 8 days back → `Date`).
  - `move_sentence_says_up_down_or_unchanged` (`0.0069` with `Weekday(Mon)` → "Up since Monday's official price.";
    `-0.0069` → "Down since …"; `0.00001` → "Unchanged since …"; Swedish `-0.0069`, `Yesterday` → "Ned sedan
    gårdagens fondkurs.").
  - `error_sentence_rounds_up_to_a_tenth` (`0.0039` → "… within 0.4% of this."; `0.003` → "0.3%"; `0.00301` → "0.3%";
    `0.0001` → "0.1%"; `None` → `None`; Swedish `0.0039` contains "0,4\u{a0}%").
  - `valuation_sentence_names_the_day_unless_it_is_today` (next at 16:00 today → starts "Today's official price is set
    at 16:00"; next tomorrow → starts "The next official price is set on" and never contains "Today's").
- [ ] **Step 2: Run** `cargo test -p fondkoll header` — Expected: FAIL (module missing).
- [ ] **Step 3: Implement the helpers**, then `show`. On screen, in this order:
  1. The fund name; tags beside it: "Currency-hedged" (amber) when hedged. No ISIN here.
  2. The problem line (amber), as now.
  3. The headline move (42 px, coloured); beside it, stacked: the move sentence; the sure word (`sure_text`) followed
     by the error sentence when there is one; the valuation sentence when `next_valuation` is known.
  4. When `nav_currency != base_currency`: "In USD: -0.31%; the exchange rate adds +0.03%." (`nav_return`,
     `nav_to_base_fx`).
  5. "Last official price: 1,280.04 SEK on Mon 15 Dec (+0.85%)." (two decimals, `locale::num`, `locale::weekday_date`).
  6. A "How is this worked out?" `CollapsingHeader` (`id_salt("how-header")`, the same id for every fund, so an expert
     who opens it keeps it open while switching funds) holding everything else from today's header, each with a
     one-line explanation: measured from / the official price it is for; updated at; coverage ("share of the fund
     priced live"); confidence score; typical error to two decimals and how it is scaled; tracking error; the holdings
     line; the exact last price (four decimals) and its source; the proxy model with "used" / "too weak to use"; ISIN.
  Stored estimate: the headline in secondary colour, then the amber "Last saved estimate, from Mon 14:05. Updating…"
  (`header-stored`), then lines 4–6 as far as they apply. No estimate: "No estimate yet" and the problem.
- [ ] **Step 4: Run** `cargo test --workspace`, fmt, clippy — Expected: PASS, clean.
- [ ] **Step 5: Look at it.** Run the demo (`cargo run --release -- --config D:\Apps\fondkoll\target\demo\fondkoll.toml`),
  check the header of a SEK fund and a USD fund with the disclosure closed and open; stop the process you started.
- [ ] **Step 6: Commit** "Say the fund's move, how sure it is and when the price comes, in plain words".

### Task 4: Today tab

**Files:**
- Modify: `crates/app/src/ui.rs` (`today`, `chart`, `contributors`, `breakdowns`, `bucket_table`, `status_text`),
  both `.ftl` files

**Interfaces:**
- Produces in `ui.rs`: `fn status_name(s: SignalStatus) -> String` and `fn region_name(r: Region) -> String`
  (exhaustive `match`es with literal `t!`s), used instead of `.label()`; `status_text` keeps its colours.

- [ ] **Step 1: Implement.** The chart's legend: "Estimate (SEK)", "Filled in from earlier prices"; hover
  `locale::day_time_ts`. Then **"What moved it most"**: the top 15 holdings with plain column titles Holding, Share of
  fund, Price today, Currency, Effect on the fund, and the price-source word (Live, Cash, Market closed, Other listing,
  Estimated from an index, Old price, Not tracked — exact English is the builder's within these meanings). Then a
  "How is this worked out?" header (`id_salt("how-today")`) with today's currency effect, modelled part, price source,
  region and currency tables under plain titles ("Currency effect", "Estimated part", "Where the price comes from",
  "Region", "Currency"). The two-column layout from 1100 px stays.
- [ ] **Step 2: Run** `cargo test --workspace`, fmt, clippy — Expected: PASS, clean (this task changes wording only;
  the id tests from Task 1 cover the new messages).
- [ ] **Step 3: Commit** "Word the Today tab plainly, with the breakdowns behind a disclosure".

### Task 5: How accurate tab

**Files:**
- Create: `crates/app/src/accuracy.rs` (`valuation_fit` and `accuracy` move here from `ui.rs`)
- Modify: `crates/app/src/ui.rs`, `crates/app/src/main.rs` (`mod accuracy;`), both `.ftl` files

**Interfaces:**
- Produces in `accuracy.rs`: `pub(crate) fn show(ui, f, a: &AccuracyView)`, `pub(crate) fn valuation_fit(ui, f, message)
  -> Option<Candidate>` (same signature as today), and
  `fn accuracy_sentence_in(lang, days: usize, mean_abs_error: f64, direction: Option<f64>) -> String`.

- [ ] **Step 1: Write the failing tests:** `accuracy_sentence_with_direction` (`64, 0.0034, Some(0.95)` → exactly
  "Over the last 64 days the estimate was within 0.34% of the official price on a typical day, and got the direction
  right 95% of the time."), `accuracy_sentence_without_direction` (`None` → ends "on a typical day." with no
  direction clause), `accuracy_sentence_one_day_in_swedish` (`1, …` → contains "den senaste dagen" or the builder's
  singular Swedish form, never "1 dagar").
- [ ] **Step 2: Run** `cargo test -p fondkoll accuracy_sentence` — Expected: FAIL.
- [ ] **Step 3: Implement.** On screen: the sentence (from `stats.n`, `stats.mean_abs_error`,
  `stats.direction_hit_rate`; without stats: "No official prices to compare with yet: each day's last estimate is
  saved at the valuation point."); a valuation suggestion when there is one, in plain words with its Use it button
  ("Another valuation point, 17:30, matches this fund's official prices better."); the two charts with legends
  "Official price", "Estimate", "Difference" and the dashed "Typical error" lines; the last ten days with columns Day,
  Estimate, Official price, Difference, How sure, and the notes "none published" / "waiting" / "replayed". Behind
  "How is this worked out?" (`id_salt("how-accuracy")`): today's statistics line, notes (replayed days, tracking
  error, tuning) and the valuation point test with its table.
- [ ] **Step 4: Run** `cargo test --workspace`, fmt, clippy — Expected: PASS, clean.
- [ ] **Step 5: Commit** "Open the How accurate tab with one plain sentence".

### Task 6: What it owns and History tabs

**Files:**
- Modify: `crates/app/src/holdings.rs`, `crates/app/src/history.rs`, both `.ftl` files

**Interfaces:**
- Produces: `fn period_name(p: Period) -> String` in `history.rs` (English 1D, 1W, 1M, YTD, 1Y, Max; Swedish 1 d,
  1 v, 1 m, i år, 1 år, Max), used instead of `Period::label`; the holdings table's `Show` labels as messages.

- [ ] **Step 1: Implement.** Plain column titles and filter names in What it owns (Name, Share of fund, Price today,
  Effect on the fund, Where the price comes from, Symbol), status words shared with Task 4's `status_name`. History:
  plain titles for the range, benchmark and table controls, `locale` for every date (`long_date`, `weekday_date`); the
  axis keeps ISO dates (`%Y-%m-%d`), which read the same in both languages.
- [ ] **Step 2: Run** `cargo test --workspace`, fmt, clippy — Expected: PASS, clean (update any existing test that
  looks for an old title to the new English one).
- [ ] **Step 3: Commit** "Word the What it owns and History tabs plainly, in both languages".

### Task 7: Settings and the fund search

**Files:**
- Modify: `crates/app/src/settings.rs`, `crates/app/src/lookup.rs`, both `.ftl` files

- [ ] **Step 1: Implement.** Every label, hover, hint and message in Settings and the fund search through `t!`. Plain
  titles where today's are expert terms, keeping the tabs and fields: Funds, General, Data sources (was Sources),
  Symbol mappings (was Mappings), API keys; "Alert when an estimate moves", "Alert when the official price differs";
  "Official price files" (was NAV files). Messages that include a path or an error from `data` keep that part as a
  `$path` / `$error` variable. The `MAPPINGS` titles move to messages (look them up through a `match` on the table key).
- [ ] **Step 2: Run** `cargo test --workspace`, fmt, clippy — Expected: PASS, clean (existing settings tests assert on
  saved files, not on wording; fix any that read a label).
- [ ] **Step 3: Commit** "Word Settings and the fund search plainly, in both languages".

### Task 8: Alerts worded by the app

**Files:**
- Modify: `crates/engine/src/lib.rs` (`Alert`), `crates/engine/src/engine/alerts.rs` (and its test),
  `crates/app/src/ui.rs` (`show_alert`), both `.ftl` files

**Interfaces:**
- Produces in `fondkoll_engine`: `pub enum Alert { EstimateMove { fund: String, nav_return: f64, coverage: f64 },
  NavDiffers { fund: String, nav_date: NaiveDate, nav_return: f64, estimated: f64 } }` (the engine stops formatting
  text; `signed_pct` goes if nothing else uses it).
- Produces in `ui.rs`: `fn alert_text_in(lang, a: &Alert) -> (String, String)` (title, body); `show_alert` uses it with
  `i18n::language()` on the engine thread.

- [ ] **Step 1: Write the failing tests:** in `alerts.rs` change the test at the end to match
  `Alert::EstimateMove { nav_return, .. }` with `nav_return` ≈ `0.025`; in `ui.rs` add `alert_text_in_both_languages`
  (`EstimateMove { fund: "Fund A", nav_return: 0.025, coverage: 0.93 }` → English title "Fund A +2.50%", body
  "Estimated move since the last official price, 93% priced live."; Swedish title "Fund A +2,50 %"; `NavDiffers` →
  English title "Fund A: official price +1.20%", body names the date with `locale::weekday_date`).
- [ ] **Step 2: Run** `cargo test --workspace alert` — Expected: FAIL (variants missing).
- [ ] **Step 3: Implement** the enum, the engine sends, and `alert_text_in`.
- [ ] **Step 4: Run** `cargo test --workspace`, fmt, clippy — Expected: PASS, clean.
- [ ] **Step 5: Commit** "Word desktop alerts in the window's language".

### Task 9: Check both languages and update the docs

**Files:**
- Modify: `docs/USER_GUIDE.md`, `docs/ARCHITECTURE.md`, `docs/ROADMAP.md`, `CLAUDE.md`, `site/screenshot.png`
  (and `site/index.html` alt text if the words in the picture changed)

- [ ] **Step 1: Find stray English.** Run
  `rg -n '(label|button|on_hover_text|hint_text|RichText::new|Window::new|CollapsingHeader::new|heading)\(\s*"[A-Za-z]' crates/app/src`
  and `rg -n 'format!\("[A-Z][a-z]' crates/app/src`. Expected: only lines outside the window (logs, `--once` and
  `--export` output in `main.rs`, test code) and the language names in `LANGUAGES`. Move anything else into the files.
- [ ] **Step 2: Look at both languages.** In the demo config set `language = "sv"`, run the demo, and check every tab of
  a SEK and a USD fund, Settings (all tabs), Sources, Problems and the update notice, at the default size and at
  760 × 480 (the list's moves stay visible with the wider Swedish numbers). Switch to English in Settings → General and
  Save and apply: the window changes at once. Put the demo back to `language = "en"`. Stop the process you started.
- [ ] **Step 3: Docs.** USER_GUIDE: the new names (official price, Quite sure, What it owns, How accurate, "How is this
  worked out?"), the Language setting under Settings → General, and the plain header. ARCHITECTURE: `i18n.rs`,
  `locale.rs`, `header.rs`, `accuracy.rs`, the `.ftl` files, and a recipe "New UI text": add the message to `en.ftl` and
  `sv.ftl`, use `t!`, numbers and dates through `locale`; `Alert` as data. CLAUDE.md, under rules: "Window texts live in
  `crates/app/i18n/en.ftl` and `sv.ftl`; add every new one to both (a test fails otherwise)." ROADMAP: stage 2 done;
  a new "When needed" item, "Engine texts in Swedish — M", listing what stayed English (status problems, activity,
  `FundView::problem`, the residual's method, holdings source labels). New `site/screenshot.png` from the demo in
  English, as in stage 1.
- [ ] **Step 4: Run** fmt, clippy and `cargo test --workspace` — Expected: clean, all pass.
- [ ] **Step 5: Commit** "Document the plain wording and the language setting".
