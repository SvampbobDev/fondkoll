# Better charts — design

Roadmap item 1, *Better charts*. Approved direction: 2026-12-17.

## Why

Fondkoll is for regular fund savers who download it from the website. Its five charts should let them see at a
glance how today is going and how close the estimates usually get, and trust what they see. Today the charts are
hard to read and cannot be zoomed or moved, and one of them shows a wrong line.

## What is wrong today (seen in v0.6.1, Swedish, a normal-sized window)

| Chart | Where | Problems |
|---|---|---|
| Today's estimate | `app/src/ui.rs` `chart` | **Bug:** the line starts at yesterday's move (+4.2 % at 23:26) and drops to 0 overnight, which also squashes today's ±1 % flat. The part filled in after start is faint and dashed, and right after start that is all of it. Time labels at odd minutes (02:13, 05:00, 07:46). No marker for *now* or the latest value. |
| History: price chart | `app/src/history.rs` `chart` | Dates as `2025-12-15` at odd points. Dense grid. The returns table below is cut off at the right. |
| History: past days | `app/src/history.rs` (`past_day_chart`) | The legend covers the line and is cut off at the right, hiding the official price and the final-estimate dot. Odd time labels. Hovering empty space shows a time and value as if they were data. |
| Accuracy: estimate vs official | `app/src/accuracy.rs` (`accuracy`) | **No numbers on the side.** The two lines lie on top of each other. |
| Accuracy: differences | `app/src/accuracy.rs` (`errors`) | Does not line up or move with the chart above. |

All five have zoom, drag and scroll turned off.

## Goals

* Every chart has readable labels on both axes, in the window's language.
* Charts over time can be zoomed and moved, without getting in the way of scrolling the tab.
* Hovering shows real data points only.
* Nothing covers the data: legends go under the chart.
* Today's line is correct from the first point.

## Non-goals

* New chart kinds (candles, volume, a holdings chart).
* Zooming the up/down scale by hand.
* Changing what the History and Accuracy tabs compute.
* Another chart library.

## Anti-goals

* A chart that traps the mouse wheel, so the tab can no longer be scrolled past it.
* Zoom that runs past the data into empty space, or leaves a zoomed-in part squashed flat.
* Labels that are precise but unreadable: odd minutes, ISO dates, `+1,00 %`.

## Approaches considered

For zooming and moving (the only real choice):

1. **Ctrl + scroll zooms time; dragging moves along time. Chosen.** The plain wheel keeps scrolling the tab, and a
   touchpad pinch zooms too. This is egui_plot's own behaviour once zoom and drag are allowed on the x axis and scroll
   stays off: its zoom reads `zoom_delta`, which is Ctrl + scroll or a pinch.
2. The wheel zooms whenever the pointer is over a chart. This is the fastest zoom, but the tab's scrolling gets stuck
   on every chart, which is the anti-goal.
3. Drag a box to zoom in, double-click to reset. It never clashes with scrolling, but it is slower and less
   familiar.

## Design

### Shared behaviour (all charts over time: Today, History ×2, Accuracy ×2)

Put it in one place (a new `app/src/chart.rs`) that all five use, so they look and behave the same.

* **Zoom:** Ctrl + scroll and pinch zoom the time axis around the pointer.
  * The plain wheel scrolls the tab as before.
  * The first time in a session that the plain wheel turns over a chart, show a small muted hint in the chart's
    corner, *Ctrl + scroll to zoom* (`en.ftl` and `sv.ftl`), for a few seconds.
* **Drag:** dragging with the left button moves along time.
* **Limits:**
  * Zoom and drag stop at the ends of the data, or of the chart's fixed window, such as the day from one valuation
    point to the next.
  * There is a smallest span: 30 minutes on intraday charts, 7 days on the History price chart, 5 days on
    Accuracy.
* **Up/down scale:**
  * Always fitted to the visible part of the lines, with a little padding.
  * It includes 0 when 0 is within or near the visible values. The builder sets the threshold.
* **Reset:**
  * Double-click resets.
  * While zoomed or moved, a small *Reset* button appears in the chart's top right corner.
  * A range button (History), another fund, or another past day also resets.
