//! Paints charts of the newest frames.

use std::sync::Arc;

use emath::Align;
use epaint::{Color32, Galley, Pos2, Rect, Stroke, StrokeKind, Vec2, pos2};

use super::layout::{Chart, Curve, Data, LINE};
use super::paint::{Brush, MISSING, Piece, faint, row};
use super::readings::Live;
use crate::analysis;

/// A counted frame rate covers this time, as that of a frame counter does.
const COUNTED_MS: f64 = 1000.0;
/// The most steps between grid lines, however high a chart is.
const MAX_STEPS: f32 = 8.0;

/// Milliseconds since the oldest frame in the chart, and the value at that time.
type Points = Vec<(f64, f64)>;

pub(super) fn paint(brush: &Brush<'_>, chart: &Chart, rect: Rect) {
    let unit = chart.unit_length * brush.scale;
    let finest = 1.0 / brush.painter.pixels_per_point();
    let thickness = |width: Option<f32>| width.map_or(0.0, |width| width * brush.scale).max(finest);

    if let Some(fill) = chart.fill {
        let radius = chart.radius * brush.scale;
        brush.painter.rect_filled(rect, radius, fill);
    }
    if let Some(color) = chart.outline {
        let radius = chart.radius * brush.scale;
        let outline = Stroke::new(thickness(chart.outline_width), color);
        brush
            .painter
            .rect_stroke(rect, radius, outline, StrokeKind::Inside);
    }
    let is_framed = chart.fill.is_some() || chart.outline.is_some();
    let mut plot = rect.shrink(if is_framed { 6.0 * unit } else { unit });

    let mut curves: Vec<(&Curve, Points)> = chart
        .curves
        .iter()
        .map(|curve| (curve, points(curve.data, brush.live)))
        .collect();
    line_up(&mut curves, brush.live);
    let line_height = LINE * chart.font_size * brush.scale;
    if chart.shows_labels {
        header(brush, chart, row(plot, plot.top(), line_height), &curves);
        plot.min.y += line_height;
    }
    if !plot.is_positive() {
        return;
    }
    let Some(axes) = Axes::around(&curves, chart.is_rate) else {
        // Frames may well run while nobody measures display times, so an empty plot needs a mark.
        // A header that shows the newest value has one already.
        if !(chart.shows_labels && chart.shows_current) {
            brush.missing(plot, chart.font_size, chart.label_color);
        }
        return;
    };

    let (ticks, decimals) = if chart.grid.is_some() {
        axes.round_values((plot.height() / (1.6 * line_height)).clamp(1.0, MAX_STEPS))
    } else {
        (vec![axes.low, axes.high], usize::from(!chart.is_rate))
    };
    if chart.shows_labels {
        plot = label_scale(brush, chart, plot, &axes, &ticks, decimals);
    }
    if let Some(color) = chart.grid {
        let line = Stroke::new(thickness(chart.outline_width), color);
        for tick in ticks {
            let height = axes.place(plot, axes.start, tick).y;
            brush.painter.hline(plot.x_range(), height, line);
        }
    }

    let thickness = thickness(chart.line_width);
    let inside = Brush {
        painter: brush.painter.with_clip_rect(plot.expand(thickness)),
        scale: brush.scale,
        live: brush.live,
    };
    for (curve, points) in &curves {
        let points = points
            .iter()
            .map(|&(time, value)| axes.place(plot, time, value))
            .collect();
        inside.curve(points, Stroke::new(thickness, curve.color));
    }
}

/// The points of a curve. Both their times and their values come from its own clock alone.
fn points(data: Data, live: &Live<'_>) -> Points {
    let intervals = live.times(data.clock());
    let mut now = 0.0;
    let mut frames: Points = Vec::with_capacity(intervals.len());
    for &ms in intervals {
        now += ms;
        frames.push((now, ms));
    }
    match data {
        Data::Times(_) => frames,
        Data::StutterLimit(_, factor) => {
            let limits = analysis::stutter_limits(intervals, factor);
            let times = frames.into_iter().map(|(time, _)| time);
            times.zip(limits).collect()
        }
        Data::FrameRates => frames
            .into_iter()
            .map(|(time, ms)| (time, 1000.0 / ms))
            .collect(),
        Data::CountedRates => {
            // A readout may hold little more than a second. A quarter of it is enough to count, so
            // that most of the chart has a curve. Before that time there is nothing to count yet.
            let span = COUNTED_MS.min(0.25 * now);
            let mut rates = analysis::rolling_fps(&frames, span);
            rates.retain(|&(time, _)| time >= span);
            rates
        }
    }
}

/// Use the reporting row as the anchor. Preserve the gap after the last
/// known display change even if Present events keep arriving.
fn line_up(curves: &mut [(&Curve, Points)], live: &Live<'_>) {
    for (curve, points) in curves {
        let offset =
            -live.age_ms(curve.data.clock()) - points.last().map_or(0.0, |&(time, _)| time);
        for (time, _) in points {
            *time += offset;
        }
    }
}

