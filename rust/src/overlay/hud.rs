//! Arranges the readings and paints them.
//!
//! Everything is placed in units, which are logical pixels at a scale of 100 %. Text grows linearly
//! with its size, so one arrangement fits the HUD itself, its preview and the pictures of the
//! presets, each painted at a scale of its own.

use super::layout::{Arrangement, Item, Layout, Metric, RED, Rgb};
use super::paint::Painter;
use super::readout::{FRAME_TIME_S, RATES};
use super::{Readout, graph, is_frame};
use emath::{Align, GuiRounding as _, Rangef};
use epaint::{
    Color32, FontFamily, FontId, Galley, Pos2, Rect, Stroke, StrokeKind, Vec2, pos2, vec2,
};
use std::sync::Arc;

/// Between the edge of the panel and its content.
const PAD: Vec2 = vec2(12.0, 8.0);
const RADIUS: f32 = 7.0;

/// Font sizes.
const LABEL: f32 = 11.0;
const VALUE: f32 = 14.0;
const TILE_VALUE: f32 = 17.0;
const STRIP_HEADLINE: f32 = 18.0;
const HEADLINE: f32 = 30.0;
const RUN_VALUE: f32 = 12.0;
const GRAPH_LABEL: f32 = 9.0;
/// Height of digits and capitals in common interface fonts, relative to the font size.
const CAPS: f32 = 0.71;

/// Heights of the pieces.
const LINE: f32 = 19.0;
const HEADLINE_LINE: f32 = 33.0;
const RUN_LINE: f32 = 16.0;
const TILE: f32 = 43.0;
const STRIP: f32 = 30.0;

const VALUE_GAP: f32 = 10.0;
const NAME_GAP: f32 = 6.0;
const UNIT_GAP: f32 = 3.0;
const TILE_GAP: f32 = 6.0;
const TILE_PAD: f32 = 9.0;
/// Above and below the graph and the run history.
const BLOCK_GAP: f32 = 5.0;
/// On either side of a rule in the strip.
const RULE_GAP: f32 = 10.0;
/// The capture's dot with the space behind it.
const DOT: f32 = 12.0;

/// Stands in for a reading that is not available.
const MISSING: &str = "–";

impl Metric {
    /// Whether it is no single number and takes the whole width of the panel.
    fn is_block(self) -> bool {
        matches!(self, Self::Graph | Self::History)
    }

    /// Name in a line. Readings of the same device carry the same one and share the line.
    fn label(self, recording: bool, display: bool) -> &'static str {
        match self {
            Self::Fps => "Present FPS",
            Self::P1 if display => "Display P1",
            Self::P1 => "Present P1",
            Self::FrameTime => "Present time",
            Self::Graph => "",
            Self::GpuLoad | Self::GpuTemp | Self::GpuPower => "GPU",
            Self::CpuLoad => "CPU",
            Self::Capture if recording => "Recording",
            Self::Capture => "Elapsed",
            Self::Low1 if display => "Display 1% low",
            Self::Low1 => "Present 1% low",
            Self::Low01 if display => "Display 0.1% low",
            Self::Low01 => "Present 0.1% low",
            Self::Low02 if display => "Display 0.2% low",
            Self::Low02 => "Present 0.2% low",
            Self::P02 if display => "Display P0.2",
            Self::P02 => "Present P0.2",
            Self::P01 if display => "Display P0.1",
            Self::P01 => "Present P0.1",
            Self::DisplayTime => "Display interval",
            Self::CpuBusy => "CPU busy",
            Self::GpuBusy => "GPU busy",
            Self::Latency => "PC latency",
            Self::AnimationError => "Animation",
            Self::GpuClock => "GPU clock",
            Self::MemoryClock => "VRAM clock",
            Self::Vram => "VRAM",
            Self::Ram => "RAM",
            Self::GpuHotspot => "Hot spot",
            Self::VramTemp => "VRAM temp",
            Self::GpuFanRpm => "GPU fan",
            Self::GpuFanPercent => "Fan target",
            Self::VramTotal => "VRAM total",
            Self::VramLoad => "VRAM load",
            Self::RamTotal => "RAM total",
            Self::RamLoad => "RAM load",
            Self::Stuttering if display => "Display stutter",
            Self::Stuttering => "Present stutter",
            Self::CpuClock => "CPU clock",
            Self::CpuTemp => "CPU temp",
            Self::CpuPower => "CPU power",
            Self::History => "Run",
        }
    }

    /// Name where it stands on its own.
    fn caption(self, recording: bool, display: bool) -> &'static str {
        match self {
            Self::GpuLoad => "GPU load",
            Self::GpuTemp => "GPU temp",
            Self::GpuPower => "GPU power",
            Self::CpuLoad => "CPU load",
            _ => self.label(recording, display),
        }
    }

    fn unit(self) -> &'static str {
        match self {
            Self::FrameTime | Self::DisplayTime => "ms",
            Self::GpuLoad
            | Self::CpuLoad
            | Self::VramLoad
            | Self::RamLoad
            | Self::GpuFanPercent => "%",
            Self::GpuTemp | Self::GpuHotspot | Self::VramTemp => "°C",
            Self::GpuFanRpm => "RPM",
            Self::GpuPower => "W",
            Self::Fps | Self::P1 | Self::Graph | Self::Capture | Self::History => "",
            Self::Low1 | Self::Low01 | Self::Low02 | Self::P02 | Self::P01 => "",
            Self::CpuBusy => "ms",
            Self::GpuBusy => "ms",
            Self::Latency => "ms",
            Self::AnimationError => "ms",
            Self::GpuClock => "MHz",
            Self::MemoryClock => "MHz",
            Self::Vram | Self::Ram | Self::VramTotal | Self::RamTotal => "GB",
            Self::Stuttering => "%",
            Self::CpuClock => "MHz",
            Self::CpuTemp => "°C",
            Self::CpuPower => "W",
        }
    }

    /// A number as wide as the usual ones. It always gets this much room, so that the HUD keeps its
    /// size while the readings change.
    fn usual(self) -> &'static str {
        match self {
            Self::Fps | Self::P1 | Self::GpuLoad | Self::GpuPower | Self::CpuLoad => "000",
            Self::FrameTime | Self::DisplayTime => "00.0",
            Self::GpuTemp | Self::GpuHotspot | Self::VramTemp => "000",
            Self::GpuFanRpm => "0000",
            Self::GpuFanPercent | Self::RamLoad | Self::VramLoad => "000",
            Self::RamTotal | Self::VramTotal => "000.0",
            Self::Capture => "0:00",
            Self::Low1 | Self::Low01 | Self::Low02 | Self::P02 | Self::P01 => "000",
            Self::CpuBusy => "00.0",
            Self::GpuBusy => "00.0",
            Self::Latency => "00.0",
            Self::AnimationError => "-00.0",
            Self::GpuClock => "0000",
            Self::MemoryClock => "00000",
            Self::Vram => "00.0",
            Self::Ram => "00.0",
            Self::Stuttering => "00.0",
            Self::CpuClock => "0000",
            Self::CpuTemp => "00",
            Self::CpuPower => "000",
            Self::Graph | Self::History => "",
        }
    }

    fn number(self, readout: &Readout) -> Option<String> {
        let rounded = |value: Option<f64>, decimals: usize| {
            value
                .filter(|value| value.is_finite())
                .map(|value| format!("{value:.decimals$}"))
        };
        match self {
            Self::Fps => rounded(readout.fps, 0),
            Self::P1 => rounded(readout.p1, 0),
            Self::FrameTime => {
                let ms = frame_time(&readout.intervals_ms);
                rounded(ms, usize::from(ms.is_some_and(|ms| ms < 99.95)))
            }
            Self::GpuLoad => rounded(readout.gpu_pct, 0),
            Self::GpuTemp => rounded(readout.gpu_c, 0),
            Self::GpuHotspot => rounded(readout.gpu_hotspot_c, 0),
            Self::VramTemp => rounded(readout.vram_c, 0),
            Self::GpuFanRpm => rounded(readout.gpu_fan_rpm, 0),
            Self::GpuFanPercent => rounded(readout.gpu_fan_pct, 0),
            Self::VramTotal => rounded(readout.vram_total_gb, 1),
            Self::VramLoad => rounded(readout.vram_pct, 0),
            Self::RamTotal => rounded(readout.ram_total_gb, 1),
            Self::RamLoad => rounded(readout.ram_pct, 0),
            Self::GpuPower => rounded(readout.gpu_w, 0),
            Self::CpuLoad => rounded(readout.cpu_pct, 0),
            Self::Capture => Some(clock(readout.elapsed_s)),
            Self::Low1 => rounded(readout.low1_fps, 0),
            Self::Low01 => rounded(readout.low01_fps, 0),
            Self::Low02 => rounded(readout.low02_fps, 0),
            Self::P02 => rounded(readout.p02_fps, 0),
            Self::P01 => rounded(readout.p01_fps, 0),
            Self::DisplayTime => rounded(readout.display_ms, 1),
            Self::CpuBusy => rounded(readout.cpu_busy_ms, 1),
            Self::GpuBusy => rounded(readout.gpu_busy_ms, 1),
            Self::Latency => rounded(readout.latency_ms, 1),
            Self::AnimationError => rounded(readout.animation_ms, 1),
            Self::GpuClock => rounded(readout.gpu_mhz, 0),
            Self::MemoryClock => rounded(readout.gpu_memory_mhz, 0),
            Self::Vram => rounded(readout.vram_gb, 1),
            Self::Ram => rounded(readout.ram_gb, 1),
            Self::Stuttering => rounded(readout.stutter_pct, 1),
            Self::CpuClock => rounded(readout.cpu_mhz, 0),
            Self::CpuTemp => rounded(readout.cpu_c, 0),
            Self::CpuPower => rounded(readout.cpu_w, 0),
            Self::Graph => None,
            // Only for the editor's list. The HUD shows the runs themselves.
            Self::History => match readout.history.len() {
                0 => None,
                1 => Some("1 run".to_owned()),
                count => Some(format!("{count} runs")),
            },
        }
    }

    /// The reading as text, for the editor's list. The graph has none.
    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub(crate) fn reading(self, readout: &Readout) -> String {
        match (self.number(readout), self.unit()) {
            (None, _) if self == Self::Graph => String::new(),
            (None, _) => MISSING.to_owned(),
            (Some(number), "") => number,
            (Some(number), unit) => format!("{number} {unit}"),
        }
    }
}

