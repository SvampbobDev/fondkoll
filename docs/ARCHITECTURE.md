# Fondkoll architecture

A map of the code for people (and agents) changing it. It says where things live and how they connect, so a change
can start in the right file.

## Crates

```
core   (fondkoll-core)    domain types and maths. No I/O, no async, no tokio. Reusable by a future server.
data   (fondkoll-data)    source traits, source adapters, HTTP plumbing, config, SQLite store.
engine (fondkoll-engine)  the update loop: turns holdings + prices + FX into estimates, records and tunes them.
app    (fondkoll)         the egui window, the settings window and the `--once`/`--export` CLI. The only binary.
```

Dependencies point one way: `app → engine → data → core`. The UI never talks to a data source directly, except
`app/src/lookup.rs`, which uses the Avanza client to search for funds (the quick search and the settings window).

## Threads and data flow

```
main thread (eframe)                       background thread (tokio runtime)
───────────────────                        ────────────────────────────────
FondkollApp::ui ── reads ── watch<Arc<Snapshot>> ◀── publish ── Engine::step (loop)
   Refresh button ── mpsc<Command> ─────────────────▶ wakes the loop
   Settings save  ── watch<(Arc<Config>, note)> ────▶ rebuilds Sources + Engine
```

* `engine/src/lib.rs`: `start()` spawns the thread and `run()`. `EngineHandle` gives the UI `snapshot()`,
  `refresh()`, `reload(cfg, note)` and `config()`; dropping it stops the engine.
* `run()` loops `Engine::step`, then sleeps until `Engine::next_run`: at once while there is more work (symbol
  resolution), `refresh_seconds` while a relevant market is open, otherwise until the next market open or valuation
  instant (at most `MAX_IDLE`). A config change cancels the step in progress and builds a new engine, unless it
  changes only how many units of a fund you own (`Config::same_except_units`): then `Engine::set_units` takes them
  in place, a snapshot is published at once and the step runs again, so saving an amount never blanks an estimate.
* The engine publishes an immutable `Snapshot` (`engine/src/view.rs`) after each phase and at the end of a step.
  **The UI reads the Snapshot.** To show something new, add it to `FundView`/`EngineStatus` and fill it in
  `Engine::snapshot` (`engine/src/engine.rs`).
* What you own: `[[fund]] units`. `core/src/portfolio.rs` (`position`, `total`) works out a holding's value at the
  official price the estimate is measured from (today's rate with the estimate's currency move taken back out) and
  today's gain (`base_return` of the live or stored estimate). `owned_view` and `portfolio_view` in `view.rs` fill
  `FundView::owned`, `FundView::unit_price` (one unit in the base currency, for amounts typed in money) and
  `Snapshot::portfolio`. A fund whose currency has no rate yet shows units only.
* The one exception is history, which is too large for every snapshot: the History tab (`app/src/history.rs`)
  reads the database through `Store::open_reader` (no migrations, `query_only`), caching results until
  `EngineStatus::last_update` changes. It needs the engine to have created the database first and retries if not.
* Updates run apart from the engine, on their own thread (`engine/src/updater.rs`, `Updater`), so a config reload
  keeps what they found. The UI reads `Updater::state()` and calls `check()` / `install()`.

## Updates

* `data/src/update.rs`: `GitHubReleases::latest` reads `/repos/<repo>/releases/latest` (drafts and pre-releases
  ignored), `Version` parses and orders `vX.Y.Z[-pre]`. The program for this platform is the asset
  `asset_name()` (`fondkoll-windows-x86_64.exe`); its SHA-256 comes from `<asset>.sha256` or GitHub's `digest`.
  Downloads must lie under `https://github.com/<repo>/releases/download/` and match the checksum.
* `install(exe, bytes)` writes `<exe>.new`, renames the running program to `<exe>.old` (Windows allows renaming a
  running program, not overwriting it) and moves the new one in; `remove_old` deletes `.old` at the next start.
