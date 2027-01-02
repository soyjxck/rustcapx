//! Turns the tree of a design into a flat list of widgets, each with its place in design units, and
//! keeps track of what gets lost on the way.

use std::ops::RangeInclusive;
use std::sync::Arc;

use anyhow::{Result, ensure};
use emath::Align;
use epaint::{Color32, Pos2, Rect, Vec2, pos2, vec2};

use super::Template;
use super::design::{
    ChartLine, Color, Design, Fit, Kind, LabelPosition, Layout, LineKind, Node, Orientation,
    Series, Theme, ValueFormat, clean,
};
use super::heatmap;
use super::history;
use super::picture::{Picture, Pictures};
use super::readings::{self, CORE_TYPES, Clock, Format, Quantity, Reading, STUTTER_FACTOR, Source};
use crate::overlay::fonts;

/// Room for the display of a 4K screen, upright or across. An overlay needs no more.
pub(super) const MAX_SIDE: f32 = 4096.0;

/// The height of a line of text, as a multiple of its font size.
pub(super) const LINE: f32 = 1.33;
/// The same for the text around bars, which stands closer.
pub(super) const CAPTION_LINE: f32 = 1.3;
/// The height of the name below a gauge, as a multiple of the small font size.
pub(super) const GAUGE_LINE: f32 = 1.5;

/// The space between the label and the value of a metric, at scale 1.
const LABEL_GAP: f32 = 3.0;
/// The space between a bar and its text, at scale 1.
const BAR_GAP: f32 = 4.0;
/// The space between two cells of a heat map, at scale 1.
const CELL_GAP: f32 = 2.0;
/// How far a widget may be off from an even grid, in design units. Rounding takes less.
const UNEVEN: f32 = 0.1;

const LENGTH: RangeInclusive<f32> = 0.0..=MAX_SIDE;
const PLACE: RangeInclusive<f32> = -MAX_SIDE..=MAX_SIDE;
const FONT: RangeInclusive<f32> = 1.0..=256.0;
const CELLS: RangeInclusive<f32> = 1.0..=32.0;
/// As many rows as the designer lets a run history have.
const ROWS: RangeInclusive<f32> = 1.0..=20.0;

/// The longest name, label or unit, in characters. The designer takes 64.
const MAX_LABEL: usize = 64;
/// The longest line of a text element, and how many of them it may have.
const MAX_LINE: usize = 500;
const MAX_LINES: usize = 16;
/// The most lines in one chart.
const MAX_CURVES: usize = 4;
/// How many times over panels and pictures may cover the canvas. A picture takes the CPU about 20 ns
/// per pixel, again for every update of the overlay. The public designs need two layers at most.
const MAX_LAYERS: f64 = 8.0;
/// The most characters that a note repeats.
const MAX_SAMPLE: usize = 20;

/// What CapFrameX uses for an outline or an empty bar, a plot and a stutter threshold without a
/// color of their own.
const OUTLINE: Color32 = Color32::from_rgba_unmultiplied_const(0x3A, 0x3A, 0x4A, 0x80);
const PLOT: Color32 = Color32::from_rgba_unmultiplied_const(0x0E, 0x0E, 0x16, 0xEE);
const THRESHOLD: Color32 = Color32::from_rgb(0xE5, 0x53, 0x4B);

/// The icon fonts of Windows. They use the same characters for the same icons, any other font may
/// have something else there.
const ICON_FONTS: [&str; 2] = ["Segoe MDL2 Assets", "Segoe Fluent Icons"];

/// How a run history differs from that of CapFrameX. A readout has completed runs, but no limit for
/// outliers and no frames to combine.
const NO_OUTLIERS: &str = "The run history marks no outliers.";
const MEDIAN: &str = "The run history ends with the median of its runs, not a combined result.";
/// How averages and groups of CPU cores differ. A readout has only the latest reading of a sensor,
/// and a design places its widgets before the CPU is known.
const LATEST: &str =
    "Averages over several seconds show the latest reading, because older ones are not kept.";
const FIXED_GROUP: &str = "Some groups of CPU cores keep the number of cores from the design.";
/// How a chart with lines of both clocks differs. A readout does not say which frame time and which
/// display time belong to the same frame.
const TWO_CLOCKS: &str = "The two curves use the most recent row for each clock. Their points can refer to different frames.";

/// A widget and where it goes.
#[derive(Debug, Clone)]
pub(super) struct Item {
    pub rect: Rect,
    /// What the panels around it let through.
    pub clip: Rect,
    pub widget: Widget,
}

#[derive(Debug, Clone)]
pub(super) enum Widget {
    Panel(Panel),
    Text(Text),
    Metric(Metric),
    Bar(Bar),
    Strip(Strip),
    Gauge(Gauge),
    Heatmap(Heatmap),
    Chart(Chart),
    RunHistory(RunHistory),
    Icon(Icon),
    Image(Image),
}

impl Widget {
    /// What it writes besides numbers.
    fn texts(&self) -> Vec<&str> {
        let texts: Vec<&String> = match self {
            Self::Panel(_) | Self::Icon(_) | Self::Image(_) => Vec::new(),
            Self::Text(text) => text.lines.iter().collect(),
            Self::Metric(metric) => {
                let second = metric.second.iter();
                let second = second.flat_map(|(separator, second)| [separator, &second.unit]);
                let first = [&metric.label, &metric.value.unit];
                first.into_iter().chain(second).collect()
            }
            Self::Bar(bar) => vec![&bar.label, &bar.value.unit],
            Self::Strip(strip) => strip.bars.iter().map(|bar| &bar.label).collect(),
            Self::Gauge(gauge) => vec![&gauge.label, &gauge.value.unit],
            Self::Heatmap(map) => vec![&map.title, &map.unit],
            Self::Chart(chart) => {
                let curves = chart.curves.iter().map(|curve| &curve.label);
                [&chart.title, &chart.unit]
                    .into_iter()
                    .chain(curves)
                    .collect()
            }
            Self::RunHistory(table) => vec![&table.title],
        };
        texts.into_iter().map(String::as_str).collect()
    }
}

