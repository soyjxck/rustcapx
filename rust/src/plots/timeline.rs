//! Samples over time, with a crosshair to read them and a range that can be dragged out.

use egui::{
    Color32, CursorIcon, Mesh, Painter, PointerButton, Pos2, Rangef, Rect, Response, Sense, Stroke,
    Ui, WidgetInfo, WidgetType, pos2,
};

use super::canvas::{Canvas, Readout, hairline, paint_tooltip, placeholder, reserve};
use super::is_light;
use super::scale::{self, Axis, Sample, is_real};
use crate::model::Window;
use crate::palette::colors;

/// How far beside the pointer, in points, a sample can still be meant.
const REACH: f32 = 4.0;

/// The narrowest range, in points, that counts as one. A drag may also run straight up.
const NARROWEST_RANGE: f32 = 3.0;

/// Draws samples over time as a line that breaks where values are missing.
///
/// `data` holds seconds and values in the order of time; a value that is not finite is a gap. `id`
/// tells the timelines of one [`Ui`] apart. `unit` labels the values and decides whether their axis
/// rests on zero, which also fills the area below the line.
///
/// Dragging across the plot marks a range of time. It reaches `selection` when the button is
/// released, so nothing that depends on it is computed for every step of the drag; Escape abandons
/// the drag. A double click clears the selection.
pub fn timeline(
    ui: &mut Ui,
    id: &str,
    data: &[(f64, f64)],
    unit: &str,
    color: Color32,
    height: f32,
    selection: &mut Option<Window>,
) {
    plot(
        ui,
        id,
        data,
        unit,
        FrameView::plain(color),
        height,
        selection,
    );
}

/// Only the frame analysis page has a reference period and an optional close-up.
/// Sensor values and latency samples must never acquire a frame budget.
#[derive(Clone, Copy)]
pub(crate) struct FrameView {
    pub color: Color32,
    pub budget: Option<(f64, Color32)>,
    pub fit: bool,
}

impl FrameView {
    fn plain(color: Color32) -> Self {
        Self {
            color,
            budget: None,
            fit: false,
        }
    }
}

pub(crate) fn frame_times(
    ui: &mut Ui,
    data: &[Sample],
    view: FrameView,
    height: f32,
    selection: &mut Option<Window>,
) {
    plot(ui, "intervals", data, "ms", view, height, selection);
}

/// Preserve every measured extreme. Do not fill to zero on a cropped axis.
fn limits(low: f64, high: f64, unit: &str, fit: bool) -> ((f64, f64), bool) {
    if fit && low > 0.0 {
        let padding = ((high - low) * 0.12).max(0.005).max(high * 0.0001);
        let bottom = (low - padding).max(0.0);
        ((bottom, high + padding), bottom == 0.0)
    } else {
        scale::value_range(low, high, unit)
    }
}

fn plot(
    ui: &mut Ui,
    id: &str,
    data: &[Sample],
    unit: &str,
    style: FrameView,
    height: f32,
    selection: &mut Option<Window>,
) {
    let (_, chart) = reserve(ui, height);
    if !ui.is_rect_visible(chart) {
        return;
    }
    let ui = &*ui;
    let painter = ui.painter();

    // The samples are read once, here, into a column per point, which is finer than the line is
    // wide. Everything below works on the few samples kept of each column.
    let span = scale::time_span(data);
    let lines = span.map_or_else(Vec::new, |span| {
        scale::decimate(data, span, chart.width().ceil() as usize)
    });
    let (Some(span), Some((low, high))) = (span, scale::extremes(&lines)) else {
        placeholder(ui, chart, "No samples");
        return;
    };

    let (range, from_zero) = limits(low, high, unit, style.fit);
    let canvas = Canvas::new(painter, colors(ui), chart, range, unit);
    let time = Axis::new(span, canvas.plot.left(), canvas.plot.right());
    let view = View {
        data,
        unit,
        color: style.color,
        budget: style.budget.filter(|(ms, _)| ms.is_finite() && *ms > 0.0),
        canvas,
        time,
        clock: scale::uses_clock(time.max),
    };

    let id = ui.make_persistent_id(("timeline", id));
    let response = ui
        .interact(view.canvas.plot, id, Sense::CLICK | Sense::DRAG)
        .on_hover_cursor(CursorIcon::Crosshair);
    let dragged = follow_drag(ui, &response, &time, selection);
    response.widget_info(|| {
        let summary = view.summary(low, high);
        WidgetInfo::labeled(WidgetType::Image, ui.is_enabled(), summary)
    });

    view.paint_time_grid(painter);
    view.canvas.paint_grid(painter);
    view.paint_lines(painter, &lines, from_zero);
    view.paint_budget(painter);
    let taken = dragged
        .or(*selection)
        .and_then(|window| view.paint_range(painter, window, dragged.is_none()));
    view.paint_times(painter, taken);
    if dragged.is_none()
        && let Some(pointer) = response.hover_pos()
    {
        view.paint_readout(ui, &response, pointer);
    }
}

