# Portfolio Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Enter how much you own of each fund (units or kr), and see today's gain or loss in money per fund and in
total.

**Architecture:** Units live on the fund's `[[fund]]` entry (`units = 12.4`). Pure arithmetic in `core`
(`portfolio.rs`) turns units, the last official price, the exchange rate and the estimate's returns into a value and
a gain. The engine fills `FundView::owned` and `Snapshot::portfolio` through `view.rs`; when a new config differs
from the running one only in units, the engine applies them in place instead of restarting, so the estimate never
blanks. The window shows the money and edits units in the header and in Settings → Funds.

**Tech Stack:** Rust workspace (core, data, engine, app), egui/eframe 0.38, toml_edit via `ConfigDocument`, Fluent.

**Spec:** `docs/superpowers/specs/2026-12-16-portfolio-design.md`

## Global Constraints

* `core` stays free of I/O, async and tokio.
* New data reaches the UI through `engine/src/view.rs`.
* Settings-file writes go through `ConfigDocument`, keeping comments and other keys.
* Every new window text in both `crates/app/i18n/en.ftl` and `sv.ftl` (CRLF files; edit with care).
* Money is shown in the base currency, whole units, the window language's number format: `kr` after the number for
  SEK, otherwise the ISO code (`USD`).
* The percent stays the big number; money is second and in the same colour.
* Money carries the same marking as the percent it comes from (stored estimate); never shown without its basis.
* The total shows *N of M funds* when it does not cover every fund with an amount.
* Saving an amount must not blank the fund's estimate or wait for a fresh update before the money shows.
* Each task ends with `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo test --workspace` passing.

## Review Focus

1. **Foreign-currency fund before the first exchange rate** (iShares in USD, right after start): no money shown,
   never money at a rate of 1. Test: `owned_view_without_rate_shows_units_only` (Task 3).
2. **A stored estimate** (start of day, before the first update): the money is marked stored like the percent.
   Test: `owned_view_from_stored_estimate_is_marked` (Task 3).
3. **What people type**: `12,4`, `12.4`, `1 000`, `0`, empty, `-5`, `abc`. Comma or point both work; 0 or empty
   removes; the rest is refused. Test: `parse_units_accepts_both_separators_and_refuses_the_rest` (Task 1).
4. **Settings open with unsaved edits while the header saves an amount**: the edits stay and Settings' later save
   keeps the new amount. Test: `units_saved_elsewhere_join_the_draft` (Task 6).
5. **Units changed while an update is running**: no restart, money shows at once, estimate kept.
   Tests: `same_except_units_ignores_only_units` (Task 1), `set_units_keeps_the_estimate` (Task 3).

---

### Task 1: Units in the settings file

**Files:**
- Modify: `crates/data/src/config.rs`, `crates/data/src/config_doc.rs`, `config/fondkoll.example.toml`
- Test: in-file `#[cfg(test)]` modules of those two files

**Interfaces:**
- Produces:
  - `FundConfig::units: Option<f64>` (serde, optional; validated > 0 and finite in `Config::validate`/load: error
    `fund {isin}: units must be a positive number`).
  - `Config::same_except_units(&self, other: &Config) -> bool`. Derive `PartialEq` on `Config` and every type it
    contains that lacks it (in `data` and, where needed, `core`).
  - `FundEntry::units: String` (empty = none), filled by `from_config` with the shortest round-trip form
    (`12.4`, not `12.400000`).
  - `pub fn parse_units(s: &str) -> Result<Option<f64>, String>` in `config_doc.rs`: trims; removes spaces and
    no-break spaces (thousands); accepts `,` or `.` as decimal separator; empty or 0 → `Ok(None)`; negative,
    non-finite or unparsable → `Err`.
  - `FundEntry::check` validates `units` through `parse_units` (error prefix `units: `); `write_to` writes
    `units = <f64>` or removes the key.
  - `ConfigDocument::set_units(&mut self, isin: &Isin, units: Option<f64>) -> Result<()>`: sets or removes `units`
    on that fund's table; error if the fund is not in the file.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn parse_units_accepts_both_separators_and_refuses_the_rest() {
    assert_eq!(parse_units("12,4").unwrap(), Some(12.4));
    assert_eq!(parse_units(" 12.4 ").unwrap(), Some(12.4));
    assert_eq!(parse_units("1 000").unwrap(), Some(1000.0));
    assert_eq!(parse_units("1\u{a0}000,5").unwrap(), Some(1000.5));
    assert_eq!(parse_units("").unwrap(), None);
    assert_eq!(parse_units("0").unwrap(), None);
    assert!(parse_units("-5").is_err());
    assert!(parse_units("abc").is_err());
}