#[derive(Debug, Clone)]
pub(super) struct Panel {
    pub fill: Color32,
    pub radius: f32,
    pub outline: Color32,
    pub outline_width: f32,
}

#[derive(Debug, Clone)]
pub(super) struct Text {
    pub lines: Vec<String>,
    pub size: f32,
    pub color: Color32,
    pub align: Align,
}

#[derive(Debug, Clone)]
pub(super) struct Metric {
    pub label: String,
    pub label_position: LabelPosition,
    pub label_size: f32,
    pub label_color: Color32,
    pub align: Align,
    pub value: Quantity,
    /// A second value and what stands between the two.
    pub second: Option<(String, Quantity)>,
    pub size: f32,
    pub color: Color32,
    pub unit_size: f32,
    pub unit_color: Color32,
    /// Between label and value, and before a unit.
    pub gap: f32,
}

#[derive(Debug, Clone)]
pub(super) struct Bar {
    pub label: String,
    pub label_color: Color32,
    pub value: Quantity,
    pub shows_value: bool,
    pub value_color: Color32,
    /// The values of an empty and of a full bar.
    pub range: (f64, f64),
    pub is_vertical: bool,
    /// The height of the track, whichever way it fills.
    pub height: f32,
    pub fill: Color32,
    pub track: Color32,
    pub font_size: f32,
    pub gap: f32,
}

/// Vertical bars without numbers in even rows, one for each core or thread of the CPU. They share
/// the place that those of the design have.
#[derive(Debug, Clone)]
pub(super) struct Strip {
    /// Those of the design, and then more of them for a CPU with more cores.
    pub bars: Vec<Bar>,
    /// How many bars the design has.
    pub placeholders: usize,
    pub rows: usize,
    pub gap: f32,
}

/// A cell for each core or thread of the CPU, the stronger the higher its value.
#[derive(Debug, Clone)]
pub(super) struct Heatmap {
    pub title: String,
    pub title_color: Color32,
    /// Those of the design, and then more of them for a CPU with more cores. None for a reading
    /// that a readout does not have.
    pub cells: Vec<Option<Reading>>,
    /// How many cells the design has, if they stand for all cores of the CPU. None if they stand
    /// for themselves.
    pub placeholders: Option<usize>,
    /// The readings of all cores once more by the type of the core, which only some CPUs tell.
    pub types: Vec<(&'static str, Vec<Option<Reading>>)>,
    pub unit: String,
    pub format: Format,
    /// The values of the faintest and of the strongest cell.
    pub range: (f64, f64),
    pub size: f32,
    pub gap: f32,
    /// Of the strongest cell.
    pub color: Color32,
    /// Of the scale and the core types.
    pub label_color: Color32,
}

#[derive(Debug, Clone)]
pub(super) struct Gauge {
    pub label: String,
    pub label_size: f32,
    pub label_color: Color32,
    pub value: Quantity,
    pub shows_value: bool,
    pub value_size: f32,
    pub value_color: Color32,
    pub range: (f64, f64),
    pub diameter: f32,
    pub thickness: f32,
    /// In radians, clockwise from the right.
    pub start: f32,
    pub sweep: f32,
    pub fill: Color32,
    pub track: Color32,
}

#[derive(Debug, Clone)]
pub(super) struct Chart {
    pub title: String,
    pub unit: String,
    pub curves: Vec<Curve>,
    /// Whether the curves are rates and not times.
    pub is_rate: bool,
    /// None for the finest line the screen can show.
    pub line_width: Option<f32>,
    pub fill: Option<Color32>,
    pub outline: Option<Color32>,
    /// Of the outline and the grid lines, as for [`Self::line_width`].
    pub outline_width: Option<f32>,
    pub grid: Option<Color32>,
    /// Title, scale and legend.
    pub shows_labels: bool,
    pub shows_current: bool,
    pub font_size: f32,
    pub label_color: Color32,
    pub value_color: Color32,
    /// One unit of the design at scale 1.
    pub unit_length: f32,
    pub radius: f32,
}

#[derive(Debug, Clone)]
pub(super) struct Curve {
    pub data: Data,
    pub color: Color32,
    /// For the legend.
    pub label: String,
}

/// What a curve shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Data {
    /// Frame times or display times.
    Times(Clock),
    /// The time above which a frame is a stutter: this many times the moving average of the same
    /// clock.
    StutterLimit(Clock, f64),
    /// The rate of every single frame.
    FrameRates,
    /// Frames counted over a second.
    CountedRates,
}

impl Data {
    /// What measures it. Rates are those of the frames that the game presents.
    pub fn clock(self) -> Clock {
        match self {
            Self::Times(clock) | Self::StutterLimit(clock, _) => clock,
            Self::FrameRates | Self::CountedRates => Clock::Present,
        }
    }

    fn is_rate(self) -> bool {
        matches!(self, Self::FrameRates | Self::CountedRates)
    }
}

