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

use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align, Align2, Color32, CursorIcon, FontId, Galley, Label, Layout, Margin, Painter, Rect,
    RichText, Sense, Stroke, StrokeKind, Ui, WidgetInfo, WidgetType, pos2, vec2,
};

use crate::analysis::is_interval;
use crate::model::{Frame, FrameKind, Run, Window};
use crate::palette::{Palette, colors};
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

/// Shows the timings of `run`. `range` is the selection of the page and may differ from pass to
/// pass. `revision` has to change with the run, because nothing is computed again otherwise.
pub fn show(
    ui: &mut Ui,
    inspector: &mut Inspector,
    run: &Run,
    range: Option<Window>,
    revision: u64,
) {
    inspector.follow(run, range, revision);
    let pal = colors(ui);
    if run.frames.is_empty() {
        ui.label(heading(pal, "No frames in this run"));
        return;
    }
    if let Some(metric) = inspector.metric() {
        chart(ui, inspector, run, metric);
        if let Some(picked) = table(ui, inspector, metric) {
            inspector.picked = Some(picked);
            // The chart above was painted before the click.
            ui.ctx().request_repaint();
        }
        ui.label(muted(
            pal,
            "Each line is measured on its own. They overlap and start at different moments, so \
             their sum is no latency.",
        ));
    } else {
        ui.label(heading(pal, "No usable timings in this run"));
    }
    presentation(ui, inspector);
    for gap in &inspector.contents.gaps {
        ui.label(muted(pal, gap));
    }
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

/// The picked timing over the whole run, with the range marked in it.
fn chart(ui: &mut Ui, inspector: &mut Inspector, run: &Run, metric: Metric) {
    let pal = colors(ui);
    let source = inspector.contents.source;
    let color = metric.kind().color(pal);
    ui.horizontal(|ui| {
        ui.label(heading(pal, metric.name(source)));
        badge(ui, metric.kind().name(), color);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.available_width() > 300.0 {
                ui.label(muted(pal, "Drag to select  ·  Double-click to reset"));
            }
        });
    });
    ui.label(muted(pal, metric.about(source)));

    if let Some(series) = &inspector.series {
        let window = ui.ctx().content_rect().height();
        let height = (0.24 * window).clamp(165.0, 260.0).floor();
        let before = inspector.range();
        let mut after = before;
        plots::timeline(
            ui,
            "recorded timing",
            &series.samples,
            "ms",
            color,
            height,
            &mut after,
        );
        if !same(before, after) {
            // Once this is cleared, the range of the page applies again.
            inspector.zoom = after;
            inspector.refresh(run);
        }
    }
    if caption(ui, inspector, metric) {
        inspector.zoom = None;
        inspector.refresh(run);
        ui.ctx().request_repaint();
    }
}

/// How many rows the numbers stand for and in which range. Returns whether to give up the range of
/// this chart.
fn caption(ui: &mut Ui, inspector: &Inspector, metric: Metric) -> bool {
    let Some(summary) = &inspector.summary else {
        return false;
    };
    let pal = colors(ui);
    let mut is_reset = false;
    // The range comes first: a badge does not wrap onto the next line, the text behind it does.
    ui.horizontal_wrapped(|ui| {
        if let Some(zoom) = inspector.zoom {
            let range = format!(
                "{:.3} – {:.3} s, only in this view",
                zoom.start_s, zoom.end_s
            );
            badge(ui, &range, pal.trace);
            is_reset = ui.small_button("Reset").clicked();
        } else if inspector.page.is_some() {
            badge(ui, "Selected interval", pal.trace);
        } else {
            badge(ui, "Full run", pal.trace);
        }
        ui.label(muted(pal, summary.coverage(metric)));
    });
    is_reset
}

