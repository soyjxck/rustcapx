//! The reduced form of a run.
//!
//! Every field is filled by hand, so a new field of the model does not get into a shared file by
//! itself. The only texts of a record that are looked at are the runtime, which marks an example,
//! and what tells generated frames. None of them is passed on.

use super::{MAX_NOTE_CHARS, Naming, is_hidden};
use crate::analysis;
use crate::model::{Run, Timing};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

const FORMAT: &str = "rustcapx-shared-summary";
const PREVIOUS_FORMAT: &str = "rustcap-shared-summary";
/// Has to rise with every change of the fields. A summary of another version is refused.
const VERSION: u32 = 1;

const UNKNOWN: &str = "it is not a summary that this version of RustCapX knows";

/// What the preview says about the rest of the record.
pub(super) const LEFT_OUT: &str = "Left out: names, title, comment, date, hardware, sensors, IDs, \
                                   import notes and the frames themselves";

/// Files that a run can come from or belong to. The name of one is no note.
const FILE_ENDINGS: [&str; 3] = [".json", ".csv", ".exe"];

/// All that a shared summary says about a run.
///
/// The numbers are rounded, because the exact ones would point to one recording. Runs that agree in
/// all of them and in the note share one file. A summary does not name the ID of its full run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SharedSummary {
    format: String,
    version: u32,
    /// What a person typed for this file. It is the only free text in it.
    pub note: String,
    /// Whether the app made the run up as an example.
    pub synthetic: bool,
    /// Three digits of the number of frames: 12,345 are 12,300.
    pub frames: usize,
    /// Whole seconds from the first to the last frame.
    pub length_s: u64,
    /// Whether labels, the log or presents in bursts hint at generated frames. Compare display
    /// timing then, if there is any.
    pub generated_frames_possible: bool,
    /// The results of every timing that the run has. They do not depend on what the app shows, so a
    /// run always gives the same file.
    pub timings: Vec<SharedTiming>,
}

/// Rounded results of one [`Timing`], named as in [`Metrics`](crate::model::Metrics).
///
/// A percentile or a low of 1 % needs 100 frames and one of 0.1 % needs 1000. With fewer it would
/// only repeat the longest frame, and is `None`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SharedTiming {
    pub timing: Timing,
    /// Three digits of the number of valid intervals.
    pub frames: usize,
    pub avg_fps: f64,
    pub p1_fps: Option<f64>,
    pub p01_fps: Option<f64>,
    pub low1_fps: Option<f64>,
    pub low01_fps: Option<f64>,
    pub p99_ms: Option<f64>,
    pub p999_ms: Option<f64>,
    pub max_ms: f64,
    pub stddev_ms: f64,
    pub stutter_pct: f64,
}

impl SharedSummary {
    pub(super) fn of(run: &Run, note: &str, naming: Naming) -> Result<Self> {
        let timings: Vec<SharedTiming> = [Timing::Present, Timing::Display, Timing::Application]
            .into_iter()
            // Without labels, application timing would repeat present timing.
            .filter(|&timing| analysis::effective_timing(run, timing) == timing)
            .filter_map(|timing| SharedTiming::of(run, timing))
            .collect();
        ensure!(!timings.is_empty(), "The run has no valid frame times");
        let times = run.frames.iter().map(|frame| frame.time_s);
        let (first_s, last_s) = times.filter(|time_s| time_s.is_finite()).fold(
            (f64::INFINITY, f64::NEG_INFINITY),
            |(first_s, last_s), time_s| (first_s.min(time_s), last_s.max(time_s)),
        );
        Ok(Self {
            format: match naming {
                Naming::Current => FORMAT,
                Naming::Previous => PREVIOUS_FORMAT,
            }
            .to_owned(),
            version: VERSION,
            note: checked_note(note)?,
            synthetic: run.is_synthetic(),
            frames: rounded_count(run.frames.len()),
            length_s: (last_s - first_s).max(0.0).round() as u64,
            generated_frames_possible: analysis::presentation_pattern(run, None).caution(),
            timings,
        })
    }

