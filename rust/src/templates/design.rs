//! The file format, reduced to what this port uses, and the limits an unknown file has to keep.

use std::fmt;
use std::io::Read;

use anyhow::{Context as _, Result, anyhow, ensure};
use emath::Align;
use epaint::Color32;
use serde::de::{Error as _, IgnoredAny, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

use super::picture::Embedded;

/// CapFrameX saves designs of at most 1 MiB. The rest is room for a file indented differently.
pub(super) const MAX_BYTES: usize = 2 * 1024 * 1024;
/// Every element is an object, and so are the settings of the designer in it.
pub(super) const MAX_OBJECTS: usize = 4096;
/// The public designs need 15 levels, one with four nested containers about 30.
pub(super) const MAX_NESTING: usize = 40;
/// As many as CapFrameX accepts. The cells of heat maps count as well.
pub(super) const MAX_NODES: usize = 512;
/// The most sensors that CapFrameX puts in a group, and so the most cells of a heat map.
pub(super) const MAX_GROUP: usize = 128;

/// A design that passed the checks of [`read`].
pub(super) struct Design {
    pub name: String,
    pub theme: Theme,
    pub root: Node,
    pub full_width: bool,
    pub pixel_shift: bool,
}

/// Fields that are not listed here are skipped while parsing and never take up memory. That goes
/// for the settings of the designer in particular, which hold copies of every picture.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct File {
    version: Option<f64>,
    name: Option<String>,
    theme: Option<Theme>,
    root: Option<Node>,
    full_width: Option<bool>,
    pixel_shift: Option<IgnoredAny>,
    /// Only in the row configurations that lie beside the designs.
    #[serde(rename = "OverlayEntries")]
    overlay_entries: Option<IgnoredAny>,
}

/// The defaults of a design, already multiplied with its scale.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Theme {
    pub panel: Option<Color>,
    pub accent: Option<Color>,
    pub text: Option<Color>,
    pub font_family: Option<String>,
    pub font_size: Option<f64>,
    pub title_size: Option<f64>,
    pub gap: Option<f64>,
}

/// An element with the fields of all kinds.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Node {
    #[serde(rename = "type")]
    pub kind: Kind,
    children: Option<Vec<Node>>,

    // The place on a canvas and the size of the contents.
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub frame_width: Option<f64>,
    pub frame_height: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,

    // Panels.
    pub layout: Layout,
    pub columns: Option<f64>,
    pub col_span: Option<f64>,
    pub gap: Option<f64>,
    pub padding: Option<f64>,
    pub radius: Option<f64>,
    pub background: Option<bool>,
    pub clip: Option<bool>,

    // Colors. Which one paints what depends on the kind.
    pub color: Option<Color>,
    pub background_color: Option<Color>,
    pub border_color: Option<Color>,
    pub border_width: Option<f64>,
    pub track_color: Option<Color>,
    pub title_color: Option<Color>,
    pub label_color: Option<Color>,
    pub value_color: Option<Color>,
    pub unit_color: Option<Color>,

    // Text.
    pub text: Option<String>,
    pub title: Option<String>,
    pub label: Option<String>,
    pub label_position: LabelPosition,
    pub align: Option<Alignment>,
    pub size: Option<f64>,
    pub label_size: Option<f64>,
    pub value_size: Option<f64>,
    pub unit_size: Option<f64>,

    // Values.
    pub key: Option<String>,
    pub unit: Option<String>,
    pub format: Option<String>,
    pub digits: Option<f64>,
    pub value_scale: Option<f64>,
    pub value_format: ValueFormat,
    pub secondary_key: Option<String>,
    pub secondary_unit: Option<String>,
    pub secondary_digits: Option<f64>,
    pub secondary_scale: Option<f64>,
    pub separator: Option<String>,
    pub show_value: Option<bool>,

    // Bars and gauges.
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub orientation: Orientation,
    pub diameter: Option<f64>,
    pub thickness: Option<f64>,
    pub start_angle: Option<f64>,
    pub sweep_angle: Option<f64>,

    // Charts.
    pub series: Option<Series>,
    pub lines: Option<Vec<ChartLine>>,
    pub line_width: Option<f64>,
    pub show_background: Option<bool>,
    pub show_border: Option<bool>,
    pub show_labels: Option<bool>,
    pub current_value: Option<bool>,
    pub grid_lines: Option<bool>,

    // Run histories.
    /// How many runs have room.
    pub runs: Option<f64>,
    /// Whether a last row sums the runs up.
    pub result: Option<bool>,
    /// Whether a last column compares them.
    pub deviation: Option<bool>,

    // Heat maps.
    /// The reading of each cell.
    keys: Option<Keys>,

    // Icons: characters of an icon font.
    pub glyph: Option<String>,
    pub family: Option<String>,

    // Pictures.
    pub data_uri: Embedded,
    pub fit: Option<Fit>,
    pub opacity: Option<f64>,
}