/// The timings of the run with their numbers in the range. Returns the one that was picked.
fn table(ui: &mut Ui, inspector: &Inspector, current: Metric) -> Option<Metric> {
    let summary = inspector.summary.as_ref()?;
    let contents = &inspector.contents;
    let mut picked = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        let table = Table::fit(ui.available_width());
        table.header(ui);
        let mut kind = None;
        for metric in Metric::ALL {
            if !contents.has(metric) {
                continue;
            }
            if kind.replace(metric.kind()) != Some(metric.kind()) {
                table.kind(ui, metric.kind());
            }
            if table.row(ui, metric, contents, summary, metric == current) {
                picked = Some(metric);
            }
        }
    });
    picked
}

/// How the frames of the range got to the screen, as far as the run says.
fn presentation(ui: &mut Ui, inspector: &Inspector) {
    let Some(summary) = &inspector.summary else {
        return;
    };
    if summary.breakdowns.is_empty() {
        return;
    }
    let pal = colors(ui);
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(heading(pal, "Presentation"));
        if !inspector.contents.runtime.is_empty() {
            badge(ui, &inspector.contents.runtime, pal.neutral);
        }
    });

    let gap = 22.0;
    let width = ui.available_width();
    let count = ((width / 290.0) as usize).clamp(1, 3);
    let gaps = gap * (count - 1) as f32;
    // Whole points keep the columns on the pixel grid.
    let column = ((width - gaps) / count as f32).floor().max(1.0);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = vec2(gap, 4.0);
        ui.set_max_width(column * count as f32 + gaps);
        for line in summary.breakdowns.chunks(count) {
            ui.columns(count, |columns| {
                for (ui, breakdown) in columns.iter_mut().zip(line) {
                    // A column would justify the text of the notes.
                    ui.vertical(|ui| breakdown.show(ui, summary.rows));
                }
            });
            ui.add_space(8.0);
        }
    });
}

/// Where the parts of the table go, measured from its left edge. All numbers are right-aligned.
struct Table {
    width: f32,
    /// The width of a statistic.
    cell: f32,
}

impl Table {
    /// The room at either end of a row.
    const PADDING: f32 = 8.0;
    /// Where the names begin, behind the marks of the kinds.
    const INDENT: f32 = 22.0;
    /// The room that the names want.
    const NAMES: f32 = 190.0;
    /// The width of the column with the share of usable rows.
    const USABLE: f32 = 62.0;

    fn fit(width: f32) -> Self {
        let room = width - Self::NAMES - Self::USABLE - Self::PADDING;
        let cell = (room / STATISTICS.len() as f32).floor().clamp(50.0, 84.0);
        Self {
            width: width.max(1.0),
            cell,
        }
    }

    /// The right edge of a statistic.
    fn edge(&self, index: usize) -> f32 {
        let behind = STATISTICS.len() - 1 - index;
        self.width - Self::PADDING - self.cell * behind as f32
    }

    /// The right edge of the column with the share of usable rows.
    fn usable_edge(&self) -> f32 {
        self.width - Self::PADDING - self.cell * STATISTICS.len() as f32
    }

    fn header(&self, ui: &mut Ui) {
        let (rect, response) = ui.allocate_exact_size(vec2(self.width, 20.0), Sense::hover());
        if ui.is_rect_visible(rect) {
            let (painter, pal) = (ui.painter(), colors(ui));
            let write = |x: f32, anchor: Align2, text: &str| {
                let place = pos2(rect.left() + x, rect.center().y);
                painter.text(place, anchor, text, FontId::proportional(12.0), pal.muted);
            };
            write(Self::PADDING, Align2::LEFT_CENTER, "Timing in ms");
            write(self.usable_edge(), Align2::RIGHT_CENTER, "Usable");
            for (index, name) in STATISTICS.into_iter().enumerate() {
                write(self.edge(index), Align2::RIGHT_CENTER, name);
            }
        }
        response.on_hover_text(
            "Usable is the share of rows with a value that counts. 95% of these values are at or \
             below P95, 99% at or below P99.",
        );
    }

