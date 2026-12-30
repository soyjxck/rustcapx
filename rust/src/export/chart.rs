//! The charts of the report as inline SVG.
//!
//! To assistive technology a chart is one image. The heading above it names it, its own `desc` says
//! what it shows, and the table below it has the numbers. What appears under the pointer is in that
//! table too. A `title` element could name a chart as well, but browsers show it as a tooltip, on
//! top of the numbers under the pointer.
//!
//! Positions are written into the markup, colors and type come from the style sheet of the page.

use super::labels::shorten;
use super::markup::Markup;
use super::numbers::{amount, fixed, share};
use super::plot::{self, Histogram, Point, Slice};
use crate::model::Sample;
use std::fmt::{self, Display};

/// Every chart is this wide. The page scales it to the space there is.
const WIDTH: f64 = 960.0;
/// Where the data of a chart over time or over frame times begins and ends. The space on the left
/// is for the labels of the axis, that on the right for the names of lines.
const LEFT: f64 = 60.0;
const RIGHT: f64 = 868.0;

/// A run with more frames than this is drawn as so many slices, each two units wide.
const SLICES: usize = 404;

/// The size of the box with the numbers under the pointer.
const BOX: (f64, f64) = (204.0, 66.0);

/// A position in a drawing. Tenths are finer than a screen can show.
struct Px(f64);

impl Display for Px {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Adding 0 turns a negative zero into a positive one.
        write!(f, "{}", (self.0 * 10.0).round() / 10.0 + 0.0)
    }
}

/// Places values on a stretch of the drawing.
#[derive(Clone, Copy)]
struct Scale {
    from: f64,
    to: f64,
    start: f64,
    end: f64,
}

impl Scale {
    fn at(self, value: f64) -> f64 {
        let span = self.to - self.from;
        let part = if span > 0.0 {
            (value - self.from) / span
        } else {
            0.5
        };
        self.start + part * (self.end - self.start)
    }
}

/// The frame times of one run.
pub(super) struct Timeline<'a> {
    /// In time order.
    pub points: &'a [Point],
    pub mean_ms: f64,
    /// The end of the frame time axis.
    pub top_ms: f64,
    /// The stretches with numbers under the pointer.
    pub readouts: &'a [Slice],
}

impl Timeline<'_> {
    /// Whether the frames are drawn as slices, and how many seconds each of them covers.
    pub fn slice_s(&self) -> Option<f64> {
        let (first, last) = (self.points.first()?, self.points.last()?);
        (self.points.len() > SLICES).then(|| (last.0 - first.0).max(1e-6) / SLICES as f64)
    }

    /// How many frames are slower than the axis reaches.
    pub fn beyond(&self) -> usize {
        let beyond = self.points.iter().filter(|point| point.1 > self.top_ms);
        beyond.count()
    }
}

