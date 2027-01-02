//! Synchronization and latency of a run, one recorded timing at a time.
//!
//! The panel lists every timing that the rows of a run carry, charts the picked one over time and
//! shows how the frames were presented: mode, type, sync interval, tearing and drops.
//!
//! # What the numbers mean
//!
//! - **Kinds stay apart.** A latency leads from one moment of a frame to a later one, an interval
//!   from one event to the next of its kind. A duration is how long one step took, and the
//!   animation error is a difference with a sign. They overlap and start at different moments, so
//!   they are never added up.
//! - **Nothing is filled in.** A row without a value stays a gap in the chart and out of the
//!   statistics, and no timing stands in for another. What a run does not hold is named.
//! - **Unusable is not missing.** A value that cannot be one, such as an interval of 0 ms or a
//!   latency that is not a number, is left out as well but counted apart.
//! - **Unknown is not no.** A frame without a dropped flag is neither dropped nor shown.
//!
//! # Ranges
//!
//! The page passes its selection, and every number describes that. A range dragged out in this
//! chart applies to this panel alone, because the page does not learn of it. It ends when it is
//! cleared, or when the page shows another run or selects another range.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::analysis::is_interval;
use crate::model::{Frame, FrameKind, Run, Window};
use crate::plots;

/// The longest a frame can take: a day in milliseconds, as for the intervals of the analysis.
const LONGEST_MS: f64 = 86_400_000.0;

/// How many different values of one label are told apart. No capture tool knows as many, but a
/// damaged file can have another one in every row.
const MAX_VALUES: usize = 64;

/// How many of them are listed. The others share a line.
const MAX_LISTED: usize = 6;

/// How many characters of a label from a capture are shown.
const MAX_LETTERS: usize = 60;

/// The statistics of a timing, in the order of [`Stats::columns`].
const STATISTICS: [&str; 6] = ["Mean", "Median", "P95", "P99", "Min", "Max"];

/// What the panel remembers between two passes: the user's choices and the numbers for them.
#[derive(Default)]
pub struct Inspector {
    /// Stays while a run without this timing is on show, which then shows another one.
    picked: Option<Metric>,
    chart: plots::Interactive,
    /// A range dragged out in this chart.
    zoom: Option<Window>,
    /// The range of the page, as of the last pass.
    page: Option<Window>,
    /// The run that everything below belongs to.
    revision: Option<u64>,
    contents: Contents,
    series: Option<Series>,
    summary: Option<Summary>,
}

use super::{Desktop, beside, detail, note, wrap};
use crate::desktop::{library::library_tip as tip, ui::*};
use gpui::{Context, Div, Hsla, div, prelude::*};

pub(super) fn show(
    inspector: &mut Inspector,
    run: &Run,
    range: Option<Window>,
    revision: u64,
    lang: super::Language,
    cx: &mut Context<Desktop>,
) -> Div {
    inspector.follow(run, range, revision);
    let p = colors(cx);
    let Some(summary) = inspector.summary.as_ref() else {
        return div();
    };
    if run.frames.is_empty() {
        return card(p).child(heading(lang.text("No frames in this run"), p));
    }
    let mut page = col();
    if let Some(metric) = inspector.metric() {
        let source = inspector.contents.source;
        let color = metric.kind().color(&p);
        let mut plot = card(p)
            .child(
                wrap()
                    .child(heading(lang.text(metric.name(source)), p))
                    .child(label(lang.text(metric.kind().name()), 13., color))
                    .child(note(
                        lang.text("Drag to select  ·  Double-click to reset"),
                        p,
                    )),
            )
            .child(note(lang.text(metric.about(source)), p));
        if let Some(series) = &inspector.series {
            let range = inspector.range();
            inspector.chart.style("ms", color, 205.);
            plot = plot.child(inspector.chart.show(
                "sync-series",
                series.samples.clone(),
                range,
                cx,
                |s, range| s.charts.inspector.zoom = range,
            ));
        }
        let mut caption = wrap();
        if let Some(w) = inspector.zoom {
            caption = caption
                .child(label(
                    lang.message(
                        "{} – {} s, only in this view",
                        [format!("{:.3}", w.start_s), format!("{:.3}", w.end_s)],
                    ),
                    13.,
                    p.blue,
                ))
                .child(button(
                    "reset-sync",
                    lang.text("Reset"),
                    false,
                    true,
                    cx,
                    |s| s.charts.inspector.zoom = None,
                ));
        } else {
            caption = caption.child(label(
                if inspector.page.is_some() {
                    lang.text("Selected interval")
                } else {
                    lang.text("Full run")
                },
                13.,
                p.blue,
            ));
        }
        page = page.child(plot.child(caption.child(note(summary.coverage_in(metric, lang), p))));
        let about = "Usable is the share of the rows with a value that counts. 95% of these values \
                     are at or below P95, 99% at or below P99.";
        // Match the keyboard focus border on each timing row so numeric columns line up.
        let mut headers = row()
            .border_1()
            .id("sync-head")
            .tooltip(tip(lang.text(about), p))
            .child(note(lang.text("Timing (ms)"), p).flex_1())
            .child(note(lang.text("Usable"), p).w(px(70.)));
        for title in STATISTICS {
            headers = headers.child(note(lang.text(title), p).w(px(70.)));
        }
        // In a wide window the numbers stay beside their names.
        let mut table = col()
            .gap(px(4.))
            .min_w(px(780.))
            .max_w(px(1000.))
            .child(headers);
        let mut group = None;
        for timing in Metric::ALL {
            if !inspector.contents.has(timing) {
                continue;
            }
            let kind = timing.kind();
            if group.replace(kind) != Some(kind) {
                table = table.child(
                    wrap()
                        .mt(px(6.))
                        .child(label(lang.text(kind.name()), 13., kind.color(&p)))
                        .child(note(lang.text(kind.about()), p)),
                );
            }
            let index = timing as usize;
            let active = timing == metric;
            let title = lang.text(timing.name(source));
            let stats = &summary.timings[index];
            let about = format!(
                "{}\n{}",
                lang.text(timing.about(source)),
                summary.coverage_in(timing, lang)
            );
            let mut line = row()
                .id(("sync-metric", index))
                .role(gpui::Role::Button)
                .aria_label(title)
                .aria_description(about.clone())
                .debug_selector(move || format!("sync-metric-{title}"))
                .tooltip(tip(about, p))
                .cursor_pointer()
                .reachable(p)
                .rounded(px(6.))
                .py(px(7.))
                .when(active, |r| r.bg(p.pressed))
                .hover(move |h| h.bg(p.hover))
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.charts.inspector.picked = Some(timing);
                    cx.notify();
                }))
                .child(
                    label(title, 13., if active { kind.color(&p) } else { p.text })
                        .pl(px(6.))
                        .flex_1(),
                )
                .child(note(percent(stats.usable, summary.rows), p).w(px(70.)));
            for value in stats.columns() {
                line =
                    line.child(label(value.map_or_else(|| "—".into(), ms), 13., p.text).w(px(70.)));
            }
            table = table.child(line.children(focus::mark(cx)));
        }
        let context =
            "Timings overlap and start at different moments. Adding them does not measure latency.";
        page = page.child(
            card(p)
                .child(div().id("sync-wide").overflow_x_scroll().child(table))
                .child(note(lang.text(context), p)),
        );
    } else {
        page = page.child(heading(lang.text("No usable timings in this run"), p));
    }
    if !summary.breakdowns.is_empty() {
        let mut groups = beside();
        for breakdown in &summary.breakdowns {
            let mut group = col()
                .gap(px(7.))
                .min_w(px(260.))
                .max_w(px(560.))
                .flex_1()
                .child(label(lang.text(breakdown.aspect.title()), 14., p.text))
                .child(note(lang.text(breakdown.aspect.about()), p));
            for share in &breakdown.shares {
                let color = match share.tone {
                    Tone::Plain => p.blue,
                    Tone::Dropped => p.red,
                    Tone::Unknown => p.muted,
                };
                let fraction = share.rows as f32 / summary.rows.max(1) as f32;
                group = group
                    .child(detail(
                        &share.label,
                        format!(
                            "{}  ·  {}",
                            count(share.rows),
                            percent(share.rows, summary.rows)
                        ),
                        p,
                    ))
                    .child(
                        div().rounded_full().bg(p.tile).h(px(4.)).w_full().child(
                            div()
                                .rounded_full()
                                .h_full()
                                .w(gpui::relative(fraction))
                                .bg(color),
                        ),
                    );
                if let Some(about) = share.about {
                    group = group.child(note(lang.text(about), p));
                }
            }
            for message in &breakdown.notes {
                group = group.child(note(message, p));
            }
            groups = groups.child(group);
        }
        page = page.child(
            card(p)
                .child(
                    wrap()
                        .child(heading(lang.text("Presentation"), p))
                        .child(note(&inspector.contents.runtime, p)),
                )
                .child(groups),
        );
    }
    for gap in &inspector.contents.gaps {
        page = page.child(note(gap, p));
    }
    page
}
impl Inspector {
    /// Drops what belongs to another run or range, and computes what is missing.
    fn follow(&mut self, run: &Run, page: Option<Window>, revision: u64) {
        if self.revision != Some(revision) {
            *self = Self {
                picked: self.picked,
                page,
                revision: Some(revision),
                contents: Contents::of(run),
                ..Self::default()
            };
        } else if !same(self.page, page) {
            self.page = page;
            self.zoom = None;
        }
        self.refresh(run);
    }