* `Updater` checks 20 s after start and then daily, if `[update] check` is on. States: `Available` (with
  `installable`) → `Downloading` → `Ready`; `CheckFailed` stays quiet (hover on the version label), `Failed`
  (install) shows in the top bar. Debug builds only notify.
* `app/src/update.rs`: the top-bar notice (Update / What's new / Restart) and the clickable version label.
  Restart starts the program again from the path captured at start, with the same arguments, and closes this one.
* Publishing: create and publish a release on GitHub with a new tag `vX.Y.Z`. `.github/workflows/release.yml`
  then runs the tests in one `windows-latest` job and, in parallel, sets the workspace version from the tag and
  builds in another. Once both pass, a third (Linux) job attaches the exe and its `.sha256`, then the installer
  `fondkoll-setup-windows-x86_64.exe` and its `.sha256`. The tests reuse CI's cache from `master` (shared-key
  `checks`); the release saves no cache, since a cache made on a tag is visible to that tag alone. Until the exe
  is attached the app ignores the release; it always ignores pre-releases. `version` in `Cargo.toml` is what
  local builds report; after a release, set it to the released version (CI fails while it is older, so a local
  build is never offered an older release as an update).
* Installer: `installer/fondkoll.iss` (Inno Setup 6; the workflow installs it with Chocolatey if the runner lacks
  it). Per-user install in `%LOCALAPPDATA%\Programs\Fondkoll`, Start menu shortcut, uninstall entry
  `HKCU\…\Uninstall\SvampbobDev.Fondkoll_is1` (the `AppId` must never change). The in-app updater replaces
  `fondkoll.exe` in place, so `app/src/install.rs` sets that entry's `DisplayVersion` at start when the running
  program is the installed copy. Uninstalling keeps the config and data.
* Icon: drawn in `assets/icon/` (`fondkoll.svg`; `fondkoll-small.svg` is the cut for 16–32 px with a thicker ring;
  `fondkoll-mono.svg` is one colour). `fondkoll.ico` packs PNG renders of both at 16–256 px; `app/build.rs` embeds
  it in the exe with `winresource` (shortcuts, Explorer, Installed apps), `ui::run` sets `fondkoll-256.png` as the
  window icon, and the installer uses it as `SetupIconFile`. The website has copies as `site/icon.svg` and
  `site/favicon.ico`. After changing the SVGs, render them again and rebuild the `.ico` and the PNG.
* Checks: `.github/workflows/ci.yml` runs fmt, clippy and the tests on every push to `master` and every pull request
  (website and Markdown-only changes skipped). `.github/workflows/live.yml` runs the `#[ignore]`d live source tests
  every Monday, one at a time, and can be run by hand; the SEC test needs a `FONDKOLL_SEC_UA` repository secret and
  skips without one.

## One engine step

`Engine::step` (`engine/src/engine.rs`) runs these phases in order. Each phase is cheap when it has nothing to do.
The phases live in `engine/src/engine/`: `holdings.rs` (holdings, symbols), `navs.rs` (NAVs, regression, long
history), `prices.rs` (references, live prices), `estimates.rs` (estimates, backfill), `finals.rs` (finals,
accuracy), `valuation.rs` (testing valuation points) and `weights.rs` (newer weights for filings). `engine.rs` keeps the `Engine` struct, `Sources`, `step`, scheduling and the snapshot.

