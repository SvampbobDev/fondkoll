//! Shared chart pieces: round axis steps and their labels, view limits, the
//! fitted up/down scale and hover snapping.
//!
//! `x` values are Unix seconds on time charts, `NaiveDate::num_days_from_ce`
//! on date charts and the day index on the Accuracy charts. `y` values are
//! percent (`r * 100`).

use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{Datelike, Local, NaiveDate, TimeZone, Utc, Weekday};
use eframe::egui::{self, Align2, Color32, Id, Rect, Response, RichText, Stroke, Ui, Vec2b};
use egui_plot::{GridInput, GridMark, Line, LineStyle, Plot, PlotPoint, PlotPoints, PlotUi, Points, VLine};

use crate::i18n::{Language, language};
use crate::locale;
use crate::theme::MUTED;

/// Least room between two axis labels, in points.
const X_LABEL_PX: f64 = 110.0;
const Y_LABEL_PX: f64 = 32.0;

/// Time steps in seconds, on round local times.
pub(crate) const TIME_STEPS: [i64; 7] = [900, 1800, 3600, 10_800, 21_600, 43_200, 86_400];

/// The smallest time step that leaves room for its labels.
pub(crate) fn time_step(span_secs: f64, width_px: f32) -> i64 {
    let least = span_secs.abs() * X_LABEL_PX / f64::from(width_px.max(1.0));
    TIME_STEPS
        .into_iter()
        .find(|s| *s as f64 >= least)
        .unwrap_or_else(|| (least / 86_400.0).ceil() as i64 * 86_400)
}

/// The instants within `bounds` (inclusive) where local time, UTC plus
/// `offset(utc_secs)` seconds, is a multiple of `step`. A local time that does
/// not exist (the hour skipped in spring) gives no mark.
pub(crate) fn time_marks(bounds: (f64, f64), step: i64, offset: impl Fn(i64) -> i64) -> Vec<f64> {
    let (lo, hi) = (bounds.0.min(bounds.1), bounds.0.max(bounds.1));
    if !lo.is_finite() || !hi.is_finite() || step <= 0 {
        return Vec::new();
    }
    let (lo, hi) = (lo.ceil() as i64, hi.floor() as i64);
    let mut marks: Vec<f64> = Vec::new();
    let mut local = (lo + offset(lo)).div_euclid(step) * step;
    loop {
        // UTC for this local time: two rounds settle the offset.
        let guess = local - offset(local - offset(lo));
        let utc = local - offset(guess);
        if utc > hi {
            break;
        }
        if utc >= lo && utc + offset(utc) == local && marks.last() != Some(&(utc as f64)) {
            marks.push(utc as f64);
        }
        local += step;
    }
    marks
}

/// The window's local offset from UTC at `utc_secs`, in seconds.
pub(crate) fn local_offset(utc_secs: i64) -> i64 {
    Local
        .timestamp_opt(utc_secs, 0)
        .single()
        .map_or(0, |t| i64::from(t.offset().local_minus_utc()))
}

/// `16:00`, or `tor 16:00` when the visible span crosses midnight.
pub(crate) fn time_label(x: f64, crosses_midnight: bool) -> String {
    let Some(t) = Utc.timestamp_opt(x as i64, 0).single() else {
        return String::new();
    };
    if crosses_midnight {
        locale::day_time(t)
    } else {
        locale::time(t)
    }
}

