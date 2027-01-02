//! Paints the widgets of a template with epaint shapes.

use std::sync::Arc;

use crate::overlay::paint::Painter;
use emath::{Align, GuiRounding as _};
use epaint::{Color32, FontId, Galley, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};

use super::chart;
use super::design::LabelPosition;
use super::heatmap;
use super::history;
use super::layout::{
    Bar, CAPTION_LINE, Cells, GAUGE_LINE, Gauge, Icon, Image, Item, LINE, Metric, Panel, Strip,
    Symbol, Text, Widget,
};
use super::readings::{Live, Quantity, shown};

/// What stands for a missing value.
pub(super) const MISSING: &str = "--";

/// The largest text, in pixels. epaint keeps every glyph in an atlas that is at least 1024 pixels
/// wide and panics on one that is wider.
const MAX_FONT: f32 = 256.0;
/// Smaller text cannot be read, for instance in a tiny preview.
const MIN_FONT: f32 = 3.0;
/// How far text shrinks to fit. After that it is cut off.
const MIN_FIT: f32 = 0.5;

/// Paints all items, whose origin goes to `origin`.
pub(super) fn items(painter: &Painter, origin: Pos2, scale: f32, items: &[Item], live: &Live<'_>) {
    let place = |rect: Rect| {
        Rect::from_min_max(
            origin + scale * rect.min.to_vec2(),
            origin + scale * rect.max.to_vec2(),
        )
    };
    for item in items {
        let brush = Brush {
            painter: painter.with_clip_rect(place(item.clip)),
            scale,
            live,
        };
        let rect = place(item.rect);
        let visible = brush.painter.clip_rect();
        if !visible.is_positive() || !visible.intersects(rect) {
            continue;
        }
        match &item.widget {
            Widget::Panel(panel) => brush.panel(panel, rect),
            Widget::Text(text) => brush.text(text, rect),
            Widget::Metric(metric) => brush.metric(metric, rect),
            Widget::Bar(bar) => brush.bar(bar, rect),
            Widget::Strip(strip) => brush.strip(strip, rect),
            Widget::Gauge(gauge) => brush.gauge(gauge, rect),
            Widget::Heatmap(map) => heatmap::paint(&brush, map, rect),
            Widget::Chart(chart) => chart::paint(&brush, chart, rect),
            Widget::RunHistory(table) => history::paint(&brush, table, rect),
            Widget::Icon(icon) => brush.icon(icon, rect),
            Widget::Image(image) => brush.image(image, rect),
        }
    }
}

/// What a widget is painted with. Lengths of a design are multiplied with `scale` for the screen.
pub(super) struct Brush<'a> {
    pub painter: Painter<'a>,
    pub scale: f32,
    pub live: &'a Live<'a>,
}

/// Text that shares its line with other pieces.
pub(super) struct Piece {
    pub text: String,
    /// As in the design, like `gap`.
    pub size: f32,
    pub color: Color32,
    /// The space in front, unless it is the first one.
    pub gap: f32,
}

impl Piece {
    pub fn new(text: impl Into<String>, size: f32, color: Color32) -> Self {
        Self {
            text: text.into(),
            size,
            color,
            gap: 0.0,
        }
    }
}