    fn refresh(&mut self, run: &Run) {
        let metric = self.metric();
        if self.series.as_ref().map(|series| series.metric) != metric {
            self.series = metric.map(|metric| Series::of(run, metric));
        }
        let range = self.range();
        if self
            .summary
            .as_ref()
            .is_none_or(|summary| !same(summary.range, range))
        {
            self.summary = Some(Summary::of(run, range, &self.contents));
        }
    }

    /// The timing on show: the picked one, or the first of the table where the run lacks it.
    fn metric(&self) -> Option<Metric> {
        self.picked
            .filter(|metric| self.contents.has(*metric))
            .or_else(|| {
                Metric::ALL
                    .into_iter()
                    .find(|metric| self.contents.has(*metric))
            })
    }

    /// The range that every number describes. None is the whole run.
    fn range(&self) -> Option<Window> {
        self.zoom.or(self.page)
    }
}

/// Whether two ranges are the same, also when one of their ends is not a number.
fn same(a: Option<Window>, b: Option<Window>) -> bool {
    let bits = |range: Option<Window>| {
        range.map(|window| (window.start_s.to_bits(), window.end_s.to_bits()))
    };
    bits(a) == bits(b)
}

/// A timing that a capture can hold for every frame.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Metric {
    PcLatency,
    UntilDisplayed,
    RenderComplete,
    Presents,
    DisplayChanges,
    CpuBusy,
    GpuBusy,
    InPresent,
    AnimationError,
}

impl Metric {
    const COUNT: usize = 9;

    /// In the order of the table, where each kind stands together. The first one that a run has is
    /// on show until another one is picked.
    const ALL: [Self; Self::COUNT] = [
        Self::PcLatency,
        Self::UntilDisplayed,
        Self::RenderComplete,
        Self::Presents,
        Self::DisplayChanges,
        Self::CpuBusy,
        Self::GpuBusy,
        Self::InPresent,
        Self::AnimationError,
    ];

    fn kind(self) -> Kind {
        match self {
            Self::PcLatency | Self::UntilDisplayed | Self::RenderComplete => Kind::Latency,
            Self::Presents | Self::DisplayChanges => Kind::Interval,
            Self::CpuBusy | Self::GpuBusy | Self::InPresent => Kind::Duration,
            Self::AnimationError => Kind::Deviation,
        }
    }

    /// What the capture holds for a frame, usable or not.
    fn value(self, frame: &Frame) -> Option<f64> {
        match self {
            Self::PcLatency => frame.latency_ms,
            Self::UntilDisplayed => frame.until_displayed_ms,
            Self::RenderComplete => frame.render_complete_ms,
            Self::Presents => frame.present_ms,
            Self::DisplayChanges => frame.display_ms,
            Self::CpuBusy => frame.cpu_busy_ms,
            Self::GpuBusy => frame.gpu_busy_ms,
            Self::InPresent => frame.in_present_ms,
            Self::AnimationError => frame.animation_ms,
        }
    }

    /// Whether a value can be one of this timing. What is not a number never is.
    fn accepts(self, ms: f64) -> bool {
        match self {
            // The rule of the analysis, so that both views count the same intervals.
            Self::Presents | Self::DisplayChanges => is_interval(ms),
            // Captures write 0 for a frame that has none.
            Self::PcLatency | Self::UntilDisplayed => ms > 0.0 && ms <= LONGEST_MS,
            // The same, but the GPU can also be done before the call.
            Self::RenderComplete => ms != 0.0 && ms.abs() <= LONGEST_MS,
            Self::CpuBusy | Self::GpuBusy | Self::InPresent => (0.0..=LONGEST_MS).contains(&ms),
            Self::AnimationError => ms.abs() <= LONGEST_MS,
        }
    }

    /// The usable value of a frame.
    fn read(self, frame: &Frame) -> Option<f64> {
        self.value(frame).filter(|ms| self.accepts(*ms))
    }

    fn name(self, source: Source) -> &'static str {
        match self {
            Self::PcLatency => "PC latency",
            Self::UntilDisplayed => "Until displayed",
            Self::RenderComplete => "Until render complete",
            Self::Presents => match source {
                Source::Present => "Between presents",
                Source::Pacer => "Between pacing releases",
            },
            Self::DisplayChanges => "Between display changes",
            Self::CpuBusy => "CPU busy",
            Self::GpuBusy => "GPU busy",
            Self::InPresent => "Inside Present",
            Self::AnimationError => "Animation error",
        }
    }

    /// What was measured, from where to where.
    fn about(self, source: Source) -> &'static str {
        match self {
            Self::PcLatency => {
                "From an input reaching the PC to its frame reaching the display, as the capture \
                 tool reports it from markers in the game. The delay of the mouse and of the \
                 screen is not included."
            }
            Self::UntilDisplayed => {
                "From the Present call until the frame was on screen. What came before the call is \
                 not included, so this is not the whole latency."
            }
            Self::RenderComplete => {
                "From the Present call until the GPU had finished the frame. Below zero, the GPU \
                 was done before the call."
            }
            Self::Presents => match source {
                Source::Present => {
                    "From one Present call to the next. Generated frames count where the capture \
                     has a row for them."
                }
                Source::Pacer => {
                    "From one release of the pacing wait to the next. The frame pacer that \
                     recorded this run does not see Present calls."
                }
            },
            Self::DisplayChanges => {
                "From one change of the picture on the screen to the next. A frame that was not \
                 shown has none."
            }
            Self::CpuBusy => {
                "From the start of the CPU's work on a frame to its Present call. This is elapsed \
                 time, not processor load."
            }
            Self::GpuBusy => {
                "How long the GPU worked on a frame. With frame generation, one row can carry the \
                 work for several."
            }
            Self::InPresent => {
                "How long the Present call took. It returns late when it has to wait, as with \
                 V-Sync or a full queue."
            }
            Self::AnimationError => {
                "How far the step of the animation is from the step on the screen, with a sign. \
                 The statistics describe its size without the sign."
            }
        }
    }
}

