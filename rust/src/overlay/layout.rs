//! What the HUD shows, how it looks and where it sits.

use super::monitors::Choice;
use super::orbit::PixelOrbit;
#[cfg(any(test, all(windows, feature = "desktop")))]
use emath::{Pos2, Vec2, vec2};
use epaint::{Color32, FontFamily};
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

pub(crate) const MINT: Rgb = Rgb([0x54, 0xE0, 0xB1]);
pub(crate) const LAVENDER: Rgb = Rgb([0xA5, 0x99, 0xFF]);
/// Labels and everything else that stands back.
pub(crate) const SLATE: Rgb = Rgb([0x98, 0xAA, 0xBF]);
pub(crate) const SNOW: Rgb = Rgb([0xEF, 0xF4, 0xFA]);
pub(crate) const INK: Rgb = Rgb([0x0D, 0x11, 0x18]);
/// A running capture.
pub(crate) const RED: Rgb = Rgb([0xFF, 0x7F, 0x83]);

pub(crate) const SCALE: RangeInclusive<f32> = 0.5..=3.0;
pub(crate) const WIDTH: RangeInclusive<f32> = 60.0..=480.0;
pub(crate) const PANEL_OPACITY: RangeInclusive<f32> = 0.0..=1.0;
pub(crate) const TEXT_OPACITY: RangeInclusive<f32> = 0.3..=1.0;
pub(crate) const GRAPH_HEIGHT: RangeInclusive<f32> = 16.0..=120.0;
pub(crate) const GRAPH_FRAMES: RangeInclusive<usize> = 30..=240;
pub(crate) const GRAPH_CEILING_MS: RangeInclusive<f32> = 4.0..=200.0;
pub(crate) const TARGET_FPS: RangeInclusive<f32> = 15.0..=500.0;
pub(crate) const HISTORY_RUNS: RangeInclusive<usize> = 1..=10;
/// The largest offset, either way.
pub(crate) const OFFSET: f32 = 4000.0;

/// An opaque color, `"#54E0B1"` in the settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct Rgb(pub [u8; 3]);

impl Rgb {
    /// The color at an opacity between 0 and 1.
    pub fn fade(self, opacity: f32) -> Color32 {
        Color32::from(self).gamma_multiply(opacity)
    }
}

impl From<Rgb> for Color32 {
    fn from(Rgb([r, g, b]): Rgb) -> Self {
        Self::from_rgb(r, g, b)
    }
}

impl From<Rgb> for String {
    fn from(Rgb([r, g, b]): Rgb) -> Self {
        format!("#{r:02X}{g:02X}{b:02X}")
    }
}

impl TryFrom<String> for Rgb {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.strip_prefix('#')
            .filter(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .map(|value| {
                let [_, r, g, b] = value.to_be_bytes();
                Self([r, g, b])
            })
            .ok_or_else(|| format!("{text:?} is not a color like \"#54E0B1\""))
    }
}

/// Something the HUD can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Metric {
    Fps,
    P1,
    FrameTime,
    Graph,
    GpuLoad,
    GpuTemp,
    GpuPower,
    CpuLoad,
    Capture,
    Low1,
    Low01,
    CpuBusy,
    GpuBusy,
    Latency,
    AnimationError,
    GpuClock,
    MemoryClock,
    Vram,
    Ram,
    Stuttering,
    CpuClock,
    CpuTemp,
    CpuPower,
    /// The completed runs of a benchmark, in a table.
    History,
    GpuHotspot,
    VramTemp,
    GpuFanRpm,
    GpuFanPercent,
    VramTotal,
    VramLoad,
    RamTotal,
    RamLoad,
    P01,
    P02,
    Low02,
    DisplayTime,
}

impl Metric {
    pub const ALL: [Self; 36] = [
        Self::Fps,
        Self::P1,
        Self::FrameTime,
        Self::Graph,
        Self::GpuLoad,
        Self::GpuTemp,
        Self::GpuPower,
        Self::CpuLoad,
        Self::Capture,
        Self::Low1,
        Self::Low01,
        Self::CpuBusy,
        Self::GpuBusy,
        Self::Latency,
        Self::AnimationError,
        Self::GpuClock,
        Self::MemoryClock,
        Self::Vram,
        Self::Ram,
        Self::Stuttering,
        Self::CpuClock,
        Self::CpuTemp,
        Self::CpuPower,
        Self::History,
        Self::GpuHotspot,
        Self::VramTemp,
        Self::GpuFanRpm,
        Self::GpuFanPercent,
        Self::VramTotal,
        Self::VramLoad,
        Self::RamTotal,
        Self::RamLoad,
        Self::P01,
        Self::P02,
        Self::Low02,
        Self::DisplayTime,
    ];