/// A range being dragged out. It holds times instead of positions, so that it stays in place when
/// the chart changes its size or its data meanwhile.
#[derive(Clone, Copy)]
struct Drag {
    from_s: f64,
    to_s: f64,
}

impl Drag {
    fn window(self) -> Window {
        ordered(Window {
            start_s: self.from_s,
            end_s: self.to_s,
        })
    }
}

fn ordered(window: Window) -> Window {
    Window {
        start_s: window.start_s.min(window.end_s),
        end_s: window.start_s.max(window.end_s),
    }
}

/// Applies a finished drag or a double click to `selection`. Returns the range of a drag that is
/// still going on.
fn follow_drag(
    ui: &Ui,
    response: &Response,
    time: &Axis,
    selection: &mut Option<Window>,
) -> Option<Window> {
    let pointer = response.interact_pointer_pos();
    let mut drag: Option<Drag> = ui.data(|data| data.get_temp(response.id));

    if response.drag_started_by(PointerButton::Primary)
        && let Some(pointer) = pointer
    {
        // egui recognises a drag after a few points of movement. It began where the button went
        // down, not where it was recognised.
        let moved = response.total_drag_delta().unwrap_or_default();
        let from_s = time.value(pointer.x - moved.x);
        drag = Some(Drag {
            from_s,
            to_s: from_s,
        });
    }
    if let Some(drag) = &mut drag
        && let Some(pointer) = pointer
    {
        drag.to_s = time.value(pointer.x);
    }

    let mut changed = false;
    if let Some(ended) = drag
        && !response.dragged_by(PointerButton::Primary)
    {
        // Escape also ends a drag, but only a released button completes it.
        let window = ended.window();
        let width = time.position(window.end_s) - time.position(window.start_s);
        if response.drag_stopped_by(PointerButton::Primary) && width >= NARROWEST_RANGE {
            *selection = Some(window);
            changed = true;
        }
        drag = None;
    }
    if response.double_clicked() {
        changed |= selection.take().is_some();
    }
    if changed {
        // What the page drew before this chart still shows the old selection.
        ui.ctx().request_repaint();
    }

    ui.data_mut(|data| match drag {
        Some(drag) => data.insert_temp(response.id, drag),
        None => data.remove::<Drag>(response.id),
    });
    drag.map(Drag::window)
}

/// A timeline laid out for one pass.
struct View<'a> {
    data: &'a [Sample],
    unit: &'a str,
    color: Color32,
    budget: Option<(f64, Color32)>,
    canvas: Canvas,
    time: Axis,
    /// Whether times are written like a clock.
    clock: bool,
}

