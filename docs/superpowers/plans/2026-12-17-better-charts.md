# Better charts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans
> to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make Fondkoll's five charts readable, zoomable and movable, with a correct Today line.

**Architecture:** One new module, `crates/app/src/chart.rs`. It holds:
* pure helpers: axis steps and labels, view clamping, the fitted up/down scale, hover snapping;
* a small wrapper around `egui_plot::Plot` that all five charts use for zoom, drag, limits, reset, hint, hover and
  the legend row.

The Today bug is fixed in the engine, where the series is read.

**Tech Stack:** Rust 2024, egui/eframe 0.38, egui_plot 0.39, Fluent (`en.ftl`/`sv.ftl`).

**Spec:** `docs/superpowers/specs/2026-12-17-better-charts-design.md`

## Global Constraints

* **Zoom, drag and scroll:**
  * Ctrl + scroll and pinch zoom the time axis only: `allow_zoom([true, false])`.
  * Dragging moves along time only: `allow_drag([true, false])`.
  * `allow_scroll(false)` stays, so the plain wheel scrolls the tab.
  * `allow_boxed_zoom(false)`.
* **Smallest span:** 30 minutes on intraday charts, 7 days on the History price chart, 5 days on Accuracy.
* **Labels:**
  * Times on round local-time steps of 15 min, 30 min, 1 h, 3 h, 6 h, 12 h or 24 h, written `HH:MM`. The weekday
    (`tor 03:00`) appears only when the visible span crosses local midnight.
  * Dates in the window's language: `16 dec`, `jan 2026`, `2026`.
  * Percentages with only the decimals the step needs: `+1 %`, `+0,5 %`, `+0,25 %`.
* **Every chart:**
  * labels on both axes;
  * grid lines only at labelled steps;
  * the legend as a row under the chart, only with more than one line;
  * hover shows real data only.
