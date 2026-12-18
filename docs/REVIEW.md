# Whole-codebase review

A review of Fondkoll as it stood on 2026-12-18 (`claude/codebase-review-796ded`, branched from master at `3bbd070`), by
someone new to the code. Every crate (`core`, `data`, `engine`, `app`), the bundled tables in `config/`, the i18n files,
the workflows and the docs were read. The findings are judged by what an ordinary fund saver running the app would
get. The workspace tests passed before the review (`cargo test --workspace`).

Severity: **Critical** gives wrong numbers or loses data for most users; **Important** gives wrong numbers for some
users or soon will; **Minor** is a small error, a rough edge or a speed cost; **Clean-up** changes nothing a user sees.
Effort is rough: S is under an hour, M a few hours, L a day or more.

## Summary

No Critical findings. The model, the valuation timing and the storage are careful and well tested. Two findings change
numbers users see:

1. **I1** A holding whose market is closed for a holiday is priced from a proxy (a US-listed ETF or a future), so the
   estimate includes a move the fund's NAV for that day will not have. The move is then counted again the day the
   market reopens.
2. **I2** The Shanghai and Shenzhen holiday dates run out at the end of 2026. From 1 January 2027 Chinese holdings are
   shown as stale, not closed, on holidays, which lowers coverage and confidence and, through I1, adds a proxy move.

The rest is minor: a manual-NAV parsing trap, a few data-freshness and retry gaps, the workspace version, some
per-frame and per-publish costs, and some dead code and stale comments.

## Status

Every finding is fixed on the review branch, each behaviour change with a test except M6 (a timeout) and M7 (a CI
check, run by hand; it caught v0.8.0, so the version is 0.8.0 since `d4be6e4`).

