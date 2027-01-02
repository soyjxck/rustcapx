//! Tile designs of CapFrameX as overlay templates: reads the public `overlay-templates/*.json`
//! files (version 1, with a `root` panel) and paints them with plain epaint shapes.
//!
//! This is an implementation of its own, made from those files and the public notes on their format.
//! It brings no renderer, font or picture of CapFrameX along, so a template looks similar here and
//! not the same.
//!
//! # What is drawn
//!
//! - Panels with fill, outline, round corners and clipping. Their contents lie on a canvas, in a
//!   grid or below each other.
//! - Static text, and metrics with label, unit and a second value.
//! - Bars, ring gauges, and charts of frame times, display times or frame rates with their scale or
//!   grid lines, several lines and stutter thresholds.
//! - The loads, clocks and other readings of single CPU cores and threads in [`Readout::cores`], by
//!   the role or the sensor that a design names, in metrics, bars and gauges.
//! - Heat maps of such readings, with a scale. Where the sensors tell the type of every core, the
//!   cells of each type form a block with its name.
//! - The run history: a table of the completed runs in [`Readout::history`] with average, P1 and 1%
//!   low, the deviation of each P1 from the median, and the medians.
//! - The icons for a monitor, a chip and a speedometer, as simple drawings.
//! - The PNG pictures inside a template: whole, cut to their place or stretched to it, and as
//!   opaque as the design wants. Each context that draws a template loads them once, as textures.
//!   They are freed with the last copy of the template.
//!
//! Values come from a [`Readout`] alone. One that is missing at the moment shows as `--`, its bar
//! stays empty and a chart without frames has no line. Where no number would show, as in the bars
//! and cells of many cores or in such a chart, the `--` tells a missing reading from one of zero. A
//! run of fewer than 100 frames has no P1 and no 1% low, and it takes two runs for a median. The
//! rows of runs still to come stay free.
//!
//! Frame times and display times are measured by clocks of their own. A line or a stutter threshold
//! of one never takes a value of the other, so it is missing if its own times are. The legend marks
//! such a line beside others with `--`.
//!
//! A design cannot know how many cores a CPU has. It holds a few placeholders for all of them, which
//! CapFrameX replaces by the sensors of the PC. Here heat maps do the same, and so do vertical bars
//! without numbers: once there are readings, as many cores as the CPU has share the place of the
//! placeholders, up to 128. One without a reading keeps its place among the others.
//!
//! # What is not
//!
//! - Other icons, sensor groups of anything but CPU cores, and embedded row overlays are left out.
//!   Everything else keeps its place.
//! - Averages over the last seconds, which heat maps ask for, are the latest reading instead. A
//!   readout keeps no older ones of its sensors.
//! - No core type is guessed. Tiles for P-cores or E-cores show `--` on a CPU whose sensors do not
//!   name them so.
//! - Other groups, such as those with a number for each core, keep the places of their design. Some
//!   show `--` on a CPU with fewer cores, and one with more has cores that do not show.
//! - A picture is left out as well if it is anything but a PNG file inside the template, such as a
//!   JPEG file or a link, or if it is broken or too large. Its colors count as sRGB, whatever
//!   profile it names, and an animated one stands still.
//! - Missing channels show `--`. CPU temperature and power, and display times, require a source that
//!   measures them.
//! - A chart with lines of both frame times and display times does not match them frame by frame,
//!   because a readout does not say which of them belong together. The newest of each stand at the
//!   right end, on one scale of time. The one that reaches back further starts the chart.
//! - A run history does not mark outliers or say how many runs a series has, because a readout
//!   knows neither. CapFrameX ends it with the result of all frames together, which takes more than
//!   the metrics of the runs.
//! - Text uses the proportional font of the app and gets smaller where it would not fit. Characters
//!   that it lacks come from the fonts of Windows. Letters do not join, and no text runs from right
//!   to left.
//! - Anchor, margins, full width and pixel shift are up to whoever places the overlay.
//!
//! [`Template::warnings`] says what of this applies to a template.
//!
//! # Unknown files
//!
//! Anyone can write a template, so nothing in one is trusted. Its size, nesting and number of
//! elements are limited before it is parsed. A heat map has at most 128 readings of its own, and each
//! counts as an element. A picture may have 512 KiB and 2048 x 2048 pixels, and all of them together
//! twice as many pixels. This is checked before a picture is unpacked, and only its pixels are.
//! Panels and pictures may cover the canvas eight times over, and no drawing takes more than twice
//! that, whatever it consists of.
//! Numbers are held within bounds, keys only compared with known ones, and text loses characters that
//! hide or reorder it. No path or link in a template is followed, and a format string only chooses
//! the decimals of a number.

mod chart;
mod design;
mod heatmap;
mod history;
mod layout;
mod paint;
mod picture;
mod readings;
#[cfg(test)]
mod tests;

use std::io::Read;

use crate::overlay::fonts::SystemFont;
use crate::overlay::paint::Painter;
use anyhow::Result;
use epaint::{Pos2, Rect, Vec2};

use crate::overlay::Readout;
use layout::Item;
use readings::Live;

/// The smallest scale template rendering uses.
pub const MIN_SCALE: f32 = 0.05;
/// The largest scale template rendering uses.
pub const MAX_SCALE: f32 = 8.0;

/// A design that is ready to be drawn. Copies share its pictures.
#[derive(Debug, Clone)]
pub struct Template {
    /// The name the design was saved under, on one line and short enough for a list.
    pub name: String,
    /// What is left out or looks different here, in sentences for the user.
    pub warnings: Vec<String>,
    size: Vec2,
    /// Whether it shows how long the capture or the replay has run.
    #[cfg(any(test, all(windows, feature = "desktop")))]
    shows_clock: bool,
    /// Those that its texts need besides the built-in ones.
    fonts: Vec<SystemFont>,
    /// From the back to the front.
    items: Vec<Item>,
}

/// Reads a template. Fails for anything but a version 1 design of a reasonable size, with a message
/// that quotes nothing from the file.
pub fn read<R: Read>(r: R) -> Result<Template> {
    layout::compile(&design::read(r)?)
}

impl Template {
    /// The size at scale 1, in points. Each side is between 1 and 4096.
    pub fn size(&self) -> Vec2 {
        self.size
    }

    #[cfg(any(test, all(windows, feature = "desktop")))]
    pub(crate) fn shows_clock(&self) -> bool {
        self.shows_clock
    }

    /// For the artboard that draws it, before it does.
    pub(crate) fn fonts(&self) -> &[SystemFont] {
        &self.fonts
    }

    /// Clip every element to the template. The reported bounds include empty space.
    pub(crate) fn draw(
        &self,
        painter: &Painter,
        origin: Pos2,
        values: &Readout,
        scale: f32,
    ) -> Rect {
        let scale = normalized_scale(scale);
        let rect = Rect::from_min_size(origin, self.size * scale);
        if painter.clip_rect().intersects(rect) {
            let live = Live::new(values);
            paint::items(
                &painter.with_clip_rect(rect),
                origin,
                scale,
                &self.items,
                &live,
            );
        }
        rect
    }
}

/// Bounds and painting must agree even when a profile supplies an invalid scale.
pub(crate) fn normalized_scale(scale: f32) -> f32 {
    if scale.is_nan() {
        1.0
    } else {
        scale.clamp(MIN_SCALE, MAX_SCALE)
    }
}
