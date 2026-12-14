# Fondkoll roadmap

Improvements, roughly in order of value. Each item names where the work goes (see
[ARCHITECTURE.md](ARCHITECTURE.md)). Effort: **S** about a session, **M** a few sessions, **L** a stage of its own.

## 1. Fund history view

Done: the History tab (NAV chart over 1M–Max, compare funds, trailing returns with volatility and drawdown, past
days' intraday curves against the published NAV), 10 years of NAVs fetched once per fund, curves stored by replays.
Follow-ups:

* **Older past days — M.** Curves exist for days the app ran plus the replay window (`REPLAY_DAYS`); hourly bars
  could extend this to about two years at a coarser resolution.

## 2. Accuracy

* **Find the valuation point automatically — M.** Score candidate valuation points (`16:00 <tz>`,
  `close 23:00 <tz>`, the US close) on the replayed history and suggest the best fit in the UI. This automates the
  manual test that showed "close 23:00" fits Robur Technology (R² 0.66) where "16:00" gave R² 0.00. Score
  `fx_fixing` candidates the same way (16:00 London fitted Robur Technology, not Ny Teknik).
* **Fresher weights — M.** FI and N-PORT holdings are 2–3 months old. Avanza's top holdings are often a month
  newer: re-weight the largest positions from them and keep the rest of the full list.
* **Bond holdings — M.** Map bonds to duration/currency-matched bond ETFs instead of leaving them untracked.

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

* **Morningstar NAVs (opt-in) — M.** Broadest coverage of non-Swedish share classes.
  Fragile, so off by default.
* **More issuer holdings — M each.** SPDR, Vanguard and Xtrackers files for ETFs and funds-of-funds.

## 6. Maintenance

* **Database retention — S.** `estimates_intraday` grows without limit; thin out old intraday points (e.g. keep
  15-minute resolution after 30 days).

## Done

* Overshoot explained: mostly holdings drift since the filing (scale now weights recent days); Robur Technology
  also converts at the 16:00 London FX fixing (`fx_fixing`).
* Tuning history: finals replayed for 90 days (15-minute bars for about 12 weeks, hourly before).
* Confidence judges the tracking error relative to the fund's daily volatility.
* History: benchmarks (the fund's proxies and configured Yahoo symbols) from daily closes.
* History: compare funds in the base currency, converted with daily FX closes.
* Split `engine.rs` into one module per phase.