/// The completed runs of a benchmark, one below the other.
#[derive(Debug, Clone)]
pub(super) struct RunHistory {
    pub title: String,
    pub title_color: Color32,
    /// The runs that have room, be they completed or not. Of more runs the newest ones count.
    pub rows: usize,
    /// Whether the last column says how far each run is from their median.
    pub shows_deviation: bool,
    /// Whether the last row is the median.
    pub shows_median: bool,
    pub size: f32,
    /// Of the median and the marks for completed runs.
    pub accent: Color32,
    /// Of captions, numbers and deviations of the runs.
    pub label_color: Color32,
    pub value_color: Color32,
}

/// A drawing in place of a character from an icon font.
#[derive(Debug, Clone)]
pub(super) struct Icon {
    pub symbol: Symbol,
    pub size: f32,
    pub color: Color32,
}

/// What an icon shows: those that public designs use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Symbol {
    Monitor,
    Chip,
    Speedometer,
}

/// An embedded picture.
#[derive(Debug, Clone)]
pub(super) struct Image {
    pub picture: Arc<Picture>,
    pub fit: Fit,
    /// White, as opaque as the picture should be.
    pub tint: Color32,
}

/// Equal cells in rows, which fill from the left.
#[derive(Debug, Clone, Copy)]
pub(super) struct Cells {
    corner: Pos2,
    size: Vec2,
    /// From the start of a cell to that of the next one.
    step: Vec2,
    columns: usize,
}

impl Cells {
    /// Divides an area for at least one cell in at least one row. A gap takes no more than half of
    /// the room for a cell, so that something is left of each, however many there are.
    pub fn new(area: Rect, count: usize, rows: usize, gap: f32) -> Self {
        let columns = count.div_ceil(rows);
        let counts = vec2(columns as f32, rows as f32);
        let room = area.size() / counts;
        let gap = Vec2::splat(gap.max(0.0)).min(0.5 * room);
        // There is one gap less than cells.
        let size = room - gap * (counts - Vec2::splat(1.0)) / counts;
        Self {
            corner: area.min,
            size,
            step: size + gap,
            columns,
        }
    }

    pub fn place(&self, index: usize) -> Rect {
        let (row, column) = (index / self.columns, index % self.columns);
        let offset = vec2(column as f32, row as f32) * self.step;
        Rect::from_min_size(self.corner + offset, self.size)
    }
}

/// Places everything a design holds.
pub(super) fn compile(design: &Design) -> Result<Template> {
    let root = &design.root;
    let mut compiler = Compiler {
        style: Style::new(&design.theme),
        items: Vec::new(),
        pictures: Pictures::default(),
        notes: Notes::default(),
    };

    let side = |length: f32| -> Result<f32> {
        ensure!(
            (1.0..=MAX_SIDE).contains(&length),
            "Each side of an overlay template needs a length from 1 to {MAX_SIDE}"
        );
        Ok(length)
    };
    let width = side(root.width.unwrap_or(0.0) as f32)?;
    let height = side(match root.height {
        Some(height) => height as f32,
        None => compiler.measure(root, width),
    })?;

    let area = Rect::from_min_size(Pos2::ZERO, vec2(width, height));
    compiler.place(root, area, area);
    ensure!(
        !compiler.items.is_empty(),
        "The overlay template holds nothing that can be drawn here"
    );
    let covered: f64 = compiler.items.iter().map(covered).sum();
    ensure!(
        covered <= MAX_LAYERS * f64::from(area.area()),
        "The overlay template stacks too many large panels and pictures to draw it live"
    );
    let texts = compiler.items.iter().flat_map(|item| item.widget.texts());
    let (fonts, missing) = fonts::find(texts.clone());
    compiler.notes.needs_shaping = texts.flat_map(str::chars).any(fonts::needs_shaping);
    compiler.notes.without_font = missing;
    let name = clean(design.name.trim(), MAX_LABEL);
    Ok(Template {
        name: if name.trim().is_empty() {
            "Unnamed template".to_owned()
        } else {
            name
        },
        warnings: compiler.notes.warnings(design),
        size: area.size(),
        #[cfg(any(test, all(windows, feature = "desktop")))]
        shows_clock: compiler.notes.has_clock,
        fonts,
        items: compiler.items,
    })
}

/// The part of the canvas that a panel or a picture fills. Everything else paints little or fills
/// its tile once.
fn covered(item: &Item) -> f64 {
    let visible = item.rect.intersect(item.clip);
    match item.widget {
        Widget::Panel(_) | Widget::Image(_) if visible.is_positive() => visible.area().into(),
        _ => 0.0,
    }
}

/// What elements fall back to when they do not say.
#[derive(Debug, Clone, Copy)]
struct Style {
    panel: Color32,
    accent: Color32,
    text: Color32,
    gap: f32,
    /// The font size of bars and gauges.
    body: f32,
    /// The font size of charts and of the text around vertical bars.
    small: f32,
    /// One unit of the design at scale 1. The other sizes of a file are already multiplied with it.
    unit: f32,
}

impl Style {
    fn new(theme: &Theme) -> Self {
        let small = number(theme.title_size, 12.0, FONT);
        Self {
            panel: color(theme.panel, PLOT),
            accent: color(theme.accent, Color32::WHITE),
            text: color(theme.text, Color32::WHITE),
            gap: number(theme.gap, 0.0, LENGTH),
            body: number(theme.font_size, 14.0, FONT),
            small,
            unit: small / 12.0,
        }
    }
}

struct Compiler<'a> {
    style: Style,
    items: Vec<Item>,
    pictures: Pictures<'a>,
    notes: Notes,
}