/// Whether the span from `lo` to `hi` (Unix seconds) holds a local midnight.
pub(crate) fn crosses_midnight(lo: f64, hi: f64) -> bool {
    let day = |x: f64| {
        let s = x as i64;
        (s + local_offset(s)).div_euclid(86_400)
    };
    lo.is_finite() && hi.is_finite() && day(lo) != day(hi)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DateStep {
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

impl DateStep {
    fn days(self) -> f64 {
        match self {
            Self::Day => 1.0,
            Self::Week => 7.0,
            Self::Month => 30.44,
            Self::Quarter => 91.3,
            Self::Year => 365.25,
        }
    }

    fn marks(self, d: NaiveDate) -> bool {
        match self {
            Self::Day => true,
            Self::Week => d.weekday() == Weekday::Mon,
            Self::Month => d.day() == 1,
            Self::Quarter => d.day() == 1 && d.month() % 3 == 1,
            Self::Year => d.day() == 1 && d.month() == 1,
        }
    }
}

/// The smallest date step that leaves room for its labels.
pub(crate) fn date_step(span_days: f64, width_px: f32) -> DateStep {
    let least = span_days.abs() * X_LABEL_PX / f64::from(width_px.max(1.0));
    [DateStep::Day, DateStep::Week, DateStep::Month, DateStep::Quarter]
        .into_iter()
        .find(|s| s.days() >= least)
        .unwrap_or(DateStep::Year)
}

/// The days within `bounds` (inclusive) that start a `step`.
pub(crate) fn date_marks(bounds: (f64, f64), step: DateStep) -> Vec<f64> {
    let (lo, hi) = (bounds.0.min(bounds.1), bounds.0.max(bounds.1));
    if !lo.is_finite() || !hi.is_finite() {
        return Vec::new();
    }
    let (lo, hi) = (lo.ceil().max(1.0) as i32, hi.floor().min(f64::from(i32::MAX)) as i32);
    (lo..=hi)
        .filter_map(NaiveDate::from_num_days_from_ce_opt)
        .filter(|d| step.marks(*d))
        .map(|d| f64::from(d.num_days_from_ce()))
        .collect()
}

/// `16 dec` for days and weeks, `jan 2026` for months and quarters, `2026`.
pub(crate) fn date_label_in(lang: Language, day: NaiveDate, step: DateStep) -> String {
    match step {
        DateStep::Day | DateStep::Week => locale::day_month_in(lang, day),
        DateStep::Month | DateStep::Quarter => {
            format!("{} {}", locale::month_name_in(lang, day.month()), day.year())
        }
        DateStep::Year => day.year().to_string(),
    }
}

pub(crate) fn date_label(day: NaiveDate, step: DateStep) -> String {
    date_label_in(language(), day, step)
}

/// Percent steps, in percentage points.
pub(crate) const PCT_STEPS: [f64; 10] = [0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0];

/// The smallest percent step that leaves room for its labels; past the
/// largest, the next multiple of 50.
pub(crate) fn pct_step(span: f64, height_px: f32) -> f64 {
    let least = span.abs() * Y_LABEL_PX / f64::from(height_px.max(1.0));
    PCT_STEPS
        .into_iter()
        .find(|s| *s >= least)
        .unwrap_or_else(|| (least / 50.0).ceil() * 50.0)
}

/// The multiples of `step` within `bounds` (inclusive).
pub(crate) fn pct_marks(bounds: (f64, f64), step: f64) -> Vec<f64> {
    let (lo, hi) = (bounds.0.min(bounds.1), bounds.0.max(bounds.1));
    if !lo.is_finite() || !hi.is_finite() || step <= 0.0 || (hi - lo) / step > 1000.0 {
        return Vec::new();
    }
    let first = (lo / step).ceil() as i64;
    let last = (hi / step).floor() as i64;
    (first..=last).map(|k| k as f64 * step).collect()
}

/// The decimals a step needs: 0 for `1`, 1 for `0.5`, 2 for `0.25`.
fn decimals(step: f64) -> usize {
    (0..2)
        .find(|d| {
            let scaled = step * 10f64.powi(*d as i32);
            (scaled - scaled.round()).abs() < 1e-9
        })
        .unwrap_or(2)
}

/// `+1 %`, `+0,5 %`, `+0,25 %`: a percent label with the decimals its step
/// needs.
pub(crate) fn pct_label_in(lang: Language, y: f64, step: f64) -> String {
    if y.abs() < step * 1e-6 {
        return locale::share_in(lang, 0.0, 0); // the zero line: `0 %`, unsigned
    }
    locale::pct_in(lang, y / 100.0, decimals(step))
}

pub(crate) fn pct_label(y: f64, step: f64) -> String {
    pct_label_in(language(), y, step)
}

/// `view` kept inside `data` and at least `min_span` wide. When the data is
/// shorter than `min_span`, `min_span` centred on the data.
pub(crate) fn clamp_view(view: (f64, f64), data: (f64, f64), min_span: f64) -> (f64, f64) {
    let (d0, d1) = (data.0.min(data.1), data.0.max(data.1));
    let min_span = min_span.max(0.0);
    if d1 - d0 <= min_span {
        let c = (d0 + d1) / 2.0;
        return (c - min_span / 2.0, c + min_span / 2.0);
    }
    let (v0, v1) = (view.0.min(view.1), view.0.max(view.1));
    let width = (v1 - v0).clamp(min_span, d1 - d0);
    let c = (v0 + v1) / 2.0;
    let mut lo = c - width / 2.0;
    if lo < d0 {
        lo = d0;
    }
    if lo + width > d1 {
        lo = d1 - width;
    }
    (lo, lo + width)
}

/// An up/down range for `values` (percent): their span padded by a tenth (at
/// least 0.05), including 0 when it is within 1 percentage point of them or
/// closer than twice their span. With no values, `(-0.5, 0.5)`.
pub(crate) fn fit_y(values: impl Iterator<Item = f64>) -> (f64, f64) {
    let (mut lo, mut hi) = values
        .filter(|v| v.is_finite())
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
    if lo > hi {
        return (-0.5, 0.5);
    }
    let span = hi - lo;
    let distance = if lo > 0.0 { lo } else { (-hi).max(0.0) };
    if distance <= 1.0 || distance < 2.0 * span {
        lo = lo.min(0.0);
        hi = hi.max(0.0);
    }
    let pad = (0.1 * (hi - lo)).max(0.05);
    (lo - pad, hi + pad)
}

/// The index of the x in `xs` (sorted) closest to `x`.
pub(crate) fn nearest(xs: &[f64], x: f64) -> Option<usize> {
    let i = xs.partition_point(|v| *v < x);
    match (i.checked_sub(1), xs.get(i)) {
        (Some(before), Some(after)) if x - xs[before] <= after - x => Some(before),
        (_, Some(_)) => Some(i),
        (Some(before), None) => Some(before),
        (None, None) => None,
    }
}

/// The y values of the points whose x is within `x` (inclusive).
pub(crate) fn visible_values(points: &[[f64; 2]], x: (f64, f64)) -> impl Iterator<Item = f64> + '_ {
    points.iter().filter(move |p| p[0] >= x.0 && p[0] <= x.1).map(|p| p[1])
}

/// The smallest step of 1, 2 or 5 times a power of ten that leaves room for
/// the labels of an index axis.
pub(crate) fn index_step(span: f64, width_px: f32) -> f64 {
    let least = span.abs() * X_LABEL_PX / f64::from(width_px.max(1.0));
    let mut base = 1.0;
    while base < 1e9 {
        if let Some(step) = [1.0, 2.0, 5.0].into_iter().map(|m| m * base).find(|s| *s >= least) {
            return step;
        }
        base *= 10.0;
    }
    base
}

// --- The chart wrapper ---------------------------------------------------

/// Room for the percent labels, the same on every chart so that charts
/// stacked above each other line up.
const Y_AXIS_WIDTH: f32 = 60.0;
/// Room for the time or date labels under a chart.
const X_AXIS_HEIGHT: f32 = 20.0;
/// How near the pointer must be to a point, in points, for the hover popup.
const HOVER_PX: f32 = 12.0;
/// How long the zoom hint shows, in seconds.
const HINT_SECS: f64 = 3.0;

/// Whether the zoom hint has been shown in this run of the program.
static HINT_SHOWN: AtomicBool = AtomicBool::new(false);

/// What the x values mean, and how they are labelled.
pub(crate) enum XAxis<'a> {
    /// Unix seconds.
    Time,
    /// `NaiveDate::num_days_from_ce`.
    Date,
    /// An index, labelled by the function.
    Index(Box<dyn Fn(usize) -> String + 'a>),
}

/// How a line is shown in the legend row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Swatch {
    Line,
    Dashed,
    Dot,
}

