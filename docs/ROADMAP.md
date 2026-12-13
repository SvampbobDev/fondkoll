# Fondkoll roadmap

Improvements, roughly in order of value. Each item names where the work goes (see
[ARCHITECTURE.md](ARCHITECTURE.md)). Effort: **S** about a session, **M** a few sessions, **L** a stage of its own.

## 1. Fund history view (requested) — M

Show each fund's history, not just today.

* **NAV chart** with ranges 1M / 3M / YTD / 1Y / 3Y / Max, as % change from the start of the range.
* **Returns table**: 1 day, 1 week, 1 month, 3 months, YTD, 1 year, 3 years (annualised), plus max drawdown and
  volatility.
* **Compare**: plot several funds (or a fund against its proxy/benchmark, e.g. ACWI) on one normalised chart.
* **Past days**: pick a date to see that day's intraday estimate curve next to the NAV that was published.
* **Estimate vs. NAV per day** already exists in the accuracy section; link it to the chosen range.

Data: the `navs` table holds about 400 days (`NAV_HISTORY_DAYS`). For longer ranges, fetch the full series once from
Avanza (`AvanzaClient::chart` takes any from/to) or Yahoo daily bars, then keep it updated. Intraday estimates are
already stored per fund in `estimates_intraday`.

Design: history is too large to copy into every `Snapshot`. Either the app opens its own read-only `Store`
connection (SQLite WAL allows a concurrent reader) and queries when a range is picked, or a new `Command::History`
asks the engine and answers on a channel. The read-only connection is simpler. Return maths (series alignment,
drawdown, annualising) belongs in `core` (`core/src/series.rs`); the view goes in a new `app/src/history.rs`, shown
as a tab in the fund detail.

## 2. Accuracy

* **Don't penalise closed markets — S.** While no market has traded since the valuation instant `R`, every holding
  is `Stale`, so coverage drops to ~0, confidence goes to Low and the typical error triples (weekends, evenings).
  A holding whose market hasn't opened since `R` should count as covered (its move so far is known to be 0).
  `core/src/estimate.rs`, `engine/src/model.rs`, `core/src/confidence.rs`.
* **Longer tuning history — S.** Finals are replayed for only `REPLAY_DAYS` = 28 days, so about 18 days with a
  NAV, which makes `scale`, `residual_beta` and the tracking error noisy. Replay 60–90 days, falling back to hourly
  bars where 15-minute bars run out. `engine/src/engine.rs` (`record_finals`, `fetch_bars`).
* **Find the valuation point automatically — M.** Score candidate valuation points (`16:00 <tz>`,
  `close 23:00 <tz>`, the US close) on the replayed history and suggest the best fit in the UI. This automates the
  manual test that showed "close 23:00" fits Robur Technology (R² 0.66) where "16:00" gave R² 0.00.
* **Fresher weights — M.** FI and N-PORT holdings are 2–3 months old. Avanza's top holdings are often a month
  newer: re-weight the largest positions from them and keep the rest of the full list.
* **Explain the overshoot — S.** Robur Technology's fitted `scale` is 0.87. Check whether the fund uses a
  different FX fixing time or holds cash/derivatives missing from the filing, and model that instead of scaling.
* **Bond holdings — M.** Map bonds to duration/currency-matched bond ETFs instead of leaving them untracked
  (PLAN.md §5).

## 3. Features

* **Portfolio — M.** Enter units or amount held per fund; show today's estimated gain/loss in the base currency
  and a portfolio total. New `[[fund]] units` setting, a column in the overview and a total row.
* **Alerts — S.** Desktop notification when a fund's estimate moves more than a set threshold, or when a NAV is
  published that differs a lot from the estimate.
* **Holdings table — S.** The full holdings list in the detail view: weight, symbol, signal status, today's move,
  with filtering, so unmapped or stale positions are easy to find.
* **Fix mappings from the UI — M.** From the holdings table, set a ticker override or alternative listing for a
  holding, written into `fondkoll.toml` through `ConfigDocument`. Today this needs a manual file edit.
* **Export — S.** CSV export of NAV history, intraday estimates and finals.

## 4. Usability

* **Remember window state — S.** Window size, position and the selected fund are not kept between runs
  (eframe's `persistence` feature is off).
* **Source health — S.** A panel listing each source's last success/failure and rate-limit state. The chains already
  return per-source attempts (`ChainResult::attempts`), but the engine only uses them for the problem text when no
  source has the fund.
* **Settings for proxies and ADRs — S.** Country proxies, alternative listings and ticker overrides are only
  editable in the file; add them to the settings window.
* **Fund ordering — S.** Reorder funds in the overview (drag or up/down in settings), sort by column.

## 5. Data sources

* **Morningstar NAVs (opt-in) — M.** Broadest coverage of non-Swedish share classes (PLAN.md §1.4, option C).
  Fragile, so off by default.
* **More issuer holdings — M each.** SPDR, Vanguard and Xtrackers files for ETFs and funds-of-funds.

## 6. Maintenance

* **Database retention — S.** `estimates_intraday` grows without limit; thin out old intraday points (e.g. keep
  15-minute resolution after 30 days).
* **Split `engine.rs` — S.** At about 1,500 lines it holds every step phase; one module per phase (holdings, navs,
  references, finals) would make changes easier to find.
