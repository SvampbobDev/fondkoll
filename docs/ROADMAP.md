# Fondkoll roadmap

Planned work in the order it should be done, most valuable for its effort first. Each item names where the work
goes (see [ARCHITECTURE.md](ARCHITECTURE.md)). Effort: **S** about a session, **M** a few sessions, **L** a stage of
its own.

## 1. Now: quick wins

* **CI on every push — S.** fmt, clippy and the tests run only when a release is built (`release.yml`), so a broken
  `master` shows up on release day. Add a workflow on push and pull request that runs the three checks every change
  must pass (`cargo fmt --check`, `clippy -D warnings`, `cargo test --workspace`) on `windows-latest`.
* **Weekly live source check — S.** Yahoo and Avanza are unofficial endpoints and the app's biggest outside risk; the
  six live tests (`#[ignore]`, e.g. `cargo test -p fondkoll-data live_yahoo -- --ignored`) are only run by hand. Run
  them on a weekly schedule in GitHub Actions, so a changed response format is found before users see missing data.
  Keep it to a handful of requests.
* **A log file — S.** Release builds use the Windows GUI subsystem and log only to stderr (`init_logging` in
  `app/src/main.rs`), so nothing is left to look at when something goes wrong for a user. Also write a rolling
  daily log to `<data_dir>/logs` (`tracing-appender`, a week kept), and add an "Open log folder" button to the
  Sources window. No secrets reach the log already (`Secret`, `http::redact_url`); keep it that way.
* **Show stored data at once — S.** At start the window stays empty until the first update has fetched NAVs, prices
  and bars: measured at 34 s before any estimate appeared, with the Accuracy tab saying "No final estimates yet"
  although 63 days were stored. Everything it then shows is already in the database. Before the first network call,
  load each fund's finals and tuning, last NAV, latest stored estimate and today's curve, publish that snapshot
  marked as from the last update, and let the first update replace it. `Engine::new`/`step`
  (`engine/src/engine.rs`), `update_accuracy` (`engine/src/engine/finals.rs`).

## 2. Next: an installable app

The installer and the config's location depend on each other, so they are one piece of work.

* **Windows installer — M.** Today Fondkoll is a single `.exe` downloaded from Releases and started from wherever
  it was saved. Ship an installer instead: a per-user install (no admin rights) under
  `%LOCALAPPDATA%\Programs\Fondkoll`, a Start menu shortcut, and an entry in *Installed apps* to uninstall it.
  `release.yml` builds it and attaches it next to the `.exe`, and the website's download button points to it.
  Watch for:
  * The in-app updater (`data/src/update.rs`) must keep working for installed copies, and also update the version
    *Installed apps* shows, or it goes stale after the first in-app update.
  * Code signing would remove the SmartScreen warning, but costs money; decide separately.
* **Config storage — S.** TOML stays: it is readable, Settings edits it without losing comments (`ConfigDocument`),
  and its funds and sources are easy to back up or copy. Three changes:
  * API keys entered in Settings are written into the file as plain `value`s. Keep them in Windows Credential
    Manager instead (the `keyring` crate), with the env variable still first.
  * The file is looked for in four places (`--config`, `FONDKOLL_CONFIG`, the current folder, `%APPDATA%\fondkoll`),
    which makes it easy to edit the wrong one. Keep `--config` and the env variable for development and otherwise
    use `%APPDATA%\fondkoll` only. A `fondkoll.toml` found next to the program is moved there once, not ignored.
  * A `version` key, so a later renamed or reshaped setting can be migrated when the file is read.

  `data/src/config.rs`, `data/src/config_doc.rs`, `config/fondkoll.example.toml`.

## 3. Then: features

* **Portfolio — M.** Enter units or amount held per fund; show today's estimated gain/loss in the base currency
  and a portfolio total. New `[[fund]] units` setting, a column in the overview and a total row. Before the UI work
  below, since it changes the overview that work reshapes.
