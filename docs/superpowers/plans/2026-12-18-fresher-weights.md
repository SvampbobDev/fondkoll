# Fresher weights Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Re-weight a filing's largest holdings to Avanza's newer weights, on by default, switchable for all funds or
one fund, shown in the header, with past days recalculated when a fund switches.

**Architecture:** `core` gets the pure mixing rule and a `WeightRefresh` carried inside `HoldingsSnapshot` (Avanza's
list, whether it was checked, whether the mix is applied). The engine's daily holdings check attaches Avanza's list to
filing snapshots before storing them, and applies the mix in memory when the fund's setting is on. Config, Settings
window, header and docs follow the existing patterns.

**Tech Stack:** Rust 2024, egui/eframe 0.38, serde, toml_edit (`config_doc.rs`), SQLite (`store.rs`), Fluent i18n.

**Spec:** `docs/superpowers/specs/2026-12-18-fresher-weights-design.md`

## Global Constraints

* `core` stays free of I/O, async and tokio.
* No SQLite migration is needed: the new data lives in the snapshot JSON, which must stay readable from snapshots
  stored before this change (`#[serde(default)]`).
* New data reaches the UI through `engine/src/view.rs`.
* Every new window text goes in both `crates/app/i18n/en.ftl` and `sv.ftl`.
* `config/fondkoll.example.toml` documents every new setting.
* Avanza failures degrade to "use the filing as it is", never panic or block the filing.
* Every task ends with `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo test --workspace` passing.
* Settings key: `fresher_weights` (`[defaults]` bool, default `true`; `[[fund]]` optional bool).
* Meta key: `fresher_weights:<ISIN>`, value `on`/`off`, missing = `off`.
* Window texts (en): *Update the largest holdings with Avanza's newer weights*; *Newer weights from Avanza*;
  header addition *largest holdings re-weighted from { $source } as of { $date }*.

## Review Focus

1. A fund that holds funds (look-through): the mix must be applied to the filing's own list *before* look-through,
   so the funds it holds are still looked through. → Task 3 test `mix_comes_before_look_through`.
2. Snapshots stored before this change (no `refresh` in the JSON) must load, count as not checked, and trigger one
   fetch. → Task 1 `old_snapshot_json_still_reads`, Task 3 `an_unchecked_filing_is_fetched_again`.
3. A fund whose primary source is Avanza itself, a manual file or proxies is never re-weighted, whatever the
   setting. → Task 3 `only_filings_are_reweighted`.
4. Turning the setting off after a start with it on: the fund goes back to the filing's own weights at once (no
   fetch) and its past days are replayed. → Task 3 `switching_off_replays_past_days`.
5. Avanza's total listed weight above the filing's (`A > D`): the rest scales to 0, never negative. → Task 1
   `rest_never_goes_negative`.

---

### Task 1: The mixing rule in `core`

**Files:**
- Modify: `crates/core/src/holding.rs` (types, `reweighted`, tests)
- Modify: every `HoldingsSnapshot { … }` literal (13 sites: `core/src/holding.rs`, `data/src/chain.rs`,
  `data/src/holdings/{avanza,fi_se,manual,sec_nport}.rs`, `data/src/store.rs`, `engine/src/engine/holdings.rs`,
  `engine/src/fund.rs`, `engine/src/model.rs`) to add `refresh: WeightRefresh::default()`
- Modify: `crates/core/src/lib.rs` (re-export)

**Interfaces:**
- Produces:
  ```rust
  /// A newer list of a fund's largest holdings, from another source.
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  pub struct NewerWeights { pub source_id: String, pub as_of: NaiveDate, pub holdings: Vec<Holding> }

  #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
  pub struct WeightRefresh {
      /// A newer list was looked for (whether or not one was found).
      #[serde(default)] pub checked: bool,
      #[serde(default, skip_serializing_if = "Option::is_none")] pub newer: Option<NewerWeights>,
      /// The holdings' weights are the mix, not the filing's own.
      #[serde(default)] pub applied: bool,
  }
  impl WeightRefresh { pub fn is_empty(&self) -> bool } // == Default

  // in HoldingsSnapshot:
  #[serde(default, skip_serializing_if = "WeightRefresh::is_empty")]
  pub refresh: WeightRefresh,

  impl HoldingsSnapshot {
      /// The filing re-weighted to `refresh.newer` (spec, "The rule"), with `refresh.applied = true`;
      /// `None` when there is no newer list, it is not later than `as_of`, or no holding matches.
      pub fn reweighted(&self) -> Option<HoldingsSnapshot>;
  }
  ```
  Re-export `NewerWeights`, `WeightRefresh` from `fondkoll_core`.