#[test]
fn units_round_trip_through_the_file() {
    // A file with a comment and one fund; set_units(Some(12.4)) then save:
    // the text contains "units = 12.4" and the comment; config().funds[0].units == Some(12.4);
    // FundEntry::from_config(..).units == "12.4"; set_units(None) removes the key.
}

#[test]
fn set_units_on_a_missing_fund_is_an_error() { /* set_units on an ISIN not in the file → Err */ }

#[test]
fn same_except_units_ignores_only_units() {
    // Two configs parsed from TOML that differ only in a fund's units → true;
    // differing in a fund's name, or in refresh_seconds → false.
}

#[test]
fn negative_units_in_the_file_are_refused() { /* units = -1 → load error naming the ISIN */ }
```

- [ ] **Step 2: Run them and watch them fail**

Run: `cargo test -p fondkoll-data units`
Expected: compile errors (`parse_units`, `set_units`, `same_except_units`, `units` not found).

- [ ] **Step 3: Implement the interfaces above.**

- [ ] **Step 4: Document the key in `config/fondkoll.example.toml`** on the first `[[fund]]` example, commented:
  `# How many units you own; the window can also take an amount in kr.` / `# units = 12.4`.

- [ ] **Step 5: Run the tests and the three checks**

Run: `cargo test -p fondkoll-data units` then fmt, clippy, `cargo test --workspace`
Expected: all pass.

- [ ] **Step 6: Commit** — `Keep how many units you own of a fund in the settings file`

---

### Task 2: The money arithmetic

**Files:**
- Create: `crates/core/src/portfolio.rs` (export from `core/src/lib.rs`)

**Interfaces:**
- Produces:
  ```rust
  pub struct Position { pub value_then: f64, pub gain: Option<f64> }
  /// units × price (NAV currency) → base currency.
  /// `returns` = (nav_return, base_return) of the estimate, if any.
  pub fn position(units: f64, price: f64, rate_now: f64, returns: Option<(f64, f64)>) -> Position;
  pub struct Total { pub gain: Option<f64>, pub change: Option<f64>, pub value_then: f64,
                     pub covered: usize, pub owned: usize }
  pub fn total(positions: &[Position]) -> Option<Total>; // None for an empty slice
  ```
- Rules: the rate at the reference is `rate_now × (1 + nav_return) / (1 + base_return)` (the estimate's currency
  move taken back out); `value_then = units × price × rate_then`; `gain = value_then × base_return`. Without
  `returns`, `value_then = units × price × rate_now` and `gain = None`. `total`: `owned` = all positions, `covered`
  = those with a gain; `gain`/`change` are `None` when none is covered, else the sum of gains and that sum ÷ the sum
  of the covered positions' `value_then`; `value_then` is the sum over all positions.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn position_in_the_fund_currency() {
    let p = position(10.0, 100.0, 1.0, Some((0.02, 0.02)));
    assert!((p.value_then - 1000.0).abs() < 1e-9);
    assert!((p.gain.unwrap() - 20.0).abs() < 1e-9);
}

#[test]
fn position_takes_the_currency_move_out_of_the_rate() {
    // USD fund: price 50, now 10.5 SEK/USD; fund +1 % in USD, +6.05 % in SEK (USD +5 %).
    let p = position(2.0, 50.0, 10.5, Some((0.01, 0.0605)));
    assert!((p.value_then - 1000.0).abs() < 1e-6); // rate then 10.0
    assert!((p.gain.unwrap() - 60.5).abs() < 1e-6);
}

#[test]
fn position_without_an_estimate_has_no_gain() {
    let p = position(10.0, 100.0, 1.0, None);
    assert_eq!(p.gain, None);
    assert!((p.value_then - 1000.0).abs() < 1e-9);
}