    fn kind(&self, ui: &mut Ui, kind: Kind) {
        let (rect, _) = ui.allocate_exact_size(vec2(self.width, 25.0), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let (painter, pal) = (ui.painter(), colors(ui));
        let middle = rect.bottom() - 10.0;
        let mark = pos2(rect.left() + Self::PADDING + 4.0, middle);
        painter.circle_filled(mark, 3.4, kind.color(pal));
        let name = painter.text(
            pos2(rect.left() + Self::INDENT, middle),
            Align2::LEFT_CENTER,
            kind.name(),
            FontId::proportional(12.5),
            pal.text,
        );
        let left = name.right() + 10.0;
        let about = single_line(painter, kind.about(), 12.0, pal.muted, rect.right() - left);
        painter.galley(pos2(left, middle - 0.5 * about.size().y), about, pal.muted);
    }

    /// One timing. Returns whether it was picked.
    fn row(
        &self,
        ui: &mut Ui,
        metric: Metric,
        contents: &Contents,
        summary: &Summary,
        is_current: bool,
    ) -> bool {
        let pal = colors(ui);
        let name = metric.name(contents.source);
        let (_, rect) = ui.allocate_space(vec2(self.width, 26.0));
        let id = ui.make_persistent_id(("timing", metric));
        let response = ui
            .interact(rect, id, Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        response.widget_info(|| {
            WidgetInfo::selected(
                WidgetType::SelectableLabel,
                ui.is_enabled(),
                is_current,
                name,
            )
        });

        if ui.is_rect_visible(rect) {
            let painter = ui.painter();
            if is_current {
                painter.rect_filled(rect, 5.0, pal.chosen);
            } else if response.hovered() {
                painter.rect_filled(rect, 5.0, pal.above);
            }
            if response.has_focus() {
                let ring = Stroke::new(1.0_f32, pal.trace);
                painter.rect_stroke(rect, 5.0, ring, StrokeKind::Inside);
            }

            let middle = rect.center().y;
            let room = self.usable_edge() - Self::USABLE - Self::INDENT;
            let color = if is_current { pal.trace } else { pal.text };
            let label = single_line(painter, name, 13.5, color, room);
            let place = pos2(rect.left() + Self::INDENT, middle - 0.5 * label.size().y);
            painter.galley(place, label, color);

            let write = |x: f32, text: String, color: Color32| {
                let place = pos2(rect.left() + x, middle);
                let font = FontId::proportional(13.0);
                painter.text(place, Align2::RIGHT_CENTER, text, font, color);
            };
            let stats = &summary.timings[metric as usize];
            let usable = percent(stats.usable, summary.rows);
            write(self.usable_edge(), usable, pal.muted);
            for (index, value) in stats.columns().into_iter().enumerate() {
                match value {
                    Some(value) => write(self.edge(index), ms(value), pal.text),
                    None => write(self.edge(index), "—".to_owned(), pal.muted),
                }
            }
        }

        let is_picked = response.clicked();
        response.on_hover_ui(|ui| {
            ui.set_max_width(380.0);
            ui.label(metric.about(contents.source));
            ui.label(muted(pal, summary.coverage(metric)));
        });
        is_picked
    }
}

fn heading(pal: &Palette, text: &str) -> RichText {
    RichText::new(text).size(17.0).strong().color(pal.text)
}

fn muted(pal: &Palette, text: impl Into<String>) -> RichText {
    RichText::new(text).size(13.0).color(pal.muted)
}

fn badge(ui: &mut Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.105))
        .inner_margin(Margin::symmetric(8, 4))
        .corner_radius(5.0)
        .show(ui, |ui| {
            let text = RichText::new(text).size(12.0).strong().color(color);
            ui.add(Label::new(text).truncate());
        });
}