    /// Name in the editor.
    #[cfg(all(windows, feature = "desktop"))]
    pub fn name(self) -> &'static str {
        match self {
            Self::Fps => "Frame rate",
            Self::P1 => "P1 frame rate",
            Self::FrameTime => "Frame time",
            Self::Graph => "Frame time graph",
            Self::GpuLoad => "GPU load",
            Self::GpuTemp => "GPU temperature",
            Self::GpuPower => "GPU power",
            Self::CpuLoad => "CPU load",
            Self::Capture => "Capture timer",
            Self::Low1 => "1% low average",
            Self::Low01 => "0.1% low average",
            Self::CpuBusy => "CPU busy time",
            Self::GpuBusy => "GPU busy time",
            Self::Latency => "Instrumented PC latency",
            Self::AnimationError => "Animation error",
            Self::GpuClock => "GPU core clock",
            Self::MemoryClock => "GPU memory clock",
            Self::Vram => "GPU memory used",
            Self::Ram => "System memory used",
            Self::Stuttering => "Stutter time",
            Self::CpuClock => "CPU clock",
            Self::CpuTemp => "CPU package temperature",
            Self::CpuPower => "CPU package power",
            Self::History => "Run history",
            Self::GpuHotspot => "GPU hot spot",
            Self::VramTemp => "GPU memory temperature",
            Self::GpuFanRpm => "GPU fan speed",
            Self::GpuFanPercent => "GPU fan target",
            Self::VramTotal => "GPU memory capacity",
            Self::VramLoad => "GPU memory load",
            Self::RamTotal => "System memory capacity",
            Self::RamLoad => "System memory load",
            Self::P01 => "P0.1 frame rate",
            Self::P02 => "P0.2 frame rate",
            Self::Low02 => "0.2% low average",
            Self::DisplayTime => "Mean display interval",
        }
    }

    /// Color until the user picks another one.
    pub fn color(self) -> Rgb {
        match self {
            Self::Fps | Self::Graph => MINT,
            Self::P1 | Self::FrameTime | Self::Capture | Self::History => SNOW,
            Self::Low1 | Self::Low01 | Self::Low02 | Self::Stuttering => MINT,
            Self::P01 | Self::P02 | Self::DisplayTime => SNOW,
            _ => LAVENDER,
        }
    }
}

/// A metric at its place in the order of the HUD.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Item {
    pub metric: Metric,
    #[serde(default)]
    pub show: bool,
    /// `None` is [`Metric::color`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Rgb>,
}

impl Item {
    fn hidden(metric: Metric) -> Self {
        Self {
            metric,
            show: false,
            color: None,
        }
    }

    pub fn tint(self) -> Rgb {
        self.color.unwrap_or(self.metric.color())
    }
}

/// Where on the screen the HUD hangs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Anchor {
    #[default]
    TopLeft,
    Top,
    TopRight,
    BottomLeft,
    Bottom,
    BottomRight,
}

#[cfg(any(test, all(windows, feature = "desktop")))]
impl Anchor {
    pub const ALL: [Self; 6] = [
        Self::TopLeft,
        Self::Top,
        Self::TopRight,
        Self::BottomLeft,
        Self::Bottom,
        Self::BottomRight,
    ];