impl Node {
    pub fn children(&self) -> &[Node] {
        self.children.as_deref().unwrap_or_default()
    }

    /// The readings of a heat map, no more than [`MAX_GROUP`].
    pub fn keys(&self) -> &[String] {
        self.keys.as_ref().map_or(&[], |keys| keys.0.as_slice())
    }

    /// This element with its cells and all inside it.
    fn count(&self) -> usize {
        let inside: usize = self.children().iter().map(Self::count).sum();
        1 + self.keys().len() + inside
    }
}

/// The first keys of a list. The others are skipped while parsing: a file has room for so many
/// short ones that they would take far more memory than itself.
struct Keys(Vec<String>);

impl<'de> Deserialize<'de> for Keys {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_seq(KeyList)
    }
}

struct KeyList;

impl<'de> Visitor<'de> for KeyList {
    type Value = Keys;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a list of keys")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Keys, A::Error> {
        let mut keys = Vec::new();
        while keys.len() < MAX_GROUP {
            match items.next_element()? {
                Some(key) => keys.push(key),
                None => return Ok(Keys(keys)),
            }
        }
        while items.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Keys(keys))
    }
}

/// One of several lines in a chart.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct ChartLine {
    pub series: Option<Series>,
    pub kind: LineKind,
    pub factor: Option<f64>,
    pub color: Option<Color>,
    pub label: Option<String>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Kind {
    Panel,
    Text,
    Metric,
    Bar,
    Gauge,
    Chart,
    Image,
    Icon,
    Heatmap,
    RunHistory,
    ClassicRows,
    #[default]
    #[serde(other)]
    Unknown,
}