impl View<'_> {
    fn time_step(&self) -> f64 {
        scale::time_step(self.time.max - self.time.min, self.canvas.columns())
    }

    fn paint_time_grid(&self, painter: &Painter) {
        let rect = self.canvas.plot;
        if rect.width() < 150.0 || rect.height() < 65.0 {
            return;
        }
        let stroke = hairline(painter, self.canvas.palette.border.gamma_multiply(0.56));
        for tick in scale::ticks((self.time.min, self.time.max), self.time_step()) {
            painter.vline(self.time.position(tick), rect.y_range(), stroke);
        }
    }

    /// A target outside the visible scale must never look like a line at its edge.
    fn paint_budget(&self, painter: &Painter) {
        let Some((ms, color)) = self.budget else {
            return;
        };
        let rect = self.canvas.plot;
        let axis = &self.canvas.values;
        if ms < axis.min || ms > axis.max || rect.width() < 32.0 || rect.height() < 16.0 {
            return;
        }
        let y = axis.position(ms);
        let stroke = Stroke::new(1.1_f32, color.gamma_multiply(0.88));
        for i in 0..(rect.width() / 9.0).ceil().min(1024.0) as usize {
            let start = rect.left() + 9.0 * i as f32;
            painter.hline(start..=(start + 5.0).min(rect.right()), y, stroke);
        }
        painter.circle_filled(pos2(rect.right(), y), 2.6, color);
    }

    /// The place of every point of a line on the screen.
    fn project(&self, line: &[Sample]) -> Vec<Pos2> {
        let mut points: Vec<Pos2> = line
            .iter()
            .map(|&(at, value)| pos2(self.time.position(at), self.canvas.values.position(value)))
            .collect();
        // Equal points in a row have no direction, and epaint would turn them into NaN.
        points.dedup();
        points
    }

    fn paint_lines(&self, painter: &Painter, lines: &[Vec<Sample>], from_zero: bool) {
        let plot = self.canvas.plot;
        let painter = painter.with_clip_rect(plot.expand(4.0));
        // Crowded samples need a finer line to stay apart.
        let width = if self.data.len() as f32 > plot.width() {
            1.25
        } else {
            1.75
        };

        // The wash fades towards zero evenly over the plot, so neighbouring columns match. Ink on
        // white looks heavier than light on graphite, so a light page gets less of it.
        let (least, rise) = if is_light(self.canvas.palette) {
            (0.02, 0.12)
        } else {
            (0.025, 0.21)
        };
        let zero = self.canvas.values.position(0.0);
        let farthest = (zero - plot.top()).max(plot.bottom() - zero).max(1.0);
        let shade = |y: f32| {
            let distance = ((y - zero).abs() / farthest).min(1.0);
            self.color.gamma_multiply(least + rise * distance)
        };

        for line in lines {
            let points = self.project(line);
            if let [point] = points.as_slice() {
                painter.circle_filled(*point, width, self.color);
                continue;
            }
            if from_zero {
                painter.add(wash(&points, zero, shade));
            }
            painter.line(points, Stroke::new(width, self.color));
        }
    }

    /// Marks a range and writes it below the plot. Returns the stretch the text takes there.
    ///
    /// Once the range is `settled` the rest of the plot steps back, which leaves the colors inside
    /// the range alone.
    fn paint_range(&self, painter: &Painter, window: Window, settled: bool) -> Option<Rangef> {
        let window = ordered(window);
        let plot = self.canvas.plot;
        let palette = self.canvas.palette;
        if window.end_s < self.time.min || window.start_s > self.time.max {
            return None;
        }
        let left = self.time.position(window.start_s).max(plot.left());
        let right = self.time.position(window.end_s).min(plot.right());

        if settled {
            let veil = palette.panel.gamma_multiply(0.6);
            painter.rect_filled(plot.with_max_x(left), 0.0, veil);
            painter.rect_filled(plot.with_min_x(right), 0.0, veil);
        }
        let marked = Rect::from_x_y_ranges(left..=right, plot.y_range());
        painter.rect_filled(marked, 0.0, palette.text.gamma_multiply(0.05));
        for x in [left, right] {
            painter.vline(x, plot.y_range(), hairline(painter, palette.muted));
        }

        let length = scale::quantity(window.end_s - window.start_s, 2, "s");
        let range = if self.clock {
            let start = scale::time_text(window.start_s, true, 1);
            let end = scale::time_text(window.end_s, true, 1);
            format!("{start} – {end}")
        } else {
            let start = scale::number(window.start_s, 2);
            let end = scale::quantity(window.end_s, 2, "s");
            format!("{start} – {end}")
        };
        let texts = [format!("{range}  ·  {length}"), length];
        self.canvas
            .paint_caption(painter, 0.5 * (left + right), texts)
    }

    fn paint_times(&self, painter: &Painter, taken: Option<Rangef>) {
        let step = self.time_step();
        let decimals = scale::decimals(step);
        let labels = scale::ticks((self.time.min, self.time.max), step)
            .into_iter()
            .map(|tick| {
                let text = scale::time_text(tick, self.clock, decimals);
                (self.time.position(tick), text)
            });
        self.canvas.paint_footer(painter, labels, taken);
    }

    fn paint_readout(&self, ui: &Ui, response: &Response, pointer: Pos2) {
        let painter = ui.painter();
        let plot = self.canvas.plot;
        let palette = self.canvas.palette;
        let decimals = if self.clock { 2 } else { 3 };

        let Some((at, value)) = self.pick(pointer) else {
            let x = pointer.x.max(plot.left()).min(plot.right());
            let faint = hairline(painter, palette.muted.gamma_multiply(0.4));
            painter.vline(x, plot.y_range(), faint);
            let time = scale::time_text(self.time.value(x), self.clock, decimals);
            let readouts = vec![
                Readout::value("No sample".to_owned()),
                Readout::detail(time),
            ];
            paint_tooltip(ui, response.id, pos2(x, pointer.y), readouts);
            return;
        };

        let point = pos2(self.time.position(at), self.canvas.values.position(value));
        let level = hairline(painter, palette.muted.gamma_multiply(0.3));
        painter.hline(plot.x_range(), point.y, level);
        let moment = hairline(painter, palette.muted.gamma_multiply(0.7));
        painter.vline(point.x, plot.y_range(), moment);
        painter.circle(point, 3.5, self.color, Stroke::new(2.0_f32, palette.panel));

        let mut readouts = vec![
            Readout::value(scale::reading(value, self.unit)),
            Readout::detail(scale::time_text(at, self.clock, decimals)),
        ];
        if let Some((ms, accent)) = self.budget {
            let over = crate::analysis::exceeds_period(value, ms);
            let difference = if over {
                format!("{:.3} ms over budget", value - ms)
            } else if crate::analysis::exceeds_period(ms, value) {
                format!("{:.3} ms under budget", ms - value)
            } else {
                "On budget".to_owned()
            };
            readouts.push(Readout::detail(difference).keyed(if over {
                accent
            } else {
                self.color
            }));
        }
        paint_tooltip(ui, response.id, pos2(point.x, pointer.y), readouts);
    }

    /// The sample the pointer means, or none when it points into a gap.
    ///
    /// Within reach that is the sample closest on screen, so that a spike can be read by pointing
    /// at its tip and the samples around it by pointing below. Farther away the nearer neighbour in
    /// time is meant, as long as the line runs between the two.
    fn pick(&self, pointer: Pos2) -> Option<Sample> {
        let index_at = |x: f32| {
            let time = self.time.value(x);
            self.data.partition_point(|sample| sample.0 < time)
        };
        let distance = |sample: &Sample| {
            let across = self.time.position(sample.0) - pointer.x;
            let up = self.canvas.values.position(sample.1) - pointer.y;
            // Sideways counts double: the crosshair should not jump about on a crowded line.
            4.0 * across * across + up * up
        };

        // One more sample than the search finds: `index_at` stops before the one at the far end.
        let last = (index_at(pointer.x + REACH) + 1).min(self.data.len());
        let close = self.data[index_at(pointer.x - REACH).min(last)..last]
            .iter()
            .filter(|sample| is_real(sample))
            .filter(|sample| (self.time.position(sample.0) - pointer.x).abs() <= REACH)
            .min_by(|a, b| distance(a).total_cmp(&distance(b)));
        if let Some(sample) = close {
            return Some(*sample);
        }

        let next = index_at(pointer.x);
        let after = self.data.get(next);
        let before = next.checked_sub(1).and_then(|index| self.data.get(index));
        let nearest = match (before, after) {
            (Some(before), Some(after)) if is_real(before) && is_real(after) => {
                let time = self.time.value(pointer.x);
                if time - before.0 <= after.0 - time {
                    before
                } else {
                    after
                }
            }
            (Some(_), Some(_)) => return None,
            (Some(only), None) | (None, Some(only)) => only,
            (None, None) => return None,
        };
        is_real(nearest).then_some(*nearest)
    }

    /// What a screen reader says about the chart.
    fn summary(&self, low: f64, high: f64) -> String {
        let mut summary = format!(
            "Timeline from {} to {}, lowest {}, highest {}",
            scale::time_text(self.time.min, self.clock, 1),
            scale::time_text(self.time.max, self.clock, 1),
            scale::reading(low, self.unit),
            scale::reading(high, self.unit),
        );
        if let Some((ms, _)) = self.budget {
            summary.push_str(&format!(", frame budget {ms:.3} ms"));
        }
        summary
    }
}