/// The mean of the latest frames, from which the readout also takes the busy times below it.
fn frame_time(intervals_ms: &[f64]) -> Option<f64> {
    let (mut sum, mut count) = (0.0_f64, 0.0_f64);
    for ms in intervals_ms.iter().rev().filter(|ms| is_frame(**ms)) {
        sum += ms;
        count += 1.0;
        if sum >= 1000.0 * FRAME_TIME_S {
            break;
        }
    }
    (count > 0.0).then(|| sum / count)
}

fn clock(seconds: f64) -> String {
    // Anything that is not a number becomes 0 here.
    let total = seconds.clamp(0.0, 359_999.0) as u64;
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Units stand smaller beside a large number, but stay readable beside a small one.
fn unit_size(number_size: f32) -> f32 {
    (0.42 * number_size).max(10.5)
}

fn dot_room(metric: Metric) -> f32 {
    if metric == Metric::Capture { DOT } else { 0.0 }
}

#[derive(Clone, Copy)]
enum Face {
    Text,
    Numbers,
}

/// Measures text, in units.
struct Ruler<'a> {
    /// Width of a character at font size 1.
    advance: Box<dyn FnMut(Face, char) -> f32 + 'a>,
    /// Width of the widest digit at font size 1. Every digit gets it.
    digit: f32,
}

impl<'a> Ruler<'a> {
    fn new(mut advance: impl FnMut(Face, char) -> f32 + 'a) -> Self {
        let digit = ('0'..='9')
            .map(|c| advance(Face::Numbers, c))
            .fold(0.0, f32::max);
        Self {
            advance: Box::new(advance),
            digit,
        }
    }

    fn text(&mut self, text: &str, size: f32) -> f32 {
        let width: f32 = text.chars().map(|c| (self.advance)(Face::Text, c)).sum();
        size * width
    }

    fn number(&mut self, text: &str, size: f32) -> f32 {
        let mut width = 0.0;
        for c in text.chars() {
            width += if c.is_ascii_digit() {
                self.digit
            } else {
                (self.advance)(Face::Numbers, c)
            };
        }
        size * width
    }
}

/// Something to paint, in units.
enum Mark {
    /// `at` is the left end of the baseline.
    Text {
        at: Pos2,
        size: f32,
        text: &'static str,
        color: Color32,
    },
    /// `at` is the end of the baseline that `side` names.
    Number {
        at: Pos2,
        side: Align,
        size: f32,
        text: String,
        color: Color32,
    },
    Dot(Pos2),
    Rule {
        x: f32,
        y: Rangef,
    },
    Tile(Rect),
    Graph {
        rect: Rect,
        color: Color32,
    },
}