/// How a panel places its children.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Layout {
    Canvas,
    Grid,
    /// One below the other, as in a panel that names no layout.
    #[default]
    #[serde(other)]
    Stack,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum LabelPosition {
    Left,
    Bottom,
    #[serde(rename = "none")]
    Hidden,
    #[default]
    #[serde(other)]
    Top,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Alignment {
    Center,
    Right,
    #[serde(other)]
    Left,
}

impl From<Alignment> for Align {
    fn from(alignment: Alignment) -> Self {
        match alignment {
            Alignment::Left => Self::Min,
            Alignment::Center => Self::Center,
            Alignment::Right => Self::Max,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum ValueFormat {
    /// Seconds as hours, minutes and seconds.
    Duration,
    #[default]
    #[serde(other)]
    Number,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Orientation {
    Vertical,
    #[default]
    #[serde(other)]
    Horizontal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Series {
    FrameTimes,
    /// 1000 / frame time of every frame.
    FrameRates,
    /// Frames counted over the last second.
    FramesPerSecond,
    DisplayTimes,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum LineKind {
    #[default]
    Value,
    /// The frame time above which a frame is a stutter.
    Stutter,
    #[serde(other)]
    Unknown,
}

/// How a picture fills a place of another shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Fit {
    /// Without gaps. What does not fit in is cut off at both ends.
    Cover,
    /// Without gaps, in the shape of the place.
    Stretch,
    /// Whole and in its own shape, in the middle.
    #[serde(other)]
    Contain,
}

/// A color as designs write it: `#RRGGBB` or `#RRGGBBAA`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Color(pub Color32);

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        let digits = text.strip_prefix('#').unwrap_or_default();
        let is_color =
            matches!(digits.len(), 6 | 8) && digits.bytes().all(|digit| digit.is_ascii_hexdigit());
        match Color32::from_hex(&text) {
            Ok(color) if is_color => Ok(Self(color)),
            _ => Err(D::Error::custom("not a color")),
        }
    }
}

/// Reads and checks a design. Nothing from the file gets into an error message.
pub(super) fn read(reader: impl Read) -> Result<Design> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .context("Cannot read the overlay template")?;
    ensure!(
        bytes.len() <= MAX_BYTES,
        "The overlay template is larger than {} MiB",
        MAX_BYTES / (1024 * 1024)
    );
    // Some editors put a byte order mark in front.
    let json = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    check_structure(json)?;

    let file: File = serde_json::from_slice(json).map_err(|error| {
        // The message of serde_json may quote the file, so only the place is passed on.
        // A type mismatch can be reported before serde reaches truncated input.
        // In that case distinguish malformed JSON from a valid, different format.
        let is_json = || serde_json::from_slice::<IgnoredAny>(json).is_ok();
        let fault = if error.is_data() && is_json() {
            "holds an unexpected value"
        } else {
            "is no valid JSON"
        };
        let (line, column) = (error.line(), error.column());
        anyhow!("The overlay template {fault} (line {line}, column {column})")
    })?;

    ensure!(
        file.overlay_entries.is_none(),
        "This file configures the row overlay of CapFrameX. Choose a tile design"
    );
    let root = file
        .root
        .context("This is no tile design of CapFrameX: it has no root panel")?;
    ensure!(
        file.version == Some(1.0),
        "Only tile designs of version 1 are supported"
    );
    ensure!(
        root.kind == Kind::Panel,
        "The root of the overlay template is no panel"
    );
    ensure!(
        root.count() <= MAX_NODES,
        "The overlay template has more than {MAX_NODES} elements"
    );
    Ok(Design {
        name: file.name.unwrap_or_default(),
        theme: file.theme.unwrap_or_default(),
        root,
        full_width: file.full_width == Some(true),
        pixel_shift: file.pixel_shift.is_some(),
    })
}

/// Limits the objects and levels of a file before it is parsed. A few bytes can stand for an element
/// that takes hundreds in memory, and every level takes some of the stack.
///
/// The parser sees the same strings and brackets up to the first fault of the file, where it stops.
fn check_structure(json: &[u8]) -> Result<()> {
    let (mut objects, mut level) = (0_usize, 0_usize);
    let (mut in_string, mut escaped) = (false, false);
    for &byte in json {
        if in_string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' | b'[' => {
                level += 1;
                objects += usize::from(byte == b'{');
                ensure!(
                    level <= MAX_NESTING && objects <= MAX_OBJECTS,
                    "The overlay template is too large or nested too deep"
                );
            }
            b'}' | b']' => level = level.saturating_sub(1),
            _ => {}
        }
    }
    Ok(())
}

/// Text from a file as it may be shown: on one line, of visible characters, and cut off with an
/// ellipsis after `limit` of them.
pub(super) fn clean(text: &str, limit: usize) -> String {
    let mut characters = text
        .chars()
        .filter(|&character| !is_hidden(character))
        .map(|character| match character {
            // The fonts of epaint have no filled circle, only this smaller one.
            '●' => '•',
            _ if character.is_control() || character.is_whitespace() => ' ',
            _ => character,
        });
    let mut shown: String = characters.by_ref().take(limit).collect();
    if characters.next().is_some() {
        shown.pop();
        shown.push('…');
    }
    shown
}

/// Characters without a look of their own, which can hide text or turn its direction, and private
/// ones, which are only icons in the font they were chosen from.
fn is_hidden(character: char) -> bool {
    matches!(
        character,
        '\u{AD}'
            | '\u{34F}'
            | '\u{61C}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{17B4}'
            | '\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{E000}'..='\u{F8FF}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF0}'..='\u{FFFB}'
            | '\u{E0000}'..='\u{10FFFF}'
    )
}
