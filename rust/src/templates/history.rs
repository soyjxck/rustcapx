//! Paints the completed runs of a benchmark as a table: a row for each, and their median below.
//!
//! All numbers come from the runs. Where a run has too few frames for a figure, or where there are
//! too few runs to compare, the cell holds a placeholder.

use emath::Align;
use epaint::{Color32, Rect, Stroke, pos2};

use super::layout::RunHistory;
use super::paint::{Brush, MISSING, Piece, faint, row};
use super::readings::{FRAMES_FOR_LOW, LIMIT};
use crate::analysis;
use crate::model::Metrics;

/// The heights of the lines, as multiples of the text size. Designs reserve exactly this room.
const TITLE: f32 = 1.6;
const CAPTIONS: f32 = 1.3;
const RUN: f32 = 1.4;
/// The median with the space above it.
const MEDIAN: f32 = 0.4 + RUN;

/// The widths that the text needs, in the same measure: for the names of the rows, the longest of
/// which is "Median", and for each column of numbers.
const NAMES: f32 = 3.6;
const COLUMN: f32 = 3.9;
/// The part of a column that keeps a long number away from the one before it.
const GAP: f32 = 0.4;

/// The size of the captions and the count, as a part of the text size.
const SMALL: f32 = 0.85;
/// How strong the earlier runs look beside the newest one.
const EARLIER: f32 = 0.75;

/// The average frame rate of a run, its 1 % percentile, and the average of the slowest 1 %.
type Rates = [Option<f64>; 3];
/// The one of them that runs are compared by, as in CapFrameX by default.
const P1: usize = 1;

/// The height of a table with all of its rows.
pub(super) fn height(table: &RunHistory) -> f32 {
    let median = if table.shows_median { MEDIAN } else { 0.0 };
    table.size * (TITLE + CAPTIONS + RUN * table.rows as f32 + median)
}

pub(super) fn paint(brush: &Brush<'_>, table: &RunHistory, rect: Rect) {
    if !rect.is_positive() {
        return;
    }
    let brush = &Brush {
        painter: brush.painter.with_clip_rect(rect),
        scale: brush.scale,
        live: brush.live,
    };
    let columns = if table.shows_deviation { 4 } else { 3 };
    let line = table.size * brush.scale;
    // In a narrow table the text of all cells gets smaller alike.
    let size = table.size.min(unit(rect, columns) / brush.scale);
    let figures = Figures::of(brush.live.history());
    let completed = figures.runs.len();

    let title = row(rect, rect.top(), TITLE * line);
    header(brush, table, title, size, completed);
    let captions = row(rect, title.bottom(), CAPTIONS * line);
    let caption = |text: &str| Piece::new(text, SMALL * size, table.label_color);
    let names = ["Avg FPS", "P1", "1% Low", "Δ P1"].map(caption);
    write(brush, captions, columns, caption("Run"), names);

    // A table that is too low for all of its rows keeps the newest runs. The little extra makes up
    // for rounding.
    let mut room = rect.height() / line - TITLE - CAPTIONS + 0.05;
    let shows_median = table.shows_median && room >= RUN + MEDIAN;
    if shows_median {
        room -= MEDIAN;
    }
    // The cast turns a negative number into 0.
    let rows = table.rows.min((room / RUN) as usize);
    let first = completed.saturating_sub(rows);
    let mut bottom = captions.bottom();
    for index in first..first + rows {
        let slot = row(rect, bottom, RUN * line);
        bottom = slot.bottom();
        let (name_color, color) = if index >= completed {
            (faint(table.label_color), table.value_color)
        } else if index + 1 == completed {
            (table.label_color, table.value_color)
        } else {
            let earlier = table.value_color.gamma_multiply(EARLIER);
            (table.label_color, earlier)
        };
        let rates = figures.runs.get(index).copied().unwrap_or_default();
        let deviation = figures.deviations.get(index).copied().flatten();
        let deviation = cell(deviation.map(signed), size, table.label_color);
        let name = Piece::new((index + 1).to_string(), size, name_color);
        let cells = cells(rates, size, color, deviation);
        write(brush, slot, columns, name, cells);
    }
    if shows_median {
        let slot = row(rect, bottom + (MEDIAN - RUN) * line, RUN * line);
        let name = Piece::new("Median", size, table.accent);
        let nothing = Piece::new("", size, table.accent);
        let cells = cells(figures.medians, size, table.accent, nothing);
        write(brush, slot, columns, name, cells);
    }
}