/// The readings, arranged.
pub(super) struct Hud {
    pub size: Vec2,
    /// Where each metric is, to pick it in the preview.
    pub cells: Vec<(Metric, Rect)>,
    marks: Vec<Mark>,
    numbers: FontFamily,
    digit: f32,
}

impl Hud {
    /// `None` if every metric is hidden.
    pub fn new(ctx: &Painter, layout: &Layout, readout: &Readout) -> Option<Self> {
        // Measure the whole layout with a single borrow of the fonts. Any size
        // gives the same proportions, and measuring draws no glyphs.
        const SIZE: f32 = 64.0;
        let text = FontId::proportional(SIZE);
        let numbers = FontId::new(SIZE, layout.numbers.family());
        ctx.fonts_mut(|fonts| {
            let ruler = Ruler::new(|face, c| {
                let font = match face {
                    Face::Text => &text,
                    Face::Numbers => &numbers,
                };
                fonts.glyph_width(font, c) / SIZE
            });
            Self::arrange(ruler, layout, readout)
        })
    }

    fn arrange(ruler: Ruler<'_>, layout: &Layout, readout: &Readout) -> Option<Self> {
        let items: Vec<Item> = layout
            .items
            .iter()
            .copied()
            .filter(|item| item.show)
            .collect();
        if items.is_empty() {
            return None;
        }
        let headline = items
            .iter()
            .map(|item| item.metric)
            .find(|metric| !metric.is_block())
            .filter(|_| layout.headline);
        let mut pen = Pen {
            ruler,
            layout,
            readout,
            headline,
            marks: Vec::new(),
            cells: Vec::new(),
        };
        let size = match layout.arrangement {
            Arrangement::List => pen.list(&items),
            Arrangement::Tiles => pen.tiles(&items),
            Arrangement::Strip => pen.strip(&items),
        };
        Some(Self {
            size: size.ceil(),
            cells: pen.cells,
            marks: pen.marks,
            numbers: layout.numbers.family(),
            digit: pen.ruler.digit,
        })
    }

    /// Paints the HUD with its top left corner at `origin`, a unit being `unit` points long. The
    /// graph keeps its scale between frames of the same renderer.
    pub fn paint(
        &self,
        painter: &Painter,
        origin: Pos2,
        unit: f32,
        layout: &Layout,
        readout: &Readout,
    ) {
        let pixel = 1.0 / painter.pixels_per_point();
        let place = |point: Pos2| origin + unit * point.to_vec2();
        let area = |rect: Rect| Rect::from_min_max(place(rect.min), place(rect.max));
        let quiet = layout.labels.fade(layout.text_opacity);

        painter.rect(
            area(Rect::from_min_size(Pos2::ZERO, self.size)),
            RADIUS * unit,
            layout.panel.fade(layout.panel_opacity),
            Stroke::new(
                pixel,
                Color32::WHITE.gamma_multiply(0.1 * layout.panel_opacity),
            ),
            StrokeKind::Inside,
        );

        // Text comes last, so that no outline covers a neighbor.
        let mut text = Vec::new();
        for mark in &self.marks {
            match mark {
                Mark::Text {
                    at,
                    size,
                    text: words,
                    color,
                } => {
                    let font = FontId::proportional(size * unit);
                    let galley = painter.layout_no_wrap((*words).to_owned(), font, *color);
                    text.push((stand(painter, place(*at), &galley), galley));
                }
                Mark::Number {
                    at,
                    side,
                    size,
                    text: number,
                    color,
                } => {
                    let digits = self.digits(painter, size * unit, number, *color);
                    text.extend(row(painter, place(*at), *side, digits));
                }
                Mark::Dot(center) => {
                    let center = place(*center);
                    if readout.recording {
                        painter.circle_filled(center, 3.4 * unit, RED.fade(layout.text_opacity));
                    } else {
                        painter.circle_stroke(center, 2.8 * unit, Stroke::new(1.2 * unit, quiet));
                    }
                }
                Mark::Rule { x, y } => {
                    let (top, bottom) = (place(pos2(*x, y.min)), place(pos2(*x, y.max)));
                    let stroke = Stroke::new(pixel, quiet.gamma_multiply(0.35));
                    painter.line_segment([top, bottom], stroke);
                }
                Mark::Tile(rect) => {
                    let fill = Color32::WHITE.gamma_multiply(0.05 * layout.panel_opacity);
                    painter.rect_filled(area(*rect), 5.0 * unit, fill);
                }
                Mark::Graph { rect, color } => {
                    let rect = area(*rect);
                    let frames = &readout.intervals_ms;
                    let top = graph::paint(painter, rect, unit, *color, layout, frames);
                    if let Some(top) = top
                        && rect.height() > 26.0 * unit
                    {
                        let font = FontId::proportional(GRAPH_LABEL * unit);
                        // Saved layouts can hold a ceiling such as 8.400001.
                        let top = (10.0 * f64::from(top)).round() / 10.0;
                        let galley = painter.layout_no_wrap(format!("{top} ms"), font, quiet);
                        text.push((rect.min, galley));
                    }
                }
            }
        }

        let shade = layout.shade();
        if shade != Color32::TRANSPARENT {
            let reach = (0.9 * unit).max(pixel);
            for (at, galley) in &text {
                for step in 0..8 {
                    let around = reach * Vec2::angled(std::f32::consts::FRAC_PI_4 * step as f32);
                    painter.galley_with_override_text_color(*at + around, galley.clone(), shade);
                }
            }
        }
        for (at, galley) in text {
            painter.galley(at, galley, quiet);
        }
    }

    /// Every character of a number with its width in points. Digits are equally wide in any font, so
    /// a changing one moves nothing else.
    fn digits(
        &self,
        painter: &Painter,
        size: f32,
        number: &str,
        color: Color32,
    ) -> Vec<(Arc<Galley>, f32)> {
        let font = FontId::new(size, self.numbers.clone());
        let digit = self.digit * size;
        number
            .chars()
            .map(|c| {
                let galley = painter.layout_no_wrap(c.to_string(), font.clone(), color);
                let width = if c.is_ascii_digit() {
                    digit
                } else {
                    galley.size().x
                };
                (galley, width.round_to_pixels(painter.pixels_per_point()))
            })
            .collect()
    }
}