/// What sort of time a timing is. Numbers of different sorts do not compare.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Latency,
    Interval,
    Duration,
    Deviation,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Latency => "Latency",
            Self::Interval => "Interval",
            Self::Duration => "Duration",
            Self::Deviation => "Deviation",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Self::Latency => "from one moment of a frame to a later one",
            Self::Interval => "from one event to the next of its kind",
            Self::Duration => "how long one step of a frame took",
            Self::Deviation => "a difference with a sign, not a length of time",
        }
    }

    /// Only a mark. The name stands beside it, so that nobody has to tell the colors apart.
    fn color(self, pal: &Palette) -> Hsla {
        match self {
            Self::Latency => pal.blue,
            Self::Interval => pal.accent,
            Self::Duration => pal.green,
            Self::Deviation => pal.gold,
        }
    }
}

/// What a row of the run stands for.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Source {
    #[default]
    Present,
    /// A release of the wait in SilkHz, a frame pacer.
    Pacer,
}

impl Source {
    fn of(run: &Run) -> Self {
        // The import gives this track to exports of SilkHz alone, and an edited run keeps it.
        let is_paced = run
            .sensors
            .iter()
            .any(|track| track.key == "wait_ms" && track.name == "Pacing Wait");
        if is_paced { Self::Pacer } else { Self::Present }
    }
}

/// What a run holds of one timing.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
enum Presence {
    #[default]
    Absent,
    /// Every value is 0. Captures hold that where nothing was measured.
    Zeros,
    /// There are values, but none that can be one.
    Unusable,
    Recorded,
}

impl Presence {
    fn of(metric: Metric, value: Option<f64>) -> Self {
        let Some(ms) = value else {
            return Self::Absent;
        };
        if ms == 0.0 {
            Self::Zeros
        } else if metric.accepts(ms) {
            Self::Recorded
        } else {
            Self::Unusable
        }
    }
}

/// What a run holds at all, whatever the range.
#[derive(Default)]
struct Contents {
    source: Source,
    runtime: String,
    timings: [Presence; Metric::COUNT],
    aspects: [bool; Aspect::COUNT],
    /// What it does not hold, in words.
    gaps: Vec<String>,
}

impl Contents {
    fn of(run: &Run) -> Self {
        let mut contents = Self {
            source: Source::of(run),
            runtime: clean(&run.runtime),
            ..Self::default()
        };
        let mut untimed = 0;
        for frame in &run.frames {
            untimed += usize::from(!frame.time_s.is_finite());
            // Most are settled by the first row.
            for metric in Metric::ALL {
                let presence = &mut contents.timings[metric as usize];
                if *presence != Presence::Recorded {
                    *presence = Presence::of(metric, metric.value(frame)).max(*presence);
                }
            }
            for aspect in Aspect::ALL {
                let is_known = &mut contents.aspects[aspect as usize];
                *is_known = *is_known || aspect.is_known(frame);
            }
        }
        contents.gaps = contents.describe_gaps(untimed);
        contents
    }

    fn has(&self, metric: Metric) -> bool {
        self.timings[metric as usize] == Presence::Recorded
    }

    fn knows(&self, aspect: Aspect) -> bool {
        self.aspects[aspect as usize]
    }

    fn describe_gaps(&self, untimed: usize) -> Vec<String> {
        let mut absent = self.names(Presence::Absent);
        let unknown = Aspect::ALL
            .into_iter()
            .filter(|aspect| !self.knows(*aspect));
        absent.extend(unknown.map(Aspect::plural));

        let mut gaps = Vec::new();
        for (start, names) in [
            ("Not in this run", absent),
            (
                "Only zeros, which stand for no measurement",
                self.names(Presence::Zeros),
            ),
            ("Without a usable value", self.names(Presence::Unusable)),
        ] {
            if !names.is_empty() {
                gaps.push(format!("{start}: {}.", names.join(", ")));
            }
        }
        if untimed > 0 {
            gaps.push(format!(
                "Rows without a usable time: {}. The chart and every selected range leave them \
                 out.",
                count(untimed)
            ));
        }
        gaps
    }

    fn names(&self, presence: Presence) -> Vec<&'static str> {
        Metric::ALL
            .into_iter()
            .filter(|metric| self.timings[*metric as usize] == presence)
            .map(|metric| metric.name(self.source))
            .collect()
    }
}

/// One timing over the whole run, for the chart.
struct Series {
    metric: Metric,
    /// Seconds and milliseconds in the order of time.
    samples: Arc<[(f64, f64)]>,
}

impl Series {
    /// A row without a usable value becomes a gap, so that the chart does not bridge it.
    fn of(run: &Run, metric: Metric) -> Self {
        let mut samples: Vec<(f64, f64)> = run
            .frames
            .iter()
            .filter(|frame| frame.time_s.is_finite())
            .map(|frame| (frame.time_s, metric.read(frame).unwrap_or(f64::NAN)))
            .collect();
        // The chart finds a sample by its time, and a capture can have rows out of order.
        if !samples.is_sorted_by(|a, b| a.0 <= b.0) {
            samples.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        Self {
            metric,
            samples: samples.into(),
        }
    }
}

/// The numbers of one range.
struct Summary {
    range: Option<Window>,
    /// The rows in the range, also those without any value.
    rows: usize,
    timings: [Stats; Metric::COUNT],
    breakdowns: Vec<Breakdown>,
}

impl Summary {
    fn of(run: &Run, range: Option<Window>, contents: &Contents) -> Self {
        let mut rows = 0;
        let mut timings = [Stats::default(); Metric::COUNT];
        let mut values: [Vec<f64>; Metric::COUNT] = Default::default();
        let mut tallies = Tallies::default();
        let mut undisplayed = 0;
        for frame in &run.frames {
            if range.is_some_and(|range| !range.contains(frame.time_s)) {
                continue;
            }
            rows += 1;
            for metric in Metric::ALL {
                let Some(ms) = metric.value(frame) else {
                    continue;
                };
                if contents.has(metric) && metric.accepts(ms) {
                    values[metric as usize].push(ms);
                } else {
                    timings[metric as usize].unusable += 1;
                }
            }
            tallies.add(frame);
            undisplayed += usize::from(frame.display_ms.is_none() && frame.dropped != Some(true));
        }
        for metric in Metric::ALL {
            let values = &mut values[metric as usize];
            let stats = &mut timings[metric as usize];
            stats.usable = values.len();
            stats.spread = Spread::of(metric.kind(), values);
        }

        // Only in a run with display intervals does it mean something to lack one.
        if !contents.has(Metric::DisplayChanges) {
            undisplayed = 0;
        }
        Self {
            range,
            rows,
            timings,
            breakdowns: tallies.finish(contents, undisplayed),
        }
    }

    /// How much of the range the numbers of a timing stand for.
    #[cfg(test)]
    fn coverage(&self, metric: Metric) -> String {
        self.coverage_in(metric, super::Language::English)
    }

    fn coverage_in(&self, metric: Metric, lang: super::Language) -> String {
        if self.rows == 0 {
            return lang.text("No rows in this range").to_owned();
        }
        let stats = &self.timings[metric as usize];
        let mut text = lang.message(
            "{} of {} rows usable ({})",
            [
                count(stats.usable),
                count(self.rows),
                percent(stats.usable, self.rows),
            ],
        );
        for (rows, what) in [
            (stats.missing(self.rows), "without a value"),
            (stats.unusable, "with an unusable one"),
        ] {
            if rows > 0 {
                text += &format!("  ·  {} {}", count(rows), lang.text(what));
            }
        }
        if metric.kind() == Kind::Deviation
            && let Some(spread) = &stats.spread
        {
            let (low, high) = spread.signed;
            text += &lang.message("  ·  {} to {} with its sign", [ms(low), quantity(high)]);
        }
        text
    }
}

/// One timing in one range.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Stats {
    /// Rows with a value that counts.
    usable: usize,
    /// Rows with a value that cannot be one.
    unusable: usize,
    /// None without a usable value.
    spread: Option<Spread>,
}