/// The area between a line and the height of zero. epaint only fills convex shapes, so this is a
/// strip of triangles.
fn wash(points: &[Pos2], zero: f32, shade: impl Fn(f32) -> Color32) -> Mesh {
    let mut mesh = Mesh::default();
    mesh.reserve_vertices(2 * points.len());
    mesh.reserve_triangles(2 * points.len());

    let mut add = |point: Pos2| {
        let next = mesh.vertices.len() as u32;
        mesh.colored_vertex(point, shade(point.y));
        mesh.colored_vertex(pos2(point.x, zero), shade(zero));
        if next > 0 {
            mesh.add_triangle(next - 2, next - 1, next);
            mesh.add_triangle(next - 1, next, next + 1);
        }
    };

    let mut previous: Option<Pos2> = None;
    for &point in points {
        if let Some(from) = previous
            && (from.y - zero) * (point.y - zero) < 0.0
        {
            // The strip has to close where the line crosses zero.
            let share = (zero - from.y) / (point.y - from.y);
            add(pos2(from.x + share * (point.x - from.x), zero));
        }
        add(point);
        previous = Some(point);
    }
    mesh
}

#[cfg(test)]
mod tests {
    use egui::epaint::ColorMode;
    use egui::{Event, Key, Modifiers, Shape, Theme};