impl Brush<'_> {
    fn panel(&self, panel: &Panel, rect: Rect) {
        let outline = Stroke::new(panel.outline_width * self.scale, panel.outline);
        self.painter.rect(
            rect,
            panel.radius * self.scale,
            panel.fill,
            outline,
            StrokeKind::Inside,
        );
    }

    fn text(&self, text: &Text, rect: Rect) {
        let height = LINE * text.size * self.scale;
        let mut slot = row(rect, rect.top(), height);
        for line in &text.lines {
            self.line(&[Piece::new(line, text.size, text.color)], slot, text.align);
            slot = slot.translate(vec2(0.0, height));
        }
    }

    fn metric(&self, metric: &Metric, rect: Rect) {
        let mut value = self.value(&metric.value, metric);
        if let Some((separator, second)) = &metric.second {
            value.push(Piece::new(separator, metric.size, metric.color));
            value.extend(self.value(second, metric));
        }
        let label = [Piece::new(
            &metric.label,
            metric.label_size,
            metric.label_color,
        )];

        let label_height = LINE * metric.label_size * self.scale;
        let value_height = LINE * metric.size * self.scale;
        let gap = metric.gap * self.scale;
        let top = rect.top();
        match metric.label_position {
            LabelPosition::Hidden => {
                self.line(&value, row(rect, top, value_height), metric.align);
            }
            LabelPosition::Top => {
                self.line(&label, row(rect, top, label_height), metric.align);
                let slot = row(rect, top + label_height + gap, value_height);
                self.line(&value, slot, metric.align);
            }
            LabelPosition::Bottom => {
                self.line(&value, row(rect, top, value_height), metric.align);
                let slot = row(rect, top + value_height + gap, label_height);
                self.line(&label, slot, metric.align);
            }
            LabelPosition::Left => {
                let slot = row(rect, top, label_height.max(value_height));
                let slot = self.label(&label, slot, gap);
                self.line(&value, slot, metric.align);
            }
        }
    }

    /// The pieces of a value: the number and its unit. A missing one is faint and has no unit.
    fn value(&self, quantity: &Quantity, metric: &Metric) -> Vec<Piece> {
        let Some(text) = quantity.text(self.live) else {
            return vec![Piece::new(MISSING, metric.size, faint(metric.color))];
        };
        let mut pieces = vec![Piece::new(text, metric.size, metric.color)];
        if !quantity.unit.is_empty() {
            pieces.push(Piece {
                gap: metric.gap,
                ..Piece::new(&quantity.unit, metric.unit_size, metric.unit_color)
            });
        }
        pieces
    }

    fn bar(&self, bar: &Bar, rect: Rect) {
        let label = [Piece::new(&bar.label, bar.font_size, bar.label_color)];
        let value = [self.caption(&bar.value, bar.font_size, bar.value_color)];
        let has_label = !bar.label.trim().is_empty();
        let share = share(bar.value.number(self.live), bar.range);

        let text_height = CAPTION_LINE * bar.font_size * self.scale;
        let gap = bar.gap * self.scale;
        let height = bar.height * self.scale;
        let mut top = rect.top();
        if bar.is_vertical {
            if bar.shows_value {
                self.line(&value, row(rect, top, text_height), Align::Center);
                top += text_height + gap;
            }
            let track = row(rect, top, height);
            let filled = track.with_min_y(track.bottom() - share * height);
            let radius = (0.5 * track.width()).min(gap);
            self.track(track, filled, radius, bar);
            if has_label {
                let slot = row(rect, track.bottom() + gap, text_height);
                self.line(&label, slot, Align::Center);
            }
        } else {
            if has_label || bar.shows_value {
                let slot = row(rect, top, text_height);
                let slot = self.label(&label, slot, gap);
                if bar.shows_value {
                    self.line(&value, slot, Align::Max);
                }
                top += text_height + gap;
            }
            let track = row(rect, top, height);
            let filled = track.with_max_x(track.left() + share * track.width());
            self.track(track, filled, 0.5 * height, bar);
        }
    }

    fn track(&self, track: Rect, filled: Rect, radius: f32, bar: &Bar) {
        self.painter.rect_filled(track, radius, bar.track);
        if filled.is_positive() {
            self.painter.rect_filled(filled, radius, bar.fill);
        }
        // Without its value beside it, an empty bar would pass for one at zero.
        if !bar.shows_value && bar.value.number(self.live).is_none() {
            self.missing(track, bar.font_size, bar.value_color);
        }
    }

    fn strip(&self, strip: &Strip, rect: Rect) {
        let values = strip.bars.iter().map(|bar| bar.value.number(self.live));
        let count = shown(&values.collect::<Vec<_>>(), strip.placeholders);
        let cells = Cells::new(rect, count, strip.rows, strip.gap * self.scale);
        for (index, bar) in strip.bars.iter().take(count).enumerate() {
            self.bar(bar, cells.place(index));
        }
    }

    fn gauge(&self, gauge: &Gauge, rect: Rect) {
        let diameter = gauge.diameter * self.scale;
        let thickness = gauge.thickness * self.scale;
        let center = pos2(rect.center().x, rect.top() + 0.5 * diameter);
        let radius = 0.5 * (diameter - thickness);
        let number = gauge.value.number(self.live);
        let share = share(number, gauge.range);
        for (sweep, color) in [
            (gauge.sweep, gauge.track),
            (gauge.sweep * share, gauge.fill),
        ] {
            let stroke = Stroke::new(thickness, color);
            self.curve(arc(center, radius, gauge.start, sweep), stroke);
        }
        let inside = (diameter - 2.0 * thickness).max(0.0);
        let height = LINE * gauge.value_size * self.scale;
        let slot = Rect::from_center_size(center, vec2(0.85 * inside, height));
        if gauge.shows_value {
            let value = self.caption(&gauge.value, gauge.value_size, gauge.value_color);
            self.line(&[value], slot, Align::Center);
        } else if number.is_none() {
            self.missing(slot, gauge.value_size, gauge.value_color);
        }
        let height = GAUGE_LINE * gauge.label_size * self.scale;
        self.line(
            &[Piece::new(
                &gauge.label,
                gauge.label_size,
                gauge.label_color,
            )],
            row(rect, rect.top() + diameter, height),
            Align::Center,
        );
    }

    /// Draws an icon where its character would stand: in the middle of a line of text.
    fn icon(&self, icon: &Icon, rect: Rect) {
        let size = icon.size * self.scale;
        let center = row(rect, rect.top(), LINE * size).center();
        let at = |x: f32, y: f32| center + size * vec2(x, y);
        let finest = 1.0 / self.painter.pixels_per_point();
        let stroke = Stroke::new((0.07 * size).max(finest), icon.color);
        let frame = |from: Pos2, to: Pos2| {
            let rect = Rect::from_min_max(from, to);
            let radius = 0.05 * size;
            self.painter
                .rect_stroke(rect, radius, stroke, StrokeKind::Inside);
        };
        match icon.symbol {
            Symbol::Monitor => {
                frame(at(-0.45, -0.35), at(0.45, 0.2));
                self.curve(vec![at(0.0, 0.2), at(0.0, 0.35)], stroke);
                self.curve(vec![at(-0.2, 0.35), at(0.2, 0.35)], stroke);
            }
            Symbol::Chip => {
                frame(at(-0.28, -0.28), at(0.28, 0.28));
                frame(at(-0.12, -0.12), at(0.12, 0.12));
                for side in [-1.0, 1.0] {
                    for pin in [-0.15, 0.0, 0.15] {
                        let (inner, outer) = (0.28 * side, 0.42 * side);
                        self.curve(vec![at(pin, inner), at(pin, outer)], stroke);
                        self.curve(vec![at(inner, pin), at(outer, pin)], stroke);
                    }
                }
            }
            Symbol::Speedometer => {
                let hub = at(0.0, 0.1);
                let (start, sweep) = (150_f32.to_radians(), 240_f32.to_radians());
                self.curve(arc(hub, 0.42 * size, start, sweep), stroke);
                self.curve(vec![hub, at(0.2, -0.16)], stroke);
                self.painter.circle_filled(hub, 0.07 * size, icon.color);
            }
        }
    }

    fn image(&self, image: &Image, rect: Rect) {
        let (place, part) = image.picture.fit(image.fit, rect);
        // Whole pixels keep a picture sharp that is drawn at its own size, and leave no seam
        // between two that touch.
        let place = place.round_to_pixels(self.painter.pixels_per_point());
        if place.is_positive()
            && let Some(texture) = image.picture.texture(&self.painter)
        {
            self.painter.image(texture, place, part, image.tint);
        }
    }

    /// A value with its unit in one piece.
    fn caption(&self, quantity: &Quantity, size: f32, color: Color32) -> Piece {
        match quantity.text(self.live) {
            None => Piece::new(MISSING, size, faint(color)),
            Some(text) if quantity.unit.is_empty() => Piece::new(text, size, color),
            Some(text) => Piece::new(format!("{text} {}", quantity.unit), size, color),
        }
    }

    /// Marks the place of a value that is missing. The mark gets as small as the place is.
    pub fn missing(&self, place: Rect, size: f32, color: Color32) {
        let size = size.min(place.height() / (LINE * self.scale));
        let mark = Piece::new(MISSING, size, faint(color));
        self.line(&[mark], place, Align::Center);
    }

    /// Writes a label at the left of a slot and returns what is left of it for the value.
    pub fn label(&self, label: &[Piece], slot: Rect, gap: f32) -> Rect {
        let most = slot.with_max_x(slot.left() + 0.6 * slot.width());
        let width = self.line(label, most, Align::Min);
        if width > 0.0 {
            slot.with_min_x((slot.left() + width + gap).min(slot.right()))
        } else {
            slot
        }
    }

    /// Writes pieces one after another on the middle of a slot, smaller if they are wider than it.
    /// Returns the width they take.
    pub fn line(&self, pieces: &[Piece], slot: Rect, align: Align) -> f32 {
        let (mut galleys, mut width) = self.set(pieces, 1.0);
        if width > slot.width() {
            let fit = (slot.width() / width).max(MIN_FIT);
            (galleys, width) = self.set(pieces, fit);
        }
        let left = align.align_size_within_range(width, slot.x_range()).min;
        for (offset, galley) in galleys {
            let top = slot.center().y - 0.5 * galley.size().y;
            let corner = pos2(left + offset, top);
            self.painter.galley(corner, galley, Color32::WHITE);
        }
        width
    }

    /// Lays out pieces at a part of their size. Returns each with its offset, and the whole width.
    fn set(&self, pieces: &[Piece], fit: f32) -> (Vec<(f32, Arc<Galley>)>, f32) {
        let mut galleys = Vec::with_capacity(pieces.len());
        let mut width = 0.0;
        for piece in pieces {
            let Some(galley) = self.galley(&piece.text, fit * piece.size, piece.color) else {
                continue;
            };
            if !galleys.is_empty() {
                width += fit * piece.gap * self.scale;
            }
            let offset = width;
            width += galley.size().x;
            galleys.push((offset, galley));
        }
        (galleys, width)
    }

    /// Lays out one line of text. None if there is nothing to read.
    pub fn galley(&self, text: &str, size: f32, color: Color32) -> Option<Arc<Galley>> {
        let pixels_per_point = self.painter.pixels_per_point();
        let pixels = (size * self.scale * pixels_per_point).min(MAX_FONT);
        // The glyphs of every font size take room in the atlas. Quarter pixels are fine enough for
        // the eye and keep a value that changes its width from filling it.
        let pixels = (4.0 * pixels).floor() / 4.0;
        (pixels >= MIN_FONT && !text.is_empty()).then(|| {
            let font = FontId::proportional(pixels / pixels_per_point);
            self.painter.layout_no_wrap(text.to_owned(), font, color)
        })
    }

    /// Paints a line through points. Points that repeat the one before are dropped, because epaint
    /// finds no direction in three equal ones.
    pub fn curve(&self, mut points: Vec<Pos2>, stroke: Stroke) {
        points.dedup();
        if points.len() >= 2 {
            self.painter.add(Shape::line(points, stroke));
        }
    }
}

/// A strip across a rectangle.
pub(super) fn row(rect: Rect, top: f32, height: f32) -> Rect {
    Rect::from_min_size(pos2(rect.left(), top), vec2(rect.width(), height))
}

/// The part of a bar that a value fills, nothing for a missing one.
pub(super) fn share(value: Option<f64>, (empty, full): (f64, f64)) -> f32 {
    match value {
        Some(value) if full > empty => ((value - empty) / (full - empty)).clamp(0.0, 1.0) as f32,
        _ => 0.0,
    }
}

/// Points on a circle, clockwise from an angle.
fn arc(center: Pos2, radius: f32, start: f32, sweep: f32) -> Vec<Pos2> {
    if radius <= 0.0 || sweep <= 0.0 {
        return Vec::new();
    }
    // Three degrees from one to the next look round.
    let steps = (sweep.to_degrees() / 3.0).ceil().max(1.0);
    (0..=steps as usize)
        .map(|step| center + radius * Vec2::angled(start + sweep * step as f32 / steps))
        .collect()
}

/// For what is not there.
pub(super) fn faint(color: Color32) -> Color32 {
    color.gamma_multiply(0.5)
}