#[test]
fn total_counts_covered_funds_only() {
    let t = total(&[position(10.0, 100.0, 1.0, Some((0.02, 0.02))), position(1.0, 500.0, 1.0, None)]).unwrap();
    assert_eq!((t.covered, t.owned), (1, 2));
    assert!((t.gain.unwrap() - 20.0).abs() < 1e-9);
    assert!((t.change.unwrap() - 0.02).abs() < 1e-9);
    assert!(total(&[]).is_none());
}
```

- [ ] **Step 2: Run them and watch them fail** — `cargo test -p fondkoll-core portfolio`; Expected: unresolved
  module.
- [ ] **Step 3: Implement `portfolio.rs`.**
- [ ] **Step 4: Run them and the three checks** — Expected: pass.
- [ ] **Step 5: Commit** — `Work out a holding's value and today's gain`

---

### Task 3: The engine hands the money to the window, and applies new units in place

**Files:**
- Modify: `crates/engine/src/view.rs`, `crates/engine/src/engine.rs`, `crates/engine/src/lib.rs`

**Interfaces:**
- Consumes: `FundConfig::units`, `Config::same_except_units` (Task 1); `position`, `total`, `Position` (Task 2).
- Produces:
  ```rust
  // view.rs
  pub struct OwnedView {
      pub units: f64,
      /// Value at the official price the estimate is measured from; None without a price or a rate.
      pub value_then: Option<f64>,
      /// value_then + gain, or value_then without a gain.
      pub value_now: Option<f64>,
      pub gain: Option<f64>,
      /// The gain comes from a stored estimate.
      pub stored: bool,
  }
  pub struct PortfolioView { pub gain: Option<f64>, pub change: Option<f64>, pub value_then: f64,
                             pub covered: usize, pub owned: usize, pub stored: bool }
  // FundView gains:
  pub owned: Option<OwnedView>,          // Some when the fund has units
  pub unit_price: Option<f64>,           // last official price × rate now, in the base currency
  // Snapshot gains:
  pub portfolio: Option<PortfolioView>,  // Some when any fund has units
  pub fn owned_view(units: Option<f64>, last_nav: Option<&NavInfo>, rate_now: Option<f64>,
                    returns: Option<(f64, f64)>, stored: bool) -> Option<OwnedView>;
  pub fn portfolio_view(funds: &[FundView]) -> Option<PortfolioView>;
  // engine.rs
  impl Engine { pub fn set_units(&mut self, cfg: &Config); pub(crate) fn config(&self) -> &Config; }
  ```
- Rules:
  * `rate_now` = `fx_now.rate(nav_currency, base_currency)` (1 when they are equal; `None` when the snapshot lacks
    the currency — then no money, only units).
  * `returns`: the live estimate's `(nav_return, base_return)`, else the stored estimate's
    (`FundView::stored_estimate`) with `stored = true`, else `None`.
  * The price is `last_nav.value`. When `last_nav` is older than the reference's day (the official price for the
    reference not out yet), it is still used: the gain is off by about today's move × that day's move, the value by
    that day's move, until the price comes out. (Plan decision: keeps the engine free of chaining final estimates.)
  * `portfolio_view`: `owned` counts every fund with `owned`; the sums use the funds with a `value_then`, turned into
    `Position`s for `total`; `covered` = funds with a gain; `stored` if any counted gain is stored. A USD fund
    before its first rate is owned but not covered, so the total says *2 of 3 funds*.
  * `Engine::set_units` copies each fund's `units` from `cfg` (by ISIN) into `FundState::cfg` and the engine's
    config; nothing else changes.
  * `lib.rs` `run`: where `configs.changed()` fires (during a step or the wait), read the new config; if
    `engine.config().same_except_units(&new)`, call `engine.set_units(&new)`, set the config note, publish a
    snapshot, and go on with the inner loop (a step that was running is run again) instead of `continue 'engines`.
    `EngineHandle::reload` keeps its signature; callers need no change.

- [ ] **Step 1: Write the failing tests** (in `view.rs` and `engine.rs` test modules)