impl<'a> Compiler<'a> {
    /// Adds an element with everything in it. `clip` is what the panels around it let through.
    fn place(&mut self, node: &'a Node, rect: Rect, clip: Rect) {
        if node.kind != Kind::Panel {
            if let Some(widget) = self.widget(node, rect) {
                self.items.push(Item { rect, clip, widget });
            }
            return;
        }

        let outline_width = number(node.border_width, 0.0, LENGTH);
        let panel = Panel {
            fill: color(node.color, self.style.panel),
            radius: number(node.radius, 0.0, LENGTH),
            outline: color(node.border_color, OUTLINE),
            outline_width,
        };
        let has_outline = outline_width > 0.0 && panel.outline != Color32::TRANSPARENT;
        if node.background != Some(false) && (has_outline || panel.fill != Color32::TRANSPARENT) {
            let widget = Widget::Panel(panel);
            self.items.push(Item { rect, clip, widget });
        }

        let clip = if node.clip == Some(true) {
            clip.intersect(rect)
        } else {
            clip
        };
        let places = self.arrange(node, contents(node, rect));
        if let Some(strip) = self.strip(node, &places) {
            let rect = around(&places);
            let widget = Widget::Strip(strip);
            self.items.push(Item { rect, clip, widget });
            return;
        }
        for (child, place) in node.children().iter().zip(places) {
            self.place(child, place, clip);
        }
    }

    /// Where the children of a panel go, whose contents start at the top left of `room`.
    fn arrange(&self, panel: &Node, room: Rect) -> Vec<Rect> {
        let children = panel.children();
        let gap = number(panel.gap, self.style.gap, LENGTH);
        match panel.layout {
            Layout::Canvas => children
                .iter()
                .map(|child| {
                    let offset = vec2(number(child.x, 0.0, PLACE), number(child.y, 0.0, PLACE));
                    let corner = room.min + offset;
                    let width = child.frame_width.or(child.width);
                    let width = number(width, (room.right() - corner.x).max(0.0), LENGTH);
                    let height = self.measure(child, width);
                    Rect::from_min_size(corner, vec2(width, height))
                })
                .collect(),
            Layout::Stack => {
                let mut top = room.top();
                children
                    .iter()
                    .map(|child| {
                        let size = vec2(room.width(), self.measure(child, room.width()));
                        let place = Rect::from_min_size(pos2(room.left(), top), size);
                        top = place.bottom() + gap;
                        place
                    })
                    .collect()
            }
            Layout::Grid => self.arrange_grid(panel, room, gap),
        }
    }

    /// Fills rows from the left. All cells of a row are as high as its highest one.
    fn arrange_grid(&self, panel: &Node, room: Rect, gap: f32) -> Vec<Rect> {
        let columns = number(panel.columns, 1.0, CELLS) as usize;
        let step = (room.width() + gap) / columns as f32;
        let mut places: Vec<Rect> = Vec::new();
        let (mut top, mut row_start, mut column) = (room.top(), 0, 0);
        for child in panel.children() {
            let span = (number(child.col_span, 1.0, CELLS) as usize).min(columns);
            if column + span > columns {
                top = level(&mut places[row_start..], top) + gap;
                (row_start, column) = (places.len(), 0);
            }
            let width = (step * span as f32 - gap).max(0.0);
            let corner = pos2(room.left() + step * column as f32, top);
            let size = vec2(width, self.measure(child, width));
            places.push(Rect::from_min_size(corner, size));
            column += span;
        }
        level(&mut places[row_start..], top);
        places
    }

    /// The height an element has or, if the design does not say, needs at a width.
    fn measure(&self, node: &Node, width: f32) -> f32 {
        if node.frame_height.is_some() {
            return number(node.frame_height, 0.0, LENGTH);
        }
        let Style {
            body, small, unit, ..
        } = self.style;
        let own_height = |default: f32| number(node.height, default, LENGTH);
        match node.kind {
            Kind::Panel => {
                let frame = Rect::from_min_size(Pos2::ZERO, vec2(width, 0.0));
                let room = contents(node, frame);
                let padding = 2.0 * (room.top() - frame.top());
                if node.height.is_some() {
                    return own_height(0.0) + padding;
                }
                let places = self.arrange(node, room);
                let bottom = places.iter().map(Rect::bottom).fold(room.top(), f32::max);
                bottom - room.top() + padding
            }
            Kind::Text => {
                let lines = node.text.as_deref().unwrap_or_default().lines().count();
                LINE * number(node.size, body, FONT) * lines.min(MAX_LINES) as f32
            }
            Kind::Metric => {
                let label = LINE * self.label_size(node);
                let value = LINE * self.value_size(node);
                match label_position(node) {
                    LabelPosition::Top | LabelPosition::Bottom => label + LABEL_GAP * unit + value,
                    LabelPosition::Left => label.max(value),
                    LabelPosition::Hidden => value,
                }
            }
            Kind::Bar => {
                let has_label = !is_blank(node.label.as_deref());
                let has_value = node.show_value != Some(false);
                let texts = match node.orientation {
                    Orientation::Vertical => {
                        let text = CAPTION_LINE * small + BAR_GAP * unit;
                        text * f32::from(u8::from(has_label) + u8::from(has_value))
                    }
                    Orientation::Horizontal if has_label || has_value => {
                        CAPTION_LINE * body + BAR_GAP * unit
                    }
                    Orientation::Horizontal => 0.0,
                };
                texts + own_height(8.0 * unit)
            }
            Kind::Gauge => {
                let label = if is_blank(node.label.as_deref()) {
                    0.0
                } else {
                    GAUGE_LINE * small
                };
                self.diameter(node) + label
            }
            Kind::Chart => own_height(80.0 * unit),
            Kind::Heatmap => {
                let size = number(node.size, body, FONT);
                let height = heatmap::height(node.keys().len(), size, self.cell_gap(node));
                own_height(height)
            }
            Kind::RunHistory => own_height(history::height(&self.run_history(node))),
            Kind::Icon => LINE * number(node.size, body, FONT),
            _ => own_height(0.0),
        }
    }

