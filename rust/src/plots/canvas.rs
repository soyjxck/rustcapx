//! What the charts share: their place on the page, the plot area with its labels, and tooltips.

use std::sync::Arc;

use egui::emath::GuiRounding as _;
use egui::{
    Align2, Color32, FontId, Galley, Id, LayerId, Order, Painter, Pos2, Rangef, Rect, Stroke,
    StrokeKind, Ui, Vec2, pos2, vec2,
};

use super::is_light;
use super::scale::{self, Axis};
use crate::palette::{Palette, colors};

/// The width of a chart whose layout offers an unlimited one.
const UNBOUNDED_WIDTH: f32 = 640.0;

/// The space between two labels, and between a label and what it stands beside.
const LABEL_GAP: f32 = 8.0;

/// The length of the marks below the plot.
const TICK: f32 = 4.0;

pub(super) fn label_font() -> FontId {
    FontId::proportional(12.0)
}

fn value_font() -> FontId {
    FontId::proportional(13.0)
}

/// A line one physical pixel wide.
pub(super) fn hairline(painter: &Painter, color: Color32) -> Stroke {
    Stroke::new(1.0 / painter.pixels_per_point(), color)
}

/// The width the layout offers a chart.
pub(super) fn offered_width(ui: &Ui) -> f32 {
    let width = ui.available_width();
    if width.is_finite() {
        width.max(1.0)
    } else {
        UNBOUNDED_WIDTH
    }
}

/// Takes the offered width at `height`, together with an id for the chart.
///
/// Both sizes go onto the grid egui lays widgets out on. Debug builds mark what is off it.
pub(super) fn reserve(ui: &mut Ui, height: f32) -> (Id, Rect) {
    let width = offered_width(ui).floor_ui();
    ui.allocate_space(vec2(width, height.max(1.0).round_ui()))
}

/// What a chart shows in place of its data.
pub(super) fn placeholder(ui: &Ui, chart: Rect, text: &str) {
    ui.painter().with_clip_rect(chart).text(
        chart.center(),
        Align2::CENTER_CENTER,
        text,
        label_font(),
        colors(ui).muted,
    );
}

/// The width of the widest of these texts.
pub(super) fn widest<'a>(texts: impl IntoIterator<Item = &'a Arc<Galley>>) -> f32 {
    texts
        .into_iter()
        .map(|text| text.size().x)
        .fold(0.0, f32::max)
}

/// The plot area of a chart with the value grid behind it and room for labels below it.
pub(super) struct Canvas {
    pub(super) plot: Rect,
    /// Runs from the bottom of the plot to its top.
    pub(super) values: Axis,
    /// The colors of everything but the data. One chart never mixes those of two modes.
    pub(super) palette: &'static Palette,
    chart: Rect,
    /// The height of every grid line, from the lowest value up.
    grid: Vec<f32>,
    /// The labels of the grid lines, none where the chart is too narrow for them.
    labels: Vec<Arc<Galley>>,
    /// Whether the chart is tall enough for labels below the plot.
    has_footer: bool,
}

impl Canvas {
    pub(super) fn new(
        painter: &Painter,
        palette: &'static Palette,
        chart: Rect,
        range: (f64, f64),
        unit: &str,
    ) -> Self {
        let line = painter.fonts_mut(|fonts| fonts.row_height(&label_font()));
        let has_footer = chart.height() >= 4.0 * line;
        let footer = if has_footer { line + TICK + 2.0 } else { 1.0 };
        // Half a line above the plot keeps the topmost label whole.
        let top = chart.top() + (0.5 * line).min(0.1 * chart.height());
        let bottom = (chart.bottom() - footer).max(top + 1.0);

        let rows = ((bottom - top) / 32.0).clamp(2.0, 6.0) as usize;
        let step = scale::nice_step(range.1 - range.0, rows);
        let decimals = scale::decimals(step);
        let ticks = scale::ticks(range, step);

        // A narrow chart drops the unit from its labels first and then the labels.
        let mut gutter = 0.0;
        let mut labels = Vec::new();
        for unit in [unit, ""] {
            let texts: Vec<Arc<Galley>> = ticks
                .iter()
                .map(|tick| {
                    let text = scale::quantity(*tick, decimals, unit);
                    painter.layout_no_wrap(text, label_font(), palette.muted)
                })
                .collect();
            let width = widest(&texts) + LABEL_GAP;
            if width <= 0.22 * chart.width() {
                gutter = width;
                labels = texts;
                break;
            }
        }

        let left = chart.left() + gutter;
        // The margin at the right leaves room for the last label below and for the marker.
        let right = (chart.right() - (0.02 * chart.width()).min(6.0)).max(left + 1.0);
        let plot = Rect::from_min_max(pos2(left, top), pos2(right, bottom))
            .round_to_pixels(painter.pixels_per_point());
        let values = Axis::new(range, plot.bottom(), plot.top());
        let grid = ticks.iter().map(|tick| values.position(*tick)).collect();
        Self {
            plot,
            values,
            palette,
            chart,
            grid,
            labels,
            has_footer,
        }
    }