impl Stats {
    /// How many of the `rows` have no value at all.
    fn missing(&self, rows: usize) -> usize {
        rows - self.usable - self.unusable
    }

    /// In the order of [`STATISTICS`].
    fn columns(&self) -> [Option<f64>; STATISTICS.len()] {
        self.spread.map_or([None; STATISTICS.len()], |s| {
            [s.mean, s.median, s.p95, s.p99, s.min, s.max].map(Some)
        })
    }
}

/// How the usable values of one timing are spread, in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spread {
    mean: f64,
    median: f64,
    p95: f64,
    p99: f64,
    min: f64,
    max: f64,
    /// The lowest and the highest value as recorded. Only a deviation differs from `min` and `max`.
    signed: (f64, f64),
}

impl Spread {
    /// None without values. Leaves them in another order.
    fn of(kind: Kind, values: &mut [f64]) -> Option<Self> {
        let signed = extremes(values)?;
        if kind == Kind::Deviation {
            // Errors in both directions would cancel each other out and look like none.
            for value in values.iter_mut() {
                *value = value.abs();
            }
        }
        let (min, max) = extremes(values)?;
        Some(Self {
            mean: values.iter().sum::<f64>() / values.len() as f64,
            median: quantile(values, 0.5),
            p95: quantile(values, 0.95),
            p99: quantile(values, 0.99),
            min,
            max,
            signed,
        })
    }
}

/// The lowest and the highest value.
fn extremes(values: &[f64]) -> Option<(f64, f64)> {
    let first = *values.first()?;
    let widen = |(low, high): (f64, f64), value: &f64| (low.min(*value), high.max(*value));
    Some(values.iter().fold((first, first), widen))
}

/// The R-8 quantile, as for the frame times of the analysis. There has to be a value. Sorts no more
/// than it needs, since a long capture has millions.
fn quantile(values: &mut [f64], fraction: f64) -> f64 {
    let count = values.len();
    let rank = (count as f64 + 1.0 / 3.0) * fraction + 1.0 / 3.0;
    let below = (rank as usize).clamp(1, count);
    let (_, low, above) = values.select_nth_unstable_by(below - 1, f64::total_cmp);
    let low = *low;
    let high = above.iter().copied().reduce(f64::min).unwrap_or(low);
    low + (rank - below as f64).clamp(0.0, 1.0) * (high - low)
}

/// A label that a capture can have for every frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Aspect {
    PresentMode,
    FrameType,
    SyncInterval,
    Tearing,
    Dropped,
    Layer,
}

impl Aspect {
    const COUNT: usize = 6;

    const ALL: [Self; Self::COUNT] = [
        Self::PresentMode,
        Self::FrameType,
        Self::SyncInterval,
        Self::Tearing,
        Self::Dropped,
        Self::Layer,
    ];

    fn is_known(self, frame: &Frame) -> bool {
        match self {
            Self::PresentMode => spoken(frame.present_mode.as_deref()).is_some(),
            Self::FrameType => spoken(frame.frame_type.as_deref()).is_some(),
            Self::SyncInterval => ordinal(frame.sync_interval).is_some(),
            Self::Tearing => frame.tearing.is_some(),
            Self::Dropped => frame.dropped.is_some(),
            Self::Layer => ordinal(frame.layer).is_some(),
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::PresentMode => "Present mode",
            Self::FrameType => "Frame type",
            Self::SyncInterval => "Requested sync interval",
            Self::Tearing => "Tearing allowed",
            Self::Dropped => "Dropped frames",
            Self::Layer => "Display layer",
        }
    }

    /// Its name in the list of what a run does not hold.
    fn plural(self) -> &'static str {
        match self {
            Self::PresentMode => "present modes",
            Self::FrameType => "frame types",
            Self::SyncInterval => "sync intervals",
            Self::Tearing => "tearing flags",
            Self::Dropped => "dropped flags",
            Self::Layer => "display layers",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Self::PresentMode => "How a frame got to the screen, in the words of the capture tool.",
            Self::FrameType => "Who made a frame, in the words of the capture tool.",
            Self::SyncInterval => {
                "How many vertical blanks the game asked its Present call to wait for. The driver \
                 can override that."
            }
            Self::Tearing => {
                "Whether a present was allowed to tear. The capture does not say whether the \
                 picture tore."
            }
            Self::Dropped => "Whether the capture tool marked a frame as never shown.",
            Self::Layer => {
                "The hardware layer that a frame was shown on. Windows reports it for some flips \
                 only."
            }
        }
    }
}

/// What a label of the capture says. PresentMon writes NA where it knows nothing.
fn spoken(label: Option<&str>) -> Option<&str> {
    label
        .map(str::trim)
        .filter(|label| !label.is_empty() && !label.eq_ignore_ascii_case("NA"))
}

/// A sync interval or a layer. Captures write -1 where they know none.
fn ordinal(number: Option<i32>) -> Option<i32> {
    number.filter(|number| *number >= 0)
}

/// How often each value of a label occurs.
#[derive(Default)]
struct Tally<T> {
    /// The first [`MAX_VALUES`] different values.
    rows: BTreeMap<T, usize>,
    /// Rows with any further value.
    other: usize,
    /// Rows without a value.
    unknown: usize,
}

impl<T: Ord> Tally<T> {
    fn add(&mut self, value: Option<T>) {
        let Some(value) = value else {
            self.unknown += 1;
            return;
        };
        if let Some(rows) = self.rows.get_mut(&value) {
            *rows += 1;
        } else if self.rows.len() < MAX_VALUES {
            self.rows.insert(value, 1);
        } else {
            self.other += 1;
        }
    }

    /// The most frequent values with their description, then all others in one, then the rows
    /// without a value.
    fn shares(self, describe: impl Fn(T) -> (String, Option<&'static str>)) -> Vec<Share> {
        let mut values: Vec<(T, usize)> = self.rows.into_iter().collect();
        // Equally frequent values keep their order.
        values.sort_by_key(|(_, rows)| Reverse(*rows));
        let unlisted: usize = values.iter().skip(MAX_LISTED).map(|(_, rows)| *rows).sum();

        let mut shares: Vec<Share> = values
            .into_iter()
            .take(MAX_LISTED)
            .map(|(value, rows)| {
                let (label, about) = describe(value);
                Share {
                    label,
                    about,
                    rows,
                    tone: Tone::Plain,
                }
            })
            .collect();
        for (label, rows) in [
            ("Other values", self.other + unlisted),
            ("Not recorded", self.unknown),
        ] {
            if rows > 0 {
                shares.push(Share::plain(label, rows, Tone::Unknown));
            }
        }
        shares
    }
}

impl Tally<bool> {
    fn count(&self, flag: bool) -> usize {
        self.rows.get(&flag).copied().unwrap_or(0)
    }

    /// Both answers, also one that never occurs, and the rows without an answer.
    fn answers(&self, yes: (&str, Tone), no: &str, unknown: &str) -> Vec<Share> {
        let (yes, tone) = yes;
        let mut shares = vec![
            Share::plain(yes, self.count(true), tone),
            Share::plain(no, self.count(false), Tone::Plain),
        ];
        if self.unknown > 0 {
            shares.push(Share::plain(unknown, self.unknown, Tone::Unknown));
        }
        shares
    }
}

/// The labels of all rows in a range.
#[derive(Default)]
struct Tallies<'run> {
    modes: Tally<&'run str>,
    types: Tally<&'run str>,
    intervals: Tally<i32>,
    tearing: Tally<bool>,
    dropped: Tally<bool>,
    layers: Tally<i32>,
}

