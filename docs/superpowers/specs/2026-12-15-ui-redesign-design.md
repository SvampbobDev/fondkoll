# Fondkoll window redesign: design

Date: 2026-12-15. Roadmap item: "A friendlier UI" (`docs/ROADMAP.md`, section 2).

## Why

Fondkoll's window was built for someone who knows the model: small grey text, dense rows of figures, and terms
such as NAV, R², RMSE, coverage, proxy model and exchange codes (XNAS). The people it is now for find it on the
website and just own a few funds. They should understand what they see without the user guide.

## Who it's for

Regular fund savers who found the app on the website (decided). They open it during the day to see how much their
funds are up or down today, and how sure that number is. They know what a fund and its daily price are; they do not
know the model's vocabulary. The owner of the project still uses it as an expert tool, so nothing technical is
removed.

## Goals

* Someone who has just installed it adds their first fund and understands the number on screen within a minute,
  without opening the user guide.
* Plain language by default; every technical figure shown today is still one click away.
* One look shared with the website and the icon.
* English by default, Swedish as a choice.

## Non-goals

* No new figures or model changes; the engine and its `Snapshot` stay as they are, apart from what the UI needs
  exposed (rule: new data reaches the UI through `engine/src/view.rs`).
* The user guide, README and website stay in English for now (my call; a Swedish website is separate work).
* No light theme in this work (my call: the dark look was chosen; a light variant can come later through the theme
  module).

## Anti-goals (a failure even if it works)

* The figures that show why the estimate can be trusted (accuracy, typical error) become hard to find.
* It looks or behaves like a trading app: flashing prices, prompts to act.
* A half-translated window: a Swedish screen with English lines in it.

## Decisions made together