- [ ] **Step 1: Write the failing tests** in `holding.rs` `mod tests`, with a filing as of 2026-09-30 of
  A 10 %, B 10 %, C 30 %, D 50 % (ISIN ids) and newer lists as of 2026-11-30:
  * `reweight_moves_listed_holdings_and_scales_the_rest`: newer A 15 %, B 5 % → A 0.15, B 0.05, C 0.30, D 0.50
    (k = (1.0 − 0.20) / (1.0 − 0.20) = 1), total 1.0, `refresh.applied`, `as_of` and `source_id` unchanged.
  * `holdings_only_avanza_lists_are_added`: newer A 20 %, E 10 % → A 0.20, E 0.10 added with Avanza's name, C and D
    scaled by (1.0 − 0.30)/(1.0 − 0.10) so the total stays 1.0 (within 1e-12).
  * `entries_without_an_identifier_are_ignored`: newer A 20 % plus an `id: None` entry of 5 % → same as A 20 % alone.
  * `rest_never_goes_negative`: newer A 60 %, B 50 % → C and D weight 0.0.
  * `not_newer_or_no_match_gives_none`: newer as of 2026-09-30 → `None`; newer as of 2026-11-30 listing only F →
    `None`; no `newer` → `None`.
  * `old_snapshot_json_still_reads`: a snapshot serialized without `refresh` (write the JSON literal) deserializes
    with `refresh == WeightRefresh::default()`; a default `refresh` is not written back out.

- [ ] **Step 2: Run** `cargo test -p fondkoll-core reweight` — Expected: compile errors (types missing).

- [ ] **Step 3: Implement** the types, the field (and the 13 literals), and `reweighted` per the spec's rule:
  match holdings by `SecurityId` equality; `D` = filing's listed weight, `A` = sum of identified newer weights,
  `M` = filing weight of matched holdings; unmatched filing holdings × `k = ((D − A) / (D − M)).max(0.0)`
  (`k = 1` when `D − M` is 0); newer holdings with an id the filing lacks are appended; `country_weights` kept.

- [ ] **Step 4: Run** `cargo test --workspace` — Expected: all pass.

- [ ] **Step 5: Commit** — "Holdings: re-weight a filing to a newer list of its largest holdings".

### Task 2: The setting in config and the file

**Files:**
- Modify: `crates/data/src/config.rs` (`Defaults`, `FundConfig`, `Config`)
- Modify: `crates/data/src/config_doc.rs` (`FundEntry`, `ConfigDocument`)
- Modify: `config/fondkoll.example.toml`

**Interfaces:**
- Produces:
  * `Defaults.fresher_weights: bool` (`#[serde(default = "yes")]`, default `true`; the hand-written `Default` for
    `Defaults`, if any, also `true`).
  * `FundConfig.fresher_weights: Option<bool>` (`#[serde(default)]`).
  * `Config::fresher_weights(&self, fund: &FundConfig) -> bool` = fund's value, else the default.
  * `FundEntry.fresher_weights: Option<bool>` (written as `fresher_weights = true/false`, removed when `None`;
    `from_config` copies it).
  * `ConfigDocument::set_fresher_weights(&mut self, on: bool)` writes `[defaults] fresher_weights`.

- [ ] **Step 1: Write the failing tests**:
  * `config.rs`: `fresher_weights_default_on_and_per_fund` — a config with no key → `true` for a fund; with
    `[defaults] fresher_weights = false` → `false`; that plus `fresher_weights = true` on the fund → `true`.
  * `config_doc.rs`: `fresher_weights_round_trip` — `set_fresher_weights(false)` and a `FundEntry` with
    `Some(true)` saved, reopened: `defaults.fresher_weights == false`, the fund's `Some(true)`; set back to `None`
    removes the key from the fund table.
- [ ] **Step 2: Run** `cargo test -p fondkoll-data fresher_weights` — Expected: compile errors.
- [ ] **Step 3: Implement** the fields and functions above. In the example config, under `[defaults]`:
  ```toml
  # Re-weight the largest holdings of a filing (fi_se, sec_nport) to Avanza's newer
  # weights when Avanza's list is newer. A fund can turn it off with
  # fresher_weights = false.
  fresher_weights = true
  ```
  and a commented `# fresher_weights = false` in the AP7 example fund.
