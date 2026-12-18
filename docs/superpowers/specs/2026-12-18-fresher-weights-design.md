# Fresher weights — design

Roadmap item 2, *Fresher weights*. Measured and approved: 2026-12-18.

## Why

A fund's estimate is only as good as its weights. The full holdings lists the app uses come from filings
(Finansinspektionen for Swedish funds, SEC N-PORT for US funds) and are 2–3 months old when used; Avanza's fund guide
lists the ~25 largest holdings with weights about a month old. The tuning (`scale`) corrects part of the drift, but
slowly, and only on average.

## Measurement (2026-12-18)

The app replayed the same 62 valuation days (18 Sep – 17 Dec 2026) for five equity funds three times: with the
filing alone (FI, 30 Sep), with Avanza alone (top ~25 as of 30 Nov, the rest modelled from its country mix), and with
the filing's list re-weighted to Avanza's weights for the holdings Avanza lists ("mixed"). Tracking error after the
app's own tuning:

| Fund | Filing | Avanza alone | Mixed |
|---|---|---|---|
| Swedbank Robur Technology A | 0.49 % | 0.47 % | 0.33 % |
| Swedbank Robur Allemansfond Komplett | 0.26 % | 0.36 % | 0.24 % |
| Swedbank Robur Globalfond A | 0.39 % | 0.26 % | 0.29 % |
| AMF Aktiefond Global | 0.94 % | 0.97 % | 0.91 % |
| SEB Teknologifond A | 0.42 % | 0.39 % | 0.31 % |

With the mixed list the fitted scale was about ×1.00 instead of ×0.82–0.92. On the 13 days after Avanza's date (the
fair comparison: those weights were already real) the mixed list beat the filing on all five funds even with each
one's best-fitting scale, by 10–20 % on three of them. Avanza alone was worse on four of five: the part it does not
list costs more than the fresher weights gain. Limits: one fixed list for all days, five funds, one quarter.

## Goals

* Use Avanza's newer weights for the largest holdings when they are newer than the filing, by default.
* Users can turn it off for all funds, or for one fund.
* The header says where the weights come from.
* Switching it on or off for a fund recalculates that fund's past days, so the tuning is learned on the weights in use.

## Non-goals

* Replacing the filing with Avanza's partial list.
* Re-weighting holdings from sources other than Avanza, or snapshots that are not filings (manual files, Avanza
  itself, proxy funds).
* Recalculating past days whenever a new filing or a new Avanza list arrives (that does not happen for filings today
  either).

## Approaches

1. **Mix in memory, keep the newer list inside the filing's stored snapshot (chosen).** The daily holdings check also
   fetches Avanza's list for funds whose holdings come from a filing and stores it with the filing's snapshot; the
   mix is applied when the snapshot is put to use. Turning the setting on or off works at once, without fetching,
   and the stored filing keeps its own weights.
2. Store the mixed snapshot instead of the filing's. Simple, but turning the setting off needs a new fetch, and the
   filing's own weights are lost.
3. Store Avanza's list as a snapshot of its own. The newest-snapshot lookups (`latest_holdings(…, None)`, also used
   for funds held by funds) would then pick Avanza's partial list over the filing.

## The rule

Given a filing snapshot (source kind `Regulatory`) and Avanza's list with a **later** `as_of`:

* Each filing holding whose identifier Avanza lists gets Avanza's weight.
* Avanza holdings the filing does not list are added (name, identifier, weight, currency, country, class from Avanza).
* Avanza entries without an identifier (index futures, cash lines) are ignored.
* The other filing holdings are scaled by `k = (D − A) / (D − M)`, where `D` is the filing's total listed weight,
  `A` the sum of Avanza's (identified) weights and `M` the filing weight of the matched holdings; `k` is clamped at
  0, and is 1 when `D − M` is 0. The total stays `D` (unless `A > D`).
* Not newer, no match at all, or Avanza does not cover the fund: the filing is used as it is.

## What the user sees

* Settings → Data sources, under Holdings: a checkbox *Update the largest holdings with Avanza's newer weights*, on
  by default (`[defaults] fresher_weights = true`).
* Edit fund → Advanced: *Newer weights from Avanza*: default / on / off (`[[fund]] fresher_weights = false`).
* The header's holdings line (behind *How is this worked out?*) adds *largest holdings re-weighted from avanza as of
  30 Nov 2026* when the mix is in use.

## Past days

The engine records per fund whether its estimates were made with the mix (`meta` key `fresher_weights:<ISIN>`,
`on`/`off`; missing counts as `off`). When the mix in use differs, the fund's stored estimates are deleted and
replayed, as after a valuation-point change, and its tuning starts over. The first start after the update therefore
replays the past days of funds whose filing gets re-weighted (a few minutes).

## Left to the builder

Names of types and functions; how the stored snapshot carries Avanza's list (it must stay readable from snapshots
stored before this change); test layout.