pub(crate) struct LegendItem {
    pub name: String,
    pub color: Color32,
    pub swatch: Swatch,
}

/// One line of a chart. Lines with the same name show one value in the
/// hover popup.
pub(crate) struct Series {
    pub name: String,
    /// Sorted by x.
    pub points: Vec<[f64; 2]>,
    pub color: Color32,
    pub width: f32,
    pub dashed: bool,
    /// Dots of this radius on every point.
    pub dots: Option<f32>,
    pub in_legend: bool,
    /// Shown under the value in the hover popup.
    pub note: Option<String>,
}

impl Series {
    pub(crate) fn line(name: impl Into<String>, points: Vec<[f64; 2]>, color: Color32, width: f32) -> Self {
        Self {
            name: name.into(),
            points,
            color,
            width,
            dashed: false,
            dots: None,
            in_legend: true,
            note: None,
        }
    }

    fn swatch(&self) -> Swatch {
        if self.dashed { Swatch::Dashed } else { Swatch::Line }
    }
}

/// The visible part of a chart.
#[derive(Debug, Clone, Copy)]
pub(crate) struct View {
    pub x: (f64, f64),
    pub y: (f64, f64),
}

/// A chart that zooms with Ctrl + scroll or pinch and moves when dragged,
/// along x only, within `data_x`.
pub(crate) struct TimeChart<'a> {
    id: Id,
    height: f32,
    x: XAxis<'a>,
    data_x: (f64, f64),
    min_span: f64,
    link: Option<Id>,
    y_include: Vec<f64>,
    legend_extra: Vec<LegendItem>,
    hover_note: Option<Box<dyn Fn(f64) -> Option<String> + 'a>>,
}

/// State shared by linked charts: the zoomed view and the hovered x.
#[derive(Debug, Clone, Copy, Default)]
struct Shared {
    view: Option<(f64, f64)>,
    hover: Option<(f64, u64, Id)>,
}

/// One chart's own state.
#[derive(Debug, Clone, Copy, Default)]
struct Own {
    /// The x range set in the last frame; a different range now is the user's.
    last_set: Option<(f64, f64)>,
    hint_until: Option<f64>,
}

struct HoverRow {
    name: String,
    color: Color32,
    y: f64,
}

struct Hover {
    x: f64,
    rows: Vec<HoverRow>,
    note: Option<String>,
}

impl<'a> TimeChart<'a> {
    /// `id` names the chart's zoom; a new id starts unzoomed.
    pub(crate) fn new(
        id: impl std::hash::Hash + std::fmt::Debug,
        height: f32,
        x: XAxis<'a>,
        data_x: (f64, f64),
        min_span: f64,
    ) -> Self {
        Self {
            id: Id::unique(id),
            height,
            x,
            data_x: (data_x.0.min(data_x.1), data_x.0.max(data_x.1)),
            min_span,
            link: None,
            y_include: Vec::new(),
            legend_extra: Vec::new(),
            hover_note: None,
        }
    }

    /// Charts with the same link zoom, move and hover together.
    pub(crate) fn link(mut self, link: impl std::hash::Hash + std::fmt::Debug) -> Self {
        self.link = Some(Id::unique(link));
        self
    }

    /// A y value the up/down scale must show, such as a line drawn in `extra`.
    pub(crate) fn include_y(mut self, y: f64) -> Self {
        self.y_include.push(y);
        self
    }

    /// A line under the values in the hover popup, for the hovered x.
    pub(crate) fn hover_note(mut self, note: impl Fn(f64) -> Option<String> + 'a) -> Self {
        self.hover_note = Some(Box::new(note));
        self
    }

    /// A legend entry for something drawn in `extra`.
    pub(crate) fn legend(mut self, name: impl Into<String>, color: Color32, swatch: Swatch) -> Self {
        self.legend_extra.push(LegendItem {
            name: name.into(),
            color,
            swatch,
        });
        self
    }