impl<'run> Tallies<'run> {
    fn add(&mut self, frame: &'run Frame) {
        self.modes.add(spoken(frame.present_mode.as_deref()));
        self.types.add(spoken(frame.frame_type.as_deref()));
        self.intervals.add(ordinal(frame.sync_interval));
        self.tearing.add(frame.tearing);
        self.dropped.add(frame.dropped);
        self.layers.add(ordinal(frame.layer));
    }

    /// Only the labels that the run has at all. `undisplayed` counts the rows that have no display
    /// interval and are not marked as dropped.
    fn finish(self, contents: &Contents, undisplayed: usize) -> Vec<Breakdown> {
        let type_notes = type_notes(&self.types);
        let drop_notes = drop_notes(&self.dropped, undisplayed);
        [
            (
                Aspect::PresentMode,
                self.modes.shares(|mode| (clean(mode), explain_mode(mode))),
                Vec::new(),
            ),
            (
                Aspect::FrameType,
                self.types
                    .shares(|name| (clean(name), Some(explain_type(name)))),
                type_notes,
            ),
            (
                Aspect::SyncInterval,
                self.intervals
                    .shares(|interval| (describe_sync(interval), None)),
                Vec::new(),
            ),
            (
                Aspect::Tearing,
                self.tearing
                    .answers(("Yes", Tone::Plain), "No", "Not recorded"),
                Vec::new(),
            ),
            (
                Aspect::Dropped,
                self.dropped
                    .answers(("Dropped", Tone::Dropped), "Not dropped", "Unknown"),
                drop_notes,
            ),
            (
                Aspect::Layer,
                self.layers.shares(|layer| (format!("Layer {layer}"), None)),
                Vec::new(),
            ),
        ]
        .into_iter()
        .filter(|(aspect, ..)| contents.knows(*aspect))
        .map(|(aspect, shares, notes)| Breakdown {
            aspect,
            shares,
            notes,
        })
        .collect()
    }
}

/// How the rows of a range divide up by one label.
struct Breakdown {
    aspect: Aspect,
    /// Together all rows of the range.
    shares: Vec<Share>,
    notes: Vec<String>,
}

/// What the bar of a share says. A share outlasts a change of the theme, so it holds no color.
#[derive(Clone, Copy)]
enum Tone {
    Plain,
    Dropped,
    /// Rows that say nothing.
    Unknown,
}

/// The rows with one value of a label.
struct Share {
    label: String,
    about: Option<&'static str>,
    rows: usize,
    tone: Tone,
}

impl Share {
    fn plain(label: &str, rows: usize, tone: Tone) -> Self {
        Self {
            label: label.to_owned(),
            about: None,
            rows,
            tone,
        }
    }
}
/// What the present modes of PresentMon mean.
fn explain_mode(mode: &str) -> Option<&'static str> {
    Some(match mode {
        "Hardware: Legacy Flip" | "Hardware: Legacy Copy to front buffer" => {
            "The game has the screen to itself, as in exclusive fullscreen."
        }
        "Hardware: Independent Flip" => {
            "The picture of the game goes to the screen directly, without the desktop compositor \
             (DWM)."
        }
        "Hardware Composed: Independent Flip" => {
            "The game has a hardware layer of its own. The display puts the layers together, not \
             the desktop compositor (DWM)."
        }
        "Composed: Flip"
        | "Composed: Copy with GPU GDI"
        | "Composed: Copy with CPU GDI"
        | "Composed: Composition Atlas" => {
            "The desktop compositor (DWM) puts the picture of the game into the desktop before it \
             is shown."
        }
        _ => return None,
    })
}

/// What a frame type establishes about the origin of a frame.
fn explain_type(label: &str) -> &'static str {
    match kind_of(label) {
        FrameKind::Application => {
            "Not reported as generated. Frames of DLSS frame generation carry this label, too."
        }
        FrameKind::Generated => "Made by a frame generation, not rendered by the game.",
        FrameKind::Repeated => "The picture of an earlier frame, shown again.",
        FrameKind::Unknown => "This label does not say who made the frame.",
    }
}

fn kind_of(label: &str) -> FrameKind {
    FrameKind::of(&Frame {
        // No known type is longer, but a damaged label can have any length.
        frame_type: Some(label.chars().take(MAX_LETTERS).collect()),
        ..Frame::default()
    })
}

fn type_notes(types: &Tally<&str>) -> Vec<String> {
    let has = |kind: FrameKind| types.rows.keys().any(|label| kind_of(label) == kind);
    if has(FrameKind::Application) && !has(FrameKind::Generated) {
        vec![
            "This does not rule out generated frames. PresentMon labels those of DLSS frame \
             generation as Application, too."
                .to_owned(),
        ]
    } else {
        Vec::new()
    }
}

/// How far the dropped flags can be trusted. A missing display interval is a fact beside them, but
/// no drop.
fn drop_notes(dropped: &Tally<bool>, undisplayed: usize) -> Vec<String> {
    let (yes, no) = (dropped.count(true), dropped.count(false));
    let flagged = yes + no;
    let mut notes = Vec::new();
    if dropped.unknown > 0 && flagged > 0 {
        notes.push(format!(
            "Of the {} rows with a flag, {} were dropped.",
            count(flagged),
            percent(yes, flagged)
        ));
    }
    if yes == 0 && no > 0 {
        notes.push(
            "No row is marked. Recent PresentMon versions report no drops, and records of \
             CapFrameX then say \"not dropped\" for every frame."
                .to_owned(),
        );
    }
    // The first row of a capture never has one.
    if undisplayed > 1 {
        notes.push(format!(
            "{} rows not marked as dropped have no display interval. That alone does not make them \
             drops.",
            count(undisplayed)
        ));
    }
    notes
}

/// A sync interval as Present takes it. Windows knows 0 to 4.
fn describe_sync(interval: i32) -> String {
    match interval {
        0 => "0  ·  no wait".to_owned(),
        1 => "1  ·  every vertical blank".to_owned(),
        2 => "2  ·  every 2nd vertical blank".to_owned(),
        3 => "3  ·  every 3rd vertical blank".to_owned(),
        4 => "4  ·  every 4th vertical blank".to_owned(),
        _ => interval.to_string(),
    }
}

/// A text from a capture on one line, without characters that hide or reorder it, and cut off after
/// [`MAX_LETTERS`].
fn clean(text: &str) -> String {
    let mut letters = text.trim().chars().map(|letter| {
        if letter.is_whitespace() {
            ' '
        } else if is_deceptive(letter) {
            char::REPLACEMENT_CHARACTER
        } else {
            letter
        }
    });
    let mut cleaned: String = letters.by_ref().take(MAX_LETTERS).collect();
    if letters.next().is_some() {
        cleaned.push('…');
    }
    cleaned
}

/// Control characters, and those that are invisible or change the direction of the text.
fn is_deceptive(letter: char) -> bool {
    letter.is_control()
        || matches!(
            letter,
            '\u{AD}'
                | '\u{61C}'
                | '\u{115F}'..='\u{1160}'
                | '\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{3164}'
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{FEFF}'
                | '\u{FFA0}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{E0000}'..='\u{E0FFF}'
        )
}

/// A number of rows: 1,234,567.
fn count(rows: usize) -> String {
    grouped(&rows.to_string())
}