    fn label_size(&self, node: &Node) -> f32 {
        number(node.label_size.or(node.size), 13.0 * self.style.unit, FONT)
    }

    fn value_size(&self, node: &Node) -> f32 {
        number(node.value_size, 28.0 * self.style.unit, FONT)
    }

    fn cell_gap(&self, node: &Node) -> f32 {
        number(node.gap, CELL_GAP * self.style.unit, LENGTH)
    }

    fn diameter(&self, node: &Node) -> f32 {
        number(
            node.diameter.or(node.height),
            80.0 * self.style.unit,
            LENGTH,
        )
    }

    /// None for what is left out.
    fn widget(&mut self, node: &'a Node, rect: Rect) -> Option<Widget> {
        let names = match node.kind {
            Kind::Text => return Some(Widget::Text(self.text(node))),
            Kind::Metric => return self.metric(node).map(Widget::Metric),
            Kind::Bar => return self.bar(node).map(Widget::Bar),
            Kind::Gauge => return self.gauge(node).map(Widget::Gauge),
            Kind::Chart => return Some(Widget::Chart(self.chart(node))),
            Kind::RunHistory => {
                let history = self.run_history(node);
                self.notes.remark(NO_OUTLIERS);
                if history.shows_median {
                    self.notes.remark(MEDIAN);
                }
                return Some(Widget::RunHistory(history));
            }
            Kind::Icon => match self.icon(node) {
                Some(icon) => return Some(Widget::Icon(icon)),
                None => ["icon", "icons"],
            },
            Kind::Image => match self.image(node, rect) {
                Some(image) => return Some(Widget::Image(image)),
                None => ["picture", "pictures"],
            },
            Kind::Heatmap => match self.heatmap(node) {
                Some(heatmap) => return Some(Widget::Heatmap(heatmap)),
                None => ["heat map", "heat maps"],
            },
            Kind::ClassicRows => ["block of overlay rows", "blocks of overlay rows"],
            Kind::Panel | Kind::Unknown => ["unknown element", "unknown elements"],
        };
        self.notes.leave_out(names);
        None
    }

    fn text(&self, node: &Node) -> Text {
        let text = node.text.as_deref().unwrap_or_default();
        Text {
            lines: text
                .lines()
                .take(MAX_LINES)
                .map(|line| clean(line, MAX_LINE))
                .collect(),
            size: number(node.size, self.style.body, FONT),
            color: color(node.color, self.style.accent),
            align: node.align.map_or(Align::Min, Align::from),
        }
    }

    fn metric(&mut self, node: &Node) -> Option<Metric> {
        let style = self.style;
        let format = Format::new(
            node.format.as_deref(),
            node.digits,
            node.value_scale,
            node.value_format == ValueFormat::Duration,
        );
        let value = self.quantity(node.key.as_deref(), node.unit.as_deref(), format)?;
        let second = node.secondary_key.as_deref().and_then(|key| {
            let format = Format::new(None, node.secondary_digits, node.secondary_scale, false);
            self.quantity(Some(key), node.secondary_unit.as_deref(), format)
        });
        let separator = clean(node.separator.as_deref().unwrap_or(" / "), MAX_LABEL);

        let label_position = label_position(node);
        let align = match node.align {
            Some(align) => Align::from(align),
            // A label at the left has the value at the right.
            None if label_position == LabelPosition::Left => Align::Max,
            None => Align::Min,
        };
        let value_color = color(node.value_color.or(node.color), style.text);
        Some(Metric {
            label: value_label(node),
            label_position,
            label_size: self.label_size(node),
            label_color: color(node.label_color, style.text),
            align,
            value,
            // A second value that never comes would only take room from the first.
            second: second
                .filter(|second| second.reading.is_some())
                .map(|second| (separator, second)),
            size: self.value_size(node),
            color: value_color,
            unit_size: number(node.unit_size.or(node.size), 13.0 * style.unit, FONT),
            unit_color: color(node.unit_color, value_color),
            gap: LABEL_GAP * style.unit,
        })
    }

    fn bar(&mut self, node: &Node) -> Option<Bar> {
        let style = self.style;
        let format = Format::new(None, node.digits, node.value_scale, false);
        let value = self.quantity(node.key.as_deref(), node.unit.as_deref(), format)?;
        let is_vertical = node.orientation == Orientation::Vertical;
        Some(Bar {
            label: value_label(node),
            label_color: color(node.label_color, style.text),
            value,
            shows_value: node.show_value != Some(false),
            value_color: color(node.value_color, style.text),
            range: range(node),
            is_vertical,
            height: number(node.height, 8.0 * style.unit, LENGTH),
            fill: color(node.color, style.accent),
            track: color(node.track_color, OUTLINE),
            font_size: if is_vertical { style.small } else { style.body },
            gap: BAR_GAP * style.unit,
        })
    }