/// Puts characters side by side on whole pixels. `at` is the end of the baseline that `side` names.
fn row(
    painter: &Painter,
    at: Pos2,
    side: Align,
    characters: Vec<(Arc<Galley>, f32)>,
) -> Vec<(Pos2, Arc<Galley>)> {
    let width: f32 = characters.iter().map(|(_, width)| width).sum();
    let start = if side == Align::Max {
        at.x - width
    } else {
        at.x
    };
    let mut x = start.round_to_pixels(painter.pixels_per_point());
    characters
        .into_iter()
        .map(|(galley, width)| {
            let inset = 0.5 * (width - galley.size().x);
            let corner = stand(painter, pos2(x + inset, at.y), &galley);
            x += width;
            (corner, galley)
        })
        .collect()
}

/// Top left corner of a text whose baseline starts at `at`.
fn stand(painter: &Painter, at: Pos2, galley: &Galley) -> Pos2 {
    let ascent = galley.rows.first().map_or(0.0, |row| {
        row.pos.y + row.glyphs.first().map_or(0.0, |glyph| glyph.pos.y)
    });
    // The ascent is a whole number of pixels, so text of any size meets on the same row of them.
    let baseline = at.y.round_to_pixels(painter.pixels_per_point());
    pos2(at.x, baseline - ascent)
}

/// [`Metric::label`] or [`Metric::caption`].
type Name = fn(Metric, bool, bool) -> &'static str;

/// Places marks. What is placed at the left returns where it ends.
struct Pen<'a> {
    ruler: Ruler<'a>,
    layout: &'a Layout,
    readout: &'a Readout,
    /// The metric to show large.
    headline: Option<Metric>,
    marks: Vec<Mark>,
    cells: Vec<(Metric, Rect)>,
}

