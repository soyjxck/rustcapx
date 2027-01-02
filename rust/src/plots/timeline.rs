//! Pointer readout works on raw readings even when the plotted curve is reduced.
use super::{
    Chart, Fitted, Gesture, brush, bubble,
    scale::{self, Axis, Sample, is_real},
    trace,
};
use crate::{
    desktop::ui::{colors, glass},
    model::Window,
};
use gpui::{
    Bounds, Context, Div, HitboxBehavior, Hsla, canvas, div, fill, point, prelude::*, px, size,
};
use std::{cell::RefCell, rc::Rc, sync::Arc};

const REACH: f32 = 4.;

/// A timeline of exactly this height, without a selection.
pub fn timeline(points: impl Into<Arc<[Sample]>>, unit: &str, color: Hsla, height: f32) -> Div {
    let points = points.into();
    let data = Data::Raw(points);
    let mut options = Interactive::new(unit, color, height);
    options.state.update(data);
    div()
        .w_full()
        .h(px(height))
        .flex_none()
        .on_mouse_move(|_, w, _| w.refresh())
        .child(options.plot())
}

#[derive(Clone)]
enum Data {
    Frames(Arc<crate::analysis::Selection>),
    Raw(Arc<[Sample]>),
}
impl Data {
    fn values(&self) -> &[Sample] {
        match self {
            Self::Frames(s) => s,
            Self::Raw(s) => s,
        }
    }
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Frames(x), Self::Frames(y)) => Arc::ptr_eq(x, y),
            (Self::Raw(x), Self::Raw(y)) => Arc::ptr_eq(x, y),
            _ => false,
        }
    }
}