    pub(super) fn paint_grid(&self, painter: &Painter) {
        let palette = self.palette;
        let across = self.plot.x_range();
        for y in &self.grid {
            painter.hline(across, *y, hairline(painter, palette.border));
        }
        painter.hline(across, self.plot.bottom(), hairline(painter, palette.axis));
        if self.values.min < 0.0 && self.values.max > 0.0 {
            let zero = self.values.position(0.0);
            painter.hline(across, zero, hairline(painter, palette.axis));
        }

        // From the bottom up, leaving out what would touch the label below it.
        let mut free = f32::INFINITY;
        for (y, label) in self.grid.iter().zip(&self.labels) {
            let size = label.size();
            let top = *y - 0.5 * size.y;
            if top + size.y <= free {
                let left = self.plot.left() - LABEL_GAP - size.x;
                painter.galley(pos2(left, top), label.clone(), palette.muted);
                free = top;
            }
        }
    }

    /// How many labels there is room for below the plot.
    pub(super) fn columns(&self) -> usize {
        ((self.plot.width() / 72.0) as usize).clamp(1, 12)
    }

    /// Where a text of this width goes below the plot: centred on `x`, but inside the chart.
    fn footer_place(&self, x: f32, width: f32) -> Rangef {
        let left = (x - 0.5 * width)
            .min(self.chart.right() - width)
            .max(self.chart.left());
        Rangef::new(left, left + width)
    }

    fn footer_top(&self) -> f32 {
        self.plot.bottom() + TICK + 2.0
    }

    /// Writes the first of `texts` that fits below the plot, centred on `x`. Returns the stretch
    /// it takes, for [`Self::paint_footer`] to keep clear.
    pub(super) fn paint_caption(
        &self,
        painter: &Painter,
        x: f32,
        texts: [String; 2],
    ) -> Option<Rangef> {
        if !self.has_footer {
            return None;
        }
        let ink = self.palette.text;
        let galley = texts
            .into_iter()
            .map(|text| painter.layout_no_wrap(text, label_font(), ink))
            .find(|galley| galley.size().x <= self.chart.width())?;
        let place = self.footer_place(x, galley.size().x);
        painter.galley(pos2(place.min, self.footer_top()), galley, ink);
        Some(place)
    }

    /// Marks positions below the plot and labels them, except where a label would touch the one
    /// before it or the `taken` stretch.
    pub(super) fn paint_footer(
        &self,
        painter: &Painter,
        labels: impl IntoIterator<Item = (f32, String)>,
        taken: Option<Rangef>,
    ) {
        if !self.has_footer {
            return;
        }
        let ink = self.palette.muted;
        let mark = hairline(painter, self.palette.axis);
        let bottom = self.plot.bottom();
        let mut free = f32::NEG_INFINITY;
        for (x, text) in labels {
            painter.vline(x, bottom..=bottom + TICK, mark);
            let galley = painter.layout_no_wrap(text, label_font(), ink);
            let place = self.footer_place(x, galley.size().x);
            let is_taken = taken.is_some_and(|taken| taken.expand(LABEL_GAP).intersects(place));
            if place.min >= free && !is_taken {
                painter.galley(pos2(place.min, self.footer_top()), galley, ink);
                free = place.max + LABEL_GAP;
            }
        }
    }
}

/// One line of a tooltip.
pub(super) struct Readout {
    text: String,
    is_value: bool,
    key: Option<Color32>,
}

impl Readout {
    /// The number the pointer asks for.
    pub(super) fn value(text: String) -> Self {
        Self {
            text,
            is_value: true,
            key: None,
        }
    }

    /// What the number belongs to.
    pub(super) fn detail(text: String) -> Self {
        Self {
            text,
            is_value: false,
            key: None,
        }
    }

    /// Puts a stroke in the color of its series in front of the line.
    pub(super) fn keyed(mut self, color: Color32) -> Self {
        self.key = Some(color);
        self
    }
}

/// Paints a tooltip beside `anchor`. It has a layer of its own above whatever the page draws after
/// the chart, so it may leave the chart, but it stays inside the window. Long lines wrap.
pub(super) fn paint_tooltip(ui: &Ui, id: Id, anchor: Pos2, readouts: Vec<Readout>) {
    const PADDING: Vec2 = vec2(10.0, 7.0);
    const SPACING: f32 = 2.0;
    const KEY: f32 = 8.0;
    const RADIUS: f32 = 6.0;

    let palette = colors(ui);
    let painter = ui.ctx().layer_painter(LayerId::new(Order::Tooltip, id));
    let window = painter.clip_rect().shrink(4.0);
    let limit = (window.width() - 2.0 * PADDING.x).clamp(40.0, 320.0);

    // Every line with its color key and the room that key takes.
    let mut size = Vec2::ZERO;
    let mut lines: Vec<(Option<Color32>, f32, Arc<Galley>)> = Vec::new();
    for readout in readouts {
        let (font, color) = if readout.is_value {
            (value_font(), palette.text)
        } else {
            (label_font(), palette.muted)
        };
        let indent = readout.key.map_or(0.0, |_| KEY + 6.0);
        let galley = painter.layout(readout.text, font, color, limit - indent);
        size.x = size.x.max(indent + galley.size().x);
        size.y += galley.size().y;
        lines.push((readout.key, indent, galley));
    }
    size.y += SPACING * lines.len().saturating_sub(1) as f32;

    let frame = beside(anchor, size + 2.0 * PADDING, window);
    let (fill, edge) = if is_light(palette) {
        // On white, a line that shines through reads as part of the text, and a thin edge alone as
        // part of the grid.
        painter.add(ui.visuals().popup_shadow.as_shape(frame, RADIUS));
        (palette.panel, palette.edge)
    } else {
        (palette.base.gamma_multiply(0.96), palette.border)
    };
    painter.rect(
        frame,
        RADIUS,
        fill,
        hairline(&painter, edge),
        StrokeKind::Inside,
    );
    let left = frame.left() + PADDING.x;
    let mut top = frame.top() + PADDING.y;
    for (key, indent, galley) in lines {
        let height = galley.size().y;
        if let Some(color) = key {
            let middle = top + 0.5 * height;
            painter.hline(left..=left + KEY, middle, Stroke::new(2.0_f32, color));
        }
        painter.galley(pos2(left + indent, top), galley, palette.text);
        top += height + SPACING;
    }
}