* Window texts in both `crates/app/i18n/en.ftl` and `sv.ftl` (a test fails otherwise).
* The UI reads only the `Snapshot`, plus the History tab's read-only store.
* Every task ends with `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and
  `cargo test --workspace` passing.

## Review Focus

1. **A fund with no points yet today** (just after the valuation point, markets closed): the Today chart shows the
   empty window with the valuation marker, no Reset button and no panic. Pinned in Task 3:
   `fit_y_with_no_points_gives_a_small_band_around_zero`.
2. **A History range with a single day of data** (a newly added fund, 1 m): the data span is shorter than the 7-day
   minimum, so clamping must centre the minimum span on the data and not invert. Pinned in Task 2:
   `clamp_keeps_the_minimum_span_when_the_data_is_shorter`.
3. **Daylight-saving days** (29 March, 25 October in Stockholm): time labels stay on round local hours across the
   change. Pinned in Task 2: `time_marks_stay_on_local_hours_across_dst`.
4. **Very flat or very large moves** (±0.02 % on a calm morning; Max range at +684 %): the percent step still gives
   at least two labels, with a sensible number of decimals. Pinned in Task 2: `pct_step_handles_tiny_and_huge_spans`.
5. **Switching fund, range or past day while zoomed:** the new chart starts unzoomed (the plot id includes a view
   key). Checked on screen in Task 6.

---

### Task 1: Today's line starts at today's valuation point

**Cause, found while planning.** `Engine::snapshot` reads intraday points with `TimeRange { start: r, end: now }`, and
`BETWEEN` is inclusive. The point stored exactly at `r` is the previous window's final estimate, so the line starts at
yesterday's move. In stored data: `2026-12-16T22:00:00Z +4.197 %`, then `2026-12-17T00:05:00Z +0.056 %`. The History
tab already reads `start + 1 s` (`history.rs`, past-day curves). The backfill's gap search (`estimates.rs`, the
`stored` list) uses the same inclusive range: the old point at `r` counts as today's, so a gap right after `r` is not
filled.

**Files:**
- Modify: `crates/engine/src/engine.rs` (`snapshot`, test `the_first_snapshot_shows_what_is_stored`)
- Modify: `crates/engine/src/engine/estimates.rs` (backfill gap search)

**Interfaces:**
- Produces: `fn since_valuation(r: DateTime<Utc>, now: DateTime<Utc>) -> TimeRange` in `engine.rs`, returning
  `start: r + 1 s, end: now`. It is the only place today's points are read from.

- [ ] **Step 1: Extend the failing test.** In `the_first_snapshot_shows_what_is_stored`, add yesterday's final at
  exactly Monday's valuation point (`16:00 Europe/Stockholm` = `15:00Z`) to `points`:
  `point("2026-12-14T15:00:00Z", 0.042)`. After the existing asserts, add:

  ```rust
  assert_eq!(f.series[0].ts, t("2026-12-15T09:00:00Z"), "the point at the valuation point is yesterday's final");
  ```

- [ ] **Step 2: Run it and watch it fail.**
  `cargo test -p fondkoll-engine the_first_snapshot_shows_what_is_stored`. Expected: FAIL on the `series.len()`
  assert (3, not 2).
- [ ] **Step 3: Add `since_valuation` and use it** in `snapshot` and in the backfill's `stored` read.
- [ ] **Step 4: Run it and watch it pass,** then run `cargo test -p fondkoll-engine`. Expected: all pass.
- [ ] **Step 5: Commit:** `Start today's line after the valuation point, not at yesterday's final`.

### Task 2: Pure chart helpers

**Files:**
- Create: `crates/app/src/chart.rs` (add `mod chart;` in `main.rs`)

**Interfaces:**
- Produces, all `pub(crate)`. `x` values are Unix seconds for time charts, `NaiveDate::num_days_from_ce` for date
  charts, and the day index on Accuracy. `y` values are percent (`r * 100`).
  * `const TIME_STEPS: [i64; 7] = [900, 1800, 3600, 10800, 21600, 43200, 86400]` (seconds).
  * `fn time_step(span_secs: f64, width_px: f32) -> i64`: the smallest step in `TIME_STEPS` with at least 90 px
    between labels.
  * `fn time_marks(bounds: (f64, f64), step: i64, offset: impl Fn(i64) -> i64) -> Vec<f64>`: marks, bounds inclusive, where local time
    (UTC + `offset(utc_secs)` seconds) is a multiple of `step`. In the app `offset` is `chrono::Local`'s offset at
    that instant; tests pass a fixed or DST-switching closure.
  * `fn time_label(x: f64, step: i64, crosses_midnight: bool) -> String`: `HH:MM`, prefixed by the short weekday
    (`locale::day_name`) when `crosses_midnight`.
  * `enum DateStep { Day, Week, Month, Quarter, Year }`;
    `fn date_step(span_days: f64, width_px: f32) -> DateStep` (at least 90 px between labels);
    `fn date_marks(bounds: (f64, f64), step: DateStep) -> Vec<f64>` (Week on Mondays, Month on the 1st, Quarter on
    1 Jan/Apr/Jul/Oct, Year on 1 Jan);
    `fn date_label(day: NaiveDate, step: DateStep) -> String` (`16 dec` for Day/Week, `jan 2026` for Month/Quarter,
    `2026` for Year, via `locale`).
  * `const PCT_STEPS: [f64; 10] = [0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0]`;
    `fn pct_step(span: f64, height_px: f32) -> f64`: the smallest step with at least 32 px between labels, past the
    largest the next multiples of 50 (100, 150, …);
    `fn pct_marks(bounds: (f64, f64), step: f64) -> Vec<f64>`;
    `fn pct_label(y: f64, step: f64) -> String`: `locale::pct(y / 100, digits)` with digits 0 for steps ≥ 1, 1 for
    0.5, 2 for smaller.
  * `fn clamp_view(view: (f64, f64), data: (f64, f64), min_span: f64) -> (f64, f64)`:
    * keeps the view inside `data`;
    * widens to `min_span` around the view's centre;
    * when `data` is shorter than `min_span`, returns `min_span` centred on the data's centre;
    * never inverts.
  * `fn fit_y(values: impl Iterator<Item = f64>) -> (f64, f64)`:
    * min/max of the values, padded by 10 % of the span (at least 0.05);
    * includes 0 when 0 is within 1 percentage point of the values, or closer than twice their span;
    * with no values: `(-0.5, 0.5)`.
  * `fn nearest(xs: &[f64], x: f64) -> Option<usize>`: index of the closest x (xs sorted); `None` when empty.

- [ ] **Step 1: Write the failing tests** in `chart.rs`'s test module. Use `Language::Sv` through the `_in`
  variants, or `locale::set_language` as the existing tests in `locale.rs` do.

  ```rust
  #[test] fn time_step_gives_room_for_labels() {
      assert_eq!(time_step(86_400.0, 800.0), 10_800);   // a day on 800 px: 3 h
      assert_eq!(time_step(7_200.0, 800.0), 900);       // two hours: 15 min
  }
  #[test] fn time_marks_stay_on_local_hours_across_dst() {
      // 2026-03-29 01:00Z is when Stockholm goes from +1 h to +2 h.
      let switch = 1_774_746_000;
      let off = |t: i64| if t < switch { 3600 } else { 7200 };
      let marks = time_marks(((switch - 7200) as f64, (switch + 7200) as f64), 3600, off);
      assert!(marks.iter().all(|m| ((*m as i64) + off(*m as i64)) % 3600 == 0));
      assert_eq!(marks.len(), 5); // bounds inclusive: 23:00Z, 00:00Z … 03:00Z
  }
  #[test] fn date_marks_fall_on_month_starts() {
      let d = |s: &str| f64::from(s.parse::<NaiveDate>().unwrap().num_days_from_ce());
      assert_eq!(date_marks((d("2026-01-10"), d("2026-04-20")), DateStep::Month),
                 vec![d("2026-02-01"), d("2026-03-01"), d("2026-04-01")]);
  }
  #[test] fn pct_step_handles_tiny_and_huge_spans() {
      assert_eq!(pct_step(0.04, 240.0), 0.05);
      assert_eq!(pct_step(700.0, 280.0), 100.0);
  }
  #[test] fn pct_labels_drop_needless_decimals() {   // Swedish
      assert_eq!(pct_label(1.0, 1.0), "+1\u{a0}%");
      assert_eq!(pct_label(0.5, 0.5), "+0,5\u{a0}%");
      assert_eq!(pct_label(0.25, 0.25), "+0,25\u{a0}%");
  }
  #[test] fn clamp_keeps_the_view_inside_the_data() {
      assert_eq!(clamp_view((-50.0, 50.0), (0.0, 1000.0), 10.0), (0.0, 100.0));
      assert_eq!(clamp_view((990.0, 1100.0), (0.0, 1000.0), 10.0), (890.0, 1000.0));
      assert_eq!(clamp_view((500.0, 502.0), (0.0, 1000.0), 10.0), (496.0, 506.0));
  }
  #[test] fn clamp_keeps_the_minimum_span_when_the_data_is_shorter() {
      assert_eq!(clamp_view((0.0, 1.0), (100.0, 101.0), 7.0), (97.0, 104.0));
  }
  #[test] fn fit_y_includes_zero_when_near() {
      let (lo, hi) = fit_y([0.6, 0.9].into_iter());
      assert!(lo <= 0.0 && hi > 0.9);
      let (lo, _) = fit_y([20.0, 30.0].into_iter());
      assert!(lo > 0.0, "0 is more than a span away");
  }
  #[test] fn fit_y_with_no_points_gives_a_small_band_around_zero() {
      assert_eq!(fit_y(std::iter::empty()), (-0.5, 0.5));
  }
  #[test] fn nearest_snaps_to_the_closest_point() {
      assert_eq!(nearest(&[0.0, 10.0, 20.0], 14.0), Some(1));
      assert_eq!(nearest(&[], 1.0), None);
  }
  ```

- [ ] **Step 2: Run them and watch them fail.** `cargo test -p fondkoll chart::`. Expected: does not compile, the
  functions are missing.
- [ ] **Step 3: Implement the helpers** listed under Interfaces.
- [ ] **Step 4: Run them and watch them pass.** `cargo test -p fondkoll chart::`. Expected: PASS.
- [ ] **Step 5: Commit:** `Chart helpers: round axis steps, labels, view limits, fitted scale`.

### Task 3: The chart wrapper, used by the Today chart

**Files:**
- Modify: `crates/app/src/chart.rs`
- Modify: `crates/app/src/ui.rs` (`chart`)
- Modify: `crates/app/i18n/en.ftl`, `sv.ftl`

**Interfaces:**
- Consumes: Task 2's helpers.
- Produces:
  * `enum XAxis { Time, Date, Index(Box<dyn Fn(usize) -> String>) }`.
  * `struct Series { name: String, points: Vec<[f64; 2]>, color: Color32, width: f32, dashed: bool, dots: bool,
    in_legend: bool }`.
  * `struct TimeChart { id: egui::Id, height: f32, x: XAxis, data_x: (f64, f64), min_span: f64, link: Option<egui::Id> }`,
    with `fn show(self, ui: &mut Ui, series: &[Series], extra: impl FnOnce(&mut PlotUi)) -> egui::Response`.
    `show` does the following:
    1. Configures the plot as Global Constraints say, with the grid spacers and formatters from Task 2.
       `label_formatter` returns `None`, because the wrapper draws its own hover.
    2. Each frame, clamps the x bounds with `clamp_view(.., data_x, min_span)` and sets y with `fit_y` over the
       points inside the visible x range, via `set_plot_bounds_x/_y`. While not zoomed, the view is `data_x`.
    3. Hover: on the pointer, `nearest` per series. Within 12 px, draw a `VLine` at the snapped x and a popup with
       the time or date and each series' value (`pct(y / 100, 2)`).
    4. Reset: while the view differs from `data_x`, a small `chart-reset` button in the top right corner. Clicking
       it, or double-clicking the chart, resets.
    5. Hint: the first time in the process (a `static AtomicBool`) that a plain wheel turns over any chart, show
       `chart-zoom-hint` muted in the chart's top left corner for 3 s.
    6. Legend: under the plot, a horizontal row of a colour swatch and name per series with `in_legend`, when there
       are two or more.
    7. `link`: when set, `link_axis(link, [true, false])` and `link_cursor(link, [true, false])`.
- New texts:
  * `chart-reset = Reset` / `Återställ`
  * `chart-zoom-hint = Ctrl + scroll to zoom` / `Ctrl + scrolla för att zooma`
  * `today-price-set = official price set { $time }` / `fondkursen sätts { $time }`

- [ ] **Step 1: Write a failing test** for the one pure piece the wrapper adds: which series values count for the
  fitted scale.

  ```rust
  #[test] fn visible_values_only_counts_points_in_view() {
      let s = [[0.0, 5.0], [10.0, 1.0], [20.0, 2.0], [30.0, 9.0]];
      let v: Vec<f64> = visible_values(&s, (5.0, 25.0)).collect();
      assert_eq!(v, vec![1.0, 2.0]);
  }
  ```

  Signature: `fn visible_values(points: &[[f64; 2]], x: (f64, f64)) -> impl Iterator<Item = f64> + '_`.