```rust
#[test]
fn owned_view_without_rate_shows_units_only() {
    let o = owned_view(Some(2.0), Some(&nav_usd(50.0)), None, Some((0.01, 0.02)), false).unwrap();
    assert_eq!(o.units, 2.0);
    assert_eq!((o.value_then, o.value_now, o.gain), (None, None, None));
}

#[test]
fn owned_view_from_stored_estimate_is_marked() {
    let o = owned_view(Some(10.0), Some(&nav_sek(100.0)), Some(1.0), Some((0.02, 0.02)), true).unwrap();
    assert!(o.stored);
    assert!((o.value_now.unwrap() - 1020.0).abs() < 1e-9);
}

#[test]
fn owned_view_needs_units() {
    assert!(owned_view(None, Some(&nav_sek(100.0)), Some(1.0), None, false).is_none());
}

#[test]
fn portfolio_view_counts_owned_funds() {
    // Three FundViews: one with a gain, one owned without an estimate, one not owned →
    // covered 1, owned 2; none owned → None.
}

#[test]
fn set_units_keeps_the_estimate() {
    // Engine as in `the_first_snapshot_shows_what_is_stored` (SEK fund, NAV 101, a stored intraday point
    // of +1 %), config without units. Snapshot: owned None, portfolio None.
    // cfg2 = same TOML plus `units = 10`; assert e.config().same_except_units(&cfg2); e.set_units(&cfg2).
    // Snapshot: owned.units 10, value_then 1010, gain ≈ 10.1, stored true; portfolio.owned 1;
    // the fund's stored estimate is still there.
}
```

- [ ] **Step 2: Run them and watch them fail** — `cargo test -p fondkoll-engine owned portfolio set_units`;
  Expected: unresolved names.
- [ ] **Step 3: Implement the view types and functions, fill them in `Engine::snapshot`, add `set_units` and
  `config`.**
- [ ] **Step 4: Change `run` in `lib.rs` as described.** No unit test drives the loop; Task 4's demo check covers it.
- [ ] **Step 5: Run the tests and the three checks** — Expected: pass.
- [ ] **Step 6: Commit** — `Hand the window each holding's value and today's gain, and apply new units without a restart`

---

### Task 4: Money texts, and the amount in the fund's header

**Files:**
- Create: `crates/app/src/owned.rs` (the edit row and its logic; `mod owned;` in `main.rs`)
- Modify: `crates/app/src/locale.rs`, `crates/app/src/header.rs`, `crates/app/src/ui.rs`, `en.ftl`, `sv.ftl`

**Interfaces:**
- Consumes: `FundView::owned`, `FundView::unit_price`, `PortfolioView` (Task 3); `parse_units`,
  `ConfigDocument::set_units` (Task 1).
- Produces:
  ```rust
  // locale.rs
  pub(crate) fn money_in(lang: Language, x: f64, ccy: Currency, signed: bool) -> String;
  pub(crate) fn money(x: f64, ccy: Currency, signed: bool) -> String;
  pub(crate) fn currency_word(ccy: Currency) -> String; // "kr" for SEK, else the ISO code
  // owned.rs
  #[derive(Clone, Copy, PartialEq, Eq, Default)] pub(crate) enum AmountKind { #[default] Units, Money }
  #[derive(Debug, PartialEq)] pub(crate) enum AmountError { Invalid, NoPrice }
  pub(crate) fn to_units(text: &str, kind: AmountKind, unit_price: Option<f64>) -> Result<Option<f64>, AmountError>;
  pub(crate) struct AmountEdit { /* text, kind, error, open */ }
  impl AmountEdit {
      /// The number box, the units/kr choice and Save/Cancel; returns Some(units) on Save.
      pub(crate) fn show(&mut self, ui: &mut Ui, f: &FundView) -> Option<Option<f64>>;
  }
  pub(crate) fn write_units(path: &Path, isin: &Isin, units: Option<f64>) -> Result<Config, String>;
  pub(crate) fn save_units(engine: &EngineHandle, isin: &Isin, units: Option<f64>) -> Result<Config, String>;
  ```