    /// Draws the chart, then the legend row under it. `extra` draws more on
    /// the plot, knowing the visible part.
    pub(crate) fn show(self, ui: &mut Ui, series: &[Series], extra: impl FnOnce(&mut PlotUi<'_>, View)) -> Response {
        let shared_id = self.link.unwrap_or(self.id).with("chart-shared");
        let own_id = self.id.with("chart-own");
        let mut shared: Shared = ui.data(|d| d.get_temp(shared_id)).unwrap_or_default();
        let mut own: Own = ui.data(|d| d.get_temp(own_id)).unwrap_or_default();
        let frame = ui.ctx().cumulative_pass_nr();
        let width = (ui.available_width() - Y_AXIS_WIDTH).max(50.0);
        let plot_height = (self.height - X_AXIS_HEIGHT).max(20.0);
        let (data_x, min_span, id) = (self.data_x, self.min_span, self.id);
        let xaxis = &self.x;
        let y_include = &self.y_include;

        let plot = Plot::new("chart")
            .id(id)
            .height(self.height)
            .allow_zoom(Vec2b::new(true, false))
            .allow_drag(Vec2b::new(true, false))
            .allow_scroll(false)
            .allow_boxed_zoom(false)
            .allow_double_click_reset(false)
            .show_x(false)
            .show_y(false)
            .y_axis_min_width(Y_AXIS_WIDTH)
            .grid_color(MUTED.gamma_multiply(0.35))
            .x_grid_spacer(move |input: GridInput| x_marks(xaxis, input.bounds, width))
            .y_grid_spacer(move |input: GridInput| {
                let (lo, hi) = input.bounds;
                let step = pct_step(hi - lo, plot_height);
                pct_marks((lo, hi), step)
                    .into_iter()
                    .map(|value| GridMark { value, step_size: step })
                    .collect()
            })
            .x_axis_formatter(move |mark, range| x_label(xaxis, mark.value, (*range.start(), *range.end()), width))
            .y_axis_formatter(|mark, _| pct_label(mark.value, mark.step_size));

        let shown = plot.show(ui, |p| {
            // A range other than the one set last frame is the user's zoom or drag.
            let b = p.plot_bounds();
            let current = (b.min()[0], b.max()[0]);
            if let Some(last) = own.last_set
                && !same(current, last)
            {
                shared.view = Some(current);
            }
            let full = clamp_view(data_x, data_x, min_span);
            let view_x = clamp_view(shared.view.unwrap_or(full), data_x, min_span);
            shared.view = (!same(view_x, full)).then_some(view_x);
            own.last_set = Some(view_x);
            let view_y = fit_y(
                series
                    .iter()
                    .flat_map(|s| visible_values(&s.points, view_x))
                    .chain(y_include.iter().copied()),
            );
            p.set_plot_bounds_x(view_x.0..=view_x.1);
            p.set_plot_bounds_y(view_y.0..=view_y.1);

            for s in series {
                let mut line = Line::new(s.name.as_str(), PlotPoints::from(s.points.clone()))
                    .color(s.color)
                    .width(s.width);
                if s.dashed {
                    line = line.style(LineStyle::dashed_loose());
                }
                p.line(line);
                if let Some(radius) = s.dots {
                    p.points(
                        Points::new(s.name.as_str(), PlotPoints::from(s.points.clone()))
                            .radius(radius)
                            .color(s.color),
                    );
                }
            }
            extra(p, View { x: view_x, y: view_y });

            let hover = hover(p, series);
            let cursor = hover.as_ref().map(|h| h.x).or_else(|| match shared.hover {
                Some((x, at, from)) if from != id && at + 1 >= frame => Some(x),
                _ => None,
            });
            if let Some(x) = cursor {
                p.vline(
                    VLine::new("", x)
                        .color(crate::theme::TEXT.gamma_multiply(0.7))
                        .width(1.0),
                );
            }
            hover
        });

        let frame_rect = *shown.transform.frame();
        let response = shown.response;
        if let Some(h) = shown.inner {
            shared.hover = Some((h.x, frame, id));
            let title = hover_title(xaxis, h.x);
            let extra_note = self.hover_note.as_ref().and_then(|n| n(h.x));
            // Drawn directly, not as an egui tooltip: a tooltip waits for the
            // pointer to stand still and hides as soon as it moves.
            let pointer = ui.ctx().pointer_hover_pos().unwrap_or(frame_rect.center());
            let (pivot, offset) = if pointer.x > frame_rect.center().x {
                (Align2::RIGHT_TOP, egui::vec2(-16.0, 16.0))
            } else {
                (Align2::LEFT_TOP, egui::vec2(16.0, 16.0))
            };
            egui::Area::new(popup_id(id))
                .order(egui::Order::Tooltip)
                .interactable(false)
                .pivot(pivot)
                .fixed_pos(pointer + offset)
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.label(RichText::new(title).small().color(MUTED));
                        for row in &h.rows {
                            ui.horizontal(|ui| {
                                swatch(ui, row.color, Swatch::Line);
                                ui.label(&row.name);
                                ui.label(RichText::new(locale::pct(row.y / 100.0, 2)).strong());
                            });
                        }
                        if let Some(note) = &h.note {
                            ui.label(RichText::new(note).small().color(MUTED));
                        }
                        if let Some(note) = &extra_note {
                            ui.label(RichText::new(note).small());
                        }
                    })
                });
        }

        // Reset: double-click, or the button while zoomed.
        if shared.view.is_some() {
            let size = egui::vec2(90.0, 20.0);
            let rect = Rect::from_min_size(frame_rect.right_top() + egui::vec2(-size.x - 4.0, 4.0), size);
            // In a child of its own: `ui.put` would move the layout cursor up into the chart.
            let mut corner = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::right_to_left(egui::Align::Min)),
            );
            let reset = corner.add(egui::Button::new(RichText::new(t!("chart-reset")).small()));
            if reset.clicked() || response.double_clicked() {
                shared.view = None;
                ui.ctx().request_repaint();
            }
        }

        // The zoom hint, the first time a plain wheel turns over a chart.
        let now = ui.input(|i| i.time);
        let plain_wheel = ui.input(|i| i.smooth_scroll_delta.y != 0.0 && !i.modifiers.command);
        if response.hovered() && plain_wheel && !HINT_SHOWN.swap(true, Ordering::Relaxed) {
            own.hint_until = Some(now + HINT_SECS);
        }
        if let Some(until) = own.hint_until {
            if now < until {
                ui.painter().text(
                    frame_rect.left_top() + egui::vec2(6.0, 4.0),
                    Align2::LEFT_TOP,
                    t!("chart-zoom-hint"),
                    egui::FontId::proportional(crate::theme::SMALL),
                    crate::theme::TEXT,
                );
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(until - now));
            } else {
                own.hint_until = None;
            }
        }

        // The legend row, when there is more than one line.
        let items = legend_items(series, self.legend_extra);
        if items.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                for item in &items {
                    swatch(ui, item.color, item.swatch);
                    ui.label(RichText::new(&item.name).small().color(MUTED));
                    ui.add_space(10.0);
                }
            });
        }

        ui.data_mut(|d| {
            d.insert_temp(shared_id, shared);
            d.insert_temp(own_id, own);
        });
        response
    }
}