    /// The bars of a panel that stand for all cores of a CPU, if they can share their place among
    /// any number of them. Another group keeps the widgets and the places of the design.
    fn strip(&mut self, panel: &Node, places: &[Rect]) -> Option<Strip> {
        let nodes = panel.children();
        let keys = nodes
            .iter()
            .map(|node| node.key.as_deref().unwrap_or_default());
        let members = readings::members(readings::role(keys)?);
        // One alone is a reading like any other.
        if !(2..=members.len()).contains(&nodes.len()) {
            return None;
        }

        let first = places[0];
        let is_beside = |place: &&Rect| (place.top() - first.top()).abs() < UNEVEN;
        let columns = places.iter().take_while(is_beside).count();
        let rows = nodes.len().div_ceil(columns);
        let gap = if columns > 1 {
            places[1].left() - first.right()
        } else {
            places[1].top() - first.bottom()
        };
        let cells = Cells::new(around(places), nodes.len(), rows, gap);
        let is_even = places.iter().enumerate().all(|(index, place)| {
            let cell = cells.place(index);
            let off = (cell.min - place.min).abs() + (cell.max - place.max).abs();
            off.max_elem() < UNEVEN
        });
        let is_plain = nodes.iter().all(|node| {
            node.kind == Kind::Bar
                && node.orientation == Orientation::Vertical
                && node.show_value == Some(false)
        });
        if !(is_even && is_plain) {
            self.notes.remark(FIXED_GROUP);
            return None;
        }

        let mut bars: Vec<Bar> = nodes.iter().filter_map(|node| self.bar(node)).collect();
        let placeholders = bars.len();
        let last = bars.last()?.clone();
        for (core, place) in members.into_iter().zip(1_usize..).skip(placeholders) {
            let mut bar = last.clone();
            bar.value.reading = Some(Reading::Core(core));
            if !bar.label.is_empty() {
                bar.label = place.to_string();
            }
            bars.push(bar);
        }
        Some(Strip {
            bars,
            placeholders,
            rows,
            gap,
        })
    }

    fn gauge(&mut self, node: &Node) -> Option<Gauge> {
        let style = self.style;
        let format = Format::new(None, node.digits, node.value_scale, false);
        let value = self.quantity(node.key.as_deref(), node.unit.as_deref(), format)?;
        let diameter = self.diameter(node);
        Some(Gauge {
            label: value_label(node),
            label_size: style.small,
            label_color: color(node.label_color, style.text),
            value,
            shows_value: node.show_value != Some(false),
            value_size: number(node.value_size, style.body, FONT),
            value_color: color(node.value_color, style.text),
            range: range(node),
            diameter,
            thickness: number(node.thickness, 0.08 * diameter, LENGTH).min(0.5 * diameter),
            start: number(node.start_angle, 135.0, -3600.0..=3600.0).to_radians(),
            sweep: number(node.sweep_angle, 270.0, 1.0..=360.0).to_radians(),
            fill: color(node.color, style.accent),
            track: color(node.track_color, OUTLINE),
        })
    }

    /// None for one without a cell that could have a value.
    fn heatmap(&mut self, node: &Node) -> Option<Heatmap> {
        let style = self.style;
        let keys = node.keys();
        let is_known = |key: &String| {
            let source = readings::averaged(key).unwrap_or(key);
            matches!(readings::find(source), Source::Reading(_))
        };
        if !keys.iter().any(is_known) {
            return None;
        }
        let format = Format::new(None, node.digits, node.value_scale, false);
        let own: Vec<Quantity> = keys
            .iter()
            .filter_map(|key| self.quantity(Some(key.as_str()), node.unit.as_deref(), format))
            .collect();
        let known = own.iter().find(|cell| cell.reading.is_some())?;
        let mut cells: Vec<Option<Reading>> = own.iter().map(|cell| cell.reading).collect();
        let mut placeholders = None;
        let mut types = Vec::new();
        if let Some(role) = readings::role(keys.iter().map(String::as_str)) {
            let cores = |role: &str| {
                let members = readings::members(role).into_iter();
                members.map(|core| Some(Reading::Core(core)))
            };
            placeholders = Some(own.len());
            cells.extend(cores(role).skip(own.len()));
            for (suffix, name) in CORE_TYPES {
                types.push((name, cores(&format!("{role}|{suffix}")).collect()));
            }
        }
        Some(Heatmap {
            title: label(node.title.as_deref()),
            title_color: color(node.title_color, style.accent),
            cells,
            placeholders,
            types,
            unit: known.unit.clone(),
            format,
            range: range(node),
            size: number(node.size, style.body, FONT),
            gap: self.cell_gap(node),
            color: color(node.color, style.text),
            label_color: color(node.label_color, style.text),
        })
    }

    fn chart(&mut self, node: &Node) -> Chart {
        let style = self.style;
        let accent = color(node.color, style.accent);
        let mut curves = Vec::new();
        match node.lines.as_deref() {
            Some(lines) if !lines.is_empty() => {
                for line in lines.iter().take(MAX_CURVES) {
                    let is_limit = line.kind == LineKind::Stutter;
                    let default = if is_limit { THRESHOLD } else { accent };
                    if let Some(data) = self.data(line) {
                        curves.push(Curve {
                            data,
                            color: color(line.color, default),
                            label: label(line.label.as_deref()),
                        });
                    }
                }
            }
            _ => {
                let line = ChartLine {
                    series: node.series,
                    ..ChartLine::default()
                };
                curves.extend(self.data(&line).map(|data| Curve {
                    data,
                    color: accent,
                    label: String::new(),
                }));
            }
        }
        // They share one scale, so all are times or all are rates, as in the designer.
        let is_rate = curves.first().is_some_and(|curve| curve.data.is_rate());
        curves.retain(|curve| curve.data.is_rate() == is_rate);
        let has = |clock: Clock| curves.iter().any(|curve| curve.data.clock() == clock);
        if has(Clock::Present) && has(Clock::Display) {
            self.notes.remark(TWO_CLOCKS);
        }

        let outline = color(node.border_color, OUTLINE);
        let width = |width: Option<f64>| width.map(|width| number(Some(width), 1.0, LENGTH));
        Chart {
            title: label(node.title.as_deref()),
            unit: label(node.unit.as_deref()),
            curves,
            is_rate,
            line_width: width(node.line_width),
            fill: (node.show_background != Some(false)).then(|| color(node.background_color, PLOT)),
            outline: (node.show_border != Some(false)).then_some(outline),
            outline_width: width(node.border_width),
            grid: (node.grid_lines == Some(true)).then_some(outline),
            shows_labels: node.show_labels != Some(false),
            shows_current: node.current_value == Some(true),
            font_size: style.small,
            label_color: color(node.label_color, style.text),
            value_color: color(node.value_color, style.text),
            unit_length: style.unit,
            radius: 4.0 * style.unit,
        }
    }