impl Pen<'_> {
    fn is_headline(&self, item: &Item) -> bool {
        Some(item.metric) == self.headline
    }

    /// Whether an item takes the whole width of the panel.
    fn is_wide(&self, item: &Item) -> bool {
        self.is_headline(item) || item.metric.is_block()
    }

    /// One line per metric. The readings of a device share theirs.
    fn list(&mut self, items: &[Item]) -> Vec2 {
        let lines = lines(items, self.headline);
        let mut width = self.layout.width - 2.0 * PAD.x;
        for line in &lines {
            width = width.max(self.line_width(line));
        }
        let mut y = PAD.y;
        for line in lines {
            let at = pos2(PAD.x, y);
            y += match line {
                [item] if self.is_headline(item) => self.headline(*item, at, width),
                [item] if item.metric.is_block() => self.block(*item, at, width),
                _ => self.line(line, at, width),
            };
        }
        vec2(width + 2.0 * PAD.x, y + PAD.y)
    }

    fn line_width(&mut self, items: &[Item]) -> f32 {
        match items {
            [item] if self.is_headline(item) => self.headline_width(item.metric),
            [item] if item.metric.is_block() => self.block_width(item.metric),
            _ => {
                let mut width = self.name_width(Metric::label, items[0].metric, LABEL);
                for item in items {
                    width += VALUE_GAP + self.value_width(item.metric, VALUE);
                }
                width
            }
        }
    }

    /// The label at the left and the values at the right.
    fn line(&mut self, items: &[Item], at: Pos2, width: f32) -> f32 {
        let baseline = at.y + 0.5 * (LINE + CAPS * VALUE);
        let row = Rangef::new(at.y, at.y + LINE);
        self.name(Metric::label, items[0].metric, at.x, baseline, LABEL);
        let mut right = at.x + width;
        for (index, item) in items.iter().enumerate().rev() {
            let start = right - self.value_width(item.metric, VALUE);
            self.value(*item, right, Align::Max, baseline, VALUE);
            // The label belongs to the first value.
            let left = if index == 0 {
                at.x
            } else {
                start - 0.5 * VALUE_GAP
            };
            let cell = Rect::from_x_y_ranges(left..=right, row);
            self.cells.push((item.metric, cell));
            right = start - VALUE_GAP;
        }
        LINE
    }

    /// Two columns of tiles, with headline, graph and run history across both.
    fn tiles(&mut self, items: &[Item]) -> Vec2 {
        let mut width = self.layout.width - 2.0 * PAD.x;
        for item in items {
            width = width.max(if self.is_headline(item) {
                self.headline_width(item.metric)
            } else if self.is_wide(item) {
                self.block_width(item.metric)
            } else {
                let name = self.name_width(Metric::caption, item.metric, LABEL);
                let value = self.value_width(item.metric, TILE_VALUE);
                2.0 * (name.max(value) + 2.0 * TILE_PAD) + TILE_GAP
            });
        }
        let half = 0.5 * (width - TILE_GAP);
        // Tiles keep the same distance to every edge of the panel, text needs less above and below.
        let margin = |wide: bool| if wide { PAD.y } else { PAD.x };
        let mut y = margin(self.is_wide(&items[0]));
        let mut rest = items;
        loop {
            let at = pos2(PAD.x, y);
            rest = match rest {
                [] => break,
                [item, rest @ ..] if self.is_headline(item) => {
                    y += self.headline(*item, at, width);
                    rest
                }
                [item, rest @ ..] if self.is_wide(item) => {
                    y += self.block(*item, at, width);
                    rest
                }
                [left, right, rest @ ..] if !self.is_wide(right) => {
                    let size = vec2(half, TILE);
                    self.tile(*left, Rect::from_min_size(at, size));
                    let beside = at + vec2(half + TILE_GAP, 0.0);
                    self.tile(*right, Rect::from_min_size(beside, size));
                    y += TILE + TILE_GAP;
                    rest
                }
                // A tile without a neighbor takes both columns.
                [item, rest @ ..] => {
                    self.tile(*item, Rect::from_min_size(at, vec2(width, TILE)));
                    y += TILE + TILE_GAP;
                    rest
                }
            };
        }
        let last_is_wide = items.last().is_some_and(|item| self.is_wide(item));
        let below = if last_is_wide { 0.0 } else { TILE_GAP };
        vec2(width + 2.0 * PAD.x, y - below + margin(last_is_wide))
    }

    fn tile(&mut self, item: Item, rect: Rect) {
        self.marks.push(Mark::Tile(rect));
        let left = rect.left() + TILE_PAD;
        self.name(Metric::caption, item.metric, left, rect.top() + 15.5, LABEL);
        let baseline = rect.bottom() - TILE_PAD;
        self.value(item, left, Align::Min, baseline, TILE_VALUE);
        self.cells.push((item.metric, rect));
    }

    /// Everything side by side, with rules between the devices.
    fn strip(&mut self, items: &[Item]) -> Vec2 {
        let tallest = if self.headline.is_some() {
            STRIP_HEADLINE
        } else {
            VALUE
        };
        let baseline = 0.5 * (STRIP + CAPS * tallest);
        let row = Rangef::new(5.0, STRIP - 5.0);
        let mut x = PAD.x;
        for (index, line) in lines(items, None).into_iter().enumerate() {
            if index > 0 {
                self.marks.push(Mark::Rule {
                    x: x + RULE_GAP,
                    y: row.shrink(3.0),
                });
                x += 2.0 * RULE_GAP;
            }
            if line[0].metric == Metric::Graph {
                let rect = Rect::from_x_y_ranges(x..=x + self.layout.width, row);
                self.plot(line[0], rect);
                x = rect.right();
                continue;
            }
            if line[0].metric == Metric::History {
                x = self.averages(line[0], x, baseline, row);
                continue;
            }
            let mut left = x;
            x = self.strip_name(line[0].metric, x, baseline);
            for item in line {
                let size = if self.is_headline(item) {
                    STRIP_HEADLINE
                } else {
                    VALUE
                };
                let right = x + self.value_width(item.metric, size);
                self.value(*item, right, Align::Max, baseline, size);
                let cell = Rect::from_x_y_ranges(left..=right, row);
                self.cells.push((item.metric, cell));
                left = right + 0.5 * VALUE_GAP;
                x = right + VALUE_GAP;
            }
            x -= VALUE_GAP;
        }
        vec2(x + PAD.x, STRIP)
    }

    /// In a strip, "ms" says enough about the frame time and the dot about the capture.
    fn strip_name(&mut self, metric: Metric, left: f32, baseline: f32) -> f32 {
        match metric {
            Metric::FrameTime => left,
            Metric::Capture => {
                self.dot(left, baseline, VALUE);
                left + DOT
            }
            _ => {
                self.name(Metric::label, metric, left, baseline, LABEL);
                left + self.name_width(Metric::label, metric, LABEL) + NAME_GAP
            }
        }
    }

    /// The large metric. Its name takes the place of a unit it does not have.
    fn headline(&mut self, item: Item, at: Pos2, width: f32) -> f32 {
        let metric = item.metric;
        let baseline = at.y + 0.5 * (HEADLINE_LINE + CAPS * HEADLINE);
        let end = self.value(item, at.x, Align::Min, baseline, HEADLINE);
        let (left, size) = if metric.unit().is_empty() {
            (end + NAME_GAP, unit_size(HEADLINE))
        } else {
            let name = self.name_width(Metric::caption, metric, LABEL);
            (at.x + width - name, LABEL)
        };
        self.name(Metric::caption, metric, left, baseline, size);
        let cell = Rect::from_min_size(at, vec2(width, HEADLINE_LINE));
        self.cells.push((metric, cell));
        HEADLINE_LINE
    }

    fn headline_width(&mut self, metric: Metric) -> f32 {
        let (gap, size) = if metric.unit().is_empty() {
            (NAME_GAP, unit_size(HEADLINE))
        } else {
            (VALUE_GAP, LABEL)
        };
        self.value_width(metric, HEADLINE) + gap + self.name_width(Metric::caption, metric, size)
    }

    /// The graph or the run history.
    fn block(&mut self, item: Item, at: Pos2, width: f32) -> f32 {
        let at = at + vec2(0.0, BLOCK_GAP);
        let height = if item.metric == Metric::History {
            self.history(item, at, width)
        } else {
            let height = self.layout.graph.height;
            self.plot(item, Rect::from_min_size(at, vec2(width, height)));
            height
        };
        height + 2.0 * BLOCK_GAP
    }

    /// Least width of the graph, which fits any, or of the run history.
    fn block_width(&mut self, metric: Metric) -> f32 {
        if metric != Metric::History {
            return 0.0;
        }
        let mut column = self.rate_width(RUN_VALUE);
        for caption in RATES {
            column = column.max(self.ruler.text(caption, LABEL));
        }
        self.run_width() + RATES.len() as f32 * (VALUE_GAP + column)
    }

    fn plot(&mut self, item: Item, rect: Rect) {
        let color = item.tint().fade(self.layout.text_opacity);
        self.marks.push(Mark::Graph { rect, color });
        self.cells.push((item.metric, rect));
    }

    /// A line of captions and one for every run, the latest at the bottom. Runs still to come have
    /// their lines from the start, so that the HUD keeps its size.
    fn history(&mut self, item: Item, at: Pos2, width: f32) -> f32 {
        let runs = self.readout.latest_runs(self.layout.history_runs);
        let size = vec2(width, RUN_LINE * (1 + runs.len()) as f32);
        let first = at.x + self.run_width();
        let column = (at.x + width - first) / RATES.len() as f32;

        let mut baseline = at.y + 0.5 * (RUN_LINE + CAPS * RUN_VALUE);
        self.name(Metric::label, item.metric, at.x, baseline, LABEL);
        let mut right = first;
        for caption in RATES {
            right += column;
            let left = right - self.ruler.text(caption, LABEL);
            self.text(left, baseline, LABEL, caption);
        }
        for (number, rates) in runs {
            baseline += RUN_LINE;
            let run = pos2(at.x, baseline);
            let color = self.layout.labels;
            self.number(run, Align::Min, RUN_VALUE, format!("#{number}"), color);
            let mut right = first;
            for rate in rates {
                right += column;
                self.rate(item, rate, pos2(right, baseline), RUN_VALUE);
            }
        }
        self.cells
            .push((item.metric, Rect::from_min_size(at, size)));
        size.y
    }

    /// The average of every run side by side, the latest at the right. A strip has no room for the
    /// rest of the history.
    fn averages(&mut self, item: Item, left: f32, baseline: f32, row: Rangef) -> f32 {
        let width = self.rate_width(VALUE);
        let mut right = self.text(left, baseline, LABEL, "Run avg") + NAME_GAP - VALUE_GAP;
        for (_, [average, ..]) in self.readout.latest_runs(self.layout.history_runs) {
            right += VALUE_GAP + width;
            self.rate(item, average, pos2(right, baseline), VALUE);
        }
        let cell = Rect::from_x_y_ranges(left..=right, row);
        self.cells.push((item.metric, cell));
        right
    }

    /// Writes a frame rate of a run so that it ends at `at`.
    fn rate(&mut self, item: Item, rate: Option<f64>, at: Pos2, size: f32) {
        let (text, color) = match rate {
            Some(rate) => (format!("{rate:.1}"), item.tint()),
            None => (MISSING.to_owned(), self.layout.labels),
        };
        self.number(at, Align::Max, size, text, color);
    }

    /// Room for any frame rate of the runs.
    fn rate_width(&mut self, size: f32) -> f32 {
        let mut width = self.ruler.number("000.0", size);
        for (_, rates) in self.readout.latest_runs(self.layout.history_runs) {
            for rate in rates.into_iter().flatten() {
                width = width.max(self.ruler.number(&format!("{rate:.1}"), size));
            }
        }
        width
    }

    /// Room for the number of any run and for its caption.
    fn run_width(&mut self) -> f32 {
        let caption = self.name_width(Metric::label, Metric::History, LABEL);
        caption.max(self.ruler.number("#00", RUN_VALUE))
    }

    fn text(&mut self, left: f32, baseline: f32, size: f32, text: &'static str) -> f32 {
        let color = self.layout.labels.fade(self.layout.text_opacity);
        let at = pos2(left, baseline);
        self.marks.push(Mark::Text {
            at,
            size,
            text,
            color,
        });
        left + self.ruler.text(text, size)
    }

    /// `at` is the end of the baseline that `side` names.
    fn number(&mut self, at: Pos2, side: Align, size: f32, text: String, color: Rgb) {
        let color = color.fade(self.layout.text_opacity);
        self.marks.push(Mark::Number {
            at,
            side,
            size,
            text,
            color,
        });
    }

    fn dot(&mut self, left: f32, baseline: f32, size: f32) {
        let center = pos2(left + 3.4, baseline - 0.5 * CAPS * size);
        self.marks.push(Mark::Dot(center));
    }

    fn name(&mut self, name: Name, metric: Metric, left: f32, baseline: f32, size: f32) -> f32 {
        if metric == Metric::Capture {
            self.dot(left, baseline, size);
        }
        let display = self.readout.stats_timing == crate::model::Timing::Display;
        let words = name(metric, self.readout.recording, display);
        self.text(left + dot_room(metric), baseline, size, words)
    }

    /// A name can change with capture state or the timing source. Reserve
    /// both widths so a temporary reporting gap cannot resize the HUD.
    fn name_width(&mut self, name: Name, metric: Metric, size: f32) -> f32 {
        let idle = self.ruler.text(name(metric, false, false), size);
        let recording = self.ruler.text(name(metric, true, true), size);
        dot_room(metric) + idle.max(recording)
    }

    /// Writes a number with its unit so that it starts or ends at `x`.
    fn value(&mut self, item: Item, x: f32, side: Align, baseline: f32, size: f32) -> f32 {
        let (text, color) = match item.metric.number(self.readout) {
            Some(number) => (number, item.tint()),
            None => (MISSING.to_owned(), self.layout.labels),
        };
        let unit = item.metric.unit();
        let unit_width = self.unit_width(item.metric, size);
        let (at, end) = if side == Align::Max {
            (x - unit_width, x - unit_width)
        } else {
            (x, x + self.ruler.number(&text, size))
        };
        if !unit.is_empty() {
            self.text(end + UNIT_GAP, baseline, unit_size(size), unit);
        }
        self.number(pos2(at, baseline), side, size, text, color);
        end + unit_width
    }

    /// Room for a number with its unit.
    fn value_width(&mut self, metric: Metric, size: f32) -> f32 {
        let usual = self.ruler.number(metric.usual(), size);
        let number = metric.number(self.readout).unwrap_or_default();
        usual.max(self.ruler.number(&number, size)) + self.unit_width(metric, size)
    }

    fn unit_width(&mut self, metric: Metric, size: f32) -> f32 {
        match metric.unit() {
            "" => 0.0,
            unit => UNIT_GAP + self.ruler.text(unit, unit_size(size)),
        }
    }
}