/// The legend's entries: one per line name, so a line drawn in pieces (live and
/// filled-in runs) is listed once, then `extra`.
fn legend_items(series: &[Series], extra: Vec<LegendItem>) -> Vec<LegendItem> {
    let mut items: Vec<LegendItem> = Vec::new();
    for s in series.iter().filter(|s| s.in_legend) {
        if !items.iter().any(|i| i.name == s.name) {
            items.push(LegendItem {
                name: s.name.clone(),
                color: s.color,
                swatch: s.swatch(),
            });
        }
    }
    items.extend(extra);
    items
}

/// Whether two ranges are the same but for rounding.
fn same(a: (f64, f64), b: (f64, f64)) -> bool {
    let tol = (b.1 - b.0).abs().max(1e-9) * 1e-6;
    (a.0 - b.0).abs() <= tol && (a.1 - b.1).abs() <= tol
}

fn x_marks(axis: &XAxis<'_>, bounds: (f64, f64), width: f32) -> Vec<GridMark> {
    let (lo, hi) = bounds;
    // No mark within half a label of the right edge, where its label would be cut off.
    let edge = (hi - lo) * X_LABEL_PX / 2.0 / f64::from(width.max(1.0));
    let bounds = (lo, hi - edge);
    let mark = |step_size: f64| move |value: f64| GridMark { value, step_size };
    match axis {
        XAxis::Time => {
            let step = time_step(hi - lo, width);
            time_marks(bounds, step, local_offset)
                .into_iter()
                .map(mark(step as f64))
                .collect()
        }
        XAxis::Date => {
            let step = date_step(hi - lo, width);
            date_marks(bounds, step).into_iter().map(mark(step.days())).collect()
        }
        XAxis::Index(_) => {
            let step = index_step(hi - lo, width);
            pct_marks((lo.max(0.0), bounds.1), step)
                .into_iter()
                .map(mark(step))
                .collect()
        }
    }
}

fn x_label(axis: &XAxis<'_>, x: f64, range: (f64, f64), width: f32) -> String {
    match axis {
        XAxis::Time => time_label(x, crosses_midnight(range.0, range.1)),
        XAxis::Date => NaiveDate::from_num_days_from_ce_opt(x.round() as i32)
            .map(|d| date_label(d, date_step(range.1 - range.0, width)))
            .unwrap_or_default(),
        XAxis::Index(label) if x >= 0.0 && x.fract() == 0.0 => label(x as usize),
        XAxis::Index(_) => String::new(),
    }
}

/// The hover popup's first line: the time or date of the point.
fn hover_title(axis: &XAxis<'_>, x: f64) -> String {
    match axis {
        XAxis::Time => locale::day_time_ts(x),
        XAxis::Date => NaiveDate::from_num_days_from_ce_opt(x.round() as i32)
            .map(locale::long_date)
            .unwrap_or_default(),
        XAxis::Index(label) => label(x.max(0.0).round() as usize),
    }
}

/// The id of a chart's hover popup.
fn popup_id(id: Id) -> Id {
    id.with("chart-popup")
}

/// The points under the pointer: the nearest point's x, and each line's
/// value there. Nothing when no point is within `HOVER_PX` of the pointer.
fn hover(p: &PlotUi<'_>, series: &[Series]) -> Option<Hover> {
    if !p.response().hovered() {
        return None;
    }
    let pointer = p.pointer_coordinate()?;
    let screen_x = |x: f64| p.screen_from_plot(PlotPoint::new(x, 0.0)).x;
    let px = screen_x(pointer.x);
    let nearest_x = |s: &Series, x: f64| {
        let xs: Vec<f64> = s.points.iter().map(|q| q[0]).collect();
        nearest(&xs, x).map(|i| s.points[i])
    };
    let (x, _) = series
        .iter()
        .filter_map(|s| nearest_x(s, pointer.x))
        .map(|q| (q[0], (screen_x(q[0]) - px).abs()))
        .filter(|(_, d)| *d <= HOVER_PX)
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    let mut rows: Vec<HoverRow> = Vec::new();
    let mut note = None;
    for s in series {
        if rows.iter().any(|r| r.name == s.name) {
            continue;
        }
        let Some(q) = nearest_x(s, x) else { continue };
        if (screen_x(q[0]) - screen_x(x)).abs() > HOVER_PX {
            continue;
        }
        if note.is_none() && q[0] == x {
            note.clone_from(&s.note);
        }
        rows.push(HoverRow {
            name: s.name.clone(),
            color: s.color,
            y: q[1],
        });
    }
    Some(Hover { x, rows, note })
}