/// Retain the source and the reduced paths across redraws. Cache keys use Arc
/// identity so replacing a recording cannot reuse a previous curve.
#[derive(Clone, Default)]
pub(crate) struct Interactive {
    state: Cache,
    gesture: Gesture,
    unit: String,
    color: Hsla,
    budget: Option<(f64, Hsla)>,
    fit: bool,
    range: Option<Window>,
    height: f32,
}
#[derive(Clone, Default)]
struct Cache(Rc<RefCell<Option<Prepared>>>);
struct Prepared {
    data: Data,
    columns: usize,
    lines: Vec<Vec<Sample>>,
    limits: Option<Sample>,
    span: Sample,
}
impl Cache {
    fn update(&mut self, data: Data) {
        if self.0.borrow().as_ref().is_some_and(|c| c.data.same(&data)) {
            return;
        }
        let span = scale::time_span(data.values()).unwrap_or((0., 1.));
        self.0.replace(Some(Prepared {
            data,
            columns: 0,
            lines: vec![],
            limits: None,
            span,
        }));
    }
}
impl Interactive {
    pub fn new(unit: &str, color: Hsla, height: f32) -> Self {
        Self {
            color,
            unit: unit.to_owned(),
            height,
            ..Default::default()
        }
    }
    pub fn show<T: 'static>(
        &mut self,
        id: &'static str,
        data: Arc<[Sample]>,
        range: Option<Window>,
        cx: &mut Context<T>,
        apply: impl Fn(&mut T, Option<Window>) + Copy + 'static,
    ) -> Div {
        self.state.update(Data::Raw(data));
        self.show_interactive(id, range, cx, apply)
    }
    pub fn style(&mut self, unit: &str, color: Hsla, height: f32) {
        self.unit = unit.to_owned();
        self.color = color;
        self.height = height;
    }
    fn show_interactive<T: 'static>(
        &mut self,
        id: &'static str,
        range: Option<Window>,
        cx: &mut Context<T>,
        apply: impl Fn(&mut T, Option<Window>) + Copy + 'static,
    ) -> Div {
        self.range = range;
        div().w_full().flex_none().child(
            brush(id, &self.gesture, cx, move |s, range| {
                apply(s, range.map(|(start_s, end_s)| Window { start_s, end_s }))
            })
            .child(Fitted::new(self.height, self.clone().plot())),
        )
    }
    fn plot(self) -> impl IntoElement {
        canvas(
            |bounds, w, _| w.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hit, w, cx| {
                let mut cache = self.state.0.borrow_mut();
                let Some(data) = cache.as_mut() else { return };
                let frames = matches!(&data.data, Data::Frames(_));
                // The frame card already pads the axes. Reclaim some of the
                // default margins, keeping room for long clock labels.
                let plot_bounds = if frames {
                    let extra = if scale::uses_clock(data.span.1) {
                        0.
                    } else {
                        16.
                    };
                    Bounds::from_corners(
                        bounds.origin - point(px(8.), px(6.)),
                        bounds.bottom_right() + point(px(extra), px(4.)),
                    )
                } else {
                    bounds
                };
                let cols = ((f32::from(plot_bounds.size.width) - 102.) * w.scale_factor())
                    .clamp(1., 16_000.) as usize;
                if cols != data.columns {
                    data.columns = cols;
                    data.lines = match &data.data {
                        Data::Frames(s) => {
                            scale::decimate_with_gaps(s, data.span, cols, |i| s.gap_before(i))
                        }
                        Data::Raw(s) => scale::decimate(s, data.span, cols),
                    };
                    data.limits = scale::extremes(&data.lines);
                }
                let Some((low, high)) = data.limits else {
                    self.gesture.clear();
                    bubble(
                        bounds,
                        bounds.center(),
                        "No available readings".to_owned(),
                        colors(cx),
                        w,
                        cx,
                    );
                    return;
                };
                let (limits, from_zero) = limits(low, high, &self.unit, self.fit);
                let Some(chart) = Chart::new(plot_bounds, data.span, limits) else {
                    return;
                };
                let p = colors(cx);
                if frames {
                    // Keep chart ink off the ambient light, with the axis labels on the glass.
                    let backdrop = Bounds::from_corners(
                        chart.rect.origin,
                        point(bounds.right(), chart.rect.bottom()),
                    );
                    w.paint_quad(fill(backdrop, glass::plot(p)).corner_radii(px(5.)));
                }
                chart.grid(&self.unit, p, w, cx);
                chart.ticks(true, p, w, cx);
                if let Some(selection) = self.range {
                    chart.highlight((selection.start_s, selection.end_s), self.color, w);
                }
                let mut points = Vec::new();
                for line in &data.lines {
                    points.clear();
                    points.extend(line.iter().map(|&(x, y)| chart.at(x, y)));
                    points.dedup();
                    if from_zero && low >= 0. && points.len() > 1 {
                        let mut area = gpui::PathBuilder::fill();
                        area.move_to(point(points[0].x, chart.rect.bottom()));
                        for &pt in &points {
                            area.line_to(pt);
                        }
                        area.line_to(point(points[points.len() - 1].x, chart.rect.bottom()));
                        area.close();
                        if let Ok(path) = area.build() {
                            w.paint_path(
                                path,
                                gpui::linear_gradient(
                                    180.,
                                    gpui::linear_color_stop(self.color.opacity(0.14), 0.),
                                    gpui::linear_color_stop(self.color.opacity(0.), 1.),
                                ),
                            );
                        }
                    }
                    trace(&points, self.color, w);
                }
                // A run close to its target would hide the line that it is measured by.
                if let Some((ms, color)) = self
                    .budget
                    .filter(|(ms, _)| (limits.0..=limits.1).contains(ms))
                {
                    w.paint_quad(
                        fill(
                            Bounds::new(
                                chart.at(chart.x.max, ms) - point(px(2.75), px(2.75)),
                                size(px(5.5), px(5.5)),
                            ),
                            color,
                        )
                        .corner_radii(px(3.)),
                    );
                    let mut left = chart.rect.left();
                    while left < chart.rect.right() {
                        w.paint_quad(fill(
                            Bounds::new(
                                point(left, px(chart.y.position(ms))),
                                size(px(6.), px(1.5)),
                            ),
                            color,
                        ));
                        left += px(10.);
                    }
                }
                self.gesture.paint(chart, w, self.color);
                let at = w.mouse_position();
                if let Some((a, b)) = self.gesture.selection(at.x) {
                    let x = px(chart.x.position(0.5 * (a + b)));
                    let caption = format!("{a:.3} – {b:.3} s    ·    {:.3} s", b - a);
                    bubble(chart.rect, point(x, chart.rect.top()), caption, p, w, cx);
                } else if hit.is_hovered(w) && chart.rect.contains(&at) {
                    let view = View {
                        data: data.data.values(),
                        frames: match &data.data {
                            Data::Frames(f) => Some(f),
                            Data::Raw(_) => None,
                        },
                        time: chart.x,
                        values: chart.y,
                    };
                    if let Some((t, y)) = view.pick((at.x.into(), at.y.into())) {
                        let marker = chart.at(t, y);
                        w.paint_quad(fill(
                            Bounds::new(
                                point(marker.x, chart.rect.top()),
                                size(px(1.), chart.rect.size.height),
                            ),
                            self.color.opacity(0.5),
                        ));
                        w.paint_quad(
                            fill(
                                Bounds::new(marker - point(px(3.5), px(3.5)), size(px(7.), px(7.))),
                                self.color,
                            )
                            .corner_radii(px(4.)),
                        );

                        w.paint_quad(fill(
                            Bounds::new(
                                point(chart.rect.left(), marker.y),
                                size(chart.rect.size.width, px(1.)),
                            ),
                            self.color.opacity(0.22),
                        ));
                        let time = scale::time_text(t, scale::uses_clock(chart.x.max), 3);
                        let mut text = format!("{time}   ·   {}", scale::reading(y, &self.unit));
                        if let Some((target, _)) = self.budget {
                            text += &format!("   ·   {}", budget_note(y, target));
                        }
                        bubble(chart.rect, marker, text, p, w, cx);
                    } else {
                        let t = chart.x.value(at.x.into());
                        let text = format!(
                            "{}   ·   No sample",
                            scale::time_text(t, scale::uses_clock(chart.x.max), 3)
                        );
                        bubble(chart.rect, at, text, p, w, cx);
                    }
                }
            },
        )
        .size_full()
    }
}
pub(crate) fn frame_times<T: 'static>(
    state: &mut Interactive,
    samples: Arc<crate::analysis::Selection>,
    range: Option<Window>,
    budget: Option<(f64, Hsla)>,
    fit: bool,
    cx: &mut Context<T>,
    apply: impl Fn(&mut T, Option<Window>) + Copy + 'static,
) -> Div {
    state.style("ms", colors(cx).accent, 214.);
    state.state.update(Data::Frames(samples));
    state.fit = fit;
    state.budget = budget;
    state.show_interactive("frame-intervals", range, cx, apply)
}
fn budget_note(value: f64, period: f64) -> String {
    if crate::analysis::exceeds_period(value, period) {
        format!("{:.3} ms over budget", value - period)
    } else if crate::analysis::exceeds_period(period, value) {
        format!("{:.3} ms under budget", period - value)
    } else {
        "On budget".into()
    }
}