* **Axis labels:**
  * *Times:* on round steps that get finer as you zoom in: 6 h, 3 h, 1 h, 30 min, 15 min. Shown as `00:00`,
    with the weekday (`tor 03:00`) only when the visible span crosses midnight.
  * *Dates:* on round steps in the window's language: days (`16 dec`), weeks, months (`jan 2026`), years (`2026`).
  * *Percentages:* only the decimals the step needs: `+1 %`, `+0,5 %`, `+0,25 %`.
  * Every chart has labels on both axes.
* **Grid:** lines only at the labelled steps, faint. No minor grid.
* **Hover:**
  * A vertical line snaps to the nearest data point in time, and a popup shows that time and each line's value
    there.
  * Pointing farther than a few pixels from any data shows nothing.
  * Linked charts (Accuracy) show the line in both.
* **Legend:** a row under the chart, never over it, only when a chart has more than one line.

### Today

```
 Today                                          Ctrl + scroll to zoom
 +1 % ┤              ╭─╮  ╭──╮ ╭─● +0,82 %           ┆ official price
      │   ╭──╮╭─────╯  ╰──╯  ╰─╯                      ┆ set 23:00
   0 %┼───╯  ╰╯                                       ┆
      00:00    03:00    06:00    09:00    12:00    15:00   ...   23:00
```

* **Fix the start of the line.** Every point is measured from the same official price as today's estimate. Find
  why points stored just after the valuation point carry yesterday's move, and fix the cause with a test. Likely
  cause: points stored before the new official price was known are measured from the older one. Then either measure
  them from the new price or leave them out.
* **One solid line.** The filled-in part (`backfilled`) is the same line in a lighter shade, not dashed. Colour stays
  green or red by the latest value.
* **Now:** a dot at the latest point with its value beside it (`+0,82 %`).
* **Valuation point:** a faint vertical marker at the next valuation point, with *official price set 23:00* (the
  fund's time, in the window's language).
* **Default view:** the whole window, from the last valuation point to the next. Zoom and drag stay within it.

### History: price chart

* Shared labels and grid: dates in the window's language, fewer grid lines.
* Zoom and drag within the range picked with the buttons (1 m … Max). Clicking a range button resets the zoom.
* Hover lists every shown line (fund, compared funds, benchmarks) at the snapped day.
* The legend moves under the chart. It is currently inside, top left.
* The returns table under the chart scrolls sideways when the window is too narrow, instead of being cut off.

### History: past days

* The legend goes under the chart.
* The official price stays a horizontal line, with its value labelled at the right end inside the chart
  (`fondkurs +4,42 %`).
* The final-estimate dot stays at the valuation point and is no longer covered.
* Zoom and drag within that day's window. Picking another day resets.

### Accuracy

* **Estimate vs official:**
  * Percent labels on the side. Today none show, even though the chart sets a `y_axis_formatter` and a grid spacer
    meant to give labels. Find why.
  * The official price is a muted line with small dots; the estimate is green and a little thicker, so they can be
    told apart where they overlap.
  * Hover shows both values and the difference.
* **Differences:** linked to the chart above (`link_axis` on x, `link_cursor`), so the bars line up under the same
  days and zoom and move together.
* The x axis stays one step per valuation day, labelled with dates in the window's language.

## Constraints

* egui_plot 0.39, the version in `Cargo.toml`. Zoom via `allow_zoom` on x only, drag via `allow_drag` on x only,
  `allow_scroll(false)`, limits and the fitted up/down scale via `PlotUi::set_plot_bounds_x/_y`, linking via
  `link_axis`/`link_cursor`.
* Window texts in both `en.ftl` and `sv.ftl`.
* The UI reads only the `Snapshot`, plus the History tab's read-only store. The Today fix belongs where the series is
  built (`engine`, `Engine::snapshot`, or how intraday points are stored), not in the UI.
* fmt, clippy `-D warnings` and the workspace tests pass.

## Left to the builder

* The exact step tables for time, date and percent labels, and the padding of the fitted scale.
* How the hint's *first time in a session* is remembered (in memory is enough).
* The Reset button's look, within the window's existing small-button style.
* The pixel distance for hover snapping.
* How the legend row and the snapping hover are drawn. egui_plot's own legend sits inside the plot, and its label
  formatter shows one series, so both probably need drawing with plain egui widgets and a `VLine`.
* Tests:
  * the Today series fix (engine);
  * the pure helpers in `chart.rs`: label steps for a given span, limit clamping, fitted scale.
  * On-screen checks for the rest.