/// A small sample of a line, dashed line or dot, for the legend and popup.
fn swatch(ui: &mut Ui, color: Color32, kind: Swatch) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 10.0), egui::Sense::hover());
    let painter = ui.painter();
    let (l, r, y) = (rect.left(), rect.right(), rect.center().y);
    let stroke = Stroke::new(2.0, color);
    match kind {
        Swatch::Line => {
            painter.line_segment([egui::pos2(l, y), egui::pos2(r, y)], stroke);
        }
        Swatch::Dashed => {
            painter.line_segment([egui::pos2(l, y), egui::pos2(l + 6.0, y)], stroke);
            painter.line_segment([egui::pos2(r - 6.0, y), egui::pos2(r, y)], stroke);
        }
        Swatch::Dot => {
            painter.circle_filled(rect.center(), 4.0, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::{Datelike, NaiveDate};

    use super::*;
    use crate::i18n::Language;

    #[test]
    fn a_line_drawn_in_pieces_is_one_legend_entry() {
        let pts = vec![[0.0, 0.0], [1.0, 1.0]];
        let est = |c| Series::line("Estimate (SEK)", pts.clone(), c, 2.0);
        let series = [
            est(Color32::GREEN),
            est(Color32::GREEN),
            Series::line("NAV", pts.clone(), Color32::GRAY, 1.0),
        ];
        let names: Vec<String> = legend_items(&series, Vec::new()).into_iter().map(|i| i.name).collect();
        assert_eq!(names, ["Estimate (SEK)", "NAV"]);
    }

    #[test]
    fn time_step_gives_room_for_labels() {
        assert_eq!(time_step(86_400.0, 1000.0), 10_800); // a day on 1000 px: 3 h
        assert_eq!(time_step(7_200.0, 1000.0), 900); // two hours: 15 min
    }

    #[test]
    fn time_marks_stay_on_local_hours_across_dst() {
        // 2026-03-29 01:00Z is when Stockholm goes from +1 h to +2 h.
        let switch = 1_774_746_000;
        let off = |t: i64| if t < switch { 3600 } else { 7200 };
        let marks = time_marks(((switch - 7200) as f64, (switch + 7200) as f64), 3600, off);
        assert!(marks.iter().all(|m| ((*m as i64) + off(*m as i64)) % 3600 == 0));
        assert_eq!(marks.len(), 5); // bounds inclusive: 23:00Z, 00:00Z … 03:00Z
    }

    #[test]
    fn time_marks_skip_the_missing_local_hour() {
        // Two-hour steps in local time across the spring change: local 02:00
        // does not exist that night (clocks go from 02:00 to 03:00).
        let switch = 1_774_746_000;
        let off = |t: i64| if t < switch { 3600 } else { 7200 };
        let marks = time_marks(((switch - 7200) as f64, (switch + 4 * 3600) as f64), 7200, off);
        let local: Vec<i64> = marks
            .iter()
            .map(|m| (*m as i64 + off(*m as i64)) % 86_400 / 3600)
            .collect();
        assert_eq!(local, vec![0, 4, 6]);
    }

    #[test]
    fn date_marks_fall_on_month_starts() {
        let d = |s: &str| f64::from(s.parse::<NaiveDate>().unwrap().num_days_from_ce());
        assert_eq!(
            date_marks((d("2026-01-10"), d("2026-04-20")), DateStep::Month),
            vec![d("2026-02-01"), d("2026-03-01"), d("2026-04-01")]
        );
    }

    #[test]
    fn date_labels_per_step() {
        let day: NaiveDate = "2026-01-16".parse().unwrap();
        assert_eq!(date_label_in(Language::Sv, day, DateStep::Day), "16 jan");
        assert_eq!(date_label_in(Language::Sv, day, DateStep::Month), "jan 2026");
        assert_eq!(date_label_in(Language::Sv, day, DateStep::Year), "2026");
    }

    #[test]
    fn pct_step_handles_tiny_and_huge_spans() {
        assert_eq!(pct_step(0.04, 240.0), 0.05);
        assert_eq!(pct_step(700.0, 280.0), 100.0);
    }

    #[test]
    fn pct_labels_drop_needless_decimals() {
        assert_eq!(pct_label_in(Language::Sv, 1.0, 1.0), "+1\u{a0}%");
        assert_eq!(pct_label_in(Language::Sv, 0.5, 0.5), "+0,5\u{a0}%");
        assert_eq!(pct_label_in(Language::Sv, 0.25, 0.25), "+0,25\u{a0}%");
        assert_eq!(pct_label_in(Language::Sv, -0.2, 0.1), "-0,2\u{a0}%");
        assert_eq!(pct_label_in(Language::Sv, 0.0, 2.0), "0\u{a0}%");
        assert_eq!(pct_label_in(Language::En, 0.0, 0.25), "0%");
    }

    #[test]
    fn clamp_keeps_the_view_inside_the_data() {
        assert_eq!(clamp_view((-50.0, 50.0), (0.0, 1000.0), 10.0), (0.0, 100.0));
        assert_eq!(clamp_view((990.0, 1100.0), (0.0, 1000.0), 10.0), (890.0, 1000.0));
        assert_eq!(clamp_view((500.0, 502.0), (0.0, 1000.0), 10.0), (496.0, 506.0));
    }

    #[test]
    fn clamp_keeps_the_minimum_span_when_the_data_is_shorter() {
        assert_eq!(clamp_view((0.0, 1.0), (100.0, 101.0), 7.0), (97.0, 104.0));
    }

    #[test]
    fn fit_y_includes_zero_when_near() {
        let (lo, hi) = fit_y([0.6, 0.9].into_iter());
        assert!(lo <= 0.0 && hi > 0.9);
        let (lo, _) = fit_y([20.0, 30.0].into_iter());
        assert!(lo > 0.0, "0 is more than a span away");
    }

    #[test]
    fn fit_y_with_no_points_gives_a_small_band_around_zero() {
        assert_eq!(fit_y(std::iter::empty()), (-0.5, 0.5));
    }

    #[test]
    fn visible_values_only_counts_points_in_view() {
        let s = [[0.0, 5.0], [10.0, 1.0], [20.0, 2.0], [30.0, 9.0]];
        let v: Vec<f64> = visible_values(&s, (5.0, 25.0)).collect();
        assert_eq!(v, vec![1.0, 2.0]);
    }

    #[test]
    fn index_step_gives_room_for_labels() {
        assert_eq!(index_step(8.0, 1000.0), 1.0);
        assert_eq!(index_step(60.0, 1000.0), 10.0);
    }

    #[test]
    fn nearest_snaps_to_the_closest_point() {
        assert_eq!(nearest(&[0.0, 10.0, 20.0], 14.0), Some(1));
        assert_eq!(nearest(&[0.0, 10.0, 20.0], 16.0), Some(2));
        assert_eq!(nearest(&[], 1.0), None);
    }

    #[test]
    fn no_label_at_the_right_edge_where_it_would_be_cut_off() {
        let axis = XAxis::Index(Box::new(|i| i.to_string()));
        let marks: Vec<f64> = x_marks(&axis, (0.0, 10.0), 1100.0)
            .into_iter()
            .map(|m| m.value)
            .collect();
        assert_eq!(marks.first(), Some(&0.0));
        assert_eq!(marks.last(), Some(&9.0), "10 sits on the right edge");
    }

    // --- The wrapper, run headless with real egui frames ------------------

    use eframe::egui::{self, Context, Event, Modifiers, MouseWheelSource, MouseWheelUnit, RawInput, TouchPhase};

    const CHART: &str = "test-chart";
    const CENTRE: egui::Pos2 = egui::pos2(400.0, 100.0);

    fn wheel(dy: f32, modifiers: Modifiers) -> Event {
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: egui::vec2(0.0, dy),
            phase: TouchPhase::Move,
            source: MouseWheelSource::Wheel,
            modifiers,
        }
    }

    /// One frame of a chart over x 0..=1000 with a 100 wide minimum span; the
    /// zoomed view afterwards.
    fn frame(ctx: &Context, time: f64, events: Vec<Event>) -> Option<(f64, f64)> {
        frame_at(ctx, time, CENTRE, events)
    }

    fn frame_at(ctx: &Context, time: f64, pointer: egui::Pos2, events: Vec<Event>) -> Option<(f64, f64)> {
        let mut all = vec![Event::PointerMoved(pointer)];
        all.extend(events);
        let input = RawInput {
            time: Some(time),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
            events: all,
            ..Default::default()
        };
        let points: Vec<[f64; 2]> = (0..=100).map(|i| [f64::from(i) * 10.0, f64::from(i % 7)]).collect();
        let series = [Series::line("line", points, Color32::WHITE, 1.0)];
        let output = ctx.run_ui(input, |ui| {
            TimeChart::new(CHART, 200.0, XAxis::Time, (0.0, 1000.0), 100.0).show(ui, &series, |_, _| {});
        });
        output.drop_without_applying_deltas();
        let id = Id::unique(CHART).with("chart-shared");
        ctx.data(|d| d.get_temp::<Shared>(id)).and_then(|s| s.view)
    }

    #[test]
    fn ctrl_wheel_zooms_within_the_data_and_a_plain_wheel_does_not() {
        let ctx = Context::default();
        let mut t = 0.0;
        let mut step = |events: Vec<Event>| {
            t += 0.1;
            frame(&ctx, t, events)
        };
        assert_eq!(step(vec![]), None, "starts unzoomed");
        for _ in 0..5 {
            step(vec![wheel(-100.0, Modifiers::NONE)]);
        }
        assert_eq!(step(vec![]), None, "a plain wheel leaves the chart alone");

        for _ in 0..3 {
            step(vec![wheel(100.0, Modifiers::COMMAND)]);
        }
        let view = step(vec![]).expect("Ctrl + wheel zooms");
        assert!(view.0 >= 0.0 && view.1 <= 1000.0, "inside the data: {view:?}");
        assert!(view.1 - view.0 < 1000.0, "narrower: {view:?}");

        for _ in 0..40 {
            step(vec![wheel(100.0, Modifiers::COMMAND)]);
        }
        let view = step(vec![]).expect("still zoomed");
        assert!(
            view.1 - view.0 >= 100.0 - 1e-6,
            "no narrower than the minimum: {view:?}"
        );

        for _ in 0..60 {
            step(vec![wheel(-100.0, Modifiers::COMMAND)]);
        }
        assert_eq!(step(vec![]), None, "zooming all the way out is unzoomed again");
    }

    #[test]
    fn dragging_stops_at_the_start_of_the_data() {
        let ctx = Context::default();
        let mut t = 0.0;
        let mut at = |pointer: egui::Pos2, events: Vec<Event>| {
            t += 0.1;
            frame_at(&ctx, t, pointer, events)
        };
        at(CENTRE, vec![]);
        for _ in 0..10 {
            at(CENTRE, vec![wheel(100.0, Modifiers::COMMAND)]);
        }
        let zoomed = at(CENTRE, vec![]).expect("zoomed");
        let press = |pressed| Event::PointerButton {
            pos: CENTRE,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        at(CENTRE, vec![press(true)]);
        for dx in 1..=30 {
            at(CENTRE + egui::vec2(dx as f32 * 20.0, 0.0), vec![]);
        }
        at(CENTRE + egui::vec2(600.0, 0.0), vec![press(false)]);
        let view = at(CENTRE + egui::vec2(600.0, 0.0), vec![]).expect("still zoomed");
        assert!(view.0 < zoomed.0, "moved back in time: {zoomed:?} -> {view:?}");
        assert!(view.0 >= 0.0, "not before the data: {view:?}");
        assert!(
            (view.1 - view.0 - (zoomed.1 - zoomed.0)).abs() < 1e-6,
            "same width: {view:?}"
        );
    }

    #[test]
    fn double_click_resets_the_zoom() {
        let ctx = Context::default();
        let mut t = 0.0;
        let mut step = |events: Vec<Event>| {
            t += 0.05;
            frame(&ctx, t, events)
        };
        step(vec![]);
        for _ in 0..5 {
            step(vec![wheel(100.0, Modifiers::COMMAND)]);
        }
        for _ in 0..30 {
            step(vec![]); // egui eases the zoom over a few frames
        }
        assert!(step(vec![]).is_some(), "zoomed");
        let click = |pressed| Event::PointerButton {
            pos: CENTRE,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for pressed in [true, false, true, false] {
            step(vec![click(pressed)]);
        }
        step(vec![]);
        assert_eq!(step(vec![]), None, "unzoomed after a double-click");
    }

    #[test]
    fn a_zoomed_chart_keeps_what_follows_below_it() {
        let ctx = Context::default();
        let points: Vec<[f64; 2]> = (0..=100).map(|i| [f64::from(i) * 10.0, f64::from(i % 7)]).collect();
        let series = [Series::line("line", points, Color32::WHITE, 1.0)];
        let mut layout = (0.0, 0.0);
        for k in 0..40 {
            let mut events = vec![Event::PointerMoved(CENTRE)];
            if (1..=5).contains(&k) {
                events.push(wheel(100.0, Modifiers::COMMAND));
            }
            let input = RawInput {
                time: Some(f64::from(k) * 0.1),
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                let plot =
                    TimeChart::new("layout", 200.0, XAxis::Time, (0.0, 1000.0), 100.0).show(ui, &series, |_, _| {});
                layout = (plot.rect.bottom(), ui.cursor().min.y);
            });
            output.drop_without_applying_deltas();
        }
        let id = Id::unique("layout").with("chart-shared");
        assert!(
            ctx.data(|d| d.get_temp::<Shared>(id)).and_then(|s| s.view).is_some(),
            "zoomed"
        );
        assert!(layout.1 >= layout.0, "the next widget goes below the chart: {layout:?}");
    }

    #[test]
    fn the_hover_popup_follows_a_moving_pointer_at_once() {
        let ctx = Context::default();
        let popup = egui::LayerId::new(egui::Order::Tooltip, popup_id(Id::unique(CHART)));
        frame_at(&ctx, 0.0, egui::pos2(300.0, 100.0), vec![]);
        for k in 1..=3 {
            let x = 300.0 + f32::from(u8::try_from(k).unwrap()) * 15.0;
            frame_at(&ctx, f64::from(k) * 0.016, egui::pos2(x, 100.0), vec![]);
            assert!(
                ctx.memory(|m| m.areas().is_visible(&popup)),
                "shown while moving, frame {k}"
            );
        }
        frame_at(&ctx, 0.1, egui::pos2(300.0, 400.0), vec![]);
        frame_at(&ctx, 0.12, egui::pos2(300.0, 400.0), vec![]);
        assert!(
            !ctx.memory(|m| m.areas().is_visible(&popup)),
            "gone when the pointer leaves the chart"
        );
    }

    #[test]
    fn linked_charts_keep_one_zoom() {
        let ctx = Context::default();
        let points: Vec<[f64; 2]> = (0..=100).map(|i| [f64::from(i), f64::from(i % 5)]).collect();
        let series = [Series::line("line", points, Color32::WHITE, 1.0)];
        let mut views = Vec::new();
        for k in 0..20 {
            let mut events = vec![Event::PointerMoved(CENTRE)];
            if (1..=4).contains(&k) {
                events.push(wheel(100.0, Modifiers::COMMAND));
            }
            let input = RawInput {
                time: Some(f64::from(k) * 0.1),
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                for name in ["upper", "lower"] {
                    TimeChart::new(name, 200.0, XAxis::Time, (0.0, 100.0), 5.0)
                        .link("pair")
                        .show(ui, &series, |_, _| {});
                }
            });
            output.drop_without_applying_deltas();
            let id = Id::unique("pair").with("chart-shared");
            views.push(ctx.data(|d| d.get_temp::<Shared>(id)).and_then(|s| s.view));
        }
        assert_eq!(views[0], None, "starts unzoomed");
        let zoomed = views[8].expect("zoomed by the wheel over the upper chart");
        assert!(zoomed.1 - zoomed.0 < 100.0);
        for v in &views[8..] {
            assert_eq!(*v, Some(zoomed), "the lower chart leaves the shared zoom alone");
        }
    }
}
