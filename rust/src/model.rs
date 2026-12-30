//! Shared representation for imported records and live frames.
//! All frame and sensor timestamps use seconds on the same per-run timeline.
//! Durations use milliseconds. Missing samples are never imputed.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type Metadata = BTreeMap<String, serde_json::Value>;

#[derive(Debug, Clone, Default, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct StreamId {
    pub application: String,
    /// Zero only when an imported format has no process identity.
    pub pid: u32,
    pub swap_chain: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Frame {
    pub time_s: f64,
    pub present_ms: Option<f64>,
    pub display_ms: Option<f64>,
    pub gpu_busy_ms: Option<f64>,
    pub cpu_busy_ms: Option<f64>,
    pub latency_ms: Option<f64>,
    pub animation_ms: Option<f64>,
    pub in_present_ms: Option<f64>,
    pub until_displayed_ms: Option<f64>,
    pub render_complete_ms: Option<f64>,
    pub qpc_ms: Option<f64>,
    pub dropped: Option<bool>,
    pub frame_type: Option<String>,
    pub present_mode: Option<String>,
    pub sync_interval: Option<i32>,
    pub tearing: Option<bool>,
    pub layer: Option<i32>,
}

/// Only labels that describe an origin establish one. A new driver string,
/// an unreported frame type or an old "Unknown" label is inconclusive.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FrameKind {
    Application,
    Generated,
    Repeated,
    #[default]
    Unknown,
}

impl FrameKind {
    pub fn of(frame: &Frame) -> Self {
        let label = frame.frame_type.as_deref().unwrap_or_default().trim();
        if label.eq_ignore_ascii_case("Application") {
            Self::Application
        } else if label.eq_ignore_ascii_case("Repeated") {
            Self::Repeated
        } else if [
            "Generated",
            "Frame Generated",
            "AMD AFMF",
            "AMD_AFMF",
            "AMD FSR-FG",
            "AMD FSR FG",
            "Intel XeSS-FG",
            "Intel XeSS FG",
            "NVIDIA DLSS-FG",
            "NVIDIA DLSS FG",
            "FSR-FG",
            "XeSS-FG",
            "DLSS-FG",
        ]
        .iter()
        .any(|known| label.eq_ignore_ascii_case(known))
        {
            Self::Generated
        } else {
            Self::Unknown
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub time_s: f64,
    pub value: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SensorTrack {
    pub key: String,
    pub name: String,
    pub kind: String,
    pub unit: String,
    pub samples: Vec<Sample>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    pub id: StreamId,
    pub runtime: String,
    pub frames: Vec<Frame>,
    pub sensors: Vec<SensorTrack>,
    pub extras: Metadata,
}

impl Run {
    /// The bundled examples and limiter simulations identify themselves in
    /// place of a graphics runtime. Frame generation in a real measurement
    /// does not make that measurement a synthetic test.
    pub fn is_synthetic(&self) -> bool {
        self.runtime.trim().eq_ignore_ascii_case("Synthetic")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub title: String,
    pub comment: String,
    pub created: String,
    pub cpu: String,
    pub gpu: String,
    /// Separate sequential benchmark runs or distinct presentation streams.
    pub runs: Vec<Run>,
    pub metadata: Metadata,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Timing {
    #[default]
    Present,
    Display,
    Application,
}

/// Both endpoints are inclusive. None at the call site selects the entire run.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub start_s: f64,
    pub end_s: f64,
}

impl Window {
    pub fn contains(self, time_s: f64) -> bool {
        time_s >= self.start_s && time_s <= self.end_s
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Metrics {
    pub valid: usize,
    pub missing: usize,
    pub mean_ms: f64,
    pub avg_fps: f64,
    pub p1_fps: f64,
    pub p01_fps: f64,
    pub low1_fps: f64,
    pub low01_fps: f64,
    pub p99_ms: f64,
    pub p999_ms: f64,
    pub min_ms: f64,
    pub max_ms: f64,
    pub stddev_ms: f64,
    pub stutter_ms: f64,
    pub stutter_count: usize,
    pub stutter_pct: f64,
}

impl Metrics {
    pub const INTERVALS_FOR_1_PCT: usize = 100;
    pub const INTERVALS_FOR_01_PCT: usize = 1_000;

    /// A short selection still has calculable quantiles. Warn before interpreting them
    /// as repeatable behavior. Keep the same numbers and schema for data exchange.
    pub fn sample_warning(&self) -> Option<&'static str> {
        if self.valid == 0 {
            None
        } else if self.valid < Self::INTERVALS_FOR_1_PCT {
            Some(
                "Fewer than 100 valid intervals. A single frame can dominate P1, P99 and the 1% and 0.1% lows.",
            )
        } else if self.valid < Self::INTERVALS_FOR_01_PCT {
            Some(
                "Fewer than 1,000 valid intervals. A single frame can dominate P0.1, P99.9 and the 0.1% low.",
            )
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Metrics;

    #[test]
    fn tail_warnings_count_only_valid_intervals() {
        let warning = |valid| {
            Metrics {
                valid,
                missing: 2000,
                ..Metrics::default()
            }
            .sample_warning()
        };
        assert_eq!(warning(0), None);
        for count in [1, 99] {
            assert!(warning(count).unwrap().contains("100 valid"));
        }
        for count in [100, 999] {
            assert!(warning(count).unwrap().contains("1,000 valid"));
        }
        assert_eq!(warning(1000), None);
    }
}