- [ ] **Step 2: Run it and watch it fail.** `cargo test -p fondkoll visible_values`.
- [ ] **Step 3: Implement `visible_values`, `TimeChart`, `Series` and `XAxis`.**
- [ ] **Step 4: Move the Today chart onto `TimeChart`.**
  * `XAxis::Time`, `data_x` from `f.reference` to `f.next_valuation`, falling back to the series' ends.
    `min_span` is 1800.
  * One series per run, as today, but the backfilled runs are solid, colour `color.gamma_multiply(0.55)` and not in
    the legend.
  * In `extra`: a point and a text `pct(last, 2)` just right of the latest point. When `f.next_valuation` is set,
    a faint `VLine` there with `today-price-set` (time in local `HH:MM`) at its top.
  * Plot id: `("intraday", f.isin, f.reference)`.
- [ ] **Step 5: Run the checks:** `cargo fmt --all`, clippy `-D warnings`, `cargo test --workspace` (the i18n test
  checks both `.ftl` files). Expected: all pass.
- [ ] **Step 6: Commit:** `Zoomable charts: shared wrapper, used by the Today chart`.

### Task 4: History charts and the returns table

**Files:**
- Modify: `crates/app/src/history.rs` (`chart`, the past-day chart, `returns_table`)
- Modify: `crates/app/i18n/en.ftl`, `sv.ftl` if a new text is needed