| Phase | What it does | Main helpers |
|---|---|---|
| `show_stored` | First step only, before any network call: loads each fund's last NAV, accuracy history and tested valuation points from the store and publishes, so the window shows the stored curve's last point (`FundView::stored_estimate`) until a live estimate replaces it. | `update_accuracy`, `load_valuation_fits` |
| `ensure_holdings` | Loads holdings from the store or the fund's holdings chain; re-checks daily. Funds-of-funds are looked through (depth `LOOK_THROUGH_DEPTH`). A filing (`SourceKind::Regulatory`) is fetched with Avanza's list of its largest holdings, kept inside it (`HoldingsSnapshot::refresh`); with `fresher_weights` on and the list newer, the fund uses `HoldingsSnapshot::reweighted` (before look-through). When a fund switches between the mix and the filing's own weights (`meta` `fresher_weights:<ISIN>`), its estimates of the last `REPLAY_DAYS` are deleted and replayed; older ones are kept (`engine/src/engine/weights.rs`). | `data::chain::HoldingsChain`, `FundState::set_snapshot` |
| `resolve_some` | Maps holdings (ISIN/CUSIP/…) to Yahoo symbols, largest weight first, a chunk per step. Results cached in `resolutions`. | `data::resolve`, `FundState::resolve_next` |
| `update_navs` | Fetches official NAVs (`NAV_HISTORY_DAYS`) via the fund's NAV chain. | `data::nav::NavChain` |
| `fit_models` | Fits the whole-fund ridge regression of NAV returns on proxies (`MIN_MODEL_OBS` days). | `core::regression` |
| `update_references` | Prices at the fund's last valuation instant `R`, stored in `reference_prices`. | `engine::pricing` |
| `poll_prices` | Latest quotes and FX for symbols whose market is open (Yahoo spark, batched). | `QuoteSource::latest` |
| `backfill` | Fills gaps in today's intraday series from bars, flagged `backfilled`. | `Engine::fetch_bars` |
| `record_finals` | The final estimate per valuation day: the last intraday point near the valuation instant, or a replay from bars (`REPLAY_DAYS` = 90): 15-minute bars as far back as Yahoo's `60d` spark range reaches (about 12 weeks, `INTRADAY_RANGE_DAYS`), hourly bars for older days. Replays also store the day's curve (an estimate per bar end) as backfilled intraday points; days already attempted are tracked in `meta` (`curve_checked:<ISIN>`). | `estimates_final`, `estimates_intraday` |
| `update_accuracy` | Matches finals with NAV returns (`engine::accuracy::settle`) and refits `Tuning`. | `engine/src/accuracy.rs` |
| `compute_estimates` | The live estimate per fund, stored as an intraday point. | `engine/src/model.rs` |
| `check_alerts` | Desktop alerts (`[alerts]`): an estimate past `estimate_move` %, once per fund and valuation window; a new NAV that differs from the final estimate by `nav_difference` %. Sent ones are kept in `meta` (`alert_move:`/`alert_nav:<ISIN>`). Each is an `Alert` (data, no text); the app's `AlertSink` words it in the window's language and shows it with notify-rust. | `engine/src/engine/alerts.rs` |
| `fit_valuation_points` | Once a week, one fund per step: replays the days 15-minute bars reach at each `Candidate` (16:00, close 18:00 and close 23:00 in the fund's time zone, with and without the 16:00 London fixing, plus the current setting), untuned, and scores each against the NAV returns (`core::ValuationFit`: R² on the days every candidate has, outliers dropped). Stored in `meta` (`valuation_fit:<ISIN>`); the Accuracy tab shows it and suggests a clearly better setting. | `engine/src/engine/valuation.rs`, `finals::ReplayStart` |
| `load_history` | Once per fund (one fund per step), fetches `HISTORY_YEARS` of NAVs for the history view; marks `nav_history:<ISIN>` in `meta`. | `NavChain` |
| `load_daily_bars` | Keeps daily closes (`1d` in `bars`) for the history view up to date, one symbol per step, once a day (`daily:<symbol>` in `meta`; after a failed fetch again in `DAILY_RETRY`): benchmarks (each fund's proxies and `benchmarks` from the config) and the USD rates of NAV, benchmark and base currencies (`Engine::daily_symbols`). A benchmark's currency is kept in `meta` (`daily_currency_key`). Today's still-moving bar is not stored; a listing's bars are dated on its exchange (`PriceHistory::trading_date`). | `QuoteSource::history`, `PriceHistory::daily_closes` |

## The estimate

Everything is measured from the fund's **previous valuation instant `R`**, not from each market's close. The
valuation point comes from config (`"16:00 Europe/Stockholm"` snapshot, or `"close 23:00 Europe/Stockholm"` = each
market's last close before that time); parsing and instant maths are in `core/src/valuation.rs`, calendars in
`data/src/calendar/`.

1. **Signals** (`engine/src/model.rs` + `engine/src/pricing.rs`). Each holding gets the best signal: own listing
   traded since `R` (`Live`) → `Closed` if its market stays shut until the next valuation instant (a holiday: the NAV
   keeps its last close, and the residual's country model uses FX only for such a country) → ADR/GDR (`AltListing`,
   from `config/alt_listings.toml`) → country proxy while its
   market is closed (`Proxy`, from `config/proxies.toml`) → `Closed` (flat, and known to be: the market's
   calendar shows no session since `R`) → `Stale` (flat, though the market has traded) → `Untracked` (no listing).
2. **Sum** (`core/src/estimate.rs`, `Estimate::compute`). Contribution = `w · ((1+r)(1+fx) − 1)`; hedged share
   classes drop the FX term. A fund with `fx_fixing` (`core::FxFixing`, e.g. WM/Reuters `16:00 Europe/London`) measures
   `fx` from the last fixing at or before `R`, and stops at the next fixing once it has passed (`model::FxFix`; live
   rates from `Engine::update_fx_fixes`, replays from their bars). Coverage = weight with a `Live`/`AltListing`/`Proxy`/`Cash`/`Closed` signal.
3. **Residual**. Untracked holdings plus the undisclosed weight are modelled by the fund regression when its R² is
   good enough, otherwise by country proxies weighted by the residual's country mix.
4. **Tuning** (`engine/src/accuracy.rs`, `Tuning::from_finals`), from past finals vs. NAVs:
   * `scale`: fund-wide multiplier on the estimate (Bayesian slope, prior 1). Mostly corrects holdings that have
     drifted since the filing, so recent days weigh more (half-life `TE_HALF_LIFE`).
   * `residual_beta`: multiplier on the modelled part, weighted the same way.
   * `tracking_error`: EWMA RMSE of the error; drives the "typical error" band.
   * `daily_volatility`: EWMA RMS of the published returns on the same days. `relative_error()` = tracking error ÷
     volatility drives confidence, so a volatile fund is not marked down for errors that are small next to its moves.
5. **Confidence** (`core/src/confidence.rs`): coverage + residual quality, live share, holdings age, relative
   error (the tracking factor halves at 0.5), missing FX → a 0–1 score and Low/Medium/High. `data_score` is the same without the tracking factor;
   it is what estimates store as `confidence`, and the typical error band is the tracking error × the finals' mean
   `data_score` ÷ today's (so the track record is not counted twice).

## Storage

SQLite at `<data_dir>/fondkoll.sqlite` (`data/src/store.rs`, WAL). Tables: `resolutions`, `holdings_snapshots`
(JSON), `symbols`, `bars`, `navs`, `reference_prices`, `estimates_intraday`, `estimates_final`, `meta`
(key/value facts the engine remembers between runs).

A fund's stored estimates are measured from its valuation instants, so when its valuation point or FX fixing differs
from the last run (`meta` `valuation:<ISIN>`), `Engine::new` deletes its intraday and final estimates
(`Store::delete_estimates`) and they are replayed with the new setting.

Retention: `reference_prices` are pruned after `REFERENCE_RETENTION`; once a day `Engine::thin_intraday` keeps one
`estimates_intraday` point per fund and 15 minutes (the last in each slot) for points older than `INTRADAY_FULL_DAYS`
(30), which leaves curves, finals and replays unchanged.

**Source health** (`engine/src/health.rs`): every source in `Sources` is wrapped in `Watched`, which records each
call's outcome in the shared `HealthLog` (not found and not covered count as answers; `DataError::RateLimited` is
flagged). The snapshot copies it into `EngineStatus::sources`. Error texts are safe to show: `DataError` redacts
credential query parameters (`http::redact_url`).

The window keeps its size, position, selected fund, tab and fund-list order in `<data_dir>/window.ron` (eframe `persistence`,
`FondkollApp::save` and `UiState` in `app/src/ui.rs`; egui's own memory, such as open sections, is kept there too).

Schema changes: **append** a new SQL string to `MIGRATIONS`; never edit an existing one. `schema_version` is the
number of migrations applied. Add the column to the matching struct (`IntradayPoint`, `FinalEstimate`) and to the
`put_*`/read functions.

## Config

* `data/src/config.rs`: `Config` (serde from `fondkoll.toml`), `validate()`, `Config::locate()` (explicit path →
  `FONDKOLL_CONFIG` → `Config::default_path()`, `%APPDATA%\fondkoll\fondkoll.toml`). `move_legacy_config`
  (`config_doc.rs`, called from `app/src/main.rs` in release builds) moves a `fondkoll.toml` next to the program
  there once, making relative folders absolute and renaming the old file to `fondkoll.toml.moved`.
* Bundled defaults compiled in with `include_str!`: `config/proxies.toml`, `config/alt_listings.toml`,
  `config/markets.toml`; users extend them from `fondkoll.toml` or a `markets.toml` next to it.
* `data/src/config_doc.rs`: `ConfigDocument` edits the file with `toml_edit` (keeps comments), validates by parsing
  the result as a `Config`, writes atomically, and adds `version = CONFIG_VERSION` (a file from a newer version is
  refused; migrate older ones in `Config::load` when the format changes). Used by the settings window.
* `data/src/secrets.rs`: API keys for the config in its normal place live in Windows Credential Manager
  (`keyring`, service `fondkoll`); `Config::credentials` resolves environment → file `value` → store, and
  `move_values_to_store` moves file values there at start (`app/src/main.rs`) and on every Settings save. A config
  used with `--config`/`FONDKOLL_CONFIG` keeps its keys in the file, so tests never touch the shared store.
* `language`: `"en"` (default) or `"sv"`, the window's language (Settings → General).
* `benchmarks`: Yahoo symbols offered in the History tab (Settings → General).
* `[alerts]`: `estimate_move` and `nav_difference` thresholds in percent; unset is off (Settings → General).
* `[update]`: `check` (default on) and `repo` (`DEFAULT_UPDATE_REPO`). Read once at start, not on reload.
* Credentials (`[api]`) are `{ env = "...", value = "..." }`; the env var wins. Held as `Secret`, never logged.
  The SEC User-Agent must come from config/env only.

## Data sources

All behind traits in `data/src/traits.rs`; registered in `Sources::from_config` (`engine/src/engine.rs`).

| Kind | Trait | Implementations (id) | Chain |
|---|---|---|---|
| Holdings | `HoldingsSource` | `fi_se`, `sec_nport`, `manual`, `avanza` (+ `proxy`, handled by the engine) | `HoldingsChain` (`data/src/chain.rs`) |
| NAV | `NavSource` | `avanza`, `yahoo`, `manual` | `NavChain` (`data/src/nav/mod.rs`) |
| Symbols | `SymbolResolver` | Yahoo search, OpenFIGI (`data/src/resolve/`) | tried in order |
| Prices, FX | `QuoteSource`, `FxSource` | Yahoo (`data/src/yahoo.rs`) | single |
| Calendars | `MarketCalendar` | `TomlCalendar` | single |

Per fund, the order comes from `holdings`/`nav` in the fund's config or `[defaults]`. An entry may carry a
parameter (`"yahoo:0P0000XXXX.ST"`), passed to the source like a `source_keys` entry. HTTP helpers
(`client`, `RateLimiter`, `send_with_retry`) are in `data/src/http.rs`.

## UI

* `app/src/theme.rs`: the look. Every colour (`BACKGROUND`, `SURFACE`, `UP`, `DOWN`, `ACCENT`…), text size and the font
  (Bahnschrift, read from the Windows fonts folder at start, egui's default if missing), applied to egui's style once
  (`apply`). Other modules use these names, never literal colours. `semibold` sets Bahnschrift's weight.
* `app/src/fund_list.rs`: the left panel: one row per fund (`show`), its order (`ListOrder`: config, today's move,
  name; `ordered`) and which fund is shown (`selected`: the remembered one, else the first listed).
* `app/src/i18n.rs` and `app/i18n/en.ftl`, `sv.ftl`: every text in the window, as Fluent messages. `t!("id", var =
  value)` looks one up in the language in use (`Language`, set from `Config::language` each frame); `t_in!(lang, …)`
  in a given one, for tests. Message ids are literals, so a test can find each one in the sources; another checks
  that both files have the same messages and variables. Engine texts (problems, activity, `FundView::problem`, the
  residual's method, holdings source labels) and logs stay English.
* `app/src/locale.rs`: numbers, percentages, dates and times in the language in use (`num`, `pct` signed, `share`
  unsigned, `time`, `day_time`, `weekday_date`, `long_date`, `ago`…; each with an `_in(lang, …)` variant). Swedish
  uses a decimal comma and a no-break space before %.
* `app/src/ui.rs`: `FondkollApp` — the top bar (`top_bar`; activity, next update and open markets in the hover of
  "Updated …", problems in a window behind a warning mark), the fund list panel, and the fund detail over four tabs:
  **Today** (intraday `chart` on `chart::TimeChart`, *What moved it most*, the breakdowns behind *How is this worked
  out?*), **What it owns**, **History** and **How accurate**. It also words desktop alerts (`alert_text_in`): the
  engine sends `Alert::EstimateMove` and `Alert::NavDiffers` as data.
* `app/src/chart.rs`: what every chart shares. `TimeChart` wraps `egui_plot::Plot`: Ctrl + scroll or pinch zooms x
  and dragging moves it, kept within the data and a minimum span (`clamp_view`); y fits the visible lines (`fit_y`);
  round time, date, index and percent steps and labels (`time_marks`, `date_marks`, `pct_step`…); a snapping hover
  popup, Reset, a one-time zoom hint and a legend row under the plot. Charts with the same `link` share zoom and
  hover. The zoom state lives in egui's memory under the chart's id, so a new id (fund, range, day) starts unzoomed.
* `app/src/header.rs`: the fund's header in plain sentences (the move since the last official price, how sure, the
  typical error, when the next official price is set, the currency effect), with the technical details (coverage,
  score, tracking error, holdings, index model) behind *How is this worked out?*.
* `app/src/accuracy.rs`: the How accurate tab — one opening sentence, a better valuation point to use, charts and
  table of finals vs. official prices, and the statistics and valuation-point test behind a disclosure.
* `app/src/holdings.rs`: the What it owns tab — every holding of today's estimate (`EstimateView::holdings`, one
  `HoldingView` each, largest weight first) with symbol, signal and move; filtered by text and signal, sorted by
  clicking a column (`rows`). The Today tab's contributors are `EstimateView::top_contributors`.
* `app/src/history.rs`: the History tab — NAV chart over a range with other funds to compare, trailing returns
  (maths in `core/src/series.rs`: `Period`, `period_return`, `rebase`, `stats`), and past days' intraday curves
  against the published NAV (windows from `AccuracyView::windows`). Funds can be shown in their NAV currency or
  all in the base currency, converted at each day's close from the stored daily USD rates (`series::cross_rate`,
  `series::convert`). Benchmarks (dashed) come from the same stored daily closes.
* `data/src/export.rs`: CSV export of every fund's NAVs, intraday estimates and finals (`navs.csv`, `intraday.csv`,
  `finals.csv`; returns as fractions, UTC times). Used by `--export` and the History tab's "Export CSV…" button
  (a new folder under Downloads).
* `app/src/settings.rs`: the Settings window (Funds, General, Data sources, Symbol mappings, API keys; Symbol mappings edits
  `country_proxies`, `alt_listings` and `ticker_overrides` through `ConfigDocument::set_mapping`; the Funds tab's ↑/↓ write the
  `[[fund]]` order through `ConfigDocument::order_funds`). Edits a `Draft`, saves through
  `ConfigDocument`, then `EngineHandle::reload`.
* `app/src/lookup.rs`: background Avanza search for "Add a fund", suggests a valuation point.
* `app/src/quick_add.rs`: the quick fund search, *Which fund do you own?*: in the middle of the window while the
  config has no funds (the fund list is hidden), and in the Add fund window from the top bar. Searches half a second
  after typing stops (`due_query`, only the latest query once the previous request is done); a picked fund is saved
  in one step by `add_fund` (`ConfigDocument::upsert_fund` + `save`, nothing written if its ISIN is listed), then
  `EngineHandle::reload`. Returns a `QuickAddEvent` that `ui.rs` acts on (select the fund, or open Settings on the
  manual form).
* `app/src/owned.rs`: how much of a fund you own: the line in the fund's header (*You own 12,4 units · 15 760 kr ·
  +233 kr today*) and its edit row (`AmountEdit`), typed as units or money (`to_units`), saved by `save_units`
  (`ConfigDocument::set_units`, then `EngineHandle::reload`, taken in place). `Settings::units_saved` brings the new
  amount into an open Settings window. The fund list's total is `fund_list::total`.
