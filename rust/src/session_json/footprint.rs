//! What a file takes in memory, estimated from the shape of its JSON before any of it is built.
//!
//! Some parts take a hundred times their text: an empty run, a sensor without readings, an object
//! with a single member. They count here, as does everything that is kept as a JSON value. The
//! numbers of the known arrays do not. They take four times their text at most, and the reader counts
//! the frames and the samples that it makes of them. An archive has these as objects, so there they
//! count as well.

use super::reader::{OWN_CLOCK, RUN_DATA, SENSOR_ENTRY};
use super::{CAPTURE_NUMBERS, NATIVE, PMD, STREAMS, TRACKS};
use crate::model::{Frame, Run, Sample, SensorTrack};
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use std::fmt;

/// A JSON value takes 32 bytes, and this many in the desktop, where a dependency makes it keep the
/// order of members. What one program saves, the other has to open.
pub(super) const VALUE: usize = 72;
const _: () = assert!(size_of::<Value>() <= VALUE);
/// A map makes room for eleven members with the first one, and is at least half full later on.
const FIRST_MEMBER: usize = 11 * (size_of::<String>() + VALUE);
const MEMBER: usize = 2 * (size_of::<String>() + VALUE);

/// The shape of a whole file.
pub(super) struct Footprint {
    /// Whether it is a [`Session`](crate::model::Session) that was serialized as it is.
    pub is_archive: bool,
    pub bytes: usize,
    /// How deep arrays and objects lie inside each other.
    pub depth: usize,
}

impl<'de> Deserialize<'de> for Footprint {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct File;

        impl<'de> Visitor<'de> for File {
            type Value = Footprint;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Footprint, A::Error> {
                let mut whole = Shape::default();
                let (mut has_metadata, mut has_runs) = (false, false);
                let (mut runs, mut kept) = (0, 0);
                while let Some(name) = map.next_key::<String>()? {
                    // These names are exact. The web API of CapFrameX has a casing of its own.
                    has_metadata |= name == "metadata";
                    has_runs |= name == "runs";
                    let member = Part::File.member(&name);
                    let shape = map.next_value_seed(member.unwrap_or(Part::Kept))?;
                    if matches!(member, Some(Part::Runs)) {
                        runs += shape.length;
                    }
                    kept += usize::from(member.is_none());
                    whole.add(&shape);
                }
                whole.keep(kept);
                let is_archive = has_metadata && has_runs;
                if !is_archive {
                    whole.take(runs, RUN_DATA);
                }
                Ok(Footprint {
                    is_archive,
                    bytes: whole.bytes,
                    depth: whole.depth,
                })
            }
        }

        deserializer.deserialize_map(File)
    }
}

/// What a part of the file becomes.
#[derive(Clone, Copy)]
enum Part {
    File,
    Runs,
    Run,
    Capture,
    /// The `SensorData2` of a record.
    Sensors,
    Sensor,
    /// The fast sensors of a record.
    Clocks,
    Clock,
    Columns,
    /// The sensors of an archive.
    Tracks,
    Track,
    /// An array with so many bytes for each element and nothing below them that counts.
    Rows(usize),
    /// A JSON value that is kept as it is.
    Kept,
}

/// What a part takes besides its own place.
#[derive(Default)]
struct Shape {
    bytes: usize,
    depth: usize,
    /// How many elements or members it has.
    length: usize,
}

impl Shape {
    fn add(&mut self, inner: &Self) {
        self.length += 1;
        self.bytes = self.bytes.saturating_add(inner.bytes);
        self.depth = self.depth.max(1 + inner.depth);
    }

    fn take(&mut self, count: usize, bytes: usize) {
        self.bytes = self.bytes.saturating_add(count.saturating_mul(bytes));
    }

    /// Adds a map with so many members.
    fn keep(&mut self, members: usize) {
        self.take(members.min(1), FIRST_MEMBER);
        self.take(members, MEMBER);
    }
}

impl Part {
    /// What the elements of an array or of a map become, and the place each of them takes.
    fn element(self) -> (Self, usize) {
        match self {
            Self::Runs => (Self::Run, size_of::<Run>()),
            Self::Sensors => (Self::Sensor, SENSOR_ENTRY + size_of::<SensorTrack>()),
            Self::Clocks => (Self::Clock, OWN_CLOCK),
            Self::Columns => (Self::Rows(0), 2 * size_of::<(String, Vec<f64>)>()),
            Self::Tracks => (Self::Track, size_of::<SensorTrack>()),
            _ => (Self::Kept, VALUE),
        }
    }