**Interfaces:**
- Consumes: `TimeChart`, `Series`, `XAxis` (Task 3); `day_x`/`x_day` stay in `history.rs`.

- [ ] **Step 1: Price chart on `TimeChart`.**
  * `XAxis::Date`, `data_x` from the range start to the last day, `min_span` 7.
  * Fund solid at width 2, compared funds solid at 1.5, benchmarks dashed. All are in the legend, which replaces the
    `Legend` inside the plot.
  * Plot id `("history", id, self.range)`, so a range button resets.
- [ ] **Step 2: Returns table** wrapped in `egui::ScrollArea::horizontal()`, so a narrow window scrolls it sideways.
- [ ] **Step 3: Past-day chart on `TimeChart`.**
  * `XAxis::Time`, `data_x` = `(w.start, w.end)`, `min_span` 1800.
  * Series: estimate (legend). In `extra`:
    * the final-estimate point at `w.end`, labelled in the legend;
    * when `fin.actual` is set, the official-price `HLine`, also in the legend, with the text `accuracy-official-price`
      and `pct(a, 2)` at its right end inside the chart.
  * Plot id `("past_day_chart", f.isin, w.nav_date)`.
- [ ] **Step 4: Run the checks** (fmt, clippy, workspace tests). Expected: all pass.
- [ ] **Step 5: Commit:** `History: zoomable charts with legends below, returns table scrolls sideways`.