/// Frame times over the time of the run.
///
/// Thousands of frames do not fit into some hundred pixels, and thinning them out would lose the
/// slow ones. So every slice shows its fastest and slowest frame as a band and its median as a
/// line. A gap interrupts both.
pub(super) fn frame_times(id: &str, description: &str, chart: &Timeline<'_>) -> Markup {
    const TOP: f64 = 18.0;
    const BOTTOM: f64 = 248.0;

    let mut svg = open(id, BOTTOM + 30.0, description);
    let (Some(first), Some(last)) = (chart.points.first(), chart.points.last()) else {
        return close(svg);
    };
    // The first interval can end a moment after the start of the run. The axis still begins there.
    let is_late = first.0 > 0.0 && first.0 <= 0.02 * last.0;
    let x = Scale {
        from: if is_late { 0.0 } else { first.0 },
        to: last.0,
        start: LEFT,
        end: RIGHT,
    };
    let y = Scale {
        from: 0.0,
        to: chart.top_ms,
        start: BOTTOM,
        end: TOP,
    };
    value_axis(&mut svg, y, " ms");
    below(&mut svg, x, 8, BOTTOM, " s");

    let height = |ms: f64| y.at(ms.min(chart.top_ms));
    let mut band = String::new();
    let mut line = String::new();
    for segment in plot::segments(chart.points) {
        let Some(slice_s) = chart.slice_s() else {
            let frames = segment
                .iter()
                .map(|&(time_s, ms)| (x.at(time_s), height(ms)));
            line.push_str(&stroke(&frames.collect::<Vec<_>>()));
            continue;
        };
        let slices = plot::slices(segment, first.0, slice_s, SLICES);
        let center = |slice: &Slice| x.at((slice.from_s + slice.to_s) / 2.0);
        let above = slices
            .iter()
            .map(|slice| (center(slice), height(slice.slowest)));
        let under = slices.iter().rev();
        let under = under.map(|slice| (center(slice), height(slice.fastest)));
        band.push_str(&corners(&above.chain(under).collect::<Vec<_>>()));
        band.push('Z');
        let median = slices
            .iter()
            .map(|slice| (center(slice), height(slice.typical)));
        line.push_str(&stroke(&median.collect::<Vec<_>>()));
    }
    if !band.is_empty() {
        path(&mut svg, "band", &band);
    }
    let mean = height(chart.mean_ms);
    rule(&mut svg, "reference", (LEFT, mean), (RIGHT, mean));
    path(&mut svg, "line", &line);
    label(&mut svg, "tick", "start", (RIGHT + 8.0, mean - 3.0), "mean");
    let mean_ms = format!("{} ms", fixed(chart.mean_ms, 2));
    label(
        &mut svg,
        "value",
        "start",
        (RIGHT + 8.0, mean + 12.0),
        mean_ms,
    );

    let mut marks = String::new();
    let mut last_mark = f64::NEG_INFINITY;
    for point in chart.points.iter().filter(|point| point.1 > chart.top_ms) {
        let center = x.at(point.0);
        // Marks that touch would be one long smear.
        if center - last_mark >= 9.0 {
            let outline = [
                (center - 4.0, TOP - 3.0),
                (center, TOP - 10.0),
                (center + 4.0, TOP - 3.0),
            ];
            marks.push_str(&corners(&outline));
            marks.push('Z');
            last_mark = center;
        }
    }
    if !marks.is_empty() {
        path(&mut svg, "beyond", &marks);
    }

    svg.raw("<g class=\"readouts\">");
    for slice in chart.readouts {
        let across = (
            x.at(slice.from_s.max(first.0)),
            x.at(slice.to_s.min(last.0)),
        );
        let value = format!("{} ms typical", fixed(slice.typical, 2));
        let range = format!(
            "{} to {} ms",
            fixed(slice.fastest, 2),
            fixed(slice.slowest, 2)
        );
        let place = format!("{}, {}", stretch(slice), amount(slice.frames, "frame"));
        readout(&mut svg, across, (TOP, BOTTOM), &value, [&range, &place]);
    }
    svg.raw("</g>");
    close(svg)
}

/// When a slice begins and ends, as in "12 to 14 s".
pub(super) fn stretch(slice: &Slice) -> String {
    let decimals = plot::decimals(slice.to_s - slice.from_s);
    format!(
        "{} to {} s",
        fixed(slice.from_s, decimals),
        fixed(slice.to_s, decimals)
    )
}

/// The frame times of a bin, as in "8.0 to 8.5 ms".
pub(super) fn step(histogram: &Histogram, bin: usize) -> String {
    let decimals = plot::decimals(histogram.width_ms);
    format!(
        "{} to {} ms",
        fixed(histogram.edge(bin), decimals),
        fixed(histogram.edge(bin + 1), decimals)
    )
}