- Rules:
  * `money_in` rounds to whole units with `num_in(.., 0)`, adds `+` when `signed` and the rounded value is above 0,
    and the currency word after a no-break space.
  * `to_units`: `parse_units` then, for `Money`, ÷ `unit_price`; `Money` without a price → `NoPrice`; parse error →
    `Invalid`.
  * `write_units`: `ConfigDocument::open`, `set_units`, `save`. `save_units`: path from `engine.config().path` or
    `ConfigDocument::default_path()`, `write_units`, then
    `engine.reload(cfg, Some(format!("Config: {}", path.display())))` (Task 3 makes this in place).
  * Header, under the confidence line (and under *No estimate yet*): with `owned`, the line
    `owned-units · <money(value_now)> · owned-today` (each part only when known), `owned-today` in the gain's
    colour, `(stored)` marking as the percent's when `stored`, then a **Change** link; without, an
    **Add how much you own** link. A link opens `AmountEdit` in place; Save calls `save_units`, closes the edit and
    returns the event so `ui.rs` can tell Settings (Task 6 wires `Settings::units_saved`). Errors show under the
    box in red: `owned-invalid`, `owned-no-price`, `owned-save-failed`.
  * The `kr` choice is disabled with `owned-no-price` as hover while `unit_price` is `None`.
- Texts (en / sv):

| id | English | Swedish |
|---|---|---|
| `owned-units` | You own { $units } units | Du äger { $units } andelar |
| `owned-today` | { $gain } today | { $gain } i dag |
| `owned-add` | Add how much you own | Lägg till hur mycket du äger |
| `owned-change` | Change | Ändra |
| `owned-kind-units` | units | andelar |
| `owned-save` | Save | Spara |
| `owned-cancel` | Cancel | Avbryt |
| `owned-invalid` | Enter a positive number, or leave it empty to remove the amount. | Skriv ett positivt tal, eller lämna tomt för att ta bort beloppet. |
| `owned-no-price` | Enter units until the fund's first official price is in. | Ange andelar tills fondens första officiella kurs finns. |
| `owned-save-failed` | Could not save the amount: { $error } | Kunde inte spara beloppet: { $error } |

  `$units` is formatted with `num(units, 2)` trimmed of trailing zeros (`12,4`, `100`).

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn money_is_whole_units_with_the_currency_word() {
    assert_eq!(money_in(Language::Sv, 1108.4, Currency::SEK, true), "+1\u{a0}108\u{a0}kr");
    assert_eq!(money_in(Language::En, -233.2, Currency::SEK, true), "-233\u{a0}kr");
    assert_eq!(money_in(Language::En, 15760.0, Currency::USD, false), "15,760\u{a0}USD");
    assert_eq!(money_in(Language::En, 0.3, Currency::SEK, true), "0\u{a0}kr");
}

#[test]
fn to_units_converts_kr_at_the_unit_price() {
    assert_eq!(to_units("12,4", AmountKind::Units, None), Ok(Some(12.4)));
    assert_eq!(to_units("1271,23", AmountKind::Money, Some(1271.23)), Ok(Some(1.0)));
    assert_eq!(to_units("100", AmountKind::Money, None), Err(AmountError::NoPrice));
    assert_eq!(to_units("", AmountKind::Money, None), Ok(None));
    assert_eq!(to_units("x", AmountKind::Units, None), Err(AmountError::Invalid));
}

#[test]
fn write_units_writes_the_file() {
    // Temp file with a comment and one fund; write_units(&path, &isin, Some(12.4)):
    // the returned config has units Some(12.4); the file has `units = 12.4` and keeps its comment;
    // write_units(.., None) removes the key.
}
```

- [ ] **Step 2: Run them and watch them fail** — `cargo test -p fondkoll money to_units units`; Expected:
  unresolved names.
- [ ] **Step 3: Implement `money_in`/`money`/`currency_word`, `owned.rs`, the texts, and the header line.**
- [ ] **Step 4: Run the tests and the three checks** — Expected: pass (including the i18n id tests).
- [ ] **Step 5: Demo check.** Release build, demo config copied to `target/demo/portfolio/` (never the user's real
  config). On Ny Teknik: *Add how much you own* → `12,4` units → Save: the line shows units, value and today's gain
  within a second, the percent never blanks. Change → `15000` kr → Save: units change to 15000 ÷ unit price.
  On the iShares (USD) fund: money appears once rates are in.
- [ ] **Step 6: Commit** — `Enter how much you own in the fund's header, and see it in kronor`

---

### Task 5: Money in the fund list, and the total