* **A friendlier UI — L, in three parts.** The window is built for someone who knows the model: small grey text,
  dense rows of figures, terms like R², RMSE and exchange codes (XNAS), and a first start that opens on an empty
  list. Settle the visual direction first, then:
  * **First run — S.** A guided start that adds the first fund, instead of an empty list.
  * **Readability — M.** Larger type and more space, plain-language labels with the technical figures one click
    away.
  * **Layout — M.** A clearer overview and fund detail.

  Mostly `app/src/ui.rs` and `app/src/settings.rs`; update `docs/USER_GUIDE.md` and the website screenshot.

## 4. Measure before building

The estimates already track the NAVs closely on equity funds (a tracking error of about 0.3–0.5% on the test funds).
These items are only worth building if a measurement shows they help.

* **Fresher weights — S to measure, M to build.** FI and N-PORT holdings are 2–3 months old; Avanza's top holdings
  are often a month newer. The `scale` tuning already corrects most of the drift, and mixing two holdings lists of
  different dates has its own risks. First replay a few funds with the largest positions re-weighted from Avanza;
  build it only if the tracking error clearly drops.
* **Bond holdings — S to measure, M to build.** Map bonds to duration/currency-matched bond ETFs instead of leaving
  them untracked. Filings rarely carry the duration this needs. First check how much untracked bond weight the
  configured funds actually have.

## 5. When needed

* **Fix mappings from the UI — M.** From the Holdings tab, set a ticker override or alternative listing for a
  holding, written into `fondkoll.toml` through `ConfigDocument::set_mapping`. Today it takes a trip to Settings →
  Mappings (global) or the file (per fund).
* **Older past days — M.** Curves exist for days the app ran plus the replay window (`REPLAY_DAYS`); hourly bars
  could extend this to about two years at a coarser resolution. Low value: the History tab already has 10 years of
  NAVs, and US hourly bars start at :30, which fits 16:00 valuation points poorly.
* **More issuer holdings — M each.** SPDR, Vanguard and Xtrackers files, when a configured ETF or fund-of-funds
  needs one.
* **Morningstar NAVs (opt-in) — M.** Broadest coverage of non-Swedish share classes, but another unofficial source
  that can break or change its terms. Only when a fund can get no NAV from Avanza or Yahoo; off by default.

## Done

* Valuation point found automatically: weekly, each fund's past days are replayed at candidate valuation points and
  FX fixings and scored (R²) against the NAVs; the Accuracy tab suggests a clearly better one and applies it. A
  changed valuation point deletes the fund's old estimates so they are replayed.
* History tab: NAV chart over 1M–Max, compare funds, trailing returns with volatility and drawdown, past days'
  intraday curves against the published NAV; 10 years of NAVs fetched once per fund, curves stored by replays.
* Database retention: intraday estimates older than 30 days are thinned to one per 15 minutes.
* Fund ordering: move funds up/down in Settings → Funds; sort the overview by clicking a column.
* Settings for proxies and ADRs: a Mappings tab for country proxies, alternative listings and ticker overrides.
* Source health: a Sources window with each source's calls, failures, last answer and rate limits.
* Remember window state: size, position, selected fund and tab (`<data_dir>/window.ron`).
* Export: CSV of NAV history, intraday estimates and finals (History tab button, `--export`).
* Holdings table: a Holdings tab with every holding, its signal and move, filtered and sortable.
* Alerts: desktop notifications for large estimates and NAVs that differ from the estimate.
* Overshoot explained: mostly holdings drift since the filing (scale now weights recent days); Robur Technology
  also converts at the 16:00 London FX fixing (`fx_fixing`).
* Tuning history: finals replayed for 90 days (15-minute bars for about 12 weeks, hourly before).
* Confidence judges the tracking error relative to the fund's daily volatility.
* History: benchmarks (the fund's proxies and configured Yahoo symbols) from daily closes.
* History: compare funds in the base currency, converted with daily FX closes.
* Split `engine.rs` into one module per phase.