fn limits(low: f64, high: f64, unit: &str, fit: bool) -> ((f64, f64), bool) {
    if fit && low > 0.0 {
        let padding = ((high - low) * 0.12).max(0.005).max(high * 0.0001);
        let bottom = (low - padding).max(0.0);
        ((bottom, high + padding), bottom == 0.0)
    } else {
        scale::value_range(low, high, unit)
    }
}

struct View<'a> {
    data: &'a [Sample],
    frames: Option<&'a crate::analysis::Selection>,
    time: Axis,
    values: Axis,
}
impl View<'_> {
    fn pick(&self, pointer: (f32, f32)) -> Option<Sample> {
        let index_at = |x: f32| {
            let time = self.time.value(x);
            self.data.partition_point(|sample| sample.0 < time)
        };
        let distance = |sample: &Sample| {
            let across = self.time.position(sample.0) - pointer.0;
            let up = self.values.position(sample.1) - pointer.1;
            // Sideways counts double: the crosshair should not jump about on a crowded line.
            4.0 * across * across + up * up
        };

        // One more sample than the search finds: `index_at` stops before the one at the far end.
        let last = (index_at(pointer.0 + REACH) + 1).min(self.data.len());
        let close = self.data[index_at(pointer.0 - REACH).min(last)..last]
            .iter()
            .filter(|sample| is_real(sample))
            .filter(|sample| (self.time.position(sample.0) - pointer.0).abs() <= REACH)
            .min_by(|a, b| distance(a).total_cmp(&distance(b)));
        if let Some(sample) = close {
            return Some(*sample);
        }

        let next = index_at(pointer.0);
        if self
            .frames
            .is_some_and(|selection| selection.gap_before(next))
        {
            return None;
        }
        let after = self.data.get(next);
        let before = next.checked_sub(1).and_then(|index| self.data.get(index));
        let nearest = match (before, after) {
            (Some(before), Some(after)) if is_real(before) && is_real(after) => {
                let time = self.time.value(pointer.0);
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
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(debug_assertions)]
    use crate::desktop::Desktop;
    fn view(data: &[Sample]) -> View<'_> {
        View {
            data,
            frames: None,
            time: Axis::new((0., 100.), 0., 100.),
            values: Axis::new((0., 100.), 100., 0.),
        }
    }
    #[test]
    fn readout_and_statistics_share_the_one_microsecond_allowance() {
        assert_eq!(budget_note(10.001, 10.), "On budget");
        assert_eq!(budget_note(10.002, 10.), "0.002 ms over budget");
        assert_eq!(budget_note(9.994, 10.), "0.006 ms under budget");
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
    fn the_pointer_height_picks_between_a_spike_and_its_neighbours() {
        let data: Vec<Sample> = (0..=1000)
            .map(|index| {
                let value = if index == 503 { 90.0 } else { 10.0 };
                (f64::from(index) * 0.1, value)
            })
            .collect();
        let view = view(&data);
        assert_eq!(view.pick((50.0, 12.0)), Some(data[503]));
        assert_eq!(view.pick((50.0, 88.0)), Some(data[500]));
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
        let value_at = |x: f32| view.pick((x, 50.0)).map(|sample| sample.1);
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
    fn missing_present_breaks_the_path_and_readout_but_display_can_span_the_gap() {
        use crate::model::{Frame, Run, Timing};
        let run = Run {
            frames: [Some(10.), None, Some(12.)]
                .into_iter()
                .enumerate()
                .map(|(i, ms)| Frame {
                    time_s: i as f64 * 50.,
                    present_ms: ms,
                    display_ms: ms,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let paths = |samples: &crate::analysis::Selection| {
            scale::decimate_with_gaps(samples, (0., 100.), 100, |i| samples.gap_before(i))
        };
        let present = crate::analysis::select(&run, Timing::Present, None);
        assert_eq!(paths(&present), [vec![(0., 10.)], vec![(100., 12.)]]);
        let mut reading = view(&present);
        reading.frames = Some(&present);
        assert_eq!(reading.pick((50., 90.)), None);
        let display = crate::analysis::select(&run, Timing::Display, None);
        assert_eq!(paths(&display), [vec![(0., 10.), (100., 12.)]]);
    }

    #[test]
    fn a_hole_in_the_recording_breaks_the_path_and_has_no_reading() {
        use crate::model::{Frame, Run, Timing};
        // Ten seconds of frames, nothing for ten seconds and ten more seconds of frames.
        let run = Run {
            frames: (0..1800)
                .filter(|index| !(600..1200).contains(index))
                .map(|index| Frame {
                    time_s: f64::from(index) / 60.,
                    present_ms: Some(1000. / 60.),
                    display_ms: Some(1000. / 60.),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        for timing in [Timing::Present, Timing::Display] {
            let samples = crate::analysis::select(&run, timing, None);
            let lines =
                scale::decimate_with_gaps(&samples, (0., 30.), 900, |i| samples.gap_before(i));
            let ends = lines.iter().map(|line| (line[0].0, line[line.len() - 1].0));
            let ends: Vec<_> = ends.collect();
            assert_eq!(ends, [(0., 599. / 60.), (20., 1799. / 60.)]);
            let view = View {
                time: Axis::new((0., 30.), 0., 900.),
                frames: Some(&samples),
                ..view(&samples)
            };
            assert_eq!(view.pick((450., 50.)), None);
            assert!(view.pick((150., 50.)).is_some() && view.pick((750., 50.)).is_some());
        }
    }

    /// The real page with the built-in sample, in a window that is only simulated.
    #[cfg(debug_assertions)]
    fn analysis(
        cx: &mut gpui::TestAppContext,
        height: f32,
    ) -> (gpui::Entity<Desktop>, gpui::VisualTestContext) {
        let (desktop, window) = cx.add_window_view(|_, _| {
            let mut desktop = Desktop::default();
            desktop.select_page(crate::desktop::Page::Analysis);
            desktop
        });
        window.simulate_resize(size(px(1300.), px(height)));
        cx.run_until_parked_with_frame();
        (desktop, window)
    }

    #[cfg(debug_assertions)]
    #[gpui::test]
    fn the_budget_lies_on_top_of_the_frame_times(cx: &mut gpui::TestAppContext) {
        use crate::desktop::{Appearance, ui::Palette};
        let (desktop, mut window) = analysis(cx, 852.);
        // The sample lasts about as long as this budget, so its line crosses the dashes.
        desktop.update(cx, |desktop, cx| {
            desktop.set_appearance(Appearance::Dark);
            desktop.set_reference_fps(125.).unwrap();
            cx.notify();
        });
        cx.run_until_parked_with_frame();
        let p = Palette::new(Appearance::Dark);
        let plot = window.debug_bounds("frame-intervals").unwrap();
        let quads = window.update(|window, _| {
            let scale = window.scale_factor();
            let mut quads = window.painted_quads();
            quads.retain(|quad| plot.scale(scale).contains(&quad.bounds.center()));
            quads
        });
        let order = |color: Hsla| {
            let of_color = quads.iter();
            let of_color = of_color.filter(move |q| q.background.as_solid() == Some(color));
            of_color.map(|quad| quad.order)
        };
        assert!(order(p.red).count() > 50);
        // The area and the line lie between the grid and the dashes. Quads that nothing separates
        // have the same place in the order.
        let grid = order(p.border).max().expect("the lines of the grid");
        let bed = order(glass::plot(p)).max().expect("the chart background");
        assert!(bed <= grid);
        assert!(order(p.red).all(|dash| dash > grid));
    }

    #[cfg(debug_assertions)]
    #[gpui::test]
    fn a_chart_grows_and_shrinks_with_the_window(cx: &mut gpui::TestAppContext) {
        let (_, mut window) = analysis(cx, 852.);
        let mut height = |window_height: f32| {
            window.simulate_resize(size(px(1300.), px(window_height)));
            cx.run_until_parked_with_frame();
            let plot = window.debug_bounds("frame-intervals").unwrap();
            f32::from(plot.size.height)
        };
        let standard = height(852.);
        assert_eq!(standard, 214.);
        assert!(height(2160.) > 2. * standard);
        assert!(height(640.) < 0.8 * standard);
    }
}