/// Writes the title at the left and at the right how many runs are completed. In front of that
/// number stands a mark for each of them and an empty one for every free row, if all have room.
fn header(brush: &Brush<'_>, table: &RunHistory, slot: Rect, size: f32, completed: usize) {
    let em = size * brush.scale;
    let title = Piece::new(&table.title, size, table.title_color);
    let room = brush.label(&[title], slot, em);
    if room.width() < 3.0 * em {
        return;
    }
    let count = match completed {
        0 => "No runs yet".to_owned(),
        1 => "1 run".to_owned(),
        _ => format!("{completed} runs"),
    };
    let count = Piece::new(count, SMALL * size, table.label_color);
    let end = room.right() - brush.line(&[count], room, Align::Max) - 0.5 * em;

    let marks = completed.max(table.rows);
    let step = 0.7 * em;
    let start = end - step * marks as f32;
    if start < room.left() {
        return;
    }
    let radius = 0.22 * em;
    let finest = 1.0 / brush.painter.pixels_per_point();
    let ring = Stroke::new((0.07 * em).max(finest), table.label_color);
    for mark in 0..marks {
        let center = pos2(start + step * (mark as f32 + 0.5), slot.center().y);
        if mark < completed {
            brush.painter.circle_filled(center, radius, table.accent);
        } else {
            // epaint puts the line around the circle.
            let inside = radius - ring.width;
            brush.painter.circle_stroke(center, inside, ring);
        }
    }
}

/// Writes a line of the table: its name at the left, and each cell at the right of its column.
fn write(brush: &Brush<'_>, slot: Rect, columns: usize, name: Piece, cells: [Piece; 4]) {
    let unit = unit(slot, columns);
    let mut right = slot.left() + NAMES * unit;
    brush.line(&[name], slot.with_max_x(right), Align::Min);
    for cell in cells.into_iter().take(columns) {
        let left = right + GAP * unit;
        right += COLUMN * unit;
        let place = slot.with_min_x(left).with_max_x(right);
        brush.line(&[cell], place, Align::Max);
    }
}

/// The text size at which the columns just fill a line, on the screen.
fn unit(line: Rect, columns: usize) -> f32 {
    line.width() / (NAMES + COLUMN * columns as f32)
}

/// The rates of a line in one color, and what stands in the last column.
fn cells(rates: Rates, size: f32, color: Color32, last: Piece) -> [Piece; 4] {
    let [average, p1, low1] = rates.map(|fps| {
        let text = fps.map(|fps| format!("{fps:.1}"));
        cell(text, size, color)
    });
    [average, p1, low1, last]
}

/// A number, or what stands for a missing one.
fn cell(text: Option<String>, size: f32, color: Color32) -> Piece {
    match text {
        Some(text) => Piece::new(text, size, color),
        None => Piece::new(MISSING, size, faint(color)),
    }
}

/// A deviation with its direction, unless rounding leaves none.
fn signed(percent: f64) -> String {
    if percent.abs() < 0.05 {
        "0.0%".to_owned()
    } else {
        format!("{percent:+.1}%")
    }
}

/// What completed runs tell. A figure that they do not give is None.
struct Figures {
    /// Oldest first.
    runs: Vec<Rates>,
    medians: Rates,
    /// How far the P1 of each run is from the median, in percent of that.
    deviations: Vec<Option<f64>>,
}

impl Figures {
    fn of(history: &[Metrics]) -> Self {
        let runs: Vec<Rates> = history.iter().map(rates).collect();
        let medians: Rates = std::array::from_fn(|column| median(&runs, column));
        let p1: Vec<Option<f64>> = runs.iter().map(|rates| rates[P1]).collect();
        // Without a median here, the only run would be compared with itself.
        let is_shown = |percent: &f64| medians[P1].is_some() && percent.abs() < LIMIT;
        let deviations = analysis::deviations_pct(&p1)
            .into_iter()
            .map(|percent| percent.filter(is_shown))
            .collect();
        Self {
            runs,
            medians,
            deviations,
        }
    }
}

/// The rates of a run. Those about one in a hundred frames need a hundred of them.
fn rates(run: &Metrics) -> Rates {
    let known = |fps: f64, frames: usize| {
        let is_rate = fps > 0.0 && fps < LIMIT;
        (is_rate && run.valid >= frames).then_some(fps)
    };
    [
        known(run.avg_fps, 1),
        known(run.p1_fps, FRAMES_FOR_LOW),
        known(run.low1_fps, FRAMES_FOR_LOW),
    ]
}

/// The median of a column. A single figure has none, because it would only repeat the run.
fn median(runs: &[Rates], column: usize) -> Option<f64> {
    let mut figures: Vec<f64> = runs.iter().filter_map(|rates| rates[column]).collect();
    if figures.len() < 2 {
        return None;
    }
    figures.sort_unstable_by(f64::total_cmp);
    // Two places for an even number of figures, the same one twice for an odd number.
    let (lower, upper) = ((figures.len() - 1) / 2, figures.len() / 2);
    Some(0.5 * (figures[lower] + figures[upper]))
}