* `app/src/sources.rs`: the Sources window (the top bar's sources dot): per source and role, calls, failures, last answer
  and last failure, from `EngineStatus::sources`.
* `app/src/main.rs`: argument parsing, config loading, `--once`, `--export <folder>`.
* `app/src/logging.rs`: logging to stderr (`FONDKOLL_LOG`, default `info`) and, for the window app, a daily file in
  `<data_dir>/logs` (about a week kept), panics included; `open_folder` for the Sources window's button.

## Recipes

**New holdings source.** Add `data/src/holdings/<name>.rs` implementing `HoldingsSource` (return `Ok(None)` when the
fund isn't covered), export it from `holdings/mod.rs`, register it in `Sources::from_config` (wrapped in
`health::Watched` like the others, so the Sources window shows it), list it in the default
order (`Config` defaults and `config/fondkoll.example.toml`) and in `HOLDINGS_SOURCES` in `app/src/settings.rs`.
Test against a recorded fixture in `crates/data/tests/fixtures/` with `wiremock`; put a live check behind
`#[ignore]`.

**New NAV source.** Same, in `data/src/nav/`, implementing `NavSource`, added to the `NavChain` in
`Sources::from_config` and to `NAV_SOURCES` in `settings.rs`. List new sources in `docs/USER_GUIDE.md` too.

**New value in the UI.** Compute it in the engine, add a field to the view type in `engine/src/view.rs`, fill it in
`Engine::snapshot`, draw it in `app/src/ui.rs`, and explain it in `docs/USER_GUIDE.md`.

**New UI text.** Add the message to both `crates/app/i18n/en.ftl` and `sv.ftl` (the same id and variables; a test
fails otherwise), and show it with `t!("id", var = value)`, the id written out as a literal. Pass numbers, dates and
times through `locale` (`pct`, `share`, `weekday_date`…), not `format!`, so they follow the language. Plain words
first: *official price*, not NAV; the technical terms go behind *How is this worked out?*.

**New config setting.** Field on `Config`/`FundConfig` (+ `validate`), setter on `ConfigDocument`/`FundEntry`
(`config_doc.rs`), control in the matching settings tab, a line in `config/fondkoll.example.toml` and in `docs/USER_GUIDE.md`.

**New stored value.** New migration in `MIGRATIONS`, struct field, `put_*`/read changes, a store test.
