# Fondkoll roadmap

Planned work in the order it should be done, most valuable for its effort first. Each item names where the work
goes (see [ARCHITECTURE.md](ARCHITECTURE.md)). Effort: **S** about a session, **M** a few sessions, **L** a stage of
its own.

## 1. Next: features

* **A friendlier UI — L, in stages** (design: `docs/superpowers/specs/2026-12-15-ui-redesign-design.md`). For
  regular fund savers who found the app on the website: plain by default, the technical figures one click away.
  * **Look and layout — done.** The website's dark colours and Bahnschrift, the funds listed down the left beside the
    chosen fund, a slim top bar.
  * **Plain language and Swedish — done.** Plain wording (*official price* for NAV, *Quite sure* for High
    confidence), the technical figures behind *How is this worked out?*, every window text in `en.ftl` and `sv.ftl`,
    English by default and Swedish in Settings → General.
  * **First start — done.** With no funds the window asks *Which fund do you own?*; picking a result adds and saves
    the fund. Add fund in the top bar opens the same search.
* **Portfolio — done** (design: `docs/superpowers/specs/2026-12-16-portfolio-design.md`). Enter how much you own of
  a fund, as units or kr, in its header or in Settings → Funds (`[[fund]] units`); the header, the fund list and a
  total at the top of the list show today's gain or loss in your currency.
* **Better charts — done** (design: `docs/superpowers/specs/2026-12-17-better-charts-design.md`). Every chart
  zooms with Ctrl + scroll or pinch and moves when dragged, within its data, with round time, date and percent
  labels, a hover popup and the legend under the chart. Today's line starts after the valuation point instead of at
  yesterday's final estimate, and the How accurate chart has its percent labels back.
* **Portfolio in the chosen currency — S.** Show the portfolio's amounts (holding value, today's gain or loss, the
  total, and the units-or-amount entry) in the currency picked in Settings → General → *Show results in*, not
  always in Swedish kronor. The amounts already take the fund's `base_currency` (`fund_list.rs`, `header.rs`,
  `owned.rs`, `locale::money`), so first find where kr still shows with another currency chosen (for example an
  amount entered or stored in kr, or a value not converted after the setting changes) and fix those paths.

## 2. Measure before building

The estimates already track the NAVs closely on equity funds (a tracking error of about 0.3–0.5% on the test funds).
These items are only worth building if a measurement shows they help.

* **Fresher weights — S to measure, M to build.** FI and N-PORT holdings are 2–3 months old; Avanza's top holdings
  are often a month newer. The `scale` tuning already corrects most of the drift, and mixing two holdings lists of
  different dates has its own risks. First replay a few funds with the largest positions re-weighted from Avanza;
  build it only if the tracking error clearly drops.
* **Bond holdings — S to measure, M to build.** Map bonds to duration/currency-matched bond ETFs instead of leaving
  them untracked; mixed funds with bonds are common among Swedish savers. Filings rarely carry the duration this
  needs. First check how much untracked bond weight a few common mixed funds have.

## 3. Last: review the whole codebase

* **Whole-codebase review and clean-up — M.** Once every item above is done, review all crates with the superpowers
  code-review skill (`superpowers:requesting-code-review`), not just one branch's diff. Write a detailed list of
  improvements and optimizations (correctness, speed, simpler code, tests, docs), and remove what is no longer
  needed: dead code, unused dependencies, settings and texts nothing reads, stale docs.

## Done

* Fewer sources: iShares holdings (US-listed iShares ETFs, which Add fund cannot find) and EODHD NAVs (paid,
  covered by Avanza and Yahoo) removed. Older settings files that name them still load; the names are dropped.

* Website download: the download buttons get the installer (`fondkoll-setup-windows-x86_64.exe`); the plain
  program stays linked below them.
* Code signing: decided against. The program and installer stay unsigned, so Windows SmartScreen warns about
  an unknown publisher; the user guide says how to run it anyway (*More info → Run anyway*).
* App icon: a ring with an off-centre green dot (`assets/icon/`), in the program, its window, the installer
  and the website.
* Windows installer: `installer/fondkoll.iss` (Inno Setup), per user without admin rights, Start menu shortcut and
  Installed apps entry, built by the release workflow; the installed copy keeps its listed version current after
  in-app updates.
* Config storage: one place (`%APPDATA%\fondkoll`, an old file next to the program moved there once), API keys in
  Windows Credential Manager instead of plain text, and a `version` key for later migrations.
* Stored data at once: before the first network call the window shows each fund's last stored estimate (marked as
  such), last NAV, accuracy history and tested valuation points, within a few seconds instead of about 34.
* A log file: the window app also logs to `<data_dir>/logs`, one file a day, a week kept; Sources → Open log folder.
* Weekly live source check: `live.yml` runs the live tests against the real sources every Monday.
* CI on every push: `ci.yml` runs fmt, clippy and the tests on pushes and pull requests.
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