/// Splits the metrics into lines. Neighbors with the same label share one, unless one of them is
/// the headline.
fn lines(items: &[Item], headline: Option<Metric>) -> Vec<&[Item]> {
    items
        .chunk_by(|a, b| {
            a.metric.label(false, false) == b.metric.label(false, false)
                && ![a.metric, b.metric].map(Some).contains(&headline)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::layout::{GraphSettings, Preset, Typeface};
    use super::*;
    use crate::model::Metrics;

    /// A font whose characters are half as wide as they are high, except for a narrow 1.
    fn arrange(layout: &Layout, readout: &Readout) -> Hud {
        let ruler = Ruler::new(|_, c| if c == '1' { 0.3 } else { 0.5 });
        Hud::arrange(ruler, layout, readout).unwrap()
    }

    /// A completed run of this many frames.
    fn run(valid: usize, avg_fps: f64) -> Metrics {
        Metrics {
            valid,
            avg_fps,
            p1_fps: 0.75 * avg_fps,
            low1_fps: 0.5 * avg_fps,
            ..Default::default()
        }
    }

    /// Shows the run history below everything else.
    fn show_history(layout: &mut Layout) {
        for item in &mut layout.items {
            item.show |= item.metric == Metric::History;
        }
    }

    fn numbers(hud: &Hud) -> Vec<&str> {
        let numbers = hud.marks.iter().filter_map(|mark| match mark {
            Mark::Number { text, .. } => Some(text.as_str()),
            _ => None,
        });
        numbers.collect()
    }

    fn names(hud: &Hud) -> Vec<&str> {
        let names = hud.marks.iter().filter_map(|mark| match mark {
            Mark::Text { text, .. } => Some(*text),
            _ => None,
        });
        names.collect()
    }

    fn readout() -> Readout {
        Readout {
            fps: Some(143.6),
            p1: Some(97.2),
            gpu_w: Some(212.4),
            gpu_c: Some(64.0),
            gpu_pct: Some(98.7),
            cpu_pct: Some(7.0),
            intervals_ms: vec![7.0; 200],
            elapsed_s: 75.0,
            recording: true,
            history: vec![run(5000, 143.6), run(90, 98.2)],
            ..Default::default()
        }
    }

    /// Every preset in every arrangement, with and without a headline and the run history.
    fn layouts() -> impl Iterator<Item = Layout> {
        let arrangements = [Arrangement::List, Arrangement::Tiles, Arrangement::Strip];
        Preset::ALL
            .into_iter()
            .flat_map(move |preset| arrangements.map(|arrangement| (preset, arrangement)))
            .flat_map(|(preset, arrangement)| {
                [true, false].map(|headline| {
                    let mut layout = Layout::default();
                    preset.apply(&mut layout);
                    layout.arrangement = arrangement;
                    layout.headline = headline;
                    layout
                })
            })
            .flat_map(|layout| {
                let mut with_history = layout.clone();
                show_history(&mut with_history);
                [layout, with_history]
            })
    }

    #[test]
    fn readings_are_short_and_missing_ones_are_not_zero() {
        let full = Readout {
            low1_fps: Some(95.),
            low01_fps: Some(71.),
            cpu_busy_ms: Some(3.7),
            gpu_busy_ms: Some(6.9),
            latency_ms: Some(13.5),
            animation_ms: Some(-1.4),
            gpu_mhz: Some(2500.),
            gpu_memory_mhz: Some(10100.),
            vram_gb: Some(11.5),
            ram_gb: Some(22.1),
            stutter_pct: Some(2.4),
            cpu_mhz: Some(4500.),
            cpu_c: Some(56.),
            cpu_w: Some(89.),
            gpu_hotspot_c: Some(78.),
            vram_c: Some(70.),
            gpu_fan_rpm: Some(0.),
            gpu_fan_pct: Some(0.),
            vram_total_gb: Some(24.),
            vram_pct: Some(48.),
            ram_total_gb: Some(64.),
            ram_pct: Some(35.),
            display_ms: Some(5.34),
            low02_fps: Some(79.),
            p02_fps: Some(84.),
            p01_fps: Some(74.),
            ..readout()
        };
        let text = Metric::ALL.map(|metric| metric.reading(&full));
        assert_eq!(
            text,
            [
                "144",
                "97",
                "7.0 ms",
                "",
                "99 %",
                "64 °C",
                "212 W",
                "7 %",
                "1:15",
                "95",
                "71",
                "3.7 ms",
                "6.9 ms",
                "13.5 ms",
                "-1.4 ms",
                "2500 MHz",
                "10100 MHz",
                "11.5 GB",
                "22.1 GB",
                "2.4 %",
                "4500 MHz",
                "56 °C",
                "89 W",
                "2 runs",
                "78 °C",
                "70 °C",
                "0 RPM",
                "0 %",
                "24.0 GB",
                "48 %",
                "64.0 GB",
                "35 %",
                "74",
                "84",
                "79",
                "5.3 ms"
            ]
        );

        let empty = Readout {
            gpu_c: Some(f64::NAN),
            ..Default::default()
        };
        let text = Metric::ALL.map(|metric| metric.reading(&empty));
        assert_eq!(&text[..9], ["–", "–", "–", "", "–", "–", "–", "–", "0:00"]);
        assert!(text[9..].iter().all(|value| value == "–"));
    }

    #[test]
    fn the_frame_time_is_the_mean_of_the_latest_frames() {
        let mut intervals = vec![50.0; 100];
        intervals.extend([10.0; 100]);
        assert_eq!(frame_time(&intervals), Some(10.0));
        assert_eq!(frame_time(&[f64::NAN, 8.0, -1.0, 12.0, 0.0]), Some(10.0));
        assert_eq!(frame_time(&[f64::INFINITY]), None);

        let slow = Readout {
            intervals_ms: vec![250.4],
            ..Default::default()
        };
        assert_eq!(Metric::FrameTime.reading(&slow), "250 ms");
    }

    #[test]
    fn the_clock_adds_hours_only_when_there_are_some() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(59.99), "0:59");
        assert_eq!(clock(600.0), "10:00");
        assert_eq!(clock(3725.0), "1:02:05");
        assert_eq!(clock(-3.0), "0:00");
        assert_eq!(clock(f64::NAN), "0:00");
    }

    #[test]
    fn every_shown_metric_has_a_cell_of_its_own_inside_the_panel() {
        for layout in layouts() {
            let hud = arrange(&layout, &readout());
            let panel = Rect::from_min_size(Pos2::ZERO, hud.size);
            for metric in Metric::ALL {
                let count = hud.cells.iter().filter(|cell| cell.0 == metric).count();
                assert_eq!(count, usize::from(layout.shows(metric)), "{metric:?}");
            }
            for (index, (metric, cell)) in hud.cells.iter().enumerate() {
                assert!(cell.is_positive(), "{metric:?} {cell:?}");
                assert!(panel.contains_rect(*cell), "{metric:?} {cell:?} {panel:?}");
                for (other, beside) in &hud.cells[index + 1..] {
                    let shared = cell.intersect(*beside);
                    assert!(!shared.is_positive(), "{metric:?} {other:?} {shared:?}");
                }
            }
        }
    }

    #[test]
    fn numbers_and_names_never_overlap() {
        let ruler = |text: &str, size: f32| 0.5 * size * text.chars().count() as f32;
        for layout in layouts() {
            let hud = arrange(&layout, &readout());
            let boxes: Vec<Rect> = hud
                .marks
                .iter()
                .filter_map(|mark| {
                    let (at, side, width, size) = match mark {
                        Mark::Text { at, size, text, .. } => {
                            (*at, Align::Min, ruler(text, *size), *size)
                        }
                        Mark::Number {
                            at,
                            side,
                            size,
                            text,
                            ..
                        } => (*at, *side, ruler(text, *size), *size),
                        _ => return None,
                    };
                    let left = if side == Align::Max {
                        at.x - width
                    } else {
                        at.x
                    };
                    let caps = Rangef::new(at.y - CAPS * size, at.y);
                    Some(Rect::from_x_y_ranges(left..=left + width, caps))
                })
                .collect();
            for (index, text) in boxes.iter().enumerate() {
                for other in &boxes[index + 1..] {
                    let shared = text.intersect(*other);
                    let apart = shared.width() < 0.01 || shared.height() < 0.01;
                    assert!(apart, "{layout:?}: {text:?} {other:?}");
                }
            }
        }
    }

    #[test]
    fn a_change_of_timing_labels_the_lows_but_keeps_the_present_headline() {
        let present = readout();
        let display = Readout {
            stats_timing: crate::model::Timing::Display,
            ..present.clone()
        };
        for arrangement in [Arrangement::List, Arrangement::Tiles, Arrangement::Strip] {
            let mut layout = Layout::default();
            Preset::Essentials.apply(&mut layout);
            layout.arrangement = arrangement;
            let before = arrange(&layout, &present);
            let after = arrange(&layout, &display);
            assert_eq!(before.size, after.size);
            assert!(names(&before).contains(&"Present P1"));
            assert!(names(&after).contains(&"Display P1"));
            assert!(names(&after).contains(&"Present FPS"));
        }
    }

    #[test]
    fn the_hud_keeps_its_size_while_readings_change() {
        let other = Readout {
            fps: Some(61.0),
            p1: None,
            gpu_w: Some(9.0),
            gpu_c: None,
            gpu_pct: Some(100.0),
            cpu_pct: Some(11.0),
            intervals_ms: vec![16.4; 50],
            elapsed_s: 5.0,
            recording: false,
            ..Default::default()
        };
        // Neither the first run of a series nor the tenth changes the size of its history.
        let long = Readout {
            history: vec![run(90, 61.0); 10],
            ..other.clone()
        };
        for layout in layouts() {
            let size = arrange(&layout, &readout()).size;
            assert_eq!(arrange(&layout, &other).size, size, "{layout:?}");
            assert_eq!(arrange(&layout, &long).size, size, "{layout:?}");
        }
        // A number that needs more room gets it.
        let mut layout = Layout::default();
        Preset::Minimal.apply(&mut layout);
        let fast = Readout {
            fps: Some(12_345.0),
            ..Default::default()
        };
        let usual = arrange(&layout, &readout()).size;
        assert!(arrange(&layout, &fast).size.x > usual.x);
    }

    #[test]
    fn the_readings_of_a_device_share_a_line() {
        let mut layout = Layout::default();
        Preset::Compact.apply(&mut layout);
        let items: Vec<Item> = layout.items.iter().copied().filter(|i| i.show).collect();
        let sizes = |headline| -> Vec<usize> {
            let lines = lines(&items, headline);
            lines.iter().map(|line| line.len()).collect()
        };
        assert_eq!(sizes(None), [1, 1, 1, 3, 1]);
        assert_eq!(sizes(Some(Metric::GpuTemp)), [1, 1, 1, 1, 1, 1, 1]);
    }

    #[test]
    fn the_run_history_is_a_table_with_a_line_per_run() {
        let mut layout = Layout::default();
        for item in &mut layout.items {
            item.show = item.metric == Metric::History;
        }
        for arrangement in [Arrangement::List, Arrangement::Tiles] {
            layout.arrangement = arrangement;
            let hud = arrange(&layout, &readout());
            assert_eq!(names(&hud), ["Run", "Avg FPS", "P1", "1% low"]);
            // The second run is too short for percentiles and the third one is still to come.
            let expected = [
                ["#1", "143.6", "107.7", "71.8"],
                ["#2", "98.2", MISSING, MISSING],
                ["#3", MISSING, MISSING, MISSING],
            ];
            assert_eq!(numbers(&hud), expected.concat());
        }
    }

    #[test]
    fn a_strip_shows_the_averages_of_the_latest_runs() {
        let mut layout = Layout::default();
        show_history(&mut layout);
        layout.arrangement = Arrangement::Strip;
        let rates = [70.0, 80.0, 90.0, 100.0];
        let full = Readout {
            history: rates.map(|fps| run(2000, fps)).to_vec(),
            ..readout()
        };
        let averages = ["80.0", "90.0", "100.0"];
        for runs in [1, 3] {
            layout.history_runs = runs;
            let hud = arrange(&layout, &full);
            let expected = [&["144", "97", "7.0"][..], &averages[3 - runs..]].concat();
            assert_eq!(numbers(&hud), expected);
            assert_eq!(names(&hud).last(), Some(&"Run avg"));
        }
    }

    #[test]
    fn more_runs_and_higher_rates_make_the_run_history_larger() {
        let mut layout = Layout::default();
        show_history(&mut layout);
        let size = arrange(&layout, &readout()).size;
        layout.history_runs += 2;
        let taller = arrange(&layout, &readout()).size;
        assert_eq!(taller - size, vec2(0.0, 2.0 * RUN_LINE));

        let mut fast = readout();
        fast.history.push(run(5000, 1_234_567.8));
        assert!(arrange(&layout, &fast).size.x > size.x);
    }

    #[test]
    fn the_first_metric_beside_the_graph_is_the_headline() {
        let mut layout = Layout::default();
        show_history(&mut layout);
        layout.move_to(Metric::Graph, Metric::Fps);
        layout.move_to(Metric::History, Metric::Graph);
        let hud = arrange(&layout, &readout());
        let large: Vec<&str> = hud
            .marks
            .iter()
            .filter_map(|mark| match mark {
                Mark::Number { size, text, .. } if *size == HEADLINE => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(large, ["144"]);
    }

    #[test]
    fn a_wider_panel_and_a_higher_graph_grow_the_hud() {
        let layout = Layout::default();
        let size = arrange(&layout, &readout()).size;
        let larger = Layout {
            width: layout.width + 50.0,
            graph: GraphSettings {
                height: layout.graph.height + 30.0,
                ..layout.graph
            },
            ..layout
        };
        let grown = arrange(&larger, &readout()).size;
        assert_eq!(grown - size, vec2(50.0, 30.0));
    }

    #[test]
    fn nothing_to_show_is_no_hud() {
        let mut layout = Layout::default();
        for item in &mut layout.items {
            item.show = false;
        }
        let ruler = Ruler::new(|_, _| 0.5);
        assert!(Hud::arrange(ruler, &layout, &readout()).is_none());
    }

    #[test]
    fn a_fixed_ceiling_shows_with_one_decimal_at_most() {
        let board = crate::overlay::paint::Artboard::default();
        let label = |ceiling_ms: f32| {
            let mut layout = Layout::default();
            layout.graph.ceiling_ms = Some(ceiling_ms);
            let frame = board.draw(1.0, Rect::EVERYTHING, |painter| {
                let readout = readout();
                let hud = Hud::new(painter, &layout, &readout).unwrap();
                hud.paint(painter, Pos2::ZERO, 1.0, &layout, &readout);
            });
            let texts = frame.shapes.iter().filter_map(|clipped| {
                if let epaint::Shape::Text(text) = &clipped.shape {
                    Some(text.galley.text().to_owned())
                } else {
                    None
                }
            });
            texts
                .filter(|text| text.ends_with(" ms"))
                .collect::<Vec<_>>()
        };
        // The first two are what the slider saved for 8.4 and 13.9 ms.
        assert_eq!(label(8.400001), ["8.4 ms"]);
        assert_eq!(label(13.900001), ["13.9 ms"]);
        assert_eq!(label(33.0), ["33 ms"]);
    }

    #[test]
    fn digits_are_equally_wide_in_every_font() {
        let board = crate::overlay::paint::Artboard::default();
        board.draw(1.0, Rect::EVERYTHING, |painter| {
            for typeface in [Typeface::Interface, Typeface::Monospace] {
                let layout = Layout {
                    numbers: typeface,
                    ..Default::default()
                };
                let hud = Hud::new(painter, &layout, &readout()).unwrap();
                let ends = |number: &str| {
                    let digits = hud.digits(painter, 14.0, number, Color32::WHITE);
                    digits.iter().map(|(_, width)| width).sum::<f32>()
                };
                assert_eq!(ends("111"), ends("888"));
            }
        });
    }
}