    /// The file, laid out so that a person can read it as well.
    pub(super) fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    /// Reads a file, which may come from someone else.
    pub(super) fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let summary: Self = serde_json::from_slice(bytes).context(UNKNOWN)?;
        ensure!(
            matches!(summary.format.as_str(), FORMAT | PREVIOUS_FORMAT)
                && summary.version == VERSION,
            UNKNOWN
        );
        // Also refuses what this version would leave out without a word.
        ensure!(summary.to_bytes()? == bytes, UNKNOWN);
        ensure!(checked_note(&summary.note)? == summary.note, UNKNOWN);
        ensure!(
            summary.timings.iter().all(SharedTiming::is_possible),
            "it holds impossible results"
        );
        Ok(summary)
    }

    /// The summary in short lines, for a dialog or a terminal.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if !self.note.is_empty() {
            lines.push(format!("Note: {}", self.note));
        }
        lines.push(format!(
            "About {} frames in {} s",
            self.frames, self.length_s
        ));
        lines.extend(self.timings.iter().map(SharedTiming::line));
        if self.generated_frames_possible {
            lines.push("Some frames may be generated".to_owned());
        }
        if self.synthetic {
            lines.push("A synthetic example, not a measurement".to_owned());
        }
        lines
    }
}

impl SharedTiming {
    /// `None` without a valid interval of the timing.
    fn of(run: &Run, timing: Timing) -> Option<Self> {
        let metrics = analysis::analyze(run, timing, None)?;
        let from = |frames: usize, value: f64, decimals: i32| {
            (metrics.valid >= frames).then(|| rounded(value, decimals))
        };
        Some(Self {
            timing,
            frames: rounded_count(metrics.valid),
            avg_fps: rounded(metrics.avg_fps, 1),
            p1_fps: from(100, metrics.p1_fps, 1),
            p01_fps: from(1000, metrics.p01_fps, 1),
            low1_fps: from(100, metrics.low1_fps, 1),
            low01_fps: from(1000, metrics.low01_fps, 1),
            p99_ms: from(100, metrics.p99_ms, 2),
            p999_ms: from(1000, metrics.p999_ms, 2),
            max_ms: rounded(metrics.max_ms, 1),
            stddev_ms: rounded(metrics.stddev_ms, 2),
            stutter_pct: rounded(metrics.stutter_pct, 1),
        })
    }

    /// Whether every number can be a result. One like 1e300 would tear a table apart.
    fn is_possible(&self) -> bool {
        [
            Some(self.avg_fps),
            self.p1_fps,
            self.p01_fps,
            self.low1_fps,
            self.low01_fps,
            self.p99_ms,
            self.p999_ms,
            Some(self.max_ms),
            Some(self.stddev_ms),
            Some(self.stutter_pct),
        ]
        .iter()
        .flatten()
        .all(|number| (0.0..=1e10).contains(number))
    }

    fn line(&self) -> String {
        let name = match self.timing {
            Timing::Present => "Present",
            Timing::Display => "Display",
            Timing::Application => "Application",
        };
        let known = |value: Option<f64>| value.map_or_else(|| "n/a".to_owned(), |v| v.to_string());
        format!(
            "{name} timing: {} FPS on average, 1% low {} FPS, P99 {} ms, max {} ms, {}% stutter",
            self.avg_fps,
            known(self.low1_fps),
            known(self.p99_ms),
            self.max_ms,
            self.stutter_pct
        )
    }
}

fn rounded(value: f64, decimals: i32) -> f64 {
    let scale = 10_f64.powi(decimals);
    (value * scale).round() / scale
}

/// Keeps three digits of a count.
fn rounded_count(count: usize) -> usize {
    let mut unit = 1;
    while count / unit >= 1000 {
        unit *= 10;
    }
    (count + unit / 2) / unit * unit
}