- [ ] **Step 4: Run** `cargo test --workspace` — Expected: all pass.
- [ ] **Step 5: Commit** — "Config: fresher_weights, on by default".

### Task 3: The engine fetches, applies and replays

**Files:**
- Modify: `crates/engine/src/engine/holdings.rs` (`ensure_holdings`, new helpers)
- Modify: `crates/engine/src/view.rs` (`HoldingsInfo`), `crates/engine/src/engine.rs` (fills it)
- Test: in `crates/engine/src/engine.rs` `mod tests` (same setup as `the_first_snapshot_shows_what_is_stored`:
  temp data dir, `Config::from_toml`, real `Sources`, snapshots put in the store, no network)

**Interfaces:**
- Consumes: Task 1 `WeightRefresh`, `NewerWeights`, `HoldingsSnapshot::reweighted`; Task 2
  `Config::fresher_weights`.
- Produces:
  * `HoldingsInfo.reweighted: Option<(String, NaiveDate)>` — Avanza's source id and date when the mix is applied.
  * `fn effective(raw: HoldingsSnapshot, on: bool) -> HoldingsSnapshot` (private, `holdings.rs`): `raw.reweighted()`
    when `on` and `raw.source == SourceKind::Regulatory`, else `raw` (with `refresh.applied = false`).
  * `Engine::attach_newer(&mut self, i: usize, snap: &mut HoldingsSnapshot)` (async, private): for a
    `Regulatory` snapshot, `self.sources.holdings.fetch(&query, &["avanza".into()])`; `Found` →
    `refresh = { checked: true, newer: Some(NewerWeights { source_id, as_of, holdings }) }`; not covered →
    `checked: true, newer: None`; failed → left unchecked (retried next check), logged at `warn`.
  * `Engine::note_weights(&mut self, i: usize)` (private): compares `funds[i].snapshot`'s `refresh.applied` with
    meta `fresher_weights:<ISIN>` (missing = `off`); when different: `store.delete_estimates`, clear
    `curve_checked:<ISIN>`, reset `tuning`, `finals`, `windows`, `finals_checked` and `backfilled_for` of the fund,
    log at `info`, then write the new value.