| Commit    | Findings  |
|-----------|-----------|
| `fbdd315` | I2 (the 2027 Shanghai/Shenzhen dates match the State Council schedule of 5 Nov 2026 as reported; Taiwan's stay provisional) |
| `ed99a4b` | I1        |
| `22a2b95` | M1, M10   |
| `4007751` | M2, M3, M4 |
| `4d7994e` | M5, M6, M7 |
| `bf052f6` | M8        |
| `442ec25` | M9        |
| `2769e3e` | C1, C2    |
| `81252ac` | C3        |
| `b23f518` | C4, C5 (the `valuation.rs` date and the `calendar` doc were already fixed with M10 and I2) |

## Critical

None.

## Important

### I1. Proxies are used for holdings whose market stays closed until after the next valuation

* **Where:** `crates/engine/src/model.rs:138-145` (`ModelContext::choose`), and the residual's country model,
  `model.rs:236-248` (`country_model` → `best_proxy`).
* **What is wrong:** When a holding's own listing has not traded since the reference `R`, `choose` takes the live
  country proxy first and only falls back to `Closed` when no proxy is live. The test
  `live_proxy_beats_closed_market` (`model.rs:725`) makes this deliberate. That is right overnight and at weekends,
  when the market opens before the fund's next valuation instant and the proxy predicts the move. It is wrong when
  the market stays closed past the next valuation instant: on a holiday the fund's NAV values the holding at its last
  close, so the move is not in that day's NAV. The proxy lists mix local indices with instruments that trade through
  the local holiday (`config/proxies.toml`: `NIY=F` and `EWJ` for Japan, `MCHI` for China, `EWY` for Korea, `EWT`
  for Taiwan). When the market reopens, the holding's own price is measured from the pre-holiday close, so the same
  move is counted a second time in the next day's estimate.
* **What a user notices:** A Swedish global or emerging-markets fund with 20-30 % Asia shows an estimate that is off by
  the proxy's move during Golden Week, Lunar New Year or China's National Day week (up to a week). The error is about
  0.2-0.5 percentage points a day. The day after, the error goes the other way. Those days also feed the tuning
  (scale, residual beta, tracking error) with errors the model did not make.
* **Fix:** Give `ModelContext` the fund's next valuation instant after `R`. It is already computed by
  `FundState::valuation_window`, and for replays it is the instant of the day being replayed. Treat a listing as
  `Closed` when its market is closed at `R` and does not open before that instant, ahead of trying a proxy. In
  `country_model`, use 0 % for countries whose markets do not open before it. Test-first: a fixture with a Tokyo
  holiday between `R` and the next valuation (Closed, not Proxy), and the existing weekend case unchanged (Proxy).
  **Effort: M.**

### I2. Holiday calendars for lunar-calendar markets run out, and nothing notices

* **Where:** `config/markets.toml:343-354` (`XSHG`, and `XSHE` through `same_as`); `config/markets.toml:318` and
  `:338` (`XTAI`, `XKRX`); `crates/data/src/calendar/mod.rs:293-297` (`TomlCalendar::holidays_known`).
* **What is wrong:**
  * Shanghai/Shenzhen list 2026 dates only. 2027 starts in two weeks, with New Year on 1 January and Spring Festival
    around 5-11 February.
  * Taiwan and Korea already carry provisional 2027 dates but still say `holidays_through = 2026`.
  * `holidays_known` is the only reader of `holidays_through`, and only tests call it. The engine never checks whether
    a year is covered, though the module comment (`calendar/mod.rs:8-11`) says callers should.
  * No test fails when the bundled data expires.
* **What a user notices:** On Chinese holidays in 2027, A-share holdings (and Chinese-listed funds' own valuation days,
  where the calendar is XSHG) are treated as trading days: the holdings show as *Stale* instead of *Closed*, coverage
  and confidence drop, polling continues, and with I1 the `MCHI` move is added to the estimate. The same will happen
  to Taiwan and Korea from 2028, and to Tokyo, Hong Kong and NZX (data through 2027) from 2028.
* **Fix:**
  1. Add the 2027 SSE/SZSE dates, marked provisional like the others until the exchanges publish them.
  2. Set `holidays_through = 2027` where 2027 dates exist.
  3. Add a test over the bundled file that fails when any market's `holidays_through` is earlier than the current
     year. CI and the weekly live job would then fail in January, as a reminder.
  4. Optionally, use `holidays_known` in `closed_since_r` so that a year without data falls back on quote freshness
     (as documented) instead of on an empty holiday list.

  **Effort: S** for the data and the test, **M** with item 4.

## Minor

### M1. Manual NAV CSV: a Swedish decimal comma breaks parsing with a confusing error

* **Where:** `crates/data/src/nav/manual.rs:36`.
* **What is wrong:** Each line is split on both `,` and `;`. A file exported by Swedish Excel,
  `2026-12-10;123,45`, becomes three columns, and the third is read as a currency.
* **What a user notices:** `line 1: bad currency '45'`, which does not point at the real cause.
* **Fix:** Pick the separator per file: `;` if the header or first line has one, else `,`. When the separator is `;`,
  accept a decimal comma. Add a test. **Effort: S.**

### M2. Daily closes for markets that open before midnight UTC get the previous day's date

* **Where:** `crates/data/src/types.rs:177` (`PriceHistory::daily_closes`), and the same heuristic in
  `crates/engine/src/engine/navs.rs:249`.
* **What is wrong:** A daily bar's date is taken as `(ts + 2 h)` in UTC. NZX opens at 10:00 NZDT, 21:00 UTC the day
  before, so `^NZ50` and NZ listings land on the wrong date. Today's still-moving bar is also kept as if it were
  yesterday's.
* **What a user notices:** On the History tab, NZ benchmarks are shifted by a day, and a provisional close is stored.
  Only NZ-heavy users are affected.
* **Fix:** Date a bar in its exchange's time zone (`exchanges::by_yahoo_symbol` → `tz`), falling back to the current
  heuristic. **Effort: S.**

### M3. The proxy regression asks for more history than it gets

* **Where:** `crates/engine/src/engine/navs.rs:276-281` (`fit_model`), and `crates/data/src/yahoo.rs:356-362`.
* **What is wrong:** NAVs are kept for 400 days (`NAV_HISTORY_DAYS`), and `fit_model` asks `recent(…, days, H1)` with
  `days` ≈ 405. `recent` maps anything over 93 days to Yahoo's `1y` range.
* **What a user notices:** The oldest ~5 weeks of NAVs never have proxy returns, so the model of a fund without
  holdings is fitted on fewer days than intended, with nothing said. The effect on the numbers is small.
* **Fix:** Fetch with `history()` over the NAV date range, or add a `2y` range to `recent`. **Effort: S.**

### M4. A failed daily-close fetch is not retried until the next day

* **Where:** `crates/engine/src/engine/navs.rs:222`.
* **What is wrong:** `daily_checked` is set before the fetch, so one transient Yahoo error (429, timeout) skips the
  symbol for the rest of the day unless the app restarts.
* **What a user notices:** A benchmark or FX line on the History tab ends a day early.
* **Fix:** Record the check only on success, with a short retry delay after an error, the way `FX_FIX_RETRY`
  works. **Effort: S.**

### M5. FI holdings: a failed download of a new quarter drops the previous quarter

* **Where:** `crates/data/src/holdings/fi_se.rs:514-515` (`FiSwedenSource::index`).
* **What is wrong:** A failed *listing* refresh keeps the old index, but when the listing names a new quarter and its
  zip download or index build fails, `?` returns the error even though the previous index is still in memory.
* **What a user notices:** Swedish funds fall through to Avanza's top holdings, with lower disclosed weight and lower
  confidence, until the download succeeds.
* **Fix:** On a download or build error, log it and return `st.index` when there is one. **Effort: S.**

### M6. Program updates use the 60-second total HTTP timeout

* **Where:** `crates/data/src/http.rs:21`, used by `crates/data/src/update.rs:293`.
* **What is wrong:** The client's `timeout(60 s)` covers the whole download of the ~20 MB executable.
* **What a user notices:** On a connection slower than about 3 Mbit/s, "Install update" always fails with a timeout.
* **Fix:** Give the asset request its own longer timeout (`RequestBuilder::timeout`, e.g. 10 minutes). The connect
  timeout stays. **Effort: S.**

### M7. The workspace version is 0.2.0 while releases are at v0.7.0

* **Where:** `Cargo.toml:6`; `.github/workflows/release.yml` rewrites it from the tag at build time.
* **What is wrong:** Anyone who builds from source, as the README describes, runs a program that calls itself 0.2.0.
* **What a user notices:** The log and `--once` show 0.2.0. The update check offers v0.7.0 as new even when the local
  build is newer, and installing it replaces newer code with older code.
* **Fix:** Bump `version` in `Cargo.toml` to the latest release, and bump it with each release (or check in CI that
  it is not older than the latest tag). **Effort: S.**

### M8. Each published snapshot re-reads every fund's intraday series from SQLite

* **Where:** `crates/engine/src/engine.rs:423-471` (`Engine::snapshot`).
* **What is wrong:** `snapshot()` runs one `store.intraday(…)` query per fund and clones `finals` and `windows`. It is
  called several times per step: after the step, on each `set_activity`, and on unit changes.
* **What a user notices:** Nothing with a few funds. With 20+ funds and several days of 1-minute points, each step
  spends noticeable time on the database, and memory churns.
* **Fix:** Keep each fund's series since `R` in `FundState`, append the new point in `compute_estimates`, reload it
  only after a backfill or a new `R`, and share `finals` and `windows` behind an `Arc`. **Effort: M.**

### M9. The History tab converts and clones every series on every frame

* **Where:** `crates/app/src/history.rs:166-176` and `:325-356` (`HistoryView::show`, `shown`).
* **What is wrong:** The cached NAV and benchmark series are cloned each frame, and with *base currency* on they are
  converted again through `cross_rate` and `convert`. That is years of daily points times each compared fund and
  benchmark, at up to 60 frames a second while the pointer moves.
* **What a user notices:** Higher CPU use while the History tab is open with several comparisons. It is not visible
  on a fast machine.
* **Fix:** Cache the `Vec<Shown>`, keyed by fund, range, `in_base`, `compare`, `benchmarks` and `loaded_for`.
  **Effort: S.**

### M10. FX fixings are assumed on every weekday

* **Where:** `crates/core/src/valuation.rs:177-180` (`FxFixing::weekday`).
* **What is wrong:** WM/Reuters publishes no fixings on 25 December and 1 January, yet `at_or_before` and `after`
  return those days.
* **What a user notices:** For funds with `fx_fixing`, the estimate on those days uses FX from a thin holiday market as
  if it were a fixing. The effect is small, two days a year.
* **Fix:** Skip 25 Dec and 1 Jan in `weekday`, and add a test. **Effort: S.**

## Clean-up

### C1. Code nothing uses outside tests

* `Store::prune_bars`: `crates/data/src/store.rs:361`. Only daily bars are stored, so nothing needs pruning.
* `CompositeResolver::with_policy`: `crates/data/src/resolve/mod.rs:134`.
* `TomlCalendar::is_holiday`: `crates/data/src/calendar/mod.rs:283`.
* `CountryProxies::all_symbols`: `crates/data/src/config.rs:327`.
* `Estimate::by_country`: `crates/core/src/estimate.rs:262`. The engine builds its own region buckets.
* `Period::label`: `crates/core/src/series.rs:98`. The UI uses its translated `period_name`.
* `EngineHandle::shutdown`: `crates/engine/src/lib.rs:99`. The app relies on `Drop`, and `docs/ARCHITECTURE.md:29`
  lists `shutdown()` as part of the handle.
* `status_label`: `crates/engine/src/engine.rs:565`, a public wrapper of `SignalStatus::label`. Only
  `status_summary` uses it.

**Fix:** Remove each (or make it `#[cfg(test)]` where a test needs it), and update ARCHITECTURE. **Effort: S.**

### C2. Unused dependency

* `chrono-tz` in `crates/app/Cargo.toml`: nothing in `crates/app/src` uses it.
* All other dependencies of every crate are used, and every `[workspace.dependencies]` entry is used by some crate.

**Effort: S.**

### C3. Two copies of the fallback-chain logic

* **Where:** `crates/data/src/chain.rs` (holdings) and `crates/data/src/nav/mod.rs` (NAVs).
* **What is wrong:**
  * Both crates hold the same try-in-order and record-attempts loop.
  * `NavChain` reports success with the holdings-specific `AttemptOutcome::Found { holdings: navs.len(),
    disclosed_weight: 1.0 }` (`nav/mod.rs:88`).
  * The engine formats the attempts twice, with different words for the same case:
    `engine/holdings.rs:86` says "unknown source", and `engine/navs.rs:53` says "not configured".
* **Fix:** One generic chain over a small trait, an outcome that fits both, and one formatter. **Effort: M.**

### C4. Misplaced doc comments

* `crates/engine/src/engine.rs:90`: "Longest sleep while nothing is open." sits on `FX_FIX_DELAY`, and `MAX_IDLE` has
  no doc comment.
* `crates/engine/src/engine.rs:528-530`: three stacked comments above `bar_ends`, and only the last one describes it.
* `crates/engine/src/engine/valuation.rs:52-57`: the doc of `fit_valuation_points` sits above `load_valuation_fits`.

**Effort: S.**

### C5. Comments and docs that no longer match the code

* `crates/core/src/confidence.rs:3`: "stage 6 calibrates them". The tuning in `engine/accuracy.rs` does this, and
  "stages" are from the original plan.
* `crates/data/src/resolve/mod.rs:41`: "SQLite from stage 3".
* `crates/data/src/config.rs:6-8`: the lookup order lists `./fondkoll.toml`, but `Config::locate` (`config.rs:391`)
  checks only `--config`, `FONDKOLL_CONFIG` and the platform directory.
* `crates/core/src/valuation.rs:241`: "Friday 12 Dec 2026" for the instant `2026-12-11T22:00Z` (Friday is the 11th).
* `crates/data/src/calendar/mod.rs:8-11`: says callers rely on data freshness when the holidays are unknown. None do
  (see I2).

**Effort: S.**

## Tests

* Coverage is good where it matters most: estimate maths, FX, valuation points, regression, settle and fold, replay,
  store migrations, HTTP sources against recorded fixtures, and i18n parity. No test was found that passes for no
  reason.
* Gaps the findings above would close:
  * a holiday between `R` and the next valuation (I1);
  * the bundled calendar data expiring (I2);
  * a semicolon CSV with decimal commas (M1);
  * an NZ daily bar (M2);
  * FI serving the previous quarter when a new zip fails (M5).
* The live tests (`live.yml`, weekly) are the only check that Yahoo, Avanza, FI and SEC still answer as the fixtures
  say. That is fine for unofficial endpoints.

## Strengths worth keeping

* `core` really is pure: no I/O, no async, and every function is tested with hand-checked numbers.
* Valuation timing (snapshot vs market-close valuation points, FX fixings, stale vs closed vs live) is explicit and
  modelled, not approximated.
* Sources degrade as documented:
  * Yahoo batches split on 422 and treat 404 as missing;
  * chains record why each source was skipped;
  * a failed refresh keeps the last good data.
* Credentials are held as `Secret`, redacted from errors, and never logged.
* SQLite migrations are append-only, numbered, and tested to run once.
* Config saves keep the user's comments and write atomically.
* Every window text exists in both languages, enforced by a test that also checks variables.