/// Places a tooltip above and right of `anchor`, or left of it where the right side has no room.
/// Either way it leaves a gap to the anchor, so it does not cover what it describes.
fn beside(anchor: Pos2, size: Vec2, window: Rect) -> Rect {
    const GAP: f32 = 12.0;
    let right = anchor.x + GAP;
    let left = anchor.x - GAP - size.x;
    let x = if right + size.x <= window.right() || left < window.left() {
        right
    } else {
        left
    };
    let min = pos2(
        x.min(window.right() - size.x).max(window.left()),
        (anchor.y - GAP - size.y)
            .min(window.bottom() - size.y)
            .max(window.top()),
    );
    Rect::from_min_size(min, size)
}

#[cfg(test)]
mod tests {
    use egui::{Shape, Theme};

    use super::*;
    use crate::plots::headless::{Stage, inks, texts};

    #[test]
    fn a_chart_of_any_size_lies_on_the_grid_of_egui() {
        let mut stage = Stage::new(333.3, 200.0);
        let shapes = stage.show(vec![], |ui| {
            // The enclosing egui allocation has already snapped the requested
            // 333.3 points to its own grid. The chart must fit that actual space.
            let available = ui.available_width();
            let (_, chart) = reserve(ui, 123.456);
            assert_eq!(chart.width(), available.floor_ui());
            assert!((chart.width() - 333.3).abs() < 0.1);
            assert!((chart.height() - 123.456).abs() < 0.1);
        });
        assert!(!texts(&shapes).contains(&"Unaligned".to_owned()));
    }

    #[test]
    fn a_tooltip_takes_the_side_with_room_and_stays_in_the_window() {
        let window = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0));
        let size = vec2(100.0, 40.0);

        let usual = beside(pos2(100.0, 100.0), size, window);
        assert!(usual.left() > 100.0 && usual.bottom() < 100.0);

        let at_the_right_edge = beside(pos2(380.0, 100.0), size, window);
        assert!(at_the_right_edge.right() < 380.0);

        let at_the_top = beside(pos2(100.0, 5.0), size, window);
        assert_eq!(at_the_top.top(), 0.0);
        assert!(at_the_top.left() > 100.0);

        let tiny = Rect::from_min_size(Pos2::ZERO, vec2(90.0, 30.0));
        assert_eq!(beside(pos2(45.0, 15.0), size, tiny).min, Pos2::ZERO);
    }

    #[test]
    fn a_tooltip_lies_flat_on_a_dark_page_and_is_lifted_off_a_white_one() {
        let mut stage = Stage::new(400.0, 200.0);
        for theme in [Theme::Dark, Theme::Light] {
            stage.set_theme(theme);
            let palette = stage.palette();
            let shapes = stage.show(vec![], |ui| {
                let readouts = vec![
                    Readout::value("8.00 ms".to_owned()),
                    Readout::detail("1.000 s".to_owned()),
                ];
                paint_tooltip(ui, Id::new("tooltip"), pos2(200.0, 100.0), readouts);
            });
            assert_eq!(inks(&shapes), [palette.text, palette.muted]);

            // The page itself has a frame that cannot be seen.
            let boxes: Vec<_> = shapes
                .iter()
                .filter_map(|shape| match shape {
                    Shape::Rect(shape) if shape.fill != Color32::TRANSPARENT => Some(shape),
                    _ => None,
                })
                .collect();
            let (frame, fill, edge) = match (theme, boxes.as_slice()) {
                (Theme::Dark, [frame]) => {
                    (frame, palette.base.gamma_multiply(0.96), palette.border)
                }
                (Theme::Light, [shadow, frame]) => {
                    assert!(shadow.blur_width > 0.0);
                    (frame, palette.panel, palette.edge)
                }
                _ => panic!("{theme:?}: {boxes:?}"),
            };
            assert_eq!((frame.fill, frame.stroke.color), (fill, edge));
        }
    }
}