/// How the frame times of one run are spread, as shares of its frames.
pub(super) fn distribution(
    id: &str,
    description: &str,
    histogram: &Histogram,
    (mean_ms, p99_ms): (f64, f64),
) -> Markup {
    const TOP: f64 = 42.0;
    const BOTTOM: f64 = 212.0;

    let mut svg = open(id, BOTTOM + 30.0, description);
    let frames = histogram.frames();
    let percent = |count: usize| 100.0 * count as f64 / frames.max(1) as f64;
    let highest = histogram.bins.iter().copied().max().unwrap_or(0);
    let highest = percent(highest.max(histogram.slower));
    let x = Scale {
        from: histogram.edge(0),
        to: histogram.end_ms(),
        start: LEFT,
        end: RIGHT,
    };
    let y = Scale {
        from: 0.0,
        to: plot::round_end(highest, 4),
        start: BOTTOM,
        end: TOP,
    };
    value_axis(&mut svg, y, "%");
    below(&mut svg, x, 8, BOTTOM, " ms");

    let mut readouts = Markup::default();
    let edges = |bin: usize| (x.at(histogram.edge(bin)), x.at(histogram.edge(bin + 1)));
    for (bin, count) in histogram.bins.iter().copied().enumerate() {
        if count > 0 {
            let across = edges(bin);
            // The space between two bars keeps them apart without an outline.
            bar_up(
                &mut svg,
                (across.0 + 1.0, across.1 - 1.0),
                (y.at(percent(count)), BOTTOM),
            );
            readout(
                &mut readouts,
                across,
                (TOP, BOTTOM),
                &format!("{} of frames", share(count, frames)),
                [&step(histogram, bin), &amount(count, "frame")],
            );
        }
    }
    if histogram.slower > 0 {
        let across = (RIGHT + 24.0, RIGHT + 46.0);
        bar_up(&mut svg, across, (y.at(percent(histogram.slower)), BOTTOM));
        label(
            &mut svg,
            "tick",
            "middle",
            (RIGHT + 35.0, BOTTOM + 20.0),
            "slower",
        );
        let decimals = plot::decimals(histogram.width_ms);
        readout(
            &mut readouts,
            (RIGHT + 14.0, RIGHT + 56.0),
            (TOP, BOTTOM),
            &format!("{} of frames", share(histogram.slower, frames)),
            [
                &format!("{} ms or more", fixed(histogram.end_ms(), decimals)),
                &amount(histogram.slower, "frame"),
            ],
        );
    }

    // Mean and P99 of a steady run are neighbours, so their names stand on rows of their own.
    for (row, (name, ms)) in [("mean", mean_ms), ("P99", p99_ms)].into_iter().enumerate() {
        if !(x.from..=x.to).contains(&ms) {
            continue;
        }
        let center = x.at(ms);
        let top = 2.0 + 17.0 * row as f64;
        rule(&mut svg, "reference", (center, top), (center, BOTTOM));
        let (anchor, side) = if center < WIDTH - 120.0 {
            ("start", center + 6.0)
        } else {
            ("end", center - 6.0)
        };
        let text = format!("{name} {} ms", fixed(ms, 2));
        label(&mut svg, "value", anchor, (side, top + 10.0), text);
    }
    svg.raw("<g class=\"readouts\">")
        .append(readouts)
        .raw("</g>");
    close(svg)
}

/// One run in the comparison.
pub(super) struct Group<'a> {
    pub title: String,
    pub name: Option<&'a str>,
    /// Average, 1% low and 0.1% low in frames per second.
    pub rates: [f64; 3],
}