| Question | Decision |
|---|---|
| Who it's for | Regular fund savers who found it on the website |
| Technical detail | **Plain by default, detail one click away** (rather than a Simple/Detailed switch, or moving the detail out of the window) |
| Visual direction | **The website at night, dark**: the website's face (Bahnschrift) and colours, dark on the icon's slate blue (rather than the website's light look, or a Windows 11 look) |
| Layout | **List beside the fund**: funds down the left, the chosen fund on the right (rather than overview-then-fund-page, or today's table-above-detail) |
| Language | **Switchable, English by default**, Swedish as the second language |
| How the work is split | **In stages**, each one a working, releasable app (rather than one big rewrite) |
| How texts are kept | **Translation files**, one per language, through a translation library (rather than a typed text table in the code); a test makes a missing translation fail the build's tests |
| Portfolio | **After the redesign**, as its last stage, built into the new list (the roadmap had it first) |

Mockups of the direction and layout: `.superpowers/brainstorm/280-1797348414/content/` (local, git-ignored).

## Approaches considered

**Technical detail.** A, plain by default with detail behind "How is this worked out?" disclosures, keeps one
window for both audiences; the cost is deciding line by line what is plain. B, a Simple/Detailed switch, means two
layouts to maintain and savers rarely finding the detailed one. C, moving the detail to logs and exports, loses the
evidence that the estimate is good. **A chosen.**

**Visual direction.** Light like the website (one product, calm in daylight); dark like the website at night (closest
to today, good in the evening when prices come out); a Windows 11 look (familiar, but generic). **Dark chosen.**

**Layout.** List beside the fund (everything on one screen, one click to switch, narrower charts at the minimum
window size); overview then a fund page (simplest start, room for charts, back-and-forth to compare); table above the
fund (least change, detail drops out of view with many funds). **List beside the fund chosen.**

**Rollout.** Stages, each releasable, with a stretch where the new layout shows old wording; or one rewrite with
nothing to show for a long time and one very large change to check. **Stages chosen.**

**Texts.** A typed table in the code (the compiler catches a missing line; translating means editing Rust); or
translation files through a library (editable without Rust; a missing line falls back to English at runtime).
**Files chosen**, with a test that compares the files' message ids so a missing line fails `cargo test`.

## The design

### Stages

1. **Look and layout.** Theme, font, the list beside the fund, the status bar's new form. Texts keep today's
   wording, moved into the new places.
2. **Plain language and Swedish.** The wording below, the "How is this worked out?" disclosures, the translation
   files with English and Swedish, the language setting.
3. **First start.** The guided first fund.
4. **Portfolio.** Units held per fund, gain or loss in money and a total, built into the new list. Portfolio
   comes after the redesign (decided), so the money column is built once, in the new layout. It gets its own design conversation before it is built (units or amount, where it is entered).

Each stage ends with fmt, clippy `-D warnings`, the workspace tests, an updated `docs/USER_GUIDE.md` and, from
stage 1, a new website screenshot (`site/screenshot.png`) taken from the demo config.

### Look (stage 1)

One module, `app/src/theme.rs`, holds every colour, size and spacing value and applies them to egui's `Style` and
`Visuals` at start; other modules use its named values instead of literals. Today's `GREEN`, `RED`, `AMBER` and `MUTED`
in `ui.rs` move there.

Colours (from the mockup, matched to the website `site/style.css` and the icon):

| Role | Value |
|---|---|
| Window background | `#15212e` (the icon's tile, the website's ink) |
| Raised surface: selected row, panels, popups | `#1f3042` |
| Lines and borders | `#2a3b4d` |
| Text | `#eef2f5` (the website's paper) |
| Secondary text | `#9db0c3` |
| Up | `#50c878` (today's green, the icon's dot) |
| Down | `#f07a72` |
| Warning (problems, stored estimates being refreshed) | `#e6b43c` |
| Accent: selection mark, active tab, links | `#8fb8ec` |

Type: Bahnschrift, the website's face, read at start from the Windows fonts folder
(`%WINDIR%\Fonts\bahnschrift.ttf`, it ships with Windows 10 and 11), so no font file is added to the program. If it
cannot be read, egui's default font is used and a line is logged. Hack stays as the fallback for arrows, as now
(`fonts()` in `ui.rs`). Sizes: body 15 px, secondary 13 px, fund names in the list 15 px, the list's moves 19 px
semibold, the fund's headline move 42 px semibold, fund title 19 px. Numbers need even digit widths so columns line
up; Bahnschrift's digits are tabular by default (check this when building; if not, right-align the moves in a fixed
width).

### Layout (stage 1)

```
┌ Fondkoll  Updated 30 seconds ago        ⚠ 2  ● sources  v0.3.0  [Add fund] [Refresh] [Settings] ┐
│ Sort: Your order ▾                 │ Swedbank Robur Ny Teknik A                                │
│ ▌Swedbank Robur Ny Teknik A −0.69% │ −0.69%                                                    │
│   Fairly sure                      │ Down so far today, since Monday's official price.         │
│ Swedbank Robur Technology A +0.12% │ Fairly sure: on most days the official price ends up      │
│   Fairly sure                      │ within 0.4% of this. Set at 16:00, out in the evening.     │
│ iShares Core S&P 500 ETF    −0.28% │ Today · What it owns · History · How accurate             │
│   Quite sure                       │ (tab content, scrolls on its own)                         │
└────────────────────────────────────┴───────────────────────────────────────────────────────────┘
```

* **Top bar.** App name; "Updated 30 seconds ago" with a spinner while an update runs (the activity text, next
  update time and open markets move into its hover text); the update notice and version as now; on the right,
  Add fund (opens Settings on the fund search), Refresh and Settings. The sources button becomes a small coloured
  dot with its window as now. Problems leave the bottom panel and become a small warning mark with the count, which
  opens the same list (as a window or a popup; builder's choice).
* **Fund list (left).** A resizable side panel, about 320 px wide by default, with its own scroll. Each row: the
  fund's name, today's move in the base currency, and how sure in words. A stored estimate shows in secondary text
  with "Updating…" on hover, as now; a fund with no estimate shows "–" and its problem on hover. Sorting moves from
  the column titles to a small "Sort" menu above the list: your order (Settings), today's move, name. The selection is
  remembered as now (`window.ron`).
* **Fund panel (right).** Scrolls on its own. Header as in the sketch; then the four tabs; then the tab's content.
  Charts take the panel's width.
* **Minimum window size** stays 760 × 480; at that size the list keeps about 300 px and the panel gets the rest.

In stage 1 the list's rows keep today's figures that matter most (move, confidence) and the rest of today's
overview columns (in NAV currency, FX, coverage, typical error, holdings, updated) move into the fund panel's
header lines, so nothing is lost before stage 2 rewords it.

### Plain language (stage 2)

The rule: the first thing on screen answers "how much, how sure, when is the official price out"; everything else
sits behind a "How is this worked out?" disclosure (a collapsed section) in the place it belongs. Proposed wording
(English; Swedish written alongside, see Languages):

| Today | Plain, on screen | Behind the disclosure |
|---|---|---|
| Estimate −0.69% | −0.69%, "Down so far today, since Monday's official price." (up: "Up so far…") | Measured from (time), estimate for the NAV of (date) |
| Medium confidence, score | "Fairly sure"; High → "Quite sure", Low → "Unsure" | The confidence score |
| Typical error ±0.39% | "On most days the official price ends up within 0.4% of this." | Typical error to two decimals, how it is scaled |
| Next valuation | "Today's official price is set at 16:00 and usually comes out in the evening." (the time is the fund's next valuation point; the app does not know when a price is published, so it never names a publication time: my call) | The valuation point setting |
| In NAV ccy, FX | Shown only when the fund's currency differs from yours: "In USD: −0.31%; the dollar's move adds +0.03%." | — |
| Coverage, holdings source and date, positions, disclosed, mapped | — | All of it, as today, with one-line explanations |
| Last NAV | "Last official price: 1 280.04 kr on Monday (+0.85%)." | The source |
| Proxy model, β, R² | — | All of it, with "used / too weak to use" in words |
| ISIN, hedged | "Currency-hedged" as a plain tag | ISIN |
| NAV (everywhere) | "official price" | — |

Tabs: **Today** (chart, then "What moved it most": the biggest contributors in plain words; the FX and residual
breakdowns behind the disclosure), **What it owns** (today's Holdings tab with plain column titles), **History**
(as today, plain titles), **How accurate** (opens with one sentence: "Over the last 64 days the estimate was within
0.34% of the official price on a typical day, and got the direction right 95% of the time." Then the charts; the
valuation point test and tuning go behind the disclosure).

Settings, Sources and the History tab's controls get plain titles and explanations in the same pass, but keep their
structure: they are where the expert detail lives.

### Languages (stage 2)

* **Library:** Fluent (`fluent-bundle`, Mozilla's format, `.ftl` files), my call: it handles variables and Swedish
  plural forms ("1 fond", "3 fonder") and the files read well for a translator. The files sit in
  `crates/app/i18n/en.ftl` and `sv.ftl` and are embedded in the program (`include_str!`), so the program stays one
  file.
* **Setting:** `language = "en"` or `"sv"` at the top level of `fondkoll.toml`, next to `base_currency`; missing means
  English. Settings → General gets a Language choice, which applies at once without a restart. Add it to
  `config/fondkoll.example.toml`.
* **Numbers and dates follow the language:** in Swedish, decimal comma and a space before % and between thousands
  (−0,69 %, 1 280,04 kr) and Swedish day and month names. Fund names, ISINs and source ids are not translated.
* **Test:** a unit test reads both files and fails if either has a message id the other lacks, or a variable used in
  one and not the other.
* Engine texts that reach the UI as finished sentences (problems, activity, alerts in `Snapshot`) stay English in
  stage 2; translating them means carrying codes instead of sentences through `view.rs`, which the builder may do
  where it is cheap and otherwise list as left over. Desktop notifications for alerts are translated.

### First start (stage 3)

With no funds configured, the fund panel shows one large search box: "Which fund do you own?". Typing a name
searches Avanza, as Settings does today (`lookup.rs`); results show name and type. Clicking one adds the fund with the
settings the lookup suggests (holdings source, valuation point) and saves the config; the fund appears in the list
and its first estimate arrives with the next update. A line under the box says the holdings source and valuation
point can be changed in Settings. Add fund in the top bar opens the same search later.

## Constraints

* Rules in `CLAUDE.md`: `core` stays free of I/O; the UI reads the engine's `Snapshot` (new data through
  `engine/src/view.rs`); only the History tab reads the database; config changes keep `fondkoll.example.toml` in step.
* egui/eframe 0.38: custom fonts, colours, rounding and spacing are all supported; no OpenType features (so no
  switching digits to tabular by setting).
* Windows only, so reading Bahnschrift from the Windows fonts folder is fine.
* Release builds have no console; anything worth knowing goes to the log.

## Left to the builder

* Exact spacing, rounding and hover styles within the theme values above.
* Whether problems open as a window or a popup.
* The Fluent crate versions and the helper that formats numbers per language.
* How the panel behaves when a fund is removed while selected (select the first, as now).
* Splitting `ui.rs` (1 162 lines) into smaller modules along the way, where it helps.