    /// What a member becomes. `None` if it is kept beside others in a map.
    fn member(self, name: &str) -> Option<Self> {
        let is = |known: &str| name.eq_ignore_ascii_case(known);
        let one_of = |known: &[&str]| known.iter().any(|known| is(known));
        Some(match self {
            Self::File if is("Runs") || is(STREAMS) => Self::Runs,
            Self::File if name == "warnings" => Self::Rows(size_of::<String>()),
            Self::File if name == "metadata" || one_of(&["Hash", "Info", NATIVE]) => Self::Kept,

            Self::Run if name == "frames" => Self::Rows(size_of::<Frame>()),
            Self::Run if name == "sensors" => Self::Tracks,
            Self::Run if one_of(&["id", "runtime", "extras"]) => Self::Kept,
            Self::Track if name == "samples" => Self::Rows(size_of::<Sample>()),
            Self::Track if one_of(&["key", "name", "kind", "unit"]) => Self::Kept,

            Self::Run if is("CaptureData") => Self::Capture,
            Self::Run if is("SensorData2") => Self::Sensors,
            Self::Run if is(TRACKS) => Self::Clocks,
            Self::Run if PMD.iter().any(|(_, _, member)| is(member)) => Self::Rows(0),
            Self::Run if one_of(&["Hash", "PresentMonRuntime", "SampleTime"]) => Self::Kept,
            Self::Run if one_of(&["SensorData", NATIVE]) => Self::Kept,
            Self::Capture if is("FrameType") => Self::Rows(size_of::<Option<String>>()),
            Self::Capture if one_of(&CAPTURE_NUMBERS) => Self::Rows(0),
            Self::Sensors | Self::Columns => self.element().0,
            Self::Sensor if is("Values") => Self::Rows(0),
            Self::Sensor if one_of(&["Name", "Type"]) => Self::Kept,
            Self::Clock if name == "times" => Self::Rows(0),
            Self::Clock if name == "values" => Self::Columns,
            _ => return None,
        })
    }
}

impl<'de> DeserializeSeed<'de> for Part {
    type Value = Shape;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Shape, D::Error> {
        if matches!(self, Self::Rows(0)) {
            deserializer.deserialize_ignored_any(IgnoredAny)?;
            return Ok(Shape {
                depth: 1,
                ..Shape::default()
            });
        }
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Part {
    type Value = Shape;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any value")
    }

    fn visit_unit<E>(self) -> Result<Shape, E> {
        Ok(Shape::default())
    }

    fn visit_bool<E>(self, _: bool) -> Result<Shape, E> {
        Ok(Shape::default())
    }

    fn visit_i64<E>(self, _: i64) -> Result<Shape, E> {
        Ok(Shape::default())
    }

    fn visit_u64<E>(self, _: u64) -> Result<Shape, E> {
        Ok(Shape::default())
    }

    fn visit_f64<E>(self, _: f64) -> Result<Shape, E> {
        Ok(Shape::default())
    }

    fn visit_str<E>(self, _: &str) -> Result<Shape, E> {
        Ok(Shape::default())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Shape, A::Error> {
        let mut shape = Shape {
            depth: 1,
            ..Shape::default()
        };
        if let Self::Rows(bytes) = self {
            while seq.next_element::<IgnoredAny>()?.is_some() {
                shape.length += 1;
            }
            shape.take(shape.length, bytes);
            return Ok(shape);
        }
        let (element, bytes) = self.element();
        while let Some(inner) = seq.next_element_seed(element)? {
            shape.add(&inner);
        }
        shape.take(shape.length, bytes);
        Ok(shape)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Shape, A::Error> {
        let mut shape = Shape {
            depth: 1,
            ..Shape::default()
        };
        let mut kept = 0;
        while let Some(name) = map.next_key::<String>()? {
            let member = self.member(&name);
            shape.add(&map.next_value_seed(member.unwrap_or(Self::Kept))?);
            kept += usize::from(member.is_none());
        }
        if matches!(self, Self::Sensors | Self::Columns) {
            shape.take(shape.length, self.element().1);
        }
        shape.keep(kept);
        Ok(shape)
    }
}