fn grouped(digits: &str) -> String {
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.char_indices() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// A part of the rows. A few are not 0%, and almost all are not 100%.
fn percent(part: usize, whole: usize) -> String {
    let share = 100.0 * part as f64 / whole as f64;
    if whole == 0 {
        "—".to_owned()
    } else if part == 0 || part == whole {
        format!("{share:.0}%")
    } else if share < 0.05 {
        "<0.1%".to_owned()
    } else if share >= 99.95 {
        ">99.9%".to_owned()
    } else {
        format!("{share:.1}%")
    }
}

/// Milliseconds without their unit and as precise as they are useful. From 100 seconds on they are
/// written in seconds, with the unit.
fn ms(value: f64) -> String {
    let size = value.abs();
    let text = if size < 1.0 {
        format!("{size:.3}")
    } else if size < 100.0 {
        format!("{size:.2}")
    } else if size < 1000.0 {
        format!("{size:.1}")
    } else if size < 100_000.0 {
        grouped(&format!("{size:.0}"))
    } else {
        grouped(&format!("{:.0}", size / 1000.0)) + " s"
    };
    // A value that rounds to zero has no sign.
    if value < 0.0 && text.contains(|digit: char| matches!(digit, '1'..='9')) {
        format!("\u{2212}{text}")
    } else {
        text
    }
}

/// [`ms`] with its unit.
fn quantity(value: f64) -> String {
    let text = ms(value);
    if text.ends_with('s') {
        text
    } else {
        text + " ms"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Rows 10 ms apart, whatever `frame` says about their time.
    fn run(rows: usize, frame: impl Fn(usize) -> Frame) -> Run {
        let frames = (0..rows).map(|index| Frame {
            time_s: index as f64 * 0.01,
            ..frame(index)
        });
        Run {
            frames: frames.collect(),
            ..Run::default()
        }
    }

    fn summary(run: &Run, range: Option<Window>) -> Summary {
        Summary::of(run, range, &Contents::of(run))
    }

    fn window(start_s: f64, end_s: f64) -> Option<Window> {
        Some(Window { start_s, end_s })
    }

    /// The labels of a breakdown with their rows.
    fn shares(summary: &Summary, aspect: Aspect) -> Vec<(&str, usize)> {
        let breakdown = breakdown(summary, aspect);
        breakdown
            .shares
            .iter()
            .map(|share| (share.label.as_str(), share.rows))
            .collect()
    }

    fn breakdown(summary: &Summary, aspect: Aspect) -> &Breakdown {
        summary
            .breakdowns
            .iter()
            .find(|breakdown| breakdown.aspect == aspect)
            .expect("the run has this label")
    }

    #[track_caller]
    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "{actual} instead of {expected}"
        );
    }

    #[test]
    fn every_timing_reads_its_own_field() {
        let frame = Frame {
            latency_ms: Some(1.0),
            until_displayed_ms: Some(2.0),
            render_complete_ms: Some(3.0),
            present_ms: Some(4.0),
            display_ms: Some(5.0),
            cpu_busy_ms: Some(6.0),
            gpu_busy_ms: Some(7.0),
            in_present_ms: Some(8.0),
            animation_ms: Some(-9.0),
            ..Frame::default()
        };
        let read = Metric::ALL.map(|metric| metric.read(&frame));
        let expected = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, -9.0].map(Some);
        assert_eq!(read, expected);
        let read = Metric::ALL.map(|metric| metric.read(&Frame::default()));
        assert_eq!(read, [None; Metric::COUNT]);
    }

    #[test]
    fn the_lists_have_the_order_of_their_indices() {
        for (index, metric) in Metric::ALL.into_iter().enumerate() {
            assert_eq!(metric as usize, index, "{metric:?}");
        }
        for (index, aspect) in Aspect::ALL.into_iter().enumerate() {
            assert_eq!(aspect as usize, index, "{aspect:?}");
        }
        // Each kind has one heading in the table.
        let mut kinds: Vec<Kind> = Metric::ALL.into_iter().map(Metric::kind).collect();
        kinds.dedup();
        assert_eq!(
            kinds,
            [
                Kind::Latency,
                Kind::Interval,
                Kind::Duration,
                Kind::Deviation
            ]
        );
    }

    #[test]
    fn what_can_be_a_value_depends_on_the_timing() {
        for metric in Metric::ALL {
            assert!(metric.accepts(8.0), "{metric:?}");
            for ms in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e12, -1e12] {
                assert!(!metric.accepts(ms), "{metric:?} of {ms}");
            }
        }
        let accepting = |ms: f64| -> Vec<Metric> {
            Metric::ALL
                .into_iter()
                .filter(|metric| metric.accepts(ms))
                .collect()
        };
        assert_eq!(
            accepting(0.0),
            [
                Metric::CpuBusy,
                Metric::GpuBusy,
                Metric::InPresent,
                Metric::AnimationError
            ]
        );
        assert_eq!(
            accepting(-2.0),
            [Metric::RenderComplete, Metric::AnimationError]
        );
    }

    #[test]
    fn a_run_names_what_it_does_not_hold() {
        let mut run = run(3, |index| Frame {
            present_ms: Some(10.0),
            cpu_busy_ms: (index == 2).then_some(4.0),
            gpu_busy_ms: Some(0.0),
            latency_ms: Some(-5.0),
            display_ms: Some(f64::NAN),
            present_mode: Some("Composed: Flip".to_owned()),
            frame_type: Some(" NA ".to_owned()),
            sync_interval: Some(-1),
            ..Frame::default()
        });
        run.frames[1].time_s = f64::NAN;
        let contents = Contents::of(&run);
        let presence = Metric::ALL.map(|metric| contents.timings[metric as usize]);
        assert_eq!(
            presence,
            [
                Presence::Unusable,
                Presence::Absent,
                Presence::Absent,
                Presence::Recorded,
                Presence::Unusable,
                Presence::Recorded,
                Presence::Zeros,
                Presence::Absent,
                Presence::Absent,
            ]
        );
        assert_eq!(
            contents.gaps,
            [
                "Not in this run: Until displayed, Until render complete, Inside Present, \
                 Animation error, frame types, sync intervals, tearing flags, dropped flags, \
                 display layers.",
                "Only zeros, which stand for no measurement: GPU busy.",
                "Without a usable value: PC latency, Between display changes.",
                "Rows without a usable time: 1. The chart and every selected range leave them out.",
            ]
        );
    }

    #[test]
    fn missing_and_unusable_rows_stay_out_of_the_statistics() {
        let latencies = [Some(20.0), None, Some(0.0), Some(40.0), Some(f64::NAN)];
        let run = run(5, |index| Frame {
            latency_ms: latencies[index],
            ..Frame::default()
        });
        let summary = summary(&run, None);
        let stats = summary.timings[Metric::PcLatency as usize];
        assert_eq!((stats.usable, stats.unusable), (2, 2));
        assert_eq!(stats.missing(summary.rows), 1);
        let spread = stats.spread.unwrap();
        assert_eq!((spread.mean, spread.min, spread.max), (30.0, 20.0, 40.0));
        assert_eq!(
            summary.coverage(Metric::PcLatency),
            "2 of 5 rows usable (40.0%)  ·  1 without a value  ·  2 with an unusable one"
        );
        // Nothing takes the place of a timing that the run does not have.
        assert_eq!(
            summary.timings[Metric::UntilDisplayed as usize].spread,
            None
        );
    }

    #[test]
    fn zeros_of_a_timing_nobody_measured_do_not_count() {
        let run = run(4, |_| Frame {
            present_ms: Some(10.0),
            gpu_busy_ms: Some(0.0),
            ..Frame::default()
        });
        let stats = summary(&run, None).timings[Metric::GpuBusy as usize];
        assert_eq!((stats.usable, stats.unusable, stats.spread), (0, 4, None));
        assert_eq!(stats.columns(), [None; 6]);
    }

    #[test]
    fn quantiles_interpolate_as_r8() {
        let mut ten: Vec<f64> = (1..=10).rev().map(f64::from).collect();
        assert_close(quantile(&mut ten, 0.25), 35.0 / 12.0);
        assert_close(quantile(&mut ten, 0.5), 5.5);
        assert_close(quantile(&mut ten, 0.0), 1.0);
        assert_close(quantile(&mut ten, 1.0), 10.0);
        let mut hundred: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_close(quantile(&mut hundred, 0.99), 298.99 / 3.0);
        assert_close(quantile(&mut [7.0], 0.95), 7.0);
    }

    #[test]
    fn a_range_includes_both_ends() {
        let mut run = run(5, |index| Frame {
            in_present_ms: Some(1.0 + index as f64),
            ..Frame::default()
        });
        run.frames[4].time_s = f64::NAN;
        let all = summary(&run, None);
        assert_eq!(all.rows, 5);
        let part = summary(&run, window(0.01, 0.02));
        let spread = part.timings[Metric::InPresent as usize].spread.unwrap();
        assert_eq!((part.rows, spread.min, spread.max), (2, 2.0, 3.0));
        for empty in [window(0.02, 0.01), window(f64::NAN, 1.0), window(5.0, 6.0)] {
            let none = summary(&run, empty);
            assert_eq!(none.rows, 0);
            assert_eq!(none.coverage(Metric::InPresent), "No rows in this range");
        }
    }

    #[test]
    fn the_animation_error_is_measured_by_its_size() {
        let errors = [-4.0, 1.0, 3.0];
        let run = run(3, |index| Frame {
            animation_ms: Some(errors[index]),
            ..Frame::default()
        });
        let summary = summary(&run, None);
        let spread = summary.timings[Metric::AnimationError as usize]
            .spread
            .unwrap();
        // With their signs the errors add up to zero.
        assert_close(spread.mean, 8.0 / 3.0);
        assert_close(spread.median, 3.0);
        assert_eq!((spread.min, spread.max), (1.0, 4.0));
        assert_eq!(
            summary.coverage(Metric::AnimationError),
            "3 of 3 rows usable (100%)  ·  \u{2212}4.00 to 3.00 ms with its sign"
        );
    }

    #[test]
    fn a_gpu_that_was_done_before_the_call_keeps_its_sign() {
        let times = [-1.5, 2.5, 0.0];
        let run = run(3, |index| Frame {
            render_complete_ms: Some(times[index]),
            ..Frame::default()
        });
        let stats = summary(&run, None).timings[Metric::RenderComplete as usize];
        let spread = stats.spread.unwrap();
        assert_eq!((stats.usable, stats.unusable), (2, 1));
        assert_eq!((spread.min, spread.mean, spread.max), (-1.5, 0.5, 2.5));
    }

    #[test]
    fn the_chart_gets_a_gap_for_every_row_without_a_value() {
        let mut run = run(4, |index| Frame {
            latency_ms: [Some(5.0), None, Some(7.0), Some(9.0)][index],
            ..Frame::default()
        });
        for (frame, time_s) in run.frames.iter_mut().zip([0.0, 0.02, 0.01, f64::INFINITY]) {
            frame.time_s = time_s;
        }
        let samples = Series::of(&run, Metric::PcLatency).samples;
        assert_eq!(samples[..2], [(0.0, 5.0), (0.01, 7.0)]);
        assert_eq!(samples.len(), 3);
        assert!(samples[2].0 == 0.02 && samples[2].1.is_nan());
    }

    #[test]
    fn dropped_not_dropped_and_unknown_stay_apart() {
        let run = run(10, |index| Frame {
            // Row 0 is marked as dropped, row 3 as not dropped, and row 8 says nothing.
            display_ms: (![0, 3, 8].contains(&index)).then_some(10.0),
            dropped: match index {
                0 | 1 => Some(true),
                2..7 => Some(false),
                _ => None,
            },
            ..Frame::default()
        });
        let summary = summary(&run, None);
        assert_eq!(
            shares(&summary, Aspect::Dropped),
            [("Dropped", 2), ("Not dropped", 5), ("Unknown", 3)]
        );
        assert_eq!(
            breakdown(&summary, Aspect::Dropped).notes,
            [
                "Of the 7 rows with a flag, 28.6% were dropped.",
                "2 rows not marked as dropped have no display interval. That alone does not make \
                 them drops.",
            ]
        );
    }

    #[test]
    fn a_flag_that_never_says_dropped_is_no_proof() {
        let run = run(3, |_| Frame {
            dropped: Some(false),
            ..Frame::default()
        });
        let summary = summary(&run, None);
        assert_eq!(
            shares(&summary, Aspect::Dropped),
            [("Dropped", 0), ("Not dropped", 3)]
        );
        let notes = &breakdown(&summary, Aspect::Dropped).notes;
        assert!(notes.len() == 1 && notes[0].starts_with("No row is marked."));
    }

    #[test]
    fn labels_are_counted_as_recorded() {
        let run = run(6, |index| Frame {
            present_mode: Some(
                ["Composed: Flip", "Hardware: Independent Flip"][usize::from(index > 1)].to_owned(),
            ),
            frame_type: (index > 0).then(|| "Application".to_owned()),
            sync_interval: Some([0, 1, 1, 1, -1, 7][index]),
            tearing: Some(index == 0),
            layer: Some(if index < 4 { 0 } else { -1 }),
            ..Frame::default()
        });
        let summary = summary(&run, None);
        assert_eq!(
            shares(&summary, Aspect::PresentMode),
            [("Hardware: Independent Flip", 4), ("Composed: Flip", 2)]
        );
        assert_eq!(
            shares(&summary, Aspect::FrameType),
            [("Application", 5), ("Not recorded", 1)]
        );
        assert_eq!(
            shares(&summary, Aspect::SyncInterval),
            [
                ("1  ·  every vertical blank", 3),
                ("0  ·  no wait", 1),
                ("7", 1),
                ("Not recorded", 1),
            ]
        );
        assert_eq!(shares(&summary, Aspect::Tearing), [("Yes", 1), ("No", 5)]);
        assert_eq!(
            shares(&summary, Aspect::Layer),
            [("Layer 0", 4), ("Not recorded", 2)]
        );
        // The dropped flags are absent, not "not dropped".
        assert!(!Contents::of(&run).knows(Aspect::Dropped));
        assert_eq!(summary.breakdowns.len(), 5);
    }

    #[test]
    fn only_a_label_of_a_frame_generation_settles_who_made_the_frames() {
        let notes = |labels: &[&str]| {
            let run = run(labels.len(), |index| Frame {
                frame_type: Some(labels[index].to_owned()),
                ..Frame::default()
            });
            breakdown(&summary(&run, None), Aspect::FrameType)
                .notes
                .len()
        };
        assert_eq!(notes(&["Application", "Application"]), 1);
        assert_eq!(notes(&["Application", "Unknown"]), 1);
        assert_eq!(notes(&["Application", "AMD FSR-FG"]), 0);
        assert_eq!(notes(&["Unknown"]), 0);
        assert!(explain_type("Intel XeSS-FG").starts_with("Made by"));
        assert!(explain_type("Something new").contains("does not say"));
    }

    #[test]
    fn a_different_label_in_every_row_stays_bounded() {
        let run = run(1100, |index| Frame {
            frame_type: Some(if index < 100 {
                "Application".to_owned()
            } else {
                format!("type {index}")
            }),
            ..Frame::default()
        });
        let summary = summary(&run, None);
        let shares = shares(&summary, Aspect::FrameType);
        assert_eq!(shares.len(), MAX_LISTED + 1);
        assert_eq!(shares[0], ("Application", 100));
        assert_eq!(shares[MAX_LISTED], ("Other values", 995));
        assert_eq!(shares.iter().map(|(_, rows)| rows).sum::<usize>(), 1100);
    }

    #[test]
    fn labels_cannot_hide_or_break_a_line() {
        assert_eq!(clean("Hardware: Legacy Flip"), "Hardware: Legacy Flip");
        assert_eq!(
            clean(" Flip\r\n\u{202E}pilF\u{0}\t\u{200B}x "),
            "Flip  \u{FFFD}pilF\u{FFFD} \u{FFFD}x"
        );
        let long = clean(&"ü".repeat(1_000_000));
        assert_eq!(long.chars().count(), MAX_LETTERS + 1);
        assert!(long.ends_with('…'));
        assert_eq!(clean(&"ü".repeat(MAX_LETTERS)).chars().count(), MAX_LETTERS);
    }

    #[test]
    fn numbers_are_as_precise_as_they_are_useful() {
        for (value, text) in [
            (0.0, "0.000"),
            (0.0612, "0.061"),
            (16.666, "16.67"),
            (123.46, "123.5"),
            (12_345.6, "12,346"),
            (86_400_000.0, "86,400 s"),
            (-2.5, "\u{2212}2.50"),
            (-0.0001, "0.000"),
        ] {
            assert_eq!(ms(value), text);
        }
        assert_eq!(quantity(2.5), "2.50 ms");
        assert_eq!(quantity(200_000.0), "200 s");
        assert_eq!(count(999), "999");
        assert_eq!(count(1_234_567), "1,234,567");
        for (part, whole, text) in [
            (0, 0, "—"),
            (0, 10, "0%"),
            (10, 10, "100%"),
            (1, 3, "33.3%"),
            (1, 100_000, "<0.1%"),
            (99_999, 100_000, ">99.9%"),
        ] {
            assert_eq!(percent(part, whole), text);
        }
    }

    #[test]
    fn the_intervals_of_a_frame_pacer_are_no_present_intervals() {
        let export = "elapsed_ms,frametime_ms,wait_ms,requested_fps,local_ceiling_fps,\
                      dropped_intervals\n\
                      10.0,10.0,4.0,100,120,0\n\
                      20.0,10.0,4.5,100,120,0\n\
                      30.0,10.0,4.0,100,120,0\n";
        let session = crate::csv_import::read(export.as_bytes()).unwrap();
        let contents = Contents::of(&session.runs[0]);
        assert_eq!(contents.source, Source::Pacer);
        assert_eq!(
            Metric::Presents.name(contents.source),
            "Between pacing releases"
        );
        assert_eq!(Source::of(&Run::default()), Source::Present);
    }

    fn complete() -> Run {
        let mut run = run(600, |index| {
            let wave = (index as f64 * 0.1).sin();
            let is_shown = index % 10 != 3;
            Frame {
                present_ms: Some(10.0 + wave),
                display_ms: is_shown.then_some(10.0),
                gpu_busy_ms: Some(7.0 + wave),
                cpu_busy_ms: Some(4.0),
                latency_ms: is_shown.then_some(31.0 + wave),
                animation_ms: Some(wave),
                in_present_ms: Some(0.06),
                until_displayed_ms: is_shown.then_some(18.0 + wave),
                render_complete_ms: Some(9.0 + wave),
                dropped: Some(!is_shown),
                frame_type: Some(["Application", "AMD FSR-FG"][index % 2].to_owned()),
                present_mode: Some("Hardware Composed: Independent Flip".to_owned()),
                sync_interval: Some(0),
                tearing: Some(true),
                layer: Some(1),
                ..Frame::default()
            }
        });
        run.runtime = "DXGI".to_owned();
        run
    }

    #[test]
    fn a_range_of_the_chart_applies_until_the_page_selects_another() {
        let run = complete();
        let mut inspector = Inspector::default();
        inspector.follow(&run, None, 1);
        assert_eq!(inspector.metric(), Some(Metric::PcLatency));
        inspector.zoom = window(2., 3.5);
        inspector.follow(&run, None, 1);
        assert_eq!(inspector.summary.as_ref().unwrap().rows, 151);
        inspector.follow(&run, window(1., 2.), 1);
        assert_eq!(inspector.zoom, None);
        assert_eq!(inspector.summary.as_ref().unwrap().rows, 101);
        inspector.follow(&run, None, 1);
        assert!(
            inspector
                .summary
                .as_ref()
                .unwrap()
                .coverage(Metric::PcLatency)
                .contains("540 of 600 rows usable (90.0%)")
        );
    }

    #[test]
    fn choosing_a_reading_changes_the_series_and_preserves_the_range() {
        let run = complete();
        let mut inspector = Inspector::default();
        inspector.follow(&run, window(1., 2.), 1);
        inspector.picked = Some(Metric::GpuBusy);
        inspector.follow(&run, window(1., 2.), 1);
        assert_eq!(inspector.series.as_ref().unwrap().metric, Metric::GpuBusy);
        assert_eq!(inspector.summary.as_ref().unwrap().rows, 101);
    }

    #[cfg(debug_assertions)]
    #[gpui::test]
    fn the_table_says_on_how_many_rows_each_timing_rests(cx: &mut gpui::TestAppContext) {
        let run = run(100, |index| Frame {
            present_ms: Some(10.0),
            latency_ms: (index % 10 == 0).then_some(30.0),
            ..Frame::default()
        });
        let (_, mut window) = cx.add_window_view(|_, _| {
            let mut desktop = Desktop::default();
            let session = crate::model::Session {
                runs: vec![run],
                ..Default::default()
            };
            desktop.open_session(session).unwrap();
            desktop.show_sync();
            desktop
        });
        window.simulate_resize(gpui::size(px(1300.), px(1200.)));
        window.simulate_accessibility_activation();
        cx.run_until_parked_with_frame();
        let heading = window.debug_bounds("Usable").expect("a column");
        for (row, usable) in [
            ("sync-metric-PC latency", "10.0%"),
            ("sync-metric-Between presents", "100%"),
        ] {
            let row = window.debug_bounds(row).expect(row);
            let cell = window.debug_bounds(usable).expect(usable);
            assert!(row.contains(&cell.center()), "{usable}");
            assert_eq!(cell.left(), heading.left());
        }
        // The explanation of a row is its tooltip and what a screen reader gets.
        window.update(|window, cx| {
            window.draw(cx);
            let tree = window
                .last_a11y_tree_update()
                .expect("an accessibility tree");
            let is_row = |label: Option<&str>| label == Some("PC latency");
            let mut rows = tree.nodes.iter().filter(|(_, node)| is_row(node.label()));
            let about = rows
                .find_map(|(_, node)| node.description())
                .expect("a description");
            assert!(
                about.starts_with("From an input reaching the PC"),
                "{about}"
            );
            assert!(
                about.ends_with("10 of 100 rows usable (10.0%)  ·  90 without a value"),
                "{about}"
            );
        });
    }

    #[test]
    fn nothing_is_computed_again_for_the_same_run_and_range() {
        let first = complete();
        let second = run(50, |_| Frame {
            present_ms: Some(20.0),
            ..Frame::default()
        });
        let mut stage = Inspector::default();
        stage.follow(&first, None, 1);
        // The panel trusts the revision, so another run under the same one goes unnoticed.
        stage.follow(&second, None, 1);
        assert_eq!(stage.summary.as_ref().unwrap().rows, 600);
        assert_eq!(stage.series.as_ref().unwrap().samples.len(), 600);
        let samples = stage.series.as_ref().unwrap().samples.as_ptr();
        stage.follow(&first, window(1.0, 2.0), 1);
        let series = stage.series.as_ref().unwrap();
        assert_eq!(series.samples.as_ptr(), samples);
        // Nor does a range that is none count as a new one in every pass.
        assert!(same(window(f64::NAN, 1.0), window(f64::NAN, 1.0)));
        assert!(!same(window(0.0, 1.0), window(0.0, 2.0)) && !same(None, window(0.0, 1.0)));

        stage.follow(&second, None, 2);
        assert_eq!(stage.summary.as_ref().unwrap().rows, 50);
        assert_eq!(stage.series.as_ref().unwrap().samples.len(), 50);
    }
}