    #[cfg(all(windows, feature = "desktop"))]
    pub fn name(self) -> &'static str {
        match self {
            Self::TopLeft => "Top left",
            Self::Top => "Top center",
            Self::TopRight => "Top right",
            Self::BottomLeft => "Bottom left",
            Self::Bottom => "Bottom center",
            Self::BottomRight => "Bottom right",
        }
    }

    pub fn is_centered(self) -> bool {
        matches!(self, Self::Top | Self::Bottom)
    }

    /// Its place on the screen: 0 is the left or top edge, 1 the right or bottom one.
    pub fn factor(self) -> Vec2 {
        match self {
            Self::TopLeft => vec2(0.0, 0.0),
            Self::Top => vec2(0.5, 0.0),
            Self::TopRight => vec2(1.0, 0.0),
            Self::BottomLeft => vec2(0.0, 1.0),
            Self::Bottom => vec2(0.5, 1.0),
            Self::BottomRight => vec2(1.0, 1.0),
        }
    }

    /// The way that leads away from the anchor's edges: 1 is right or down, -1 is left or up. A
    /// centered anchor leads to the right.
    pub fn inward(self) -> Vec2 {
        let way = |factor: f32| if factor == 1.0 { -1.0 } else { 1.0 };
        let factor = self.factor();
        vec2(way(factor.x), way(factor.y))
    }

    /// The top left corner of a HUD of this size. The offset leads away from the anchor's edges, and
    /// to the right from a centered anchor. The HUD never leaves the screen.
    pub fn place(self, offset: Vec2, size: Vec2, screen: Vec2) -> Pos2 {
        let room = (screen - size).max(Vec2::ZERO);
        let corner = self.factor() * room + self.inward() * offset;
        corner.clamp(Vec2::ZERO, room).to_pos2()
    }

    /// How far a HUD whose top left corner is at `corner` can go [`Self::inward`] before it leaves
    /// the screen.
    pub fn room(self, corner: Pos2, size: Vec2, screen: Vec2) -> Vec2 {
        let ahead = (screen - size).max(Vec2::ZERO) - corner.to_vec2();
        let inward = self.inward();
        vec2(
            if inward.x > 0.0 { ahead.x } else { corner.x },
            if inward.y > 0.0 { ahead.y } else { corner.y },
        )
    }

    /// The anchor next to a HUD whose top left corner is at `corner`, and its offset from there.
    /// [`Self::place`] leads back to the same corner.
    pub fn nearest(corner: Pos2, size: Vec2, screen: Vec2) -> (Self, Vec2) {
        let room = (screen - size).max(Vec2::ZERO);
        let corner = corner.to_vec2().clamp(Vec2::ZERO, room);
        let center = corner + 0.5 * size;
        let (at_top, at_bottom, x) = if center.x < screen.x / 3.0 {
            (Self::TopLeft, Self::BottomLeft, corner.x)
        } else if center.x > screen.x * 2.0 / 3.0 {
            (Self::TopRight, Self::BottomRight, room.x - corner.x)
        } else {
            (Self::Top, Self::Bottom, corner.x - 0.5 * room.x)
        };
        if center.y > 0.5 * screen.y {
            (at_bottom, vec2(x, room.y - corner.y))
        } else {
            (at_top, vec2(x, corner.y))
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Arrangement {
    /// One line per metric; the readings of a device share one.
    #[default]
    List,
    /// Two columns of tiles.
    Tiles,
    /// Everything in a single line.
    Strip,
}

/// The font the numbers are written in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Typeface {
    #[default]
    Interface,
    Monospace,
}

impl Typeface {
    pub fn family(self) -> FontFamily {
        match self {
            Self::Interface => FontFamily::Proportional,
            Self::Monospace => FontFamily::Monospace,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GraphStyle {
    Line,
    #[default]
    Area,
    Bars,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct GraphSettings {
    pub style: GraphStyle,
    /// Not used in a strip, which has a height of its own.
    pub height: f32,
    /// How many frames fit into the graph.
    pub frames: usize,
    /// Top of the scale. `None` follows the frames.
    pub ceiling_ms: Option<f32>,
    /// Marks the frame time of this frame rate.
    pub target_fps: Option<f32>,
}

impl Default for GraphSettings {
    fn default() -> Self {
        Self {
            style: GraphStyle::Area,
            height: 40.0,
            frames: 240,
            ceiling_ms: None,
            target_fps: None,
        }
    }
}

/// Everything about the HUD except whether it is on. The overlay studio changes it.
///
/// Lengths are logical pixels: at a scale of 100 %, a HUD 200 wide takes 300 physical pixels on a
/// monitor set to 150 %. Only the pixel orbit counts physical ones. A setting missing from a file
/// takes its standard value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    /// The monitor the HUD is on. `None` is the main one, whichever that is, and is written out as
    /// well: the desktop merges a layout into its settings file, where the last choice would stay.
    pub(crate) monitor: Option<Choice>,
    pub(crate) anchor: Anchor,
    /// Distance from the anchor's edges. The pixel orbit only adds to it.
    pub(crate) offset: [f32; 2],
    pub(crate) pixel_orbit: PixelOrbit,
    pub(crate) scale: f32,
    pub(crate) arrangement: Arrangement,
    /// Least width of the panel. In a strip, the width of the graph.
    pub(crate) width: f32,
    /// Shows the first metric large.
    pub(crate) headline: bool,
    pub(crate) items: Vec<Item>,
    pub(crate) graph: GraphSettings,
    /// How many runs the run history has room for.
    pub(crate) history_runs: usize,
    pub(crate) panel: Rgb,
    pub(crate) panel_opacity: f32,
    pub(crate) labels: Rgb,
    pub(crate) text_opacity: f32,
    pub(crate) numbers: Typeface,
}

impl Default for Layout {
    fn default() -> Self {
        let mut layout = Self {
            monitor: None,
            anchor: Anchor::TopLeft,
            offset: [16.0, 16.0],
            pixel_orbit: PixelOrbit::default(),
            scale: 1.0,
            arrangement: Arrangement::List,
            width: 200.0,
            headline: true,
            items: Metric::ALL.map(Item::hidden).to_vec(),
            graph: GraphSettings::default(),
            history_runs: 3,
            panel: INK,
            panel_opacity: 0.84,
            labels: SLATE,
            text_opacity: 1.0,
            numbers: Typeface::Interface,
        };
        Preset::Essentials.apply(&mut layout);
        layout
    }
}

impl Layout {
    /// Used for a new desktop profile only. Layouts without an explicit item
    /// tint must still resolve to the same colors they had when exported.
    #[cfg(all(windows, feature = "desktop"))]
    pub(crate) fn graphite() -> Self {
        let mut layout = Self::default();
        Scheme::Graphite.apply(&mut layout);
        layout
    }

    /// The layout with every value in its range and every metric in it once, whatever a settings
    /// file held.
    pub(crate) fn normalized(&self) -> Self {
        let standard = Self::default();
        let mut items: Vec<Item> = Vec::with_capacity(Metric::ALL.len());
        for item in self
            .items
            .iter()
            .copied()
            .chain(Metric::ALL.map(Item::hidden))
        {
            if !items.iter().any(|known| known.metric == item.metric) {
                items.push(item);
            }
        }
        let graph = GraphSettings {
            style: self.graph.style,
            height: within(self.graph.height, GRAPH_HEIGHT, standard.graph.height),
            frames: self
                .graph
                .frames
                .clamp(*GRAPH_FRAMES.start(), *GRAPH_FRAMES.end()),
            ceiling_ms: self
                .graph
                .ceiling_ms
                .map(|ms| within(ms, GRAPH_CEILING_MS, 33.0)),
            target_fps: self
                .graph
                .target_fps
                .map(|fps| within(fps, TARGET_FPS, 60.0)),
        };
        Self {
            monitor: self.monitor.as_ref().and_then(Choice::normalized),
            offset: self.offset.map(|x| within(x, -OFFSET..=OFFSET, 0.0)),
            pixel_orbit: self.pixel_orbit.normalized(),
            scale: within(self.scale, SCALE, standard.scale),
            width: within(self.width, WIDTH, standard.width),
            items,
            graph,
            history_runs: self
                .history_runs
                .clamp(*HISTORY_RUNS.start(), *HISTORY_RUNS.end()),
            panel_opacity: within(self.panel_opacity, PANEL_OPACITY, standard.panel_opacity),
            text_opacity: within(self.text_opacity, TEXT_OPACITY, standard.text_opacity),
            ..self.clone()
        }
    }

    /// Leaves the HUD on the monitor it has in `current`. A layout from a file does not name one.
    pub fn keep_monitor(&mut self, current: &Self) {
        self.monitor.clone_from(&current.monitor);
    }

    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub(crate) fn shows(&self, metric: Metric) -> bool {
        self.items
            .iter()
            .any(|item| item.show && item.metric == metric)
    }

    /// Moves the item at `from` to `to`. Those in between move over.
    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub(crate) fn shift(&mut self, from: usize, to: usize) {
        let item = self.items.remove(from);
        self.items.insert(to, item);
    }

    /// Moves `metric` to where `place` is.
    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub(crate) fn move_to(&mut self, metric: Metric, place: Metric) {
        let index = |metric| self.items.iter().position(|item| item.metric == metric);
        if let (Some(from), Some(to)) = (index(metric), index(place)) {
            self.shift(from, to);
        }
    }

    /// Hangs the HUD somewhere else at the same distance from the edges, or centered.
    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub(crate) fn hang_at(&mut self, anchor: Anchor) {
        if anchor.is_centered() != self.anchor.is_centered() {
            self.offset[0] = if anchor.is_centered() {
                0.0
            } else {
                self.offset[1]
            };
        }
        self.anchor = anchor;
    }

    /// Outline of text and lines. Light text needs something dark around it once the panel fades.
    pub(crate) fn shade(&self) -> Color32 {
        let strength = (1.0 - self.panel_opacity / 0.6).max(0.0);
        Color32::BLACK.gamma_multiply(0.7 * strength * self.text_opacity)
    }
}

fn within(value: f32, range: RangeInclusive<f32>, standard: f32) -> f32 {
    if value.is_finite() {
        value.clamp(*range.start(), *range.end())
    } else {
        standard
    }
}

/// Geometry, opacity, display selection and custom ordering are independent of color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(any(test, all(windows, feature = "desktop")))]
pub(crate) enum Scheme {
    Graphite,
    Classic,
}

#[cfg(any(test, all(windows, feature = "desktop")))]
impl Scheme {
    pub fn apply(self, layout: &mut Layout) {
        let (background, labels) = match self {
            Self::Graphite => (Rgb([23, 25, 28]), Rgb([182, 186, 191])),
            Self::Classic => (INK, SLATE),
        };
        layout.panel = background;
        layout.labels = labels;
        for item in &mut layout.items {
            item.color = match self {
                Self::Graphite => Some(Rgb([255; 3])),
                Self::Classic => None,
            };
        }
    }
}

/// A starting point: which metrics the HUD shows and how it arranges them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
// The SDK defaults to Essentials and loads other arrangements from profiles.
// The built-in preset picker is part of the desktop editor.
#[cfg_attr(not(any(test, all(windows, feature = "desktop"))), allow(dead_code))]
pub(crate) enum Preset {
    Essentials,
    Minimal,
    Compact,
    Benchmark,
    Strip,
}

impl Preset {
    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub const ALL: [Self; 5] = [
        Self::Essentials,
        Self::Minimal,
        Self::Compact,
        Self::Benchmark,
        Self::Strip,
    ];

    #[cfg(all(windows, feature = "desktop"))]
    pub fn name(self) -> &'static str {
        match self {
            Self::Essentials => "Essentials",
            Self::Minimal => "Minimal",
            Self::Compact => "Compact",
            Self::Benchmark => "Benchmark",
            Self::Strip => "Strip",
        }
    }

    #[cfg(all(windows, feature = "desktop"))]
    pub fn hint(self) -> &'static str {
        match self {
            Self::Essentials => "Frame rate, P1 and frame time over a graph",
            Self::Minimal => "The frame rate alone",
            Self::Compact => "Frame rates, GPU and CPU in a few short lines",
            Self::Benchmark => "Every reading in tiles, with graph and capture timer",
            Self::Strip => "Everything in one line along an edge of the screen",
        }
    }

    fn metrics(self) -> &'static [Metric] {
        use Metric::{Capture, CpuLoad, Fps, FrameTime, GpuLoad, GpuPower, GpuTemp, Graph, P1};
        match self {
            Self::Essentials => &[Fps, P1, FrameTime, Graph],
            Self::Minimal => &[Fps],
            Self::Compact => &[Fps, P1, FrameTime, GpuLoad, GpuTemp, GpuPower, CpuLoad],
            Self::Benchmark => &[
                Fps, Graph, P1, FrameTime, GpuLoad, GpuTemp, GpuPower, CpuLoad, Capture,
            ],
            Self::Strip => &[
                Fps, P1, FrameTime, Graph, GpuLoad, GpuTemp, GpuPower, CpuLoad,
            ],
        }
    }

    /// Position, scale, colors and the settings of graph and run history stay as they are.
    pub fn apply(self, layout: &mut Layout) {
        (layout.arrangement, layout.headline, layout.width) = match self {
            Self::Essentials => (Arrangement::List, true, 200.0),
            Self::Minimal => (Arrangement::List, true, 60.0),
            Self::Compact => (Arrangement::List, false, 200.0),
            Self::Benchmark => (Arrangement::Tiles, true, 250.0),
            Self::Strip => (Arrangement::Strip, false, 120.0),
        };
        let shown = self.metrics();
        // Hidden metrics follow in the order they had.
        layout.items.sort_by_key(|item| {
            shown
                .iter()
                .position(|metric| *metric == item.metric)
                .unwrap_or(shown.len())
        });
        for item in &mut layout.items {
            item.show = shown.contains(&item.metric);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::monitors::simulated::monitor;
    use super::*;
    use serde_json::json;

    const SCREEN: Vec2 = vec2(1920.0, 1080.0);
    const SIZE: Vec2 = vec2(200.0, 140.0);

    fn shown(layout: &Layout) -> Vec<Metric> {
        layout
            .items
            .iter()
            .filter(|item| item.show)
            .map(|item| item.metric)
            .collect()
    }

    #[test]
    fn a_layout_survives_the_settings_file() {
        let mut layout = Layout::default();
        Preset::Benchmark.apply(&mut layout);
        layout.anchor = Anchor::BottomRight;
        layout.items[1].color = Some(Rgb([1, 2, 0xAB]));
        layout.graph.target_fps = Some(144.0);
        layout.pixel_orbit = PixelOrbit {
            enabled: true,
            interval_s: 60,
            radius_px: 4,
        };
        layout.history_runs = 7;
        let other = monitor("DELL U2720Q", [-3840, 0], [3840, 2160], 1.5);
        layout.monitor = Some(other.choice());
        let text = serde_json::to_string(&layout).unwrap();
        assert_eq!(serde_json::from_str::<Layout>(&text).unwrap(), layout);
    }

    #[test]
    fn missing_settings_take_their_standard_values() {
        let read = |value| serde_json::from_value::<Layout>(value).unwrap();
        assert_eq!(read(json!({})), Layout::default());

        let layout = read(json!({
            "anchor": "top_right",
            "graph": { "style": "bars" },
            "items": [{ "metric": "gpu_temp", "show": true }],
        }));
        assert_eq!(layout.anchor, Anchor::TopRight);
        assert_eq!(layout.scale, 1.0);
        assert_eq!(layout.graph.style, GraphStyle::Bars);
        assert_eq!(layout.graph.height, GraphSettings::default().height);
        assert_eq!(shown(&layout.normalized()), [Metric::GpuTemp]);
        // A file from before the pixel orbit and the run history turns neither of them on, and one
        // from before there was a choice of monitors keeps the HUD on the main one.
        assert_eq!(layout.pixel_orbit, PixelOrbit::default());
        assert_eq!(layout.history_runs, Layout::default().history_runs);
        assert_eq!(layout.normalized().monitor, None);

        let layout = read(json!({ "pixel_orbit": { "enabled": true } }));
        let expected = PixelOrbit {
            enabled: true,
            ..Default::default()
        };
        assert_eq!(layout.pixel_orbit, expected);
    }

    #[test]
    fn going_back_to_the_main_monitor_overwrites_the_choice_in_a_settings_file() {
        let value = serde_json::to_value(Layout::default()).unwrap();
        assert_eq!(value.get("monitor"), Some(&json!(null)));
        assert_eq!(
            serde_json::from_value::<Layout>(value).unwrap().monitor,
            None
        );
    }

    #[test]
    fn an_imported_layout_leaves_the_hud_on_its_monitor() {
        let other = monitor("DELL U2720Q", [-3840, 0], [3840, 2160], 1.5);
        let current = Layout {
            monitor: Some(other.choice()),
            ..Default::default()
        };
        let mut imported = Layout {
            anchor: Anchor::Bottom,
            ..Default::default()
        };
        imported.keep_monitor(&current);
        assert_eq!(imported.monitor, current.monitor);
        assert_eq!(imported.anchor, Anchor::Bottom);
        imported.keep_monitor(&Layout::default());
        assert_eq!(imported.monitor, None);
    }

    #[test]
    fn the_pixel_orbit_and_the_run_history_wait_for_the_user() {
        assert!(!Layout::default().pixel_orbit.enabled);
        for preset in Preset::ALL {
            let mut layout = Layout::default();
            preset.apply(&mut layout);
            assert!(!layout.pixel_orbit.enabled, "{preset:?}");
            assert!(!layout.shows(Metric::History), "{preset:?}");
        }
    }

    #[test]
    fn the_settings_do_not_say_whether_the_hud_is_on() {
        let value = serde_json::to_value(Layout::default()).unwrap();
        let mut keys = value.as_object().unwrap().keys();
        assert!(!keys.any(|key| ["enabled", "visible", "active", "on"].contains(&key.as_str())));
    }

    #[test]
    fn normalizing_repairs_a_damaged_layout() {
        let damaged = Layout {
            // It names no monitor.
            monitor: Some(Choice::default()),
            scale: 90.0,
            width: f32::NAN,
            text_opacity: -1.0,
            offset: [f32::INFINITY, 1e9],
            items: vec![
                Item {
                    metric: Metric::Fps,
                    show: true,
                    color: None,
                },
                Item::hidden(Metric::Fps),
            ],
            graph: GraphSettings {
                frames: 0,
                height: 1e6,
                ceiling_ms: Some(0.0),
                target_fps: Some(f32::NAN),
                ..Default::default()
            },
            pixel_orbit: PixelOrbit {
                enabled: true,
                interval_s: 0,
                radius_px: 99,
            },
            history_runs: 0,
            ..Default::default()
        };
        let layout = damaged.normalized();
        assert_eq!(layout.monitor, None);
        assert_eq!((layout.scale, layout.width), (3.0, 200.0));
        assert_eq!(layout.text_opacity, 0.3);
        assert_eq!(layout.offset, [0.0, OFFSET]);
        assert_eq!((layout.graph.frames, layout.graph.height), (30, 120.0));
        assert_eq!(layout.graph.ceiling_ms, Some(4.0));
        assert_eq!(layout.graph.target_fps, Some(60.0));
        let orbit = layout.pixel_orbit;
        assert_eq!((orbit.interval_s, orbit.radius_px), (10, 32));
        assert!(orbit.enabled);
        assert_eq!(layout.history_runs, 1);
        assert_eq!(shown(&layout), [Metric::Fps]);
        for metric in Metric::ALL {
            let count = layout.items.iter().filter(|i| i.metric == metric).count();
            assert_eq!(count, 1, "{metric:?}");
        }
        assert_eq!(layout.normalized(), layout);
    }

    #[test]
    fn changing_the_color_scheme_leaves_position_visibility_and_timing_alone() {
        let mut classic = Layout::default();
        Preset::Strip.apply(&mut classic);
        classic.scale = 1.5;
        classic.offset = [28., 10.];
        classic.panel_opacity = 0.6;
        classic.anchor = Anchor::BottomRight;
        let earlier = serde_json::to_value(&classic).unwrap();
        let mut layout: Layout = serde_json::from_value(earlier).unwrap();
        assert_eq!(layout, classic);
        assert!(layout.items.iter().any(|item| item.tint() == MINT));
        Scheme::Graphite.apply(&mut layout);
        assert!(layout.items.iter().all(|item| item.tint() == Rgb([255; 3])));
        assert_eq!(layout.normalized(), layout);
        let stored: Layout =
            serde_json::from_value(serde_json::to_value(&layout).unwrap()).unwrap();
        assert_eq!(stored, layout);
        Scheme::Classic.apply(&mut layout);
        assert_eq!(layout, classic);
    }

    #[test]
    fn standard_values_are_already_normal() {
        for preset in Preset::ALL {
            let mut layout = Layout::default();
            preset.apply(&mut layout);
            assert_eq!(layout.normalized(), layout, "{preset:?}");
        }
    }

    #[test]
    fn offsets_lead_away_from_the_anchored_edges() {
        let place = |anchor: Anchor, x, y| anchor.place(vec2(x, y), SIZE, SCREEN);
        assert_eq!(place(Anchor::TopLeft, 16.0, 24.0), Pos2::new(16.0, 24.0));
        assert_eq!(
            place(Anchor::BottomRight, 16.0, 24.0),
            Pos2::new(1920.0 - 200.0 - 16.0, 1080.0 - 140.0 - 24.0)
        );
        assert_eq!(place(Anchor::Top, 0.0, 16.0), Pos2::new(860.0, 16.0));
        assert_eq!(place(Anchor::Bottom, -60.0, 0.0), Pos2::new(800.0, 940.0));
    }

    #[test]
    fn the_hud_never_leaves_the_screen() {
        for anchor in Anchor::ALL {
            for offset in [vec2(-9e3, -9e3), vec2(9e3, 9e3)] {
                let corner = anchor.place(offset, SIZE, SCREEN);
                assert!(corner.x >= 0.0 && corner.x + SIZE.x <= SCREEN.x);
                assert!(corner.y >= 0.0 && corner.y + SIZE.y <= SCREEN.y);
            }
            // One larger than the screen shows its top left corner.
            let corner = anchor.place(Vec2::ZERO, 2.0 * SCREEN, SCREEN);
            assert_eq!(corner, Pos2::ZERO);
        }
    }

    #[test]
    fn the_room_ahead_ends_at_the_other_side_of_the_screen() {
        let far = SCREEN - SIZE;
        for anchor in Anchor::ALL {
            let corner = anchor.place(vec2(16.0, 24.0), SIZE, SCREEN);
            let room = anchor.room(corner, SIZE, SCREEN);
            let end = corner + anchor.inward() * room;
            let factor = anchor.factor();
            let x = if factor.x == 1.0 { 0.0 } else { far.x };
            let y = if factor.y == 1.0 { 0.0 } else { far.y };
            assert_eq!(end, Pos2::new(x, y), "{anchor:?}");

            // A HUD at the other side, or one that fills the screen, has none left.
            let corner = anchor.place(Vec2::splat(9e3), SIZE, SCREEN);
            assert_eq!(anchor.room(corner, SIZE, SCREEN), Vec2::ZERO);
            let corner = anchor.place(Vec2::ZERO, SCREEN, SCREEN);
            assert_eq!(anchor.room(corner, SCREEN, SCREEN), Vec2::ZERO);
        }
    }

    #[test]
    fn the_nearest_anchor_keeps_the_hud_in_place() {
        for (x, y, expected) in [
            (10.0, 10.0, Anchor::TopLeft),
            (860.0, 30.0, Anchor::Top),
            (1700.0, 0.0, Anchor::TopRight),
            (0.0, 900.0, Anchor::BottomLeft),
            (900.0, 940.0, Anchor::Bottom),
            (1690.0, 800.0, Anchor::BottomRight),
        ] {
            let corner = Pos2::new(x, y);
            let (anchor, offset) = Anchor::nearest(corner, SIZE, SCREEN);
            assert_eq!(anchor, expected);
            assert!(anchor.place(offset, SIZE, SCREEN).distance(corner) < 0.01);
        }
    }

    #[test]
    fn a_preset_keeps_position_and_colors() {
        let other = monitor("DELL U2720Q", [-3840, 0], [3840, 2160], 1.5);
        let mut layout = Layout {
            monitor: Some(other.choice()),
            anchor: Anchor::BottomLeft,
            scale: 1.5,
            panel_opacity: 0.2,
            history_runs: 5,
            ..Default::default()
        };
        layout.items[0].color = Some(LAVENDER);
        layout.pixel_orbit.enabled = true;
        let before = layout.clone();
        Preset::Strip.apply(&mut layout);
        assert_eq!(layout.arrangement, Arrangement::Strip);
        assert_eq!(shown(&layout), Preset::Strip.metrics());
        assert_eq!(layout.monitor, before.monitor);
        assert_eq!(
            (layout.anchor, layout.scale, layout.panel_opacity),
            (before.anchor, before.scale, before.panel_opacity)
        );
        assert_eq!(
            (layout.pixel_orbit, layout.history_runs),
            (before.pixel_orbit, before.history_runs)
        );
        let fps = |layout: &Layout| {
            *layout
                .items
                .iter()
                .find(|i| i.metric == Metric::Fps)
                .unwrap()
        };
        assert_eq!(fps(&layout).color, fps(&before).color);

        // Applying it again changes nothing, which is how the editor recognizes it.
        let once = layout.clone();
        Preset::Strip.apply(&mut layout);
        assert_eq!(layout, once);
    }

    #[test]
    fn moving_a_metric_shifts_those_in_between() {
        let mut layout = Layout::default();
        layout.move_to(Metric::Fps, Metric::FrameTime);
        assert_eq!(
            shown(&layout),
            [Metric::P1, Metric::FrameTime, Metric::Fps, Metric::Graph]
        );
        layout.move_to(Metric::Graph, Metric::P1);
        assert_eq!(
            shown(&layout),
            [Metric::Graph, Metric::P1, Metric::FrameTime, Metric::Fps]
        );
    }

    #[test]
    fn a_centered_anchor_starts_in_the_middle() {
        let mut layout = Layout {
            offset: [40.0, 24.0],
            ..Default::default()
        };
        layout.hang_at(Anchor::TopRight);
        assert_eq!(layout.offset, [40.0, 24.0]);
        layout.hang_at(Anchor::Bottom);
        assert_eq!(layout.offset, [0.0, 24.0]);
        layout.hang_at(Anchor::BottomLeft);
        assert_eq!(layout.offset, [24.0, 24.0]);
    }

    #[test]
    fn colors_are_six_hex_digits() {
        assert_eq!(String::from(MINT), "#54E0B1");
        assert_eq!(Rgb::try_from("#54e0b1".to_owned()), Ok(MINT));
        for text in ["54E0B1", "#54E0B", "#54E0B1FF", "#+4E0B1", "mint", ""] {
            assert!(Rgb::try_from(text.to_owned()).is_err(), "{text}");
        }
    }
}