/// The frame rates of several runs side by side. Every bar has its number, so there is nothing left
/// for the pointer to show.
pub(super) fn comparison(id: &str, description: &str, groups: &[Group<'_>]) -> Markup {
    const START: f64 = 212.0;
    const END: f64 = 884.0;
    const BAR: f64 = 14.0;
    const PITCH: f64 = 68.0;
    const TOP: f64 = 6.0;
    const STEPS: usize = 6;

    let bottom = TOP + PITCH * groups.len() as f64 - 12.0;
    let mut svg = open(id, bottom + 28.0, description);
    let rates = groups.iter().flat_map(|group| group.rates);
    let x = Scale {
        from: 0.0,
        to: plot::round_end(rates.fold(0.0, f64::max), STEPS),
        start: START,
        end: END,
    };
    for tick in plot::ticks(x.from, x.to, STEPS) {
        let place = x.at(tick);
        let class = if tick == 0.0 { "axis" } else { "grid" };
        rule(&mut svg, class, (place, 0.0), (place, bottom));
    }
    below(&mut svg, x, STEPS, bottom, " FPS");

    for (index, group) in groups.iter().enumerate() {
        let top = TOP + PITCH * index as f64;
        label(&mut svg, "value", "start", (0.0, top + 12.0), &group.title);
        if let Some(name) = group.name {
            label(
                &mut svg,
                "tick",
                "start",
                (0.0, top + 30.0),
                shorten(name, 30),
            );
        }
        let bars = group.rates.into_iter().zip(["average", "low", "lowest"]);
        for (bar, (rate, class)) in bars.enumerate() {
            let y = top + (BAR + 2.0) * bar as f64;
            let end = x.at(rate);
            bar_right(&mut svg, class, (START, end), (y, y + BAR));
            label(
                &mut svg,
                "value",
                "start",
                (end + 7.0, y + 11.0),
                fixed(rate, 1),
            );
        }
    }
    close(svg)
}

/// The course of a sensor from its lowest to its highest value, without a scale. The cells beside
/// it have the numbers, so assistive technology skips it. `None` if there is nothing to draw.
pub(super) fn trend(samples: &[Sample], (min, max): (f64, f64)) -> Option<Markup> {
    const SIZE: (f64, f64) = (132.0, 26.0);

    let x = Scale {
        from: samples.first()?.time_s,
        to: samples.last()?.time_s,
        start: 2.0,
        end: SIZE.0 - 2.0,
    };
    let y = Scale {
        from: min,
        to: max,
        start: SIZE.1 - 3.0,
        end: 3.0,
    };
    let mut line = String::new();
    for part in samples.chunk_by(|a, b| a.value.is_some() && b.value.is_some()) {
        let points = part
            .iter()
            .filter_map(|sample| Some((x.at(sample.time_s), y.at(sample.value?))));
        line.push_str(&stroke(&points.collect::<Vec<_>>()));
    }
    if line.is_empty() {
        return None;
    }
    let mut svg = Markup::default();
    svg.raw("<svg class=\"trend\" aria-hidden=\"true\"")
        .attr("viewBox", format_args!("0 0 {} {}", SIZE.0, SIZE.1))
        .raw(">");
    path(&mut svg, "line", &line);
    Some(close(svg))
}

fn open(id: &str, height: f64, description: &str) -> Markup {
    let mut svg = Markup::default();
    svg.raw("<svg class=\"chart\" role=\"img\"")
        .attr("viewBox", format_args!("0 0 {WIDTH} {}", Px(height)))
        .attr("aria-labelledby", id)
        .attr("aria-describedby", format_args!("{id}-text"))
        .raw("><desc")
        .attr("id", format_args!("{id}-text"))
        .raw(">")
        .text(description)
        .raw("</desc>");
    svg
}

fn close(mut svg: Markup) -> Markup {
    svg.raw("</svg>");
    svg
}

/// Lines across the chart at round values, labelled on the left. The one at 0 is the axis.
fn value_axis(svg: &mut Markup, scale: Scale, unit: &'static str) {
    let decimals = plot::decimals(plot::round_step(scale.to - scale.from, 5));
    for tick in plot::ticks(scale.from, scale.to, 5) {
        let y = scale.at(tick);
        let class = if tick == 0.0 { "axis" } else { "grid" };
        rule(svg, class, (LEFT, y), (RIGHT, y));
        let text = format!("{}{unit}", fixed(tick, decimals));
        label(svg, "tick", "end", (LEFT - 8.0, y + 4.0), text);
    }
}

/// Labels at round values below the chart, at most `count` steps apart in all.
fn below(svg: &mut Markup, scale: Scale, count: usize, bottom: f64, unit: &'static str) {
    let decimals = plot::decimals(plot::round_step(scale.to - scale.from, count));
    for tick in plot::ticks(scale.from, scale.to, count) {
        let text = format!("{}{unit}", fixed(tick, decimals));
        label(svg, "tick", "middle", (scale.at(tick), bottom + 20.0), text);
    }
}

/// A stretch of a chart that shows its numbers while the pointer is over it. The style sheet hides
/// them otherwise.
fn readout(svg: &mut Markup, across: (f64, f64), down: (f64, f64), value: &str, lines: [&str; 2]) {
    let center = (across.0 + across.1) / 2.0;
    // The box opens towards the middle of the chart.
    let left = if center < WIDTH / 2.0 {
        center + 10.0
    } else {
        center - 10.0 - BOX.0
    };
    let top = down.0 + 6.0;
    svg.raw("<g class=\"readout\">");
    // Wide enough to hit, even where a stretch is less than a pixel.
    let width = (across.1 - across.0).max(2.0);
    rect(
        svg,
        "hit",
        (center - width / 2.0, down.0),
        (width, down.1 - down.0),
    );
    svg.raw("<g class=\"numbers\">");
    rule(svg, "cross", (center, down.0), (center, down.1));
    rect(svg, "box", (left, top), BOX);
    label(svg, "value", "start", (left + 12.0, top + 21.0), value);
    label(svg, "tick", "start", (left + 12.0, top + 38.0), lines[0]);
    label(svg, "tick", "start", (left + 12.0, top + 54.0), lines[1]);
    svg.raw("</g></g>");
}

/// A bar that grows upwards, with round corners at its end. `down` runs from its top to its foot.
fn bar_up(svg: &mut Markup, across: (f64, f64), down: (f64, f64)) {
    let radius = 4.0_f64
        .min((across.1 - across.0) / 2.0)
        .min(down.1 - down.0)
        .max(0.0);
    let data = format!(
        "M{} {}V{}q0 {} {} {}H{}q{} 0 {} {}V{}Z",
        Px(across.0),
        Px(down.1),
        Px(down.0 + radius),
        Px(-radius),
        Px(radius),
        Px(-radius),
        Px(across.1 - radius),
        Px(radius),
        Px(radius),
        Px(radius),
        Px(down.1)
    );
    path(svg, "bar", &data);
}

/// A bar that grows to the right, with round corners at its end.
fn bar_right(svg: &mut Markup, class: &'static str, across: (f64, f64), down: (f64, f64)) {
    let radius = 4.0_f64.min(across.1 - across.0).max(0.0);
    let data = format!(
        "M{} {}H{}q{} 0 {} {}V{}q0 {} {} {}H{}Z",
        Px(across.0),
        Px(down.0),
        Px(across.1 - radius),
        Px(radius),
        Px(radius),
        Px(radius),
        Px(down.1 - radius),
        Px(radius),
        Px(-radius),
        Px(radius),
        Px(across.0)
    );
    path(svg, class, &data);
}

/// Path data through all points.
fn corners(points: &[(f64, f64)]) -> String {
    let mut data = String::with_capacity(12 * points.len());
    for (x, y) in points {
        data.push(if data.is_empty() { 'M' } else { ' ' });
        data.push_str(&format!("{} {}", Px(*x), Px(*y)));
    }
    data
}

/// Path data of a line. A single point becomes a dot, since a line without a length is not drawn.
fn stroke(points: &[(f64, f64)]) -> String {
    let mut data = corners(points);
    if points.len() == 1 {
        data.push_str("h.1");
    }
    data
}

fn path(svg: &mut Markup, class: &'static str, data: &str) {
    svg.raw("<path")
        .attr("class", class)
        .attr("d", data)
        .raw("/>");
}

fn rule(svg: &mut Markup, class: &'static str, from: (f64, f64), to: (f64, f64)) {
    svg.raw("<line")
        .attr("class", class)
        .attr("x1", Px(from.0))
        .attr("y1", Px(from.1))
        .attr("x2", Px(to.0))
        .attr("y2", Px(to.1))
        .raw("/>");
}

fn rect(svg: &mut Markup, class: &'static str, at: (f64, f64), size: (f64, f64)) {
    svg.raw("<rect")
        .attr("class", class)
        .attr("x", Px(at.0))
        .attr("y", Px(at.1))
        .attr("width", Px(size.0))
        .attr("height", Px(size.1))
        .raw("/>");
}

fn label(
    svg: &mut Markup,
    class: &'static str,
    anchor: &'static str,
    at: (f64, f64),
    text: impl Display,
) {
    svg.raw("<text")
        .attr("class", class)
        .attr("text-anchor", anchor)
        .attr("x", Px(at.0))
        .attr("y", Px(at.1))
        .raw(">")
        .text(text)
        .raw("</text>");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All numbers of a drawing, to find any that is none or far outside.
    fn assert_drawable(svg: &str) {
        for word in ["NaN", "inf", "n/a"] {
            assert!(!svg.contains(word), "{word} in {svg}");
        }
        assert_eq!(svg.matches("<svg").count(), 1);
        assert!(svg.ends_with("</svg>"));
    }

    fn class_count(svg: &str, class: &str) -> usize {
        svg.matches(&format!(" class=\"{class}\"")).count()
    }

    fn steady(count: u32, ms: f64) -> Vec<Point> {
        (0..count)
            .map(|index| (f64::from(index) * ms / 1000.0, ms))
            .collect()
    }

    fn draw(points: &[Point], top_ms: f64) -> String {
        let readouts = plot::round_slices(points, 60);
        let chart = Timeline {
            points,
            mean_ms: 10.0,
            top_ms,
            readouts: &readouts,
        };
        let svg = frame_times("run-1-times", "Frames & times", &chart).finish();
        assert_drawable(&svg);
        assert_eq!(class_count(&svg, "readout"), readouts.len());
        svg
    }

    #[test]
    fn positions_are_short() {
        let text = |value| Px(value).to_string();
        assert_eq!(text(12.0), "12");
        assert_eq!(text(12.34), "12.3");
        assert_eq!(text(-0.04), "0");
        assert_eq!(text(-7.25), "-7.3");
    }

    #[test]
    fn a_short_run_shows_every_frame() {
        let svg = draw(&steady(100, 10.0), 20.0);
        assert_eq!(class_count(&svg, "band"), 0);
        // 100 frames from one edge to the other, half-way up.
        assert!(svg.contains("d=\"M60 133 "), "{svg}");
        assert!(svg.contains(" 868 133\""), "{svg}");
        assert!(svg.contains("aria-labelledby=\"run-1-times\""));
        assert!(svg.contains("<desc id=\"run-1-times-text\">Frames &amp; times</desc>"));
    }

    #[test]
    fn a_long_run_keeps_its_slowest_frame() {
        let mut points = steady(20_000, 10.0);
        points[7000].1 = 40.0;
        let svg = draw(&points, 50.0);
        assert_eq!(class_count(&svg, "band"), 1);
        assert_eq!(class_count(&svg, "beyond"), 0);
        // 40 of 50 ms on an axis from 248 to 18.
        assert!(svg.contains(" 64 "), "no peak in {svg}");
        assert!(svg.len() < 60_000, "{} bytes", svg.len());
    }

    #[test]
    fn frames_beyond_the_axis_are_marked() {
        let mut points = steady(1000, 10.0);
        for index in [100, 101, 102, 900] {
            points[index].1 = 400.0;
        }
        let svg = draw(&points, 50.0);
        let marks = svg.split(" class=\"beyond\" d=\"").nth(1).unwrap();
        // Three frames next to each other share a mark.
        assert_eq!(marks.split('"').next().unwrap().matches('M').count(), 2);
        let chart = Timeline {
            points: &points,
            mean_ms: 10.0,
            top_ms: 50.0,
            readouts: &[],
        };
        assert_eq!(chart.beyond(), 4);
    }

    #[test]
    fn a_gap_interrupts_the_line() {
        let mut points = steady(50, 10.0);
        points.extend(
            steady(50, 10.0)
                .iter()
                .map(|point| (point.0 + 5.0, point.1)),
        );
        let svg = draw(&points, 20.0);
        let line = svg.split(" class=\"line\" d=\"").nth(1).unwrap();
        assert_eq!(line.split('"').next().unwrap().matches('M').count(), 2);
    }

    #[test]
    fn the_axis_begins_with_the_run() {
        let late = |start_s: f64| -> Vec<Point> {
            let points = steady(400, 10.0);
            points
                .iter()
                .map(|point| (point.0 + start_s, point.1))
                .collect()
        };
        assert!(draw(&late(0.01), 20.0).contains(">0.0 s</text>"));
        // A part from the middle of a run keeps its time.
        let part = draw(&late(7.0), 20.0);
        assert!(
            !part.contains(">0.0 s</text>") && part.contains(">7.5 s</text>"),
            "{part}"
        );
    }

    #[test]
    fn odd_runs_can_be_drawn() {
        draw(&[], 20.0);
        let dot = draw(&[(3.0, 10.0)], 20.0);
        assert!(dot.contains("h.1\""), "{dot}");
        draw(&[(3.0, 10.0); 1000], 20.0);
        draw(&[(-5.0, 1e-6), (1e8, 86_400_000.0)], 1e-6);
    }

    #[test]
    fn a_distribution_has_a_bar_for_every_bin_with_frames() {
        let mut points = steady(99, 10.0);
        points.push((1.0, 100.0));
        let histogram = Histogram::new(&points, 15.0).unwrap();
        let svg = distribution("spread", "", &histogram, (10.9, 11.0)).finish();
        assert_drawable(&svg);
        assert_eq!(class_count(&svg, "bar"), 2);
        assert_eq!(class_count(&svg, "readout"), 2);
        assert!(svg.contains("99.0% of frames") && svg.contains("1.0% of frames"));
        assert!(svg.contains(">slower</text>"));

        // Close together, but not on top of each other.
        assert_eq!(class_count(&svg, "reference"), 2);
        assert!(svg.contains("y=\"12\">mean 10.90 ms<"), "{svg}");
        assert!(svg.contains("y=\"29\">P99 11.00 ms<"), "{svg}");
        for values in [(f64::NAN, f64::NAN), (500.0, 1.0)] {
            let svg = distribution("spread", "", &histogram, values).finish();
            assert_eq!(class_count(&svg, "reference"), 0);
        }
    }

    #[test]
    fn a_comparison_labels_every_bar() {
        let groups: Vec<Group> = (1..=3)
            .map(|run| Group {
                title: format!("Run {run}"),
                name: Some("a <long> name that does not fit beside the bars"),
                rates: [100.0 * f64::from(run), 80.0, 0.0],
            })
            .collect();
        let svg = comparison("comparison", "", &groups).finish();
        assert_drawable(&svg);
        for class in ["average", "low", "lowest"] {
            assert_eq!(class_count(&svg, class), 3);
        }
        assert!(svg.contains(">300.0</text>") && svg.contains(">Run 3</text>"));
        assert!(
            svg.contains("a &lt;long&gt; name that does not f…"),
            "{svg}"
        );
        // Every line across the chart has its label below it.
        for (rate, place) in [(0, "212"), (50, "324"), (100, "436"), (300, "884")] {
            assert!(svg.contains(&format!("x1=\"{place}\" y1=\"0\"")), "{svg}");
            assert!(svg.contains(&format!(">{rate} FPS</text>")), "{svg}");
        }
        assert_drawable(&comparison("comparison", "", &[]).finish());
    }

    #[test]
    fn a_trend_leaves_pauses_open() {
        let samples = |values: &[Option<f64>]| -> Vec<Sample> {
            let samples = values.iter().zip(0_i32..);
            samples
                .map(|(value, index)| Sample {
                    time_s: f64::from(index),
                    value: *value,
                })
                .collect()
        };
        let values = [Some(1.0), Some(3.0), None, None, Some(2.0)];
        let svg = trend(&samples(&values), (1.0, 3.0)).unwrap().finish();
        assert_drawable(&svg);
        assert!(svg.contains("d=\"M2 23 34 3M130 13h.1\""), "{svg}");
        assert!(trend(&samples(&[None, None]), (0.0, 1.0)).is_none());
        assert!(trend(&[], (0.0, 1.0)).is_none());
        // A sensor that never changes is a level line.
        let level = trend(&samples(&[Some(5.0); 3]), (5.0, 5.0))
            .unwrap()
            .finish();
        assert!(level.contains("d=\"M2 13 66 13 130 13\""), "{level}");
    }
}
