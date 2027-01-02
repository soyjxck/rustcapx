//! Paints a heat map: a cell for each core or thread of the CPU, the stronger the higher its value.
//!
//! A cell without a reading is an outline with a placeholder, so that nobody takes it for an idle
//! core. Core types show as blocks where the sensors tell the type of every core. They are never
//! guessed from the number of cores or the name of the processor.

use emath::Align;
use epaint::{Color32, Rect, Stroke, StrokeKind, Vec2, pos2};

use super::design::MAX_GROUP;
use super::layout::{CAPTION_LINE, Cells, Heatmap};
use super::paint::{Brush, Piece, row, share};
use super::readings::{LIMIT, Live, Reading, shown};

/// The heights of the lines, as multiples of the text size: the title and the names of the core
/// types, each with the space below it, and a cell of a design that names no height.
const TITLE: f32 = 1.6;
const NAMES: f32 = 1.2;
const CELL: f32 = 1.1;
/// The size of the scale, the names and the placeholders, as a part of the text size.
const SMALL: f32 = 0.85;

/// The most cells side by side, as in CapFrameX.
const COLUMNS: usize = 16;
/// How far blocks stand apart, as a multiple of the space between two cells.
const APART: f32 = 3.0;
/// How strong the faintest cell looks beside the strongest one.
const IDLE: f32 = 0.15;
/// How many samples the scale has, and the width it needs, as a multiple of the text size.
const SAMPLES: usize = 5;
const SCALE: f32 = 9.0;

/// The name of a core type and the values of its cores. Without core types it is one block without
/// a name.
type Block = (&'static str, Vec<Option<f64>>);

/// The height of a heat map with so many cells in one block.
pub(super) fn height(cells: usize, size: f32, gap: f32) -> f32 {
    let rows = rows(&[cells]) as f32;
    size * (TITLE + CELL * rows) + gap * (rows - 1.0)
}

pub(super) fn paint(brush: &Brush<'_>, map: &Heatmap, rect: Rect) {
    if !rect.is_positive() {
        return;
    }
    let brush = &Brush {
        painter: brush.painter.with_clip_rect(rect),
        scale: brush.scale,
        live: brush.live,
    };
    let line = map.size * brush.scale;
    header(brush, map, row(rect, rect.top(), CAPTION_LINE * line));

    let blocks = blocks(map, brush.live);
    let has_names = blocks.iter().any(|(name, _)| !name.is_empty());
    let names = if has_names { NAMES * line } else { 0.0 };
    let top = rect.top() + TITLE * line;
    let area = rect.with_min_y(top + names);
    if !area.is_positive() {
        return;
    }

    let sizes: Vec<usize> = blocks.iter().map(|(_, values)| values.len()).collect();
    let rows = rows(&sizes);
    let gap = map.gap * brush.scale;
    let apart = APART * gap;
    let width = area.width() - apart * (blocks.len() - 1) as f32;
    let column = width.max(0.0) / columns(&sizes, rows) as f32;
    let mut left = area.left();
    for (name, values) in &blocks {
        let columns = values.len().div_ceil(rows);
        let right = left + column * columns as f32;
        let block = area.with_min_x(left).with_max_x(right);
        left = right + apart;

        let name = Piece::new(*name, SMALL * map.size, map.label_color);
        brush.line(&[name], row(block, top, names), Align::Min);
        let cells = Cells::new(block, values.len(), rows, gap);
        for (index, value) in values.iter().enumerate() {
            cell(brush, map, *value, cells.place(index));
        }
    }
}

/// Writes the title at the left and, where there is room, what the cells mean at the right.
fn header(brush: &Brush<'_>, map: &Heatmap, slot: Rect) {
    let em = map.size * brush.scale;
    let title = Piece::new(&map.title, map.size, map.title_color);
    let mut slot = brush.label(&[title], slot, em);
    let (low, high) = map.range;
    let is_scale = low < high && low.abs() < LIMIT && high.abs() < LIMIT;
    if !is_scale || slot.width() < SCALE * em {
        return;
    }

    let end = |text: &str| Piece::new(text, SMALL * map.size, map.label_color);
    let most = format!("{} {}", map.format.write(high), map.unit);
    slot.max.x -= brush.line(&[end(most.trim_end())], slot, Align::Max) + 0.5 * em;
    let side = 0.7 * em;
    for sample in (0..SAMPLES).rev() {
        let center = pos2(slot.right() - 0.5 * side, slot.center().y);
        let place = Rect::from_center_size(center, Vec2::splat(side));
        let share = sample as f32 / (SAMPLES - 1) as f32;
        brush.painter.rect_filled(place, 0.0, shade(map, share));
        slot.max.x -= side;
    }
    slot.max.x -= 0.5 * em;
    brush.line(&[end(&map.format.write(low))], slot, Align::Max);
}

fn cell(brush: &Brush<'_>, map: &Heatmap, value: Option<f64>, place: Rect) {
    let radius = map.gap * brush.scale;
    if value.is_some() {
        let fill = shade(map, share(value, map.range));
        brush.painter.rect_filled(place, radius, fill);
        return;
    }
    let finest = 1.0 / brush.painter.pixels_per_point();
    let outline = Stroke::new(finest, shade(map, 0.0));
    brush
        .painter
        .rect_stroke(place, radius, outline, StrokeKind::Inside);
    brush.missing(place, SMALL * map.size, map.label_color);
}

/// The color of a cell whose value is this far up in the range.
fn shade(map: &Heatmap, share: f32) -> Color32 {
    map.color.gamma_multiply(IDLE + (1.0 - IDLE) * share)
}

/// The values of the cells that show, by core type if that is known for each of them.
fn blocks(map: &Heatmap, live: &Live<'_>) -> Vec<Block> {
    let values = |cells: &[Option<Reading>], placeholders: Option<usize>| {
        let number = |cell: &Option<Reading>| map.format.convert(live.number((*cell)?)?);
        let mut values: Vec<Option<f64>> = cells.iter().map(number).collect();
        if let Some(placeholders) = placeholders {
            values.truncate(shown(&values, placeholders));
        }
        values
    };
    let all = values(&map.cells, map.placeholders);
    let mut typed: Vec<Block> = Vec::new();
    for (name, cells) in &map.types {
        let values = values(cells, Some(0));
        if !values.is_empty() {
            typed.push((*name, values));
        }
    }

    let known = |values: &[Option<f64>]| values.iter().flatten().count();
    let with_type: usize = typed.iter().map(|(_, values)| known(values)).sum();
    if with_type > 0 && with_type == known(&all) {
        typed
    } else {
        vec![("", all)]
    }
}

/// The fewest rows in which blocks of these sizes stand side by side.
fn rows(sizes: &[usize]) -> usize {
    let has_room = |rows: &usize| columns(sizes, *rows) <= COLUMNS;
    (1..=MAX_GROUP).find(has_room).unwrap_or(MAX_GROUP)
}

/// The columns that blocks of these sizes take together. Each block fills its own rows.
fn columns(sizes: &[usize], rows: usize) -> usize {
    sizes.iter().map(|size| size.div_ceil(rows)).sum()
}