/// A note on one line of visible text. A path, an address or a file name gets into a text field by
/// accident and can name a person, so it is refused.
fn checked_note(text: &str) -> Result<String> {
    let note = text.trim();
    ensure!(
        note.chars().count() <= MAX_NOTE_CHARS,
        "A note can have up to {MAX_NOTE_CHARS} characters"
    );
    ensure!(
        !note.chars().any(|c| c.is_control() || is_hidden(c)),
        "A note is one line of visible text"
    );
    let is_location = |word: &str| {
        let word = word.to_lowercase();
        word.contains('\\')
            || word.contains(":/")
            || word.starts_with("~/")
            || (word.starts_with('/') && word.len() > 1)
            || FILE_ENDINGS.iter().any(|&ending| word.ends_with(ending))
    };
    ensure!(
        !note.split_whitespace().any(is_location),
        "The note looks like a file, a folder or an address. Describe the run instead"
    );
    Ok(note.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Frame;

    fn run(intervals: &[f64]) -> Run {
        let mut time_s = 0.0;
        let frames = intervals.iter().map(|&present_ms| {
            time_s += present_ms / 1000.0;
            Frame {
                time_s,
                present_ms: Some(present_ms),
                ..Frame::default()
            }
        });
        Run {
            frames: frames.collect(),
            ..Run::default()
        }
    }

    #[test]
    fn numbers_are_rounded() {
        for (count, expected) in [
            (0, 0),
            (7, 7),
            (999, 999),
            (1004, 1000),
            (1005, 1010),
            (12_345, 12_300),
            (999_999, 1_000_000),
        ] {
            assert_eq!(rounded_count(count), expected);
        }
        assert_eq!(rounded(1000.0 / 14.0, 1), 71.4);
        assert_eq!(rounded(6.945, 1), 6.9);
        assert_eq!(rounded(0.04, 1), 0.0);
    }

    #[test]
    fn a_result_that_would_be_one_frame_is_left_out() {
        let few = SharedSummary::of(&run(&[10.0; 99]), "", Naming::Current).unwrap();
        let [timing] = few.timings.as_slice() else {
            panic!("{few:?}")
        };
        assert_eq!((timing.frames, timing.avg_fps), (99, 100.0));
        assert_eq!((timing.p1_fps, timing.p99_ms), (None, None));
        let more = SharedSummary::of(&run(&[10.0; 999]), "", Naming::Current).unwrap();
        assert_eq!(more.timings[0].low1_fps, Some(100.0));
        assert_eq!(more.timings[0].low01_fps, None);
        let many = SharedSummary::of(&run(&[10.0; 1000]), "", Naming::Current).unwrap();
        assert_eq!(many.timings[0].p999_ms, Some(10.0));
        assert!(SharedSummary::of(&run(&[]), "", Naming::Current).is_err());
        assert!(SharedSummary::of(&run(&[0.0; 200]), "", Naming::Current).is_err());
    }

    #[test]
    fn every_timing_has_results_of_its_own() {
        // A generated frame follows every rendered one.
        let mut source = run(&[10.0; 200]);
        for (index, frame) in source.frames.iter_mut().enumerate() {
            let label = ["Application", "AMD FSR-FG"][index % 2];
            frame.frame_type = Some(label.to_owned());
            frame.display_ms = Some(20.0);
        }
        source.runtime = "Synthetic".into();
        let summary = SharedSummary::of(&source, "", Naming::Current).unwrap();
        let rates: Vec<_> = summary
            .timings
            .iter()
            .map(|timing| (timing.timing, timing.avg_fps))
            .collect();
        assert_eq!(
            rates,
            [
                (Timing::Present, 100.0),
                (Timing::Display, 50.0),
                (Timing::Application, 50.0),
            ]
        );
        assert!(summary.synthetic && summary.generated_frames_possible);
        assert_eq!(summary.lines().len(), 6);
    }

    #[test]
    fn a_note_is_what_a_person_would_type() {
        for note in [
            "",
            "Stock settings",
            "1440p @ 165 Hz, DLSS w/ FG",
            "4K/Ultra, -80 mV",
            "~60 FPS cap",
            "기본 설정",
        ] {
            assert_eq!(checked_note(&format!(" {note} ")).unwrap(), note);
        }
        let long = "x".repeat(MAX_NOTE_CHARS + 1);
        for note in [
            r"C:\Users\Jane\run 1",
            r"\\server\jane",
            "from C:/Users/Jane",
            "/home/jane/captures",
            "~/captures",
            "https://example.com/jane",
            "RustCapX-game.exe-2026-12-30T013300.JSON",
            "Game.exe stock",
            "two\nlines",
            "hidden\u{202e}text",
            long.as_str(),
        ] {
            assert!(checked_note(note).is_err(), "{note}");
        }
    }

    #[test]
    fn only_the_own_format_is_read() {
        let summary = SharedSummary::of(&run(&[10.0; 200]), "Stock", Naming::Current).unwrap();
        let bytes = summary.to_bytes().unwrap();
        assert_eq!(SharedSummary::from_bytes(&bytes).unwrap(), summary);
        let text = String::from_utf8(bytes).unwrap();
        for (from, to) in [
            ("\"version\": 1", "\"version\": 2"),
            (FORMAT, "capframex-summary"),
            ("\"Stock\"", "\"C:\\\\Jane\""),
            ("\"Stock\",", "\"Stock\",\n  \"path\": \"x\","),
            ("\"stutter_pct\": 0.0", "\"stutter_pct\": -1.0"),
            ("\"avg_fps\": 100.0", "\"avg_fps\": 1e300"),
            ("{\n", "{\n\n"),
        ] {
            let changed = text.replacen(from, to, 1);
            assert_ne!(changed, text, "{from}");
            assert!(SharedSummary::from_bytes(changed.as_bytes()).is_err());
        }
        assert!(SharedSummary::from_bytes(b"").is_err());
    }
}