Flow in `ensure_holdings`: the fetched snapshot gets `attach_newer` **before** `put_holdings` (so the stored filing
carries Avanza's list); from the store or the fetch, the fund's snapshot is
`look_through(effective(raw, cfg.fresher_weights(&fund.cfg)))`, then `note_weights(i)`. A stored `Regulatory`
snapshot with `refresh.checked == false` sets `holdings_checked = None`, so it is fetched in the same step. The
"changed" test also compares `refresh.newer`'s `as_of`.

- [ ] **Step 1: Write the failing tests** (all without network; store a `fi_se` snapshot, as of 2026-09-30, of two
  Swedish holdings, with `refresh.checked = true` and a newer list as of 2026-11-30, then run `ensure_holdings` with
  `holdings_checked` recent so nothing is fetched):
  * `a_stored_filing_is_reweighted_when_on`: the fund's snapshot has Avanza's weights, `refresh.applied`, and the
    view's `HoldingsInfo.reweighted == Some(("avanza", 2026-11-30))`.
  * `switching_off_replays_past_days`: after a run with it on (meta `on`, a stored final), a new engine with
    `[defaults] fresher_weights = false`: the filing's own weights, `HoldingsInfo.reweighted == None`, meta `off`,
    the stored final deleted.
  * `first_use_replays_past_days`: no meta, setting on, a stored final → final deleted, meta `on`; a second
    `ensure_holdings` does not delete again.
  * `only_filings_are_reweighted`: the same snapshot with `source: Aggregator` (source id `avanza`) or `Manual` →
    weights unchanged, meta stays missing/`off`, nothing deleted.
  * `mix_comes_before_look_through`: `effective` is applied to the raw snapshot; test `effective` directly: a filing
    holding a fund ISIN keeps that holding (re-weighted) so `FundState::fund_holdings` still lists it.
  * `an_unchecked_filing_is_fetched_again`: a stored `Regulatory` snapshot without `refresh` → after loading,
    `holdings_checked` is `None` (call the load part on its own, or assert before the fetch with a config whose
    holdings order is empty).
- [ ] **Step 2: Run** `cargo test -p fondkoll-engine reweight` and `… replays_past_days` — Expected: fail.
- [ ] **Step 3: Implement** the flow above.
- [ ] **Step 4: Run** `cargo test --workspace` — Expected: all pass.
- [ ] **Step 5: Commit** — "Engine: newer weights from Avanza for filings, and replays when a fund switches".

### Task 4: Settings window and header

**Files:**
- Modify: `crates/app/src/settings.rs` (`Draft`, `sources_tab`, `FundEditor`/`fund_editor`, save/load)
- Modify: `crates/app/src/header.rs` (holdings line)
- Modify: `crates/app/i18n/en.ftl`, `crates/app/i18n/sv.ftl`

**Interfaces:**
- Consumes: Task 2 `Defaults.fresher_weights`, `FundEntry.fresher_weights`, `ConfigDocument::set_fresher_weights`;
  Task 3 `HoldingsInfo.reweighted`.
- Produces: texts (en / sv):
  * `settings-fresher-weights = Update the largest holdings with Avanza's newer weights` /
    `Uppdatera de största innehaven med Avanzas nyare vikter`
  * `settings-fresher-weights-help = Filings are 2–3 months old; Avanza lists the largest holdings about a month after
    the fact. Used when Avanza's list is newer.` / `Rapporterna till myndigheterna är 2–3 månader gamla; Avanza visar
    de största innehaven ungefär en månad i efterhand. Används när Avanzas lista är nyare.`
  * `settings-fund-fresher-weights = Newer weights from Avanza` / `Nyare vikter från Avanza`
  * `settings-on = on` / `på` (`settings-default` and `settings-off` exist)
  * `header-holdings-reweighted = { " · " }largest holdings re-weighted from { $source } as of { $date }` /
    `{ " · " }största innehaven omviktade från { $source } per { $date }`

- [ ] **Step 1: Write the failing tests** in `settings.rs` `mod tests`:
  `draft_saves_fresher_weights` — a draft with the checkbox off and one fund set to `Some(true)`, saved and reloaded
  → `defaults.fresher_weights == false`, the fund's entry `Some(true)`. (The i18n key test covers the texts.)
- [ ] **Step 2: Run** `cargo test -p fondkoll draft_saves_fresher_weights` — Expected: fail.
- [ ] **Step 3: Implement**: a checkbox with the help text under the Holdings order in `sources_tab`; in the fund
  editor's Advanced grid a row with three radio buttons *default / on / off*; `header.rs` appends
  `header-holdings-reweighted` (date via `locale::long_date`) when `h.reweighted` is set.
- [ ] **Step 4: Run** `cargo test --workspace` — Expected: all pass.
- [ ] **Step 5: Commit** — "Settings and header: newer weights from Avanza".

### Task 5: Check it live, then the docs

**Files:**
- Modify: `docs/USER_GUIDE.md` (Data sources settings; *How is this worked out?* holdings line)
- Modify: `docs/ARCHITECTURE.md` (`ensure_holdings` row; Estimate model holdings; `core/src/holding.rs`)
- Modify: `docs/ROADMAP.md` (Fresher weights → Done, with the measurement table's one-line summary)

- [ ] **Step 1: Live run** with `target/demo/weights/fi/fondkoll.toml` (FI holdings; delete nothing — copy it to
  `target/demo/weights/live/` with its own `data_dir`): `cargo run --release -- --config <that> --once`.
  Expected: each of the five funds' holdings line names Avanza 2026-11-30 (or later), the funds' tracking errors are
  close to the "mixed" column of the spec (within ~0.05 pp), and no Avanza error.
- [ ] **Step 2: Live run with it off** (`[defaults] fresher_weights = false`, same data dir): Expected: the log says
  the past days are replayed; tracking errors close to the "filing" column.
- [ ] **Step 3: On screen**, the window app with that config, English and Swedish: Settings → Data sources shows the
  checkbox; Edit fund → Advanced shows the three choices; the header's holdings line shows the re-weighting.
- [ ] **Step 4: Docs** as listed above.
- [ ] **Step 5: Run** fmt, clippy, tests — Expected: clean. **Commit** — "Docs: fresher weights; roadmap item done".
