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

# README and website review

A review of `README.md` and `site/` (`index.html`, `style.css`, `icon.svg`, `favicon.ico`, `screenshot.png`) on
2026-12-18, against the app on master at `aa11c1d` (v0.8.0). The published site at https://fondkoll.byeric.me/ is the
same as `site/` on master, apart from line endings. The findings are judged by what an ordinary fund saver who finds
the app on the website would notice. The same severity scale is used as above, with numbers prefixed W.

Checked and fine:

* **Links:** every link on the site and in the README answers, including both `releases/latest/download/…` files
  (v0.8.0). HTTP redirects to HTTPS.
* **Claims that match the app:**
  * the installer is per-user, without admin rights, with a Start menu entry, and unsigned;
  * updates are checked daily and installed on *Update*;
  * estimates refresh every minute (`refresh_seconds = 60`) while markets are open;
  * History reaches ten years and compares with funds and benchmarks;
  * the confidence words (*Quite sure*, *Fairly sure*, *Unsure*) and the alerts are as described;
  * API keys go to Windows Credential Manager, and `FONDKOLL_SEC_UA` is the SEC User-Agent variable;
  * an old `fondkoll.toml` next to the program is moved, leaving `fondkoll.toml.moved`;
  * the README's Rust 1.95 matches `rust-version`.
* **Personal details:**
  * no email addresses, local paths or usernames in the README, the HTML, the CSS or the icons;
  * `screenshot.png` has no text, EXIF or other metadata chunks.
* **Accessibility basics:**
  * one `h1` and then `h2`s in order, and `lang="en"`;
  * the example chart is an `img` with a text label, and the screenshot has a full alt text;
  * a visible `:focus-visible` outline, and the animation stops under `prefers-reduced-motion`;
  * body, muted and link text contrast are 5.4:1 to 8.1:1.
* **Narrow screens:** at 375 px nothing overflows, the timeline turns into a column and the terms stack.

## Status

All of W1–W10 are fixed on `claude/readme-site-review`:

* **W1:** the new screenshot is v0.8.0 with the demo config, made-up units and the same 1202×852 size.
* **W7:** `og.png` is a 1200×630 crop of it.
* **W8:** the chart stretches to 170 px on phones; strokes don't scale and the dots are round-capped lines, so the
  shapes hold.
* **W10:** the screenshot is no longer a link. A caption link opens it full size, and `404.html` links home.

## Summary

Two findings mislead a new user. The screenshot shows a window from v0.2.0 with the old Today chart. The site's
*Get started* names a button that the *Add fund* window does not have. The rest is minor: Swedish is never
mentioned, the privacy sentence leaves out what is sent to data sources, the README's features and release steps
have fallen behind, the green text is slightly short of AA contrast, there is no link preview, and the example chart is
small on phones.

## Important

### W1. The screenshot shows an old window

* **Where:** `site/index.html:69-70` (`screenshot.png`, last updated in `1c77b17`, 2026-12-16).
* **What is wrong:**
  * The top bar says **v0.2.0**, while the download is v0.8.0.
  * The Today chart is the one *Better charts* replaced. Its time labels fall on odd minutes (`Tue 22:26`,
    `Wed 01:13`, …) and the whole line is dashed.
  * The current window has the new chart, with readable hour labels and a solid line.
* **What a reader notices:** after installing, the window does not look like the picture, and the picture
  advertises an old version number. The screenshot is also the one image people share.
* **Fix:**
  * Take a new screenshot of v0.8.0 with the demo config (`target/demo`) at the same 1202×852 size.
  * Update the alt text if what is shown changes.
  * Make sure the owned amounts shown (*12.4 units*, *16,002 kr*, *+514 kr*) are demo values, not real holdings.
* **Effort:** S.

### W2. *Get started* names a button the *Add fund* window does not have

* **Where:** `site/index.html:131`; `README.md:32-33`.
* **What is wrong:**
  * The site says: click *Add fund*, search, and click *Save and apply*. The *Add fund* window (`quick_add.rs`) adds
    and saves the fund as soon as a search result is picked. *Save and apply* exists only in Settings.
  * On first start the window itself asks *Which fund do you own?*, and the site does not say so.
  * The README sends readers the long way, through *Settings → Funds → Add a fund*. That still works, but it is not
    what a new user sees.
* **What a reader notices:** they look for a *Save and apply* button that is not there, and wonder whether the fund
  was added.
* **Fix:**
  * On the site: "The window asks *Which fund do you own?* (later: *Add fund* at the top). Search by name or ISIN and
    pick your fund; it is added and saved at once."
  * In the README, use the same wording and keep Settings as the place for details.
* **Effort:** S.

## Minor

### W3. Neither the site nor the README says the window is in Swedish too

* **Where:** `site/index.html` (nowhere); `README.md:11-20`.
* **What is wrong:**
  * The window is in English or Swedish (*Settings → General → Language*), and English is the default.
  * The site and README never mention this, although the site's readers are mostly Swedish fund savers.