/// The title at the left. At the right the newest value and then, as far as there is room, the
/// legend.
fn header(brush: &Brush<'_>, chart: &Chart, slot: Rect, curves: &[(&Curve, Points)]) {
    let unit = chart.unit_length * brush.scale;
    let (gap, dash) = (4.0 * unit, 10.0 * unit);

    let title = Piece::new(&chart.title, chart.font_size, chart.label_color);
    let most = slot.with_max_x(slot.left() + 0.6 * slot.width());
    let left = slot.left() + brush.line(&[title], most, Align::Min) + gap;
    let mut right = slot.right();
    if chart.shows_current {
        // That of the first line. While it has none, no other line stands in for it.
        let measured = curves
            .iter()
            .find(|(curve, _)| !matches!(curve.data, Data::StutterLimit(..)));
        let value = match measured.and_then(|(_, points)| points.last()) {
            Some((_, value)) => {
                let decimals = usize::from(!chart.is_rate);
                let text = format!("{value:.decimals$} {}", chart.unit);
                Piece::new(text, chart.font_size, chart.value_color)
            }
            None => Piece::new(MISSING, chart.font_size, faint(chart.value_color)),
        };
        right -= brush.line(&[value], slot.with_min_x(left.min(right)), Align::Max) + 2.0 * gap;
    }
    let has_data = curves.iter().any(|(_, points)| !points.is_empty());
    for (curve, points) in curves.iter().rev() {
        if curve.label.is_empty() {
            continue;
        }
        // One that is missing beside others might pass for a line that they cover.
        let (text, color) = if has_data && points.is_empty() {
            let text = format!("{} {MISSING}", curve.label);
            (text, faint(chart.label_color))
        } else {
            (curve.label.clone(), chart.label_color)
        };
        let Some(label) = brush.galley(&text, chart.font_size, color) else {
            continue;
        };
        let start = right - label.size().x;
        if start - gap - dash < left {
            break;
        }
        let middle = slot.center().y;
        let corner = pos2(start, middle - 0.5 * label.size().y);
        brush.painter.galley(corner, label, Color32::WHITE);
        let sample = Stroke::new(1.5 * unit, curve.color);
        let end = start - gap;
        brush.painter.hline(end - dash..=end, middle, sample);
        right = end - dash - 2.0 * gap;
    }
}

/// Writes the scale at the right of a plot and returns what is left of it for the curves. A plot
/// that is too small for both keeps the curves.
fn label_scale(
    brush: &Brush<'_>,
    chart: &Chart,
    plot: Rect,
    axes: &Axes,
    ticks: &[f64],
    decimals: usize,
) -> Rect {
    // Between grid lines the title says what they count.
    let unit = if chart.grid.is_some() {
        ""
    } else {
        chart.unit.as_str()
    };
    let labels: Vec<(f64, Arc<Galley>)> = ticks
        .iter()
        .filter_map(|&tick| {
            let text = format!("{tick:.decimals$}{unit}");
            let label = brush.galley(&text, chart.font_size, chart.label_color)?;
            Some((tick, label))
        })
        .collect();
    let largest = labels
        .iter()
        .fold(Vec2::ZERO, |size, (_, label)| size.max(label.size()));
    let column = largest.x + 4.0 * chart.unit_length * brush.scale;
    if column > 0.4 * plot.width() || 2.0 * largest.y > plot.height() {
        return plot;
    }
    for (tick, label) in labels {
        let middle = axes.place(plot, axes.start, tick).y;
        // The lowest and the highest one stay inside.
        let top = (middle - 0.5 * largest.y)
            .min(plot.bottom() - largest.y)
            .max(plot.top());
        let corner = pos2(plot.right() - label.size().x, top);
        brush.painter.galley(corner, label, Color32::WHITE);
    }
    plot.with_max_x(plot.right() - column)
}

/// The times from left to right and the values from bottom to top.
struct Axes {
    start: f64,
    end: f64,
    low: f64,
    high: f64,
}

impl Axes {
    /// None without two points in time to draw a line between.
    fn around(curves: &[(&Curve, Points)], is_rate: bool) -> Option<Self> {
        let mut points = curves.iter().flat_map(|(_, points)| points);
        let &(time, value) = points.next()?;
        let mut axes = Self {
            start: time,
            end: time,
            low: value,
            high: value,
        };
        for &(time, value) in points {
            axes.start = axes.start.min(time);
            axes.end = axes.end.max(time);
            axes.low = axes.low.min(value);
            axes.high = axes.high.max(value);
        }
        if is_rate {
            // Rates stand on zero and get some air above.
            axes.low = 0.0;
            axes.high *= 1.25;
        } else {
            // At least a fifth of the frame time fits in, so that steady frames give a calm line.
            let middle = 0.5 * (axes.low + axes.high);
            let half = (0.5 * (axes.high - axes.low)).max(0.1 * middle);
            axes.low = middle - half;
            axes.high = middle + half;
        }
        if axes.end <= axes.start {
            return None;
        }
        axes.end = axes.end.max(0.);
        Some(axes)
    }

    fn place(&self, plot: Rect, time: f64, value: f64) -> Pos2 {
        let across = (time - self.start) / (self.end - self.start);
        let up = (value - self.low) / (self.high - self.low);
        pos2(
            plot.left() + across as f32 * plot.width(),
            plot.bottom() - up as f32 * plot.height(),
        )
    }

    /// Round values for grid lines, with at most `steps` steps in between, and the decimals it takes
    /// to write them.
    fn round_values(&self, steps: f32) -> (Vec<f64>, usize) {
        let least = (self.high - self.low) / f64::from(steps);
        let decade = 10_f64.powf(least.log10().floor());
        let step = [1.0, 2.0, 2.5, 5.0]
            .map(|factor| factor * decade)
            .into_iter()
            .find(|&step| step >= least)
            .unwrap_or(10.0 * decade);
        let decimals = (0..6).find(|&decimals| {
            let digits = step * 10_f64.powi(decimals);
            (digits - digits.round()).abs() < 1e-6 * digits
        });
        let first = (self.low / step).ceil() as i64;
        let last = (self.high / step).floor() as i64;
        let values = (first..=last).map(|index| index as f64 * step).collect();
        (values, decimals.unwrap_or(6) as usize)
    }
}