    fn run_history(&self, node: &Node) -> RunHistory {
        let style = self.style;
        let accent = color(node.color, style.accent);
        RunHistory {
            title: label(node.title.as_deref()),
            title_color: color(node.title_color, accent),
            rows: number(node.runs, 3.0, ROWS) as usize,
            shows_deviation: node.deviation != Some(false),
            shows_median: node.result != Some(false),
            size: number(node.size, style.body, FONT),
            accent,
            label_color: color(node.label_color, style.text),
            value_color: color(node.value_color, style.text),
        }
    }

    /// None for an icon without a drawing here.
    fn icon(&self, node: &Node) -> Option<Icon> {
        Some(Icon {
            symbol: symbol(node)?,
            size: number(node.size, self.style.body, FONT),
            color: color(node.color, self.style.accent),
        })
    }

    /// None for a picture that cannot be shown, or that has no place to show in.
    fn image(&mut self, node: &'a Node, rect: Rect) -> Option<Image> {
        if !rect.is_positive() {
            return None;
        }
        let opacity = number(node.opacity, 1.0, 0.0..=1.0);
        Some(Image {
            picture: self.pictures.get(&node.data_uri)?,
            fit: node.fit.unwrap_or(Fit::Contain),
            tint: Color32::WHITE.gamma_multiply(opacity),
        })
    }

    /// What a line of a chart shows, None if that is not available.
    fn data(&mut self, line: &ChartLine) -> Option<Data> {
        let series = line.series.unwrap_or(Series::FrameTimes);
        let limit = |clock: Clock| {
            let factor = line.factor.unwrap_or(STUTTER_FACTOR);
            Data::StutterLimit(clock, factor.clamp(1.0, 10.0))
        };
        let data = match (series, line.kind) {
            (Series::FrameTimes, LineKind::Value) => Data::Times(Clock::Present),
            (Series::FrameTimes, LineKind::Stutter) => limit(Clock::Present),
            (Series::DisplayTimes, LineKind::Value) => Data::Times(Clock::Display),
            (Series::DisplayTimes, LineKind::Stutter) => limit(Clock::Display),
            (Series::FrameRates, LineKind::Value) => Data::FrameRates,
            (Series::FramesPerSecond, LineKind::Value) => Data::CountedRates,
            _ => {
                self.notes.miss("other readings");
                return None;
            }
        };
        Some(data)
    }

    /// The value behind a key. None for one of many sensors, which is left out altogether.
    fn quantity(
        &mut self,
        key: Option<&str>,
        unit: Option<&str>,
        format: Format,
    ) -> Option<Quantity> {
        let key = key.unwrap_or_default();
        let averaged = readings::averaged(key);
        let key = averaged.unwrap_or(key);
        let reading = match readings::find(key) {
            Source::Reading(reading) => {
                self.notes.explain(reading, key.starts_with("sensor:"));
                if averaged.is_some() {
                    self.notes.remark(LATEST);
                }
                Some(reading)
            }
            Source::Absent(name) => {
                self.notes.miss(name);
                None
            }
            Source::Member(names) => {
                self.notes.leave_out(names);
                return None;
            }
        };
        let unit = match reading {
            // CapFrameX writes the unit of the sensor, too, unless the design converts the value.
            Some(Reading::Core(core)) if format.keeps_unit() => core.unit().to_owned(),
            _ => label(unit),
        };
        Some(Quantity {
            reading,
            unit,
            format,
        })
    }
}

