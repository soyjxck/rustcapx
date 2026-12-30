//! Estimate the space for decoded archive rows during format detection.
//! Read only the shape of the run and sensor arrays. In particular, avoid
//! building a second copy of the full frame list while checking its size.
use crate::model::{Frame, Run, Sample, SensorTrack};
use serde::de::{IgnoredAny, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use std::{fmt, marker::PhantomData};

#[derive(Deserialize)]
pub(super) struct Header {
    metadata: Option<IgnoredAny>,
    runs: Option<Rows<RunShape>>,
}

impl Header {
    pub fn archive_bytes(&self) -> Option<usize> {
        self.metadata.as_ref()?;
        self.runs.as_ref().map(|rows| rows.0)
    }
}

#[derive(Deserialize)]
struct RunShape {
    frames: Option<Rows<IgnoredAny>>,
    sensors: Option<Rows<TrackShape>>,
}

#[derive(Deserialize)]
struct TrackShape {
    samples: Option<Rows<IgnoredAny>>,
}

trait Weight {
    fn weight(&self) -> usize;
}

impl Weight for IgnoredAny {
    fn weight(&self) -> usize {
        1
    }
}

impl Weight for TrackShape {
    fn weight(&self) -> usize {
        let samples = self.samples.as_ref().map_or(0, |r| r.0);
        size_of::<SensorTrack>().saturating_add(samples.saturating_mul(size_of::<Sample>()))
    }
}

impl Weight for RunShape {
    fn weight(&self) -> usize {
        let frames = self.frames.as_ref().map_or(0, |r| r.0);
        let tracks = self.sensors.as_ref().map_or(0, |r| r.0);
        size_of::<Run>()
            .saturating_add(frames.saturating_mul(size_of::<Frame>()))
            .saturating_add(tracks)
    }
}

/// At leaves the sum is a row count. Enclosing rows convert counts to bytes.
struct Rows<T>(usize, PhantomData<T>);

impl<'de, T: Weight + Deserialize<'de>> Deserialize<'de> for Rows<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_seq(Self(0, PhantomData))
    }
}

impl<'de, T: Weight + Deserialize<'de>> Visitor<'de> for Rows<T> {
    type Value = Self;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a record array")
    }

    fn visit_seq<A: SeqAccess<'de>>(mut self, mut seq: A) -> Result<Self, A::Error> {
        while let Some(item) = seq.next_element::<T>()? {
            self.0 = self.0.saturating_add(item.weight());
        }
        Ok(self)
    }
}