/// Text on one line, ended with an ellipsis where it is wider than `width`.
fn single_line(
    painter: &Painter,
    text: &str,
    size: f32,
    color: Color32,
    width: f32,
) -> Arc<Galley> {
    let font = FontId::proportional(size);
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(width.max(0.0));
    painter.layout_job(job)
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
    fn color(self, pal: &Palette) -> Color32 {
        match self {
            Self::Latency => pal.alternate,
            Self::Interval => pal.trace,
            Self::Duration => pal.neutral,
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
    samples: Vec<(f64, f64)>,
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
        Self { metric, samples }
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
    fn coverage(&self, metric: Metric) -> String {
        if self.rows == 0 {
            return "No rows in this range".to_owned();
        }
        let stats = &self.timings[metric as usize];
        let mut text = format!(
            "{} of {} rows usable ({})",
            count(stats.usable),
            count(self.rows),
            percent(stats.usable, self.rows)
        );
        for (rows, what) in [
            (stats.missing(self.rows), "without a value"),
            (stats.unusable, "with an unusable one"),
        ] {
            if rows > 0 {
                text += &format!("  ·  {} {what}", count(rows));
            }
        }
        if metric.kind() == Kind::Deviation
            && let Some(spread) = &stats.spread
        {
            let (low, high) = spread.signed;
            text += &format!("  ·  {} to {} with its sign", ms(low), quantity(high));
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

impl Breakdown {
    fn show(&self, ui: &mut Ui, rows: usize) {
        let pal = colors(ui);
        let title = RichText::new(self.aspect.title()).size(13.5).strong();
        ui.label(title.color(pal.text))
            .on_hover_text(self.aspect.about());
        for share in &self.shares {
            share.show(ui, rows);
        }
        for note in &self.notes {
            ui.label(muted(pal, note).size(12.0));
        }
    }
}

/// What the bar of a share says. A share outlasts a change of the theme, so it holds no color.
#[derive(Clone, Copy)]
enum Tone {
    Plain,
    Dropped,
    /// Rows that say nothing.
    Unknown,
}

impl Tone {
    fn color(self, ui: &Ui) -> Color32 {
        let pal = colors(ui);
        match self {
            Self::Plain => pal.neutral,
            Self::Dropped => pal.red,
            Self::Unknown if ui.visuals().dark_mode => Color32::from_rgb(95, 100, 108),
            Self::Unknown => Color32::from_rgb(145, 150, 157),
        }
    }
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

    /// The label and its part of `all` rows, with a bar below them.
    fn show(&self, ui: &mut Ui, all: usize) {
        let size = vec2(ui.available_width(), 30.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let (painter, pal) = (ui.painter(), colors(ui));
        let middle = rect.top() + 11.0;
        let value = format!("{}  ·  {}", count(self.rows), percent(self.rows, all));
        let value = painter.layout_no_wrap(value, FontId::proportional(12.5), pal.text);
        let room = rect.width() - value.size().x - 12.0;
        let label = single_line(painter, &self.label, 13.0, pal.text, room);
        let is_cut = label.elided;
        painter.galley(
            pos2(rect.left(), middle - 0.5 * label.size().y),
            label,
            pal.text,
        );
        painter.galley(
            pos2(rect.right() - value.size().x, middle - 0.5 * value.size().y),
            value,
            pal.text,
        );

        let rail = Rect::from_min_max(
            pos2(rect.left(), rect.bottom() - 7.0),
            pos2(rect.right(), rect.bottom() - 4.0),
        );
        painter.rect_filled(rail, 1.5, pal.above);
        if self.rows > 0 {
            let part = self.rows as f32 / all as f32;
            // Even a single row out of many can be seen.
            let length = (part * rail.width()).max(2.0);
            let bar = rail.with_max_x(rail.left() + length);
            painter.rect_filled(bar, 1.5, self.tone.color(ui));
        }

        if is_cut || self.about.is_some() {
            response.on_hover_ui(|ui| {
                ui.set_max_width(380.0);
                ui.label(&self.label);
                if let Some(about) = self.about {
                    ui.label(muted(pal, about));
                }
            });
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
    use egui::{
        CentralPanel, Context, Event, Modifiers, PointerButton, Pos2, RawInput, Shape, Theme,
        epaint::Primitive,
    };

    use super::*;
    use crate::palette::for_context;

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

    /// Shows the panel without a window. egui decides what the pointer is over from the pass
    /// before, so the panel has to be shown once before it reacts.
    struct Stage {
        ctx: Context,
        width: f32,
        time: f64,
        inspector: Inspector,
        /// The colors of the texts and of the rectangles in the last pass.
        inks: Vec<Color32>,
        fills: Vec<Color32>,
    }

    impl Stage {
        fn new(width: f32) -> Self {
            Self {
                ctx: Context::default(),
                width,
                time: 1.0,
                inspector: Inspector::default(),
                inks: Vec::new(),
                fills: Vec::new(),
            }
        }

        /// Every text of the panel and its place.
        fn show(&mut self, run: &Run, page: Option<Window>, revision: u64) -> Vec<(String, Rect)> {
            self.react(run, page, revision, vec![])
        }

        fn react(
            &mut self,
            run: &Run,
            page: Option<Window>,
            revision: u64,
            events: Vec<Event>,
        ) -> Vec<(String, Rect)> {
            self.time += 1.0 / 60.0;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(self.width, 3000.0))),
                time: Some(self.time),
                events,
                ..RawInput::default()
            };
            let inspector = &mut self.inspector;
            let output = self.ctx.run(input, |ctx| {
                CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| show(ui, inspector, run, page, revision));
            });
            let texts = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    Shape::Text(text) => {
                        let place = clipped.shape.visual_bounding_rect();
                        Some((text.galley.text().to_owned(), place))
                    }
                    _ => None,
                })
                // Debug builds of egui mark uneven layouts with a text of their own.
                .filter(|(text, _)| text != "Unaligned")
                .collect();
            self.inks.clear();
            self.fills.clear();
            for clipped in &output.shapes {
                match &clipped.shape {
                    Shape::Text(text) if text.galley.text() != "Unaligned" => {
                        let sections = text.galley.job.sections.iter();
                        self.inks
                            .extend(sections.map(|section| section.format.color));
                    }
                    Shape::Rect(shape) => self.fills.push(shape.fill),
                    _ => {}
                }
            }
            for clipped in self.ctx.tessellate(output.shapes, output.pixels_per_point) {
                if let Primitive::Mesh(mesh) = clipped.primitive {
                    let is_placed = mesh.vertices.iter().all(|vertex| vertex.pos.is_finite());
                    assert!(is_placed, "a vertex without a position");
                }
            }
            texts
        }

        /// Moves the pointer with the button down from one place to another.
        fn drag(&mut self, run: &Run, from: Pos2, to: Pos2) {
            let button = |pos: Pos2, pressed: bool| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            for event in [
                Event::PointerMoved(from),
                button(from, true),
                Event::PointerMoved(to),
                button(to, false),
            ] {
                self.react(run, None, 1, vec![event]);
            }
        }
    }

    fn occurrences(texts: &[(String, Rect)], wanted: &str) -> usize {
        texts.iter().filter(|(text, _)| text == wanted).count()
    }

    fn contains(texts: &[(String, Rect)], wanted: &str) -> bool {
        texts.iter().any(|(text, _)| text.contains(wanted))
    }

    fn place(texts: &[(String, Rect)], wanted: &str) -> Rect {
        let found = texts.iter().find(|(text, _)| text.contains(wanted));
        found.expect("the panel has this text").1
    }

    /// Six seconds with every field, in which every tenth frame was dropped.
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
    fn only_what_was_recorded_is_offered() {
        let run = run(100, |_| Frame {
            present_ms: Some(10.0),
            until_displayed_ms: Some(18.0),
            sync_interval: Some(1),
            ..Frame::default()
        });
        let texts = Stage::new(700.0).show(&run, None, 1);
        // The heading of the chart and the line in the table.
        assert_eq!(occurrences(&texts, "Until displayed"), 2);
        assert_eq!(occurrences(&texts, "Between presents"), 1);
        assert_eq!(occurrences(&texts, "Requested sync interval"), 1);
        for absent in ["PC latency", "GPU busy", "Dropped frames", "Present mode"] {
            assert_eq!(occurrences(&texts, absent), 0, "{absent}");
        }
        assert!(contains(&texts, "Not in this run: PC latency"));
        assert!(contains(&texts, "100 of 100 rows usable (100%)"));
        assert!(contains(&texts, "their sum is no latency"));
    }

    #[test]
    fn the_panel_keeps_to_its_width() {
        let run = complete();
        for width in [600.0, 650.0, 850.0, 1050.0, 1700.0] {
            let mut stage = Stage::new(width);
            for metric in Metric::ALL {
                stage.inspector.picked = Some(metric);
                let texts = stage.show(&run, None, 1);
                for name in ["Animation error", "Max", "Display layer", "Presentation"] {
                    assert!(contains(&texts, name), "{name} at {width}");
                }
                for (text, place) in &texts {
                    let is_inside = place.left() >= -1.0 && place.right() <= width + 1.0;
                    assert!(
                        is_inside || !place.is_finite(),
                        "{text:?} at {place:?} in {width}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_click_on_a_line_charts_its_timing() {
        let other = run(10, |_| Frame {
            present_ms: Some(10.0),
            ..Frame::default()
        });
        let run = complete();
        let mut stage = Stage::new(900.0);
        let texts = stage.show(&run, None, 1);
        assert_eq!(occurrences(&texts, "PC latency"), 2);
        assert_eq!(occurrences(&texts, "GPU busy"), 1);

        let line = place(&texts, "GPU busy").center();
        stage.drag(&run, line, line);
        let texts = stage.show(&run, None, 1);
        assert_eq!(occurrences(&texts, "PC latency"), 1);
        assert_eq!(occurrences(&texts, "GPU busy"), 2);

        // The choice waits while a run without the timing is on show.
        let texts = stage.show(&other, None, 2);
        assert_eq!(occurrences(&texts, "Between presents"), 2);
        let texts = stage.show(&run, None, 3);
        assert_eq!(occurrences(&texts, "GPU busy"), 2);
    }

    #[test]
    fn a_range_of_the_chart_applies_until_the_page_selects_another() {
        let run = complete();
        let mut stage = Stage::new(900.0);
        let texts = stage.show(&run, None, 1);
        assert!(contains(&texts, "Full run"));
        let above = place(&texts, "From an input reaching the PC").bottom();
        let below = place(&texts, "of 600 rows usable").top();
        let middle = 0.5 * (above + below);

        stage.drag(&run, pos2(300.0, middle), pos2(500.0, middle));
        let texts = stage.show(&run, None, 1);
        let zoom = stage.inspector.zoom.expect("a range");
        assert!(0.0 < zoom.start_s && zoom.start_s < zoom.end_s && zoom.end_s < 6.0);
        assert!(contains(&texts, "only in this view"));
        let rows = stage.inspector.summary.as_ref().unwrap().rows;
        assert!((100..200).contains(&rows), "{rows} rows");

        let texts = stage.show(&run, window(1.0, 2.0), 1);
        assert_eq!(stage.inspector.zoom, None);
        assert!(contains(&texts, "Selected interval"));
        assert_eq!(stage.inspector.summary.as_ref().unwrap().rows, 101);

        let texts = stage.show(&run, None, 1);
        assert!(contains(&texts, "Full run"));
        assert!(contains(&texts, "540 of 600 rows usable (90.0%)"));
    }

    #[test]
    fn nothing_is_computed_again_for_the_same_run_and_range() {
        let first = complete();
        let second = run(50, |_| Frame {
            present_ms: Some(20.0),
            ..Frame::default()
        });
        let mut stage = Stage::new(900.0);
        stage.show(&first, None, 1);
        // The panel trusts the revision, so another run under the same one goes unnoticed.
        stage.show(&second, None, 1);
        assert_eq!(stage.inspector.summary.as_ref().unwrap().rows, 600);
        assert_eq!(stage.inspector.series.as_ref().unwrap().samples.len(), 600);
        let samples = stage.inspector.series.as_ref().unwrap().samples.as_ptr();
        stage.show(&first, window(1.0, 2.0), 1);
        let series = stage.inspector.series.as_ref().unwrap();
        assert_eq!(series.samples.as_ptr(), samples);
        // Nor does a range that is none count as a new one in every pass.
        assert!(same(window(f64::NAN, 1.0), window(f64::NAN, 1.0)));
        assert!(!same(window(0.0, 1.0), window(0.0, 2.0)) && !same(None, window(0.0, 1.0)));

        stage.show(&second, None, 2);
        assert_eq!(stage.inspector.summary.as_ref().unwrap().rows, 50);
        assert_eq!(stage.inspector.series.as_ref().unwrap().samples.len(), 50);
    }

    #[test]
    fn texts_and_kept_shares_follow_the_theme() {
        let mut run = complete();
        run.frames[0].dropped = None;
        let mut stage = Stage::new(900.0);
        let unknown = [
            (Theme::Dark, Color32::from_rgb(95, 100, 108)),
            (Theme::Light, Color32::from_rgb(145, 150, 157)),
        ];
        for (theme, unknown) in unknown {
            stage.ctx.set_theme(theme);
            let pal = for_context(&stage.ctx);
            stage.show(&run, None, 1);
            // The numbers are those of the first pass, the bars have the colors of this one.
            for fill in [pal.neutral, pal.red, unknown] {
                let is_painted = stage.fills.contains(&fill);
                assert!(is_painted, "{theme:?} without {fill:?}: {:?}", stage.fills);
            }
            let inks = [
                pal.text,
                pal.muted,
                pal.alternate,
                pal.gold,
                Color32::PLACEHOLDER,
            ];
            let is_known = stage.inks.iter().all(|ink| inks.contains(ink));
            assert!(is_known, "{theme:?}: {:?}", stage.inks);
        }
    }

    #[test]
    fn odd_runs_can_be_shown_at_any_width() {
        let odd = [f64::NAN, f64::INFINITY, -1.0, 0.0, 1e300, 5.0];
        let mut hostile = run(120, |index| {
            let value = Some(odd[index % odd.len()]);
            Frame {
                present_ms: value,
                display_ms: value,
                latency_ms: value,
                animation_ms: value,
                until_displayed_ms: value,
                render_complete_ms: value,
                frame_type: Some(format!("{index}\u{202E}\n{}", "W".repeat(500))),
                present_mode: Some("\u{0}".repeat(40)),
                sync_interval: Some(i32::MAX),
                layer: Some(i32::MIN),
                dropped: (index % 3 == 0).then_some(index % 2 == 0),
                ..Frame::default()
            }
        });
        hostile.runtime = "\u{202E}\n".repeat(300);
        hostile.frames[7].time_s = f64::NAN;
        hostile.frames[8].time_s = 0.0;
        let silent = run(3, |_| Frame::default());

        for width in [320.0, 650.0, 1050.0] {
            let mut stage = Stage::new(width);
            let runs = [&Run::default(), &silent, &hostile];
            for (revision, run) in runs.into_iter().enumerate() {
                for range in [None, window(0.2, 0.5), window(f64::NAN, 1.0)] {
                    // The second pass has the sizes of the first one.
                    stage.show(run, range, revision as u64);
                    stage.show(run, range, revision as u64);
                }
            }
        }
        let texts = Stage::new(650.0).show(&Run::default(), None, 1);
        assert_eq!(occurrences(&texts, "No frames in this run"), 1);
        let texts = Stage::new(650.0).show(&silent, None, 1);
        assert_eq!(occurrences(&texts, "No usable timings in this run"), 1);
        let texts = Stage::new(650.0).show(&hostile, None, 1);
        assert!(
            texts
                .iter()
                .all(|(text, _)| !text.contains(['\n', '\u{202E}', '\u{0}']))
        );
    }
}