    use super::*;
    use crate::plots::headless::{Stage, button, moved, texts};

    /// Ten minutes of samples would only slow the tests down; a minute has every feature.
    const MINUTE: usize = 6001;

    fn minute(value: impl Fn(usize) -> f64) -> Vec<Sample> {
        (0..MINUTE)
            .map(|index| (index as f64 * 0.01, value(index)))
            .collect()
    }

    fn show(
        stage: &mut Stage,
        events: Vec<Event>,
        data: &[Sample],
        selection: &mut Option<Window>,
    ) -> Vec<Shape> {
        stage.show(events, |ui| {
            timeline(ui, "test", data, "ms", Color32::WHITE, 200.0, selection);
        })
    }

    /// Presses the button at `from` and releases it at `to` on a chart of 800 points and 60 s.
    fn drag(from: f32, to: f32) -> Option<Window> {
        let data = minute(|_| 8.0);
        let mut stage = Stage::new(800.0, 200.0);
        let mut selection = None;
        for events in [
            vec![],
            vec![moved(from, 100.0)],
            vec![button(from, 100.0, true)],
            vec![moved(to, 100.0)],
        ] {
            show(&mut stage, events, &data, &mut selection);
            assert_eq!(selection, None, "a range counts once the button is up");
        }
        let release = vec![button(to, 100.0, false)];
        show(&mut stage, release, &data, &mut selection);
        selection
    }

    /// The points of the painted line.
    fn line(shapes: &[Shape]) -> Vec<Pos2> {
        shapes
            .iter()
            .find_map(|shape| match shape {
                Shape::Path(path) => Some(path.points.clone()),
                _ => None,
            })
            .expect("a line was painted")
    }

