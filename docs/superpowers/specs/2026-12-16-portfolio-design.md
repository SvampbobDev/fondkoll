# Portfolio — design

Stage 4 of the UI redesign (`2026-12-15-ui-redesign-design.md`) and the next roadmap item.

## Intent

Fondkoll shows how much each fund has moved today, in percent. Portfolio lets you say how much you own of each fund,
so the app can also show what today's move means in money: *+233 kr today* per fund, and a total for everything you
own. The percent stays the main figure, because the estimate and its accuracy are about the percent; the money is
what it means for you.

## Goals

* Enter how much you own of a fund, either as a **number of units** or as a **value in your currency** (kr). Both
  are accepted; the app always stores units.
* Enter or change it in two places: the **fund's header** and **Settings → Funds**.
* Show today's gain or loss in money for each fund you own, and a **total** at the top of the fund list.

## Non-goals

* No purchase history, cost basis, or gain since you bought. Only today's move.
* No money figures in the History or How accurate tabs, alerts, or the CSV export.
* No sorting by money.
* No *hide amounts* switch (offered, not taken up).
* Adding a fund stays one click: the first-start search asks nothing about amounts.

## Anti-goals

* Money figures that look exact when the percent behind them is stale or missing. The money must carry the same
  marking as the percent (stored estimate, no estimate yet), never more confidence.
* A total that silently leaves funds out. When some funds have no amount, the total says how many it covers.
* Changing your holding blanking the fund's estimate for the half-minute a fresh update takes.

## What you see

Fund list, with the total at the top. It appears only when at least one fund has an amount:

```
Your funds today         +1 108 kr
                          +0,9 %
2 of 3 funds                        <- only when some funds have no amount
───────────────────────────────────
Swedbank Robur Ny Teknik A   +1,48 %
Fairly sure                  +233 kr
Swedbank Robur Technology    +2,99 %
Fairly sure                  +875 kr
iShares Core S&P 500 ETF     +1,79 %
Quite sure
```

* Each fund's row keeps the percent as the big number. Kronor go under it, in the same colour (green, red or
  neutral). A fund with no amount looks as it does today.
* The total is today's gain or loss in money, and that as a percent of what the counted funds were worth at their
  last official price.

The fund's header, under the headline and the confidence line:

```
Swedbank Robur Ny Teknik A
+1,48 %   Up since yesterday's official price.
You own 12,4 units · 15 760 kr · +233 kr today   [Change]
```

* Without an amount the line reads *Add how much you own*, as a link.
* **Change** (or the link) turns the line into a number box, a *units / kr* choice and Save / Cancel. Save writes
  the settings file and the money figures appear or update.
* *15 760 kr* is the value now: the last official price moved by today's estimate.

Settings → Funds: the fund form gets the same number box and *units / kr* choice. Saving there behaves the same.

When the estimate is a stored one (from an earlier update or run), the money is worked out from it and marked the
same way the percent is. Before any estimate today, a fund with an amount shows its value at the last official price
and no gain.

## Rules

* **Stored:** units, as `units = 12.4` on the fund's `[[fund]]` entry in `fondkoll.toml`. Removing the amount (an
  empty box) removes the key. `config/fondkoll.example.toml` documents it.
* **Entering kr:** converted to units on Save, using the fund's latest official price and today's exchange rate from
  the fund's currency to yours. That matches what a bank or broker shows as the holding's value, which is the
  number people will copy. If the fund has no official price yet (just added), kr can't be converted: the form
  says *Enter units until the first official price is in* and keeps kr disabled.
* **Today's gain** for a fund = units × the official price the estimate is measured from × the rate to your currency
  at that point × the estimate's return in your currency (`EstimateView::base_return`, which already includes the
  currency's move). Value now = value then + gain.
* **Total** = sum of the gains of funds that have both an amount and an estimate; its percent = that sum ÷ the sum
  of their values then. Funds with an amount but no estimate yet count in *N of M funds* as not covered.
* **Currency:** money is always shown in the base currency (`base_currency`, normally SEK), formatted with the
  window language's number format, in whole kronor everywhere.
* **Validation:** the box takes a positive number with either decimal separator; zero or empty removes the amount;
  anything else shows an error under the box and saves nothing.

## Approach (decided: 1)

1. **The engine works out the money; units live in the settings file.** *Chosen.* The fund config gets
   `units: Option<f64>`. The engine already holds the official prices and the live exchange rates (`fx_now`, and the
   snapshots at each valuation point), so it computes each fund's value and gain and the total and hands them to the
   window through `engine/src/view.rs`, as the project's rule requires. The window only displays them and edits the
   units.
2. The window computes the money from the percent and the official price it already has. Less engine work, but funds
   priced in another currency need the exchange rate passed to the window anyway, and the arithmetic would sit in
   drawing code that is hard to test. Not chosen.
3. Holdings in a separate file or in the database, so the settings file can be shared without revealing amounts. A
   second file to back up and keep in step. Not chosen.

## Constraints

* `core` stays free of I/O; the arithmetic can live in `core` or `engine`, tested there.
* New figures reach the window through `engine/src/view.rs` (`FundView` gets the fund's holding; `Snapshot` gets
  the total).
* Settings writes go through `ConfigDocument` so comments and the rest of the file are kept (as the quick search
  does).
* Every new window text in both `en.ftl` and `sv.ftl`.
* `docs/USER_GUIDE.md`, `docs/ARCHITECTURE.md` (the recipe for a new setting), `docs/ROADMAP.md` and the example
  config are updated; a new website screenshot from the demo config.

## Left to the builder

* How saving units reaches the running engine without blanking the estimate (anti-goal above): for example an engine
  command that updates one fund's units in place, rather than a full reload. Must not lose the stored estimate or
  wait for a fresh update before the money shows.
* Exact names of the view types and fields, and where the arithmetic lives.
* Layout details of the edit row in the header and the form, within the sketches above.
* The kr ↔ units conversion is done where the official price and rate are known (the engine's view hands the window
  the price per unit in your currency for this).