**Files:**
- Modify: `crates/app/src/fund_list.rs`, `crates/app/src/ui.rs`, `en.ftl`, `sv.ftl`

**Interfaces:**
- Consumes: `FundView::owned`, `Snapshot::portfolio`, `money` (Task 4).
- Produces: `pub(crate) fn total(ui: &mut Ui, p: &PortfolioView, base: Currency)` in `fund_list.rs`, drawn above the
  rows when `snap.portfolio` is `Some`.
- Rules:
  * Row: under the percent, right-aligned, `money(gain, base, true)` in the percent's colour (smaller, as the
    confidence line); stored marking as the percent's. No gain → nothing.
  * Total: `portfolio-title` left, `money(gain)` big right with `pct(change)` under it, both coloured by the gain;
    no gain → `money(value_then, false)` and no percent. When `covered < owned`, `portfolio-covered` under it in
    SECONDARY. A separator below.
- Texts: `portfolio-title` = Your funds today / Dina fonder i dag; `portfolio-covered` =
  { $covered } of { $owned } funds / { $covered } av { $owned } fonder.

- [ ] **Step 1: Write the failing test** — in `fund_list.rs` tests, extend `fund(..)` with an optional
  `OwnedView`, render with `list_frame`, and assert via `text_position` that `"+20\u{a0}kr"`
  is drawn (window language English, as in the other tests) for an owned fund with gain 20, and that a fund without `owned` draws no `kr`.
- [ ] **Step 2: Run it and watch it fail.**
- [ ] **Step 3: Implement the row money and `total`.**
- [ ] **Step 4: Run the tests and the three checks; demo check** that the total and *2 of 3 funds* show as sketched
  in the spec, in English and Swedish.
- [ ] **Step 5: Commit** — `Show today's gain in kronor in the fund list, with a total`

---

### Task 6: The amount in Settings → Funds, docs and screenshot

**Files:**
- Modify: `crates/app/src/settings.rs`, `crates/app/src/ui.rs`, `en.ftl`, `sv.ftl`, `docs/USER_GUIDE.md`,
  `docs/ARCHITECTURE.md`, `docs/ROADMAP.md`, `site/screenshot.png`

**Interfaces:**
- Consumes: `FundEntry::units`, `AmountKind`, `to_units` (Tasks 1, 4).
- Produces: `Draft::take_units(&mut self, isin: &Isin, units: Option<f64>)` (sets the units on the draft's
  document and on the listed fund entry, nothing else); `Settings::units_saved(&mut self, isin: &Isin,
  units: Option<f64>)` (calls it when open); `ui.rs` calls `units_saved` after a header Save.
- Rules: the fund form gets a row `settings-fund-units` with the number box (bound to `FundEntry::units`) and the
  units/kr choice; on Save with kr, `to_units` converts with the fund's `unit_price` from the snapshot before
  `check`; `NoPrice` shows `owned-no-price`. Settings' existing Save path needs no change: `engine.reload` applies
  units-only changes in place (Task 3).
- Texts: `settings-fund-units` = How much you own / Hur mycket du äger.

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn units_saved_elsewhere_join_the_draft() {
    // As `a_fund_added_elsewhere_joins_the_draft_and_keeps_its_edits`: load a draft, change refresh_seconds,
    // write units = 12.4 to the file through ConfigDocument, d.take_units(&isin, Some(12.4)).
    // d.save(): refresh_seconds kept, the fund's units == Some(12.4).
}
```

- [ ] **Step 2: Run it and watch it fail.**
- [ ] **Step 3: Implement `take_units`, `units_saved`, the form row and the wiring.**
- [ ] **Step 4: Docs.** USER_GUIDE: a "What you own" section (entering units or kr, where, what the list and total
  show, that the settings file then holds your amounts); ARCHITECTURE: `portfolio.rs`, `owned.rs`, the units-only
  reload; ROADMAP: Portfolio done. New `site/screenshot.png` from the demo config with amounts on two of three funds.
- [ ] **Step 5: Run the tests and the three checks; demo check** that Settings shows and saves the amount, in both
  languages, and that a header Save while Settings is open keeps Settings' unsaved edits.
- [ ] **Step 6: Commit** — `Enter how much you own in Settings, and document the portfolio`