### Task 5: Accuracy charts

**Cause of the missing labels, found while planning.** `accuracy.rs` sets
`y_grid_spacer(uniform_grid_spacer(|_| [0.5, 1.0, 2.0]))`. With fixed steps and a ±span of several percent on 200 px,
the steps are closer than egui_plot's y label spacing (20–30 px), so it draws no labels. The shared percent spacer from
Task 2 picks steps from the height.

**Files:**
- Modify: `crates/app/src/accuracy.rs` (the `accuracy` and `errors` plots)

**Interfaces:**
- Consumes: `TimeChart` with `XAxis::Index(label)` (the existing day-label closure) and `link`.

- [ ] **Step 1: Estimate vs official on `TimeChart`.**
  * Remove the fixed spacer and the `include_y(±span)`.
  * Series: official muted, width 1.5, with dots of radius 2; estimate green, width 2, with dots of radius 2.5.
    Both are in the legend.
  * `data_x` `(0, days.len() - 1)`, `min_span` 5, `link` `Id::new(("accuracy-link", f.isin))`.
  * The hover popup shows both values and, when both exist, `accuracy-difference` with `pct(est - act, 2)`.
- [ ] **Step 2: Differences on `TimeChart`.**
  * Same `data_x`, `min_span` and `link`.
  * Bars drawn in `extra`, as now.
  * The typical-error lines dashed, in the legend once.
- [ ] **Step 3: Run the checks** (fmt, clippy, workspace tests). Expected: all pass.
- [ ] **Step 4: Commit:** `Accuracy: labelled, zoomable charts that move together`.

### Task 6: On-screen check and docs

**Files:**
- Modify: `docs/USER_GUIDE.md` (a short *Charts* paragraph: Ctrl + scroll or pinch to zoom, drag to move,
  double-click or Reset to go back)
- Modify: `docs/ARCHITECTURE.md` (UI file list: `app/src/chart.rs`)
- Modify: `docs/ROADMAP.md` (Better charts → done, with the spec path)

- [ ] **Step 1: Build and run a test copy.**
  * Build: `cargo build --release --bin fondkoll`.
  * Run it with the demo config only: `--config D:\Apps\fondkoll\target\demo\portfolio\fondkoll.toml`.
  * In Swedish and in English, check each chart against the spec:
    * labels on both axes, round steps;
    * Ctrl + scroll zooms, a plain wheel scrolls the tab, the hint shows once;
    * dragging stops at the ends;
    * Reset and double-click work;
    * switching fund, range or day resets;
    * hover snaps and shows nothing over empty space;
    * legends under the charts;
    * the Accuracy charts move together;
    * the returns table scrolls sideways in a narrow window;
    * Today starts near 0.
  * Fix anything that fails, with a test where the cause is in a helper.
- [ ] **Step 2: Update the three docs.**
- [ ] **Step 3: Run the checks** (fmt, clippy, workspace tests). Expected: all pass.
- [ ] **Step 4: Commit:** `Docs: charts zoom and move; Better charts done`.