/// What a template loses or shows in another way.
#[derive(Debug, Default)]
struct Notes {
    /// Singular and plural of what was left out, and how often.
    left_out: Vec<([&'static str; 2], usize)>,
    missing: Vec<&'static str>,
    /// Hardware whose model a tile should name.
    models: Vec<&'static str>,
    /// Values that only the newest frames give.
    recent: Vec<&'static str>,
    has_foreign_sensors: bool,
    /// Whether a value is the time since the start, which never rests.
    #[cfg(any(test, all(windows, feature = "desktop")))]
    has_clock: bool,
    /// Characters that show as squares.
    without_font: String,
    needs_shaping: bool,
    /// Anything else, in whole sentences.
    remarks: Vec<&'static str>,
}

impl Notes {
    fn leave_out(&mut self, names: [&'static str; 2]) {
        let known = self.left_out.iter().position(|(known, _)| *known == names);
        match known {
            Some(index) => self.left_out[index].1 += 1,
            None => self.left_out.push((names, 1)),
        }
    }

    fn miss(&mut self, name: &'static str) {
        add_once(&mut self.missing, name);
    }

    fn remark(&mut self, sentence: &'static str) {
        add_once(&mut self.remarks, sentence);
    }

    /// Notes what a value does not quite show as the design has it.
    fn explain(&mut self, reading: Reading, is_foreign_sensor: bool) {
        self.has_foreign_sensors |= is_foreign_sensor;
        match reading {
            #[cfg(any(test, all(windows, feature = "desktop")))]
            Reading::Elapsed => self.has_clock = true,
            Reading::GpuName => add_once(&mut self.models, "GPU"),
            Reading::CpuName => add_once(&mut self.models, "CPU"),
            Reading::P1 => add_once(&mut self.recent, "P1"),
            Reading::Low1 => add_once(&mut self.recent, "1% low"),
            Reading::Low02 => add_once(&mut self.recent, "0.2% low"),
            Reading::P02 => add_once(&mut self.recent, "P0.2"),
            Reading::Low01 => add_once(&mut self.recent, "0.1% low"),
            Reading::P01 => add_once(&mut self.recent, "P0.1"),
            Reading::Stuttering => add_once(&mut self.recent, "stuttering"),
            _ => {}
        }
    }

    fn warnings(&self, design: &Design) -> Vec<String> {
        let mut warnings = Vec::new();
        if !self.left_out.is_empty() {
            let parts: Vec<String> = self
                .left_out
                .iter()
                .map(|([one, many], count)| {
                    format!("{count} {}", if *count == 1 { one } else { many })
                })
                .collect();
            warnings.push(format!("Left out: {}.", parts.join(", ")));
        }
        if !self.missing.is_empty() {
            warnings.push(format!("No live data for: {}.", self.missing.join(", ")));
        }
        if !self.models.is_empty() {
            warnings.push(format!(
                "Model names are not available. Tiles show {} instead.",
                self.models.join(" or ")
            ));
        }
        if !self.recent.is_empty() {
            warnings.push(format!(
                "Only the most recent frames count for {}.",
                self.recent.join(" and ")
            ));
        }
        if self.has_foreign_sensors {
            warnings.push(
                "Sensors of the PC it was saved on are replaced by those of this PC.".to_owned(),
            );
        }
        warnings.extend(self.remarks.iter().map(|&remark| remark.to_owned()));
        let font = clean(
            design.theme.font_family.as_deref().unwrap_or_default(),
            MAX_LABEL,
        );
        if !font.trim().is_empty() {
            warnings.push(format!("Text uses the font of this app instead of {font}."));
        }
        if !self.without_font.is_empty() {
            warnings.push(format!(
                "No font on this PC has these characters, so they show as squares: {}",
                clean(&self.without_font, MAX_SAMPLE)
            ));
        }
        if self.needs_shaping {
            warnings.push(
                "Arabic, Hebrew and Indic text is hard to read here. Its letters stand one by one from left to right.".to_owned(),
            );
        }
        if design.full_width {
            warnings.push("The overlay keeps its width instead of spanning the screen.".to_owned());
        }
        if design.pixel_shift {
            warnings.push("The design's pixel shift is ignored. Enable pixel orbit in the overlay editor to move the window.".to_owned());
        }
        warnings
    }
}

fn add_once(names: &mut Vec<&'static str>, name: &'static str) {
    if !names.contains(&name) {
        names.push(name);
    }
}

/// Makes the cells of a row equally high and returns where the row ends.
fn level(row: &mut [Rect], top: f32) -> f32 {
    let bottom = row.iter().map(Rect::bottom).fold(top, f32::max);
    for cell in row {
        cell.set_bottom(bottom);
    }
    bottom
}

/// The room that places take together.
fn around(places: &[Rect]) -> Rect {
    places
        .iter()
        .fold(Rect::NOTHING, |all, place| all.union(*place))
}

/// The room inside the padding of a panel.
fn contents(panel: &Node, frame: Rect) -> Rect {
    let padding = Vec2::splat(number(panel.padding, 0.0, LENGTH));
    let size = (frame.size() - 2.0 * padding).max(Vec2::ZERO);
    Rect::from_min_size(frame.min + padding, size)
}

fn label_position(metric: &Node) -> LabelPosition {
    if is_blank(metric.label.as_deref()) {
        LabelPosition::Hidden
    } else {
        metric.label_position
    }
}

/// Looks the character of an icon up in the fonts of Windows.
fn symbol(icon: &Node) -> Option<Symbol> {
    let family = icon.family.as_deref();
    if family.is_some_and(|family| !ICON_FONTS.contains(&family)) {
        return None;
    }
    match icon.glyph.as_deref()? {
        "\u{E7F4}" => Some(Symbol::Monitor),
        "\u{E950}" => Some(Symbol::Chip),
        "\u{EC4A}" => Some(Symbol::Speedometer),
        _ => None,
    }
}

fn is_blank(text: Option<&str>) -> bool {
    label(text).trim().is_empty()
}

fn label(text: Option<&str>) -> String {
    clean(text.unwrap_or_default(), MAX_LABEL)
}

/// The label of a value. CapFrameX calls the placeholders of a group "C1", "C2" and so on until it
/// knows the sensors. The second one can also be another thread of the first core, so only the
/// number is right for every CPU.
fn value_label(node: &Node) -> String {
    let label = label(node.label.as_deref());
    match node.key.as_deref().and_then(readings::placeholder) {
        Some((_, place)) if label == format!("C{place}") => place.to_string(),
        _ => label,
    }
}

/// The values of an empty and of a full bar.
fn range(node: &Node) -> (f64, f64) {
    (node.min.unwrap_or(0.0), node.max.unwrap_or(100.0))
}

fn color(color: Option<Color>, default: Color32) -> Color32 {
    color.map_or(default, |color| color.0)
}

/// A number of a file, held within a range. JSON has no NaN, but it does have 1e300.
fn number(value: Option<f64>, default: f32, range: RangeInclusive<f32>) -> f32 {
    let value = value.map_or(default, |value| value as f32);
    value.clamp(*range.start(), *range.end())
}