* **What a reader notices:** a Swedish reader may think the app is English-only, or never find the setting.
* **Fix:** one line in the hero's small print and in *Get started* step 3 or the README features: "In English or
  Swedish (Settings → General → Language)." **Effort:** S.

### W4. "Everything runs on your own computer" leaves out what is sent to data sources

* **Where:** `site/index.html:118-120`.
* **What is wrong:**
  * The fund list and history do stay in a local file.
  * But to work, the app sends the funds' ISINs, names or tickers to Avanza, Yahoo and SEC, and their holdings'
    identifiers to OpenFIGI and Yahoo. It also asks GitHub for updates.
  * The sentence next to "no account" reads as if nothing leaves the computer.
* **What a reader notices:** a privacy-minded reader who later sees the network traffic may feel misled.
* **Fix:** "There is no account, and your funds, amounts and history stay in a local file. To fetch prices it asks
  the sources above about your funds and their holdings, never about you or how much you own." **Effort:** S.

### W5. The README's feature list and release steps have fallen behind

* **Where:** `README.md:11-20`, `28-31`, `60-66`.
* **What is wrong:**
  * The features list omits what the site leads with: *What you own* (gain in money), alerts, benchmarks and the
    Swedish window.
  * *Getting started* does not warn that the installer is unsigned. The site does, at `index.html:129`.
  * *Releases* uses `v0.2.0` as its example tag.
  * It also does not say to set `version` in `Cargo.toml` to the release afterwards, which CI now requires
    (`CLAUDE.md`, `docs/ARCHITECTURE.md`).
  * "Every push and pull request is checked by the CI workflow" is not quite right. CI runs on pushes to `master`
    and on pull requests, and skips changes to `site/` and Markdown files only.
* **What a reader notices:** a GitHub visitor sees a shorter app than the website describes. A maintainer who
  follows the README's release steps gets a failing CI.
* **Fix:**
  * Add the missing features and the SmartScreen note.
  * Change the example tag to `vX.Y.Z` and add the version step.
  * Say "pushes to master and pull requests".
* **Effort:** S.

### W6. The green numbers are slightly below AA contrast

* **Where:** `site/style.css:9` (`--up: #17804a`), used for `+1.42%` and `+1.38%` at 16 px semibold
  (`index.html:56`, `60`).
* **What is wrong:** 4.42:1 on the page colour, just under the 4.5:1 that WCAG AA asks of text this size.
* **What a reader notices:** little for most readers; the two key numbers are a little faint for low-vision readers.
* **Fix:**
  * Darken `--up` slightly, e.g. `#136f40`, which is 5.5:1 and still reads as the app's green.
  * The chart line uses the same variable and would follow.
* **Effort:** S.

### W7. No link preview

* **Where:** `site/index.html:3-11`.
* **What is wrong:** there are no `og:title`, `og:description` or `og:image` tags, nor a Twitter card.
* **What a reader notices:** a link shared in a chat, forum or social site shows no picture and, on some sites, no
  description. Word of mouth is how a free app like this spreads.
* **Fix:** add the Open Graph tags with an absolute `og:image` (e.g. a 1200×630 crop of the new screenshot from W1).
  **Effort:** S.

### W8. On a phone the example chart is tiny and the download is a Windows program

* **Where:** `site/style.css:168-177` and `359-391`; `site/index.html:29-31`.
* **What is wrong:**
  * At 375 px the hero chart is about 75 px tall: the 1000×230 viewBox shrinks to the width.
  * Its four moments are listed below it, no longer lined up with it.
  * The big *Download for Windows* button offers a phone an `.exe`.
* **What a reader notices:**
  * the chart, the page's most memorable part, is a thin squiggle;
  * a phone visitor may tap download and get a file they cannot open.
* **Fix:**
  * On narrow screens give the chart a taller viewBox, or a `min-height` with `preserveAspectRatio="none"`.
  * Under the button, add "On your Windows PC" or similar for small screens.
* **Effort:** S.

### W9. "in kronor" for an app that works in any base currency

* **Where:** `site/index.html:78-79`.
* **What is wrong:** *What you own* says "today's gain or loss in kronor". The amounts are in the base currency
  (`base_currency`, SEK by default), and the rest of the site says "your own currency".
* **What a reader notices:** a reader outside Sweden may think the app works in kronor only.
* **Fix:** "in your own currency". **Effort:** S.

## Clean-up

### W10. Small markup details

* `site/index.html:69`: the screenshot link has no text of its own, so its name is the 238-character alt text.
  Giving it an `aria-label` such as "Open the screenshot full size" would let the alt text describe only the image.
* There is no `site/404.html`, so a mistyped address gets GitHub's generic 404 page. A one-line page linking home
  would keep visitors on the site.