    /// A view whose plot is 100 points wide and high, a point per second and per value.
    fn view(data: &[Sample]) -> View<'_> {
        let mut view = None;
        Stage::new(400.0, 200.0).show(vec![], |ui| {
            let chart = ui.max_rect();
            let mut canvas = Canvas::new(ui.painter(), colors(ui), chart, (0.0, 100.0), "");
            canvas.values = Axis::new((0.0, 100.0), 100.0, 0.0);
            view = Some(View {
                data,
                unit: "",
                color: Color32::WHITE,
                budget: None,
                canvas,
                time: Axis::new((0.0, 100.0), 0.0, 100.0),
                clock: false,
            });
        });
        view.expect("the stage showed the view")
    }

    #[test]
    fn a_drag_selects_seconds() {
        let window = drag(300.0, 500.0).expect("a range");
        assert!(0.0 < window.start_s && window.end_s < 60.0);
        // 200 points of a plot that is a little narrower than the 800 points of the chart.
        let length = window.end_s - window.start_s;
        assert!((15.0..17.5).contains(&length), "{length} s");
    }

    #[test]
    fn a_drag_to_the_left_selects_the_same_range() {
        assert_eq!(drag(500.0, 300.0), drag(300.0, 500.0));
    }

    #[test]
    fn a_drag_past_the_edge_stops_at_the_ends_of_the_data() {
        assert_eq!(drag(400.0, 5000.0).expect("a range").end_s, 60.0);
        assert_eq!(drag(400.0, -50.0).expect("a range").start_s, 0.0);
    }

    #[test]
    fn a_double_click_clears_the_selection_and_a_click_does_not() {
        let data = minute(|_| 8.0);
        let range = Some(Window {
            start_s: 10.0,
            end_s: 20.0,
        });
        let mut stage = Stage::new(800.0, 200.0);
        let mut selection = range;
        for events in [
            vec![],
            vec![moved(400.0, 100.0)],
            vec![button(400.0, 100.0, true)],
            vec![button(400.0, 100.0, false)],
        ] {
            show(&mut stage, events, &data, &mut selection);
            assert_eq!(selection, range);
        }
        for pressed in [true, false] {
            let events = vec![button(400.0, 100.0, pressed)];
            show(&mut stage, events, &data, &mut selection);
        }
        assert_eq!(selection, None);
    }

    #[test]
    fn escape_abandons_a_drag() {
        let data = minute(|_| 8.0);
        let escape = Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let mut stage = Stage::new(800.0, 200.0);
        let mut selection = None;
        for events in [
            vec![],
            vec![moved(300.0, 100.0)],
            vec![button(300.0, 100.0, true)],
            vec![moved(500.0, 100.0)],
            vec![escape],
            vec![moved(600.0, 100.0)],
            vec![button(600.0, 100.0, false)],
        ] {
            show(&mut stage, events, &data, &mut selection);
        }
        assert_eq!(selection, None);
    }

    #[test]
    fn a_drag_straight_up_selects_nothing() {
        let data = minute(|_| 8.0);
        let mut stage = Stage::new(800.0, 200.0);
        let mut selection = None;
        for events in [
            vec![],
            vec![moved(400.0, 150.0)],
            vec![button(400.0, 150.0, true)],
            vec![moved(401.0, 60.0)],
            vec![button(401.0, 60.0, false)],
        ] {
            show(&mut stage, events, &data, &mut selection);
        }
        assert_eq!(selection, None);
    }

    #[test]
    fn fitted_frame_axis_never_crops_spikes_and_distinguishes_equal_values() {
        for (low, high) in [(33.3, 34.4), (1.0, 1.0), (0.01, 3000.0), (66.666, 66.667)] {
            let ((bottom, top), fill) = limits(low, high, "ms", true);
            assert!(bottom >= 0.0 && bottom < low && high < top);
            assert_eq!(fill, bottom == 0.0);
            assert_eq!(
                limits(low, high, "ms", false),
                scale::value_range(low, high, "ms")
            );
        }
        let ((min, max), fill) = limits(33.3, 34.4, "ms", true);
        assert!(min > 33.0 && max < 35.0 && !fill);
    }

    #[test]
    fn budget_for_a_frame_matches_the_statistics_tolerance_and_a_hidden_line_stays_hidden() {
        let mut stage = Stage::new(800.0, 200.0);
        let mut show = |value, fit, events| {
            stage.show(events, |ui| {
                frame_times(
                    ui,
                    &[(0., value), (2., value)],
                    FrameView {
                        color: Color32::WHITE,
                        budget: Some((10.0, Color32::GOLD)),
                        fit,
                    },
                    200.,
                    &mut None,
                );
            })
        };
        let marker = |shapes: &[Shape]| {
            shapes
                .iter()
                .any(|shape| matches!(shape, Shape::Circle(circle) if circle.fill == Color32::GOLD))
        };
        assert!(marker(&show(10.0, false, vec![])));
        for (value, note) in [
            (10.001, "On budget"),
            (10.002, "0.002 ms over budget"),
            (9.994, "0.006 ms under budget"),
        ] {
            let contents = texts(&show(value, false, vec![moved(400., 80.)]));
            assert!(contents.contains(&note.to_owned()), "{contents:?}");
        }
        assert!(!marker(&show(20.0, true, vec![Event::PointerGone])));
    }

    #[test]
    fn a_spike_of_one_frame_is_painted_and_can_be_read() {
        let data = minute(|index| if index == 3000 { 40.0 } else { 8.0 });
        let mut stage = Stage::new(800.0, 200.0);
        let mut selection = None;

        let shapes = show(&mut stage, vec![], &data, &mut selection);
        assert!(!texts(&shapes).contains(&"40.00 ms".to_owned()));
        let points = line(&shapes);
        assert!(points.len() < 4 * 800, "{} points", points.len());
        let tip = points
            .iter()
            .copied()
            .min_by(|a, b| a.y.total_cmp(&b.y))
            .expect("points");
        assert!(tip.y < 40.0, "the spike reaches the top, not {tip:?}");
        assert!(points.iter().filter(|point| point.y < 120.0).count() == 1);

        let shapes = show(&mut stage, vec![moved(tip.x, tip.y)], &data, &mut selection);
        let texts = texts(&shapes);
        assert!(texts.contains(&"40.00 ms".to_owned()), "{texts:?}");
        assert!(texts.contains(&"30.000 s".to_owned()), "{texts:?}");
    }

    #[test]
    fn a_selection_is_written_below_the_plot() {
        let data = minute(|_| 8.0);
        let mut stage = Stage::new(800.0, 200.0);
        let mut selection = Some(Window {
            start_s: 12.4,
            end_s: 18.9,
        });
        let shapes = show(&mut stage, vec![], &data, &mut selection);
        let expected = "12.40 – 18.90 s  ·  6.50 s".to_owned();
        assert!(texts(&shapes).contains(&expected));

        // A selection of another recording leaves no trace.
        selection = Some(Window {
            start_s: 100.0,
            end_s: 200.0,
        });
        let shapes = show(&mut stage, vec![], &data, &mut selection);
        assert!(!texts(&shapes).iter().any(|text| text.contains('–')));
    }

    #[test]
    fn the_page_decides_every_color_but_that_of_the_data() {
        let color = Color32::from_rgb(20, 120, 200);
        let mut stage = Stage::new(800.0, 200.0);
        let washes = [Theme::Dark, Theme::Light].map(|theme| {
            stage.set_theme(theme);
            let palette = stage.palette();
            let mut selection = Some(Window {
                start_s: 2.0,
                end_s: 5.0,
            });
            let mut show = |events| {
                stage.show(events, |ui| {
                    let data = [(0.0, 8.0), (10.0, 12.0)];
                    timeline(ui, "test", &data, "ms", color, 200.0, &mut selection);
                })
            };
            show(vec![]);
            let shapes = show(vec![moved(300.0, 100.0)]);

            let is_data = |shape: &Shape| match shape {
                Shape::Path(path) => {
                    matches!(path.stroke.color, ColorMode::Solid(ink) if ink == color)
                }
                _ => false,
            };
            assert!(shapes.iter().any(is_data), "{theme:?}: the line");
            let is_marker = |shape: &Shape| match shape {
                Shape::Circle(dot) => (dot.fill, dot.stroke.color) == (color, palette.panel),
                _ => false,
            };
            assert!(shapes.iter().any(is_marker), "{theme:?}: the marker");
            let count = |fill: Color32| {
                let is_filled =
                    |shape: &&Shape| matches!(shape, Shape::Rect(rect) if rect.fill == fill);
                shapes.iter().filter(is_filled).count()
            };
            let veil = palette.panel.gamma_multiply(0.6);
            let mark = palette.text.gamma_multiply(0.05);
            assert_eq!([veil, mark].map(count), [2, 1], "{theme:?}: the selection");

            let wash = shapes.iter().find_map(|shape| match shape {
                Shape::Mesh(mesh) => mesh.vertices.iter().map(|vertex| vertex.color.a()).max(),
                _ => None,
            });
            wash.expect("an axis from zero has a wash")
        });
        assert!(0 < washes[1] && washes[1] < washes[0], "{washes:?}");
    }

    #[test]
    fn the_pointer_height_picks_between_a_spike_and_its_neighbours() {
        let data: Vec<Sample> = (0..=1000)
            .map(|index| {
                let value = if index == 503 { 90.0 } else { 10.0 };
                (f64::from(index) * 0.1, value)
            })
            .collect();
        let view = view(&data);
        assert_eq!(view.pick(pos2(50.0, 12.0)), Some(data[503]));
        assert_eq!(view.pick(pos2(50.0, 88.0)), Some(data[500]));
    }

    #[test]
    fn the_pointer_finds_distant_samples_but_nothing_in_a_gap() {
        let data = [
            (10.0, 1.0),
            (40.0, 2.0),
            (50.0, f64::NAN),
            (60.0, 3.0),
            (90.0, 4.0),
        ];
        let view = view(&data);
        let value_at = |x: f32| view.pick(pos2(x, 50.0)).map(|sample| sample.1);
        assert_eq!(value_at(0.0), Some(1.0));
        assert_eq!(value_at(20.0), Some(1.0));
        assert_eq!(value_at(30.0), Some(2.0));
        assert_eq!(value_at(42.0), Some(2.0));
        assert_eq!(value_at(48.0), None);
        assert_eq!(value_at(55.0), None);
        assert_eq!(value_at(57.0), Some(3.0));
        assert_eq!(value_at(100.0), Some(4.0));
    }

    #[test]
    fn the_wash_closes_where_the_line_crosses_zero() {
        let shade = |_: f32| Color32::WHITE;
        let above = [pos2(0.0, 50.0), pos2(10.0, 80.0)];
        let mesh = wash(&above, 100.0, shade);
        assert_eq!((mesh.vertices.len(), mesh.indices.len()), (4, 6));

        let crossing = [pos2(0.0, 50.0), pos2(10.0, 150.0)];
        let mesh = wash(&crossing, 100.0, shade);
        assert_eq!((mesh.vertices.len(), mesh.indices.len()), (6, 12));
        assert_eq!(mesh.vertices[2].pos, pos2(5.0, 100.0));
        assert!(mesh.is_valid());
    }

    #[test]
    fn any_data_paints_at_any_size() {
        let count = 100;
        let every = |value: fn(usize) -> f64| -> Vec<Sample> {
            (0..count)
                .map(|index| (index as f64, value(index)))
                .collect()
        };
        let recordings = [
            vec![],
            vec![(0.0, f64::NAN)],
            vec![(5.0, 8.0)],
            vec![(0.0, 8.0); 4],
            every(|_| 0.0),
            every(|_| -3.5),
            every(|_| 16.67),
            every(|index| {
                if index.is_multiple_of(3) {
                    f64::NAN
                } else {
                    (index % 7) as f64 - 3.0
                }
            }),
            vec![
                (0.0, 1.0),
                (f64::NAN, 2.0),
                (2.0, f64::INFINITY),
                (3.0, 1e12),
            ],
        ];

        let mut stage = Stage::new(1.0, 1.0);
        for data in &recordings {
            for unit in ["ms", "°C", ""] {
                for width in [1.0, 5.0, 40.0, 130.0, 900.0] {
                    for height in [1.0, 14.0, 60.0, 220.0] {
                        stage.resize(width, height);
                        let mut selection = Some(Window {
                            start_s: 1.0,
                            end_s: 2.0,
                        });
                        // The stage checks every vertex, here with and without a crosshair.
                        for events in [vec![], vec![moved(0.6 * width, 0.4 * height)]] {
                            stage.show(events, |ui| {
                                timeline(
                                    ui,
                                    "test",
                                    data,
                                    unit,
                                    Color32::WHITE,
                                    height,
                                    &mut selection,
                                );
                            });
                        }
                    }
                }
            }
        }
    }
}
