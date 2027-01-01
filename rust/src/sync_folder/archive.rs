//! The full form of a run: a record with this run alone, stored as the RustCapX archive of
//! [`storage`](crate::storage).

use super::{MAX_RUN_BYTES, one_line};
use crate::model::Session;
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::Value;
use std::borrow::Cow;
use std::fmt;
use std::io::{self, Write};

/// What a file may describe. A small one can take a hundred times its size in memory, so this is
/// checked before anything is built. Recordings stay below it: 256 MiB hold about 700,000 frames.
struct Limits {
    bytes: u64,
    frames: usize,
    sensors: usize,
    readings: usize,
    notes: usize,
    /// The [`Cost`] of the metadata and the extras.
    values: usize,
}

const LIMITS: Limits = Limits {
    bytes: MAX_RUN_BYTES,
    frames: 1_000_000,
    sensors: 4096,
    readings: 8_000_000,
    notes: 10_000,
    values: 4_000_000,
};

/// The longest name, title or label.
const MAX_LABEL_BYTES: usize = 4096;
/// The longest comment with all import notes. One of a combined record lists those of its sources.
const MAX_TEXT_BYTES: usize = 1024 * 1024;
/// No time of a run is further from its start than this, about 115 days. Charts step through the
/// time of a run.
const MAX_TIME_S: f64 = 1e7;

/// The chosen run as a record of its own.
///
/// A record with a single run stays as it is. A shared run therefore keeps its ID when the computer
/// that imported it shares it again.
pub(super) fn select(session: &Session, run: usize) -> Result<Cow<'_, Session>> {
    let chosen = session.runs.get(run);
    let chosen = chosen.with_context(|| format!("The record has no run {}", run + 1))?;
    if session.runs.len() == 1 {
        return Ok(Cow::Borrowed(session));
    }
    Ok(Cow::Owned(crate::edit::extract(
        session,
        vec![(run, chosen.clone())],
    )))
}

/// The file for a record with one run.
pub(super) fn encode(session: &Session) -> Result<Vec<u8>> {
    encode_within(session, &LIMITS)
}

fn encode_within(session: &Session, limits: &Limits) -> Result<Vec<u8>> {
    check(session)?;
    let mut output = Limited {
        bytes: Vec::new(),
        limit: limits.bytes,
    };
    serde_json::to_writer(&mut output, session).with_context(|| {
        format!(
            "The run takes more than {} MiB. Keep a shorter part of it first",
            limits.bytes >> 20
        )
    })?;
    // This is what the other computer does with the file. Nothing is offered that would not arrive.
    let copy = decode_within(&output.bytes, limits).context("The run cannot be shared")?;
    ensure!(
        copy == *session,
        "The run holds a value that is no number, which a file cannot store"
    );
    Ok(output.bytes)
}

/// Reads a file, which may come from someone else.
pub(super) fn decode(bytes: &[u8]) -> Result<Session> {
    decode_within(bytes, &LIMITS)
}

fn decode_within(bytes: &[u8], limits: &Limits) -> Result<Session> {
    let shape: Shape = serde_json::from_slice(bytes).context("it is not a full run of RustCapX")?;
    shape.check(limits)?;
    // The shape above is the Rust format. Decode exactly that shape, without
    // cloning the bytes or probing for a second, unrelated legacy record.
    let session: Session =
        serde_json::from_slice(bytes).context("the archive is not a valid session")?;
    check(&session)?;
    Ok(session)
}

/// Whether this version writes a record exactly like that. Otherwise the file has data that this
/// one does not know, or lacks some that it does.
pub(super) fn is_exact(session: &Session, bytes: &[u8]) -> bool {
    serde_json::to_vec(session).is_ok_and(|own| own == bytes)
}

/// What a full run gives away, one point per line. The texts are those of the record.
pub(super) fn describe(session: &Session) -> Vec<String> {
    let computer = session.metadata.get("DeviceName").and_then(Value::as_str);
    let mut points = vec![
        ("Title", session.title.clone()),
        ("Comment", session.comment.clone()),
        ("Recorded", session.created.clone()),
        ("CPU", session.cpu.clone()),
        ("GPU", session.gpu.clone()),
        ("Computer", computer.unwrap_or_default().to_owned()),
    ];
    let mut details: Vec<&str> = session.metadata.keys().map(String::as_str).collect();
    for run in &session.runs {
        points.push((
            "Program",
            format!(
                "{}, process ID {}, swap chain {}",
                run.id.application, run.id.pid, run.id.swap_chain
            ),
        ));
        points.push((
            "Frames",
            format!("{} with all their timings", run.frames.len()),
        ));
        if !run.sensors.is_empty() {
            let names: Vec<_> = run.sensors.iter().map(|t| t.name.as_str()).collect();
            let names = names.join(", ");
            points.push((
                "Sensors",
                format!("{} with all their readings: {names}", run.sensors.len()),
            ));
        }
        details.extend(run.extras.keys().map(String::as_str));
    }
    points.push(("Further entries", details.join(", ")));
    points.push(("Import notes", session.warnings.join(" ")));
    points
        .into_iter()
        .map(|(name, text)| (name, one_line(&text)))
        .filter(|(_, text)| !text.is_empty())
        .map(|(name, text)| format!("{name}: {text}"))
        .collect()
}

/// Checks what the shape of a file does not tell.
fn check(session: &Session) -> Result<()> {
    let [run] = session.runs.as_slice() else {
        bail!("it holds {} runs instead of one", session.runs.len());
    };
    let record = [
        &session.title,
        &session.created,
        &session.cpu,
        &session.gpu,
        &run.id.application,
        &run.id.swap_chain,
        &run.runtime,
    ];
    let sensors = run.sensors.iter();
    let sensors = sensors.flat_map(|track| [&track.key, &track.name, &track.kind, &track.unit]);
    let frames = run.frames.iter();
    let frames = frames.flat_map(|frame| [&frame.frame_type, &frame.present_mode]);
    let mut labels = record.into_iter().chain(sensors).chain(frames.flatten());
    ensure!(
        labels.all(|label| label.len() <= MAX_LABEL_BYTES),
        "it holds a name of more than {MAX_LABEL_BYTES} bytes"
    );
    let notes: usize = session.warnings.iter().map(String::len).sum();
    ensure!(
        session.comment.len() + notes <= MAX_TEXT_BYTES,
        "its comment and import notes take more than {MAX_TEXT_BYTES} bytes"
    );
    let readings = run.sensors.iter().flat_map(|track| &track.samples);
    let readings = readings.map(|sample| sample.time_s);
    let mut times = run.frames.iter().map(|frame| frame.time_s).chain(readings);
    ensure!(
        times.all(|time_s| time_s.abs() <= MAX_TIME_S),
        "a frame or a sensor reading has no usable time"
    );
    Ok(())
}

/// Stops a file at its limit instead of filling the memory first.
struct Limited {
    bytes: Vec<u8>,
    limit: u64,
}

impl Write for Limited {
    fn write(&mut self, part: &[u8]) -> io::Result<usize> {
        if (self.bytes.len() + part.len()) as u64 > self.limit {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.bytes.extend_from_slice(part);
        Ok(part.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// How much a file holds, read without building any of it. All members that count have to be there,
/// so a record of the original CapFrameX is none of these.
#[derive(Deserialize)]
struct Shape {
    runs: Vec<RunShape>,
    metadata: Cost,
    warnings: Vec<IgnoredAny>,
}

#[derive(Deserialize)]
struct RunShape {
    frames: Vec<IgnoredAny>,
    sensors: Vec<TrackShape>,
    extras: Cost,
}

#[derive(Deserialize)]
struct TrackShape {
    samples: Vec<IgnoredAny>,
}

impl Shape {
    fn check(&self, limits: &Limits) -> Result<()> {
        let [run] = self.runs.as_slice() else {
            bail!("it holds {} runs instead of one", self.runs.len());
        };
        ensure!(!run.frames.is_empty(), "it holds no frames");
        let readings: usize = run.sensors.iter().map(|t| t.samples.len()).sum();
        for (count, limit, what) in [
            (run.frames.len(), limits.frames, "frames"),
            (run.sensors.len(), limits.sensors, "sensors"),
            (readings, limits.readings, "sensor readings"),
            (self.warnings.len(), limits.notes, "import notes"),
            (
                self.metadata.0 + run.extras.0,
                limits.values,
                "other values",
            ),
        ] {
            ensure!(count <= limit, "it holds more than {limit} {what}");
        }
        Ok(())
    }
}

/// What JSON of any shape takes in memory, in multiples of a plain [`Value`].
struct Cost(usize);

impl<'de> Deserialize<'de> for Cost {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Values;

        impl<'de> Visitor<'de> for Values {
            type Value = Cost;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any value")
            }

            fn visit_unit<E>(self) -> Result<Cost, E> {
                Ok(Cost(1))
            }

            fn visit_bool<E>(self, _: bool) -> Result<Cost, E> {
                Ok(Cost(1))
            }

            fn visit_i64<E>(self, _: i64) -> Result<Cost, E> {
                Ok(Cost(1))
            }

            fn visit_u64<E>(self, _: u64) -> Result<Cost, E> {
                Ok(Cost(1))
            }

            fn visit_f64<E>(self, _: f64) -> Result<Cost, E> {
                Ok(Cost(1))
            }

            fn visit_str<E>(self, _: &str) -> Result<Cost, E> {
                Ok(Cost(1))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Cost, A::Error> {
                let mut cost = 1;
                while let Some(Cost(value)) = seq.next_element()? {
                    cost += value;
                }
                Ok(Cost(cost))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Cost, A::Error> {
                // Even an object with one member has room for eleven.
                let mut cost = 20;
                while let Some((_, Cost(value))) = map.next_entry::<IgnoredAny, Cost>()? {
                    cost += value + 2;
                }
                Ok(Cost(cost))
            }
        }

        deserializer.deserialize_any(Values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Frame, Metadata, Run, Sample, SensorTrack, StreamId};
    use serde_json::json;

    /// A record with 3 frames, a sensor with 2 readings, a note and metadata that cost 23.
    fn record() -> Session {
        Session {
            metadata: Metadata::from([("OS".to_owned(), json!("Windows 11"))]),
            warnings: vec!["a note".into()],
            runs: vec![Run {
                frames: vec![Frame::default(); 3],
                sensors: vec![SensorTrack {
                    samples: vec![Sample::default(); 2],
                    ..SensorTrack::default()
                }],
                ..Run::default()
            }],
            ..Session::default()
        }
    }

    fn reason<T: fmt::Debug>(result: Result<T>) -> String {
        format!("{:#}", result.unwrap_err())
    }

    #[test]
    fn a_record_is_read_as_it_was_written() {
        let mut session = record();
        session.title = "\"quoted\" \\ 게임 \u{1}".into();
        session.runs[0].frames[1].present_ms = Some(0.1 + 0.2);
        session.runs[0].frames[2].animation_ms = Some(-0.0);
        session.runs[0].sensors[0].samples[0].value = Some(1e-300);
        session.runs[0]
            .extras
            .insert("nested".into(), json!({"b": [1, 2.0, null], "a": u64::MAX}));
        let bytes = encode(&session).unwrap();
        let copy = decode(&bytes).unwrap();
        assert_eq!(copy, session);
        assert_eq!(encode(&copy).unwrap(), bytes);
        assert!(is_exact(&copy, &bytes));

        // Another version may have written more. It is not lost in silence.
        let text = String::from_utf8(bytes).unwrap();
        let longer = text.replacen("{\"title\"", "{\"future\":1,\"title\"", 1);
        assert_ne!(longer, text);
        let read = decode(longer.as_bytes()).unwrap();
        assert_eq!(read, session);
        assert!(!is_exact(&read, longer.as_bytes()));
    }

    #[test]
    fn every_limit_counts() {
        let session = record();
        let bytes = encode(&session).unwrap();
        let exact = || Limits {
            bytes: bytes.len() as u64,
            frames: 3,
            sensors: 1,
            readings: 2,
            notes: 1,
            // One object with one text, and the empty extras.
            values: 23 + 20,
        };
        assert_eq!(encode_within(&session, &exact()).unwrap(), bytes);
        type Reduction = (&'static str, fn(&mut Limits));
        let lower: [Reduction; 6] = [
            ("MiB", |limits| limits.bytes -= 1),
            ("2 frames", |limits| limits.frames -= 1),
            ("0 sensors", |limits| limits.sensors -= 1),
            ("1 sensor readings", |limits| limits.readings -= 1),
            ("0 import notes", |limits| limits.notes -= 1),
            ("42 other values", |limits| limits.values -= 1),
        ];
        for (expected, change) in lower {
            let mut limits = exact();
            change(&mut limits);
            let reason = reason(encode_within(&session, &limits));
            assert!(reason.contains(expected), "{reason}");
        }
    }

    #[test]
    fn json_of_any_shape_has_a_cost() {
        for (text, expected) in [
            ("null", 1),
            ("[]", 1),
            ("{}", 20),
            (r#"[1, -2, 0.5, "text", true]"#, 6),
            (r#"{"a": [null, {"b": 1}]}"#, 47),
        ] {
            let Cost(cost) = serde_json::from_str(text).unwrap();
            assert_eq!(cost, expected, "{text}");
        }
    }

    #[test]
    fn what_a_file_cannot_hold_is_refused() {
        let mut session = record();
        session.runs[0].frames[1].time_s = f64::NAN;
        assert!(reason(encode(&session)).contains("no usable time"));
        let mut session = record();
        session.runs[0].frames[1].present_ms = Some(f64::INFINITY);
        assert!(reason(encode(&session)).contains("no number"));
        let mut session = record();
        session.runs[0].id.swap_chain = "x".repeat(MAX_LABEL_BYTES + 1);
        assert!(reason(encode(&session)).contains("a name of more than"));
        let mut session = record();
        session.comment = "x".repeat(MAX_TEXT_BYTES);
        assert!(reason(encode(&session)).contains("its comment"));
        assert!(reason(encode(&Session::default())).contains("0 runs"));
    }

    #[test]
    fn a_file_from_someone_else_is_checked() {
        let file = |runs: Value| json!({"runs": runs, "metadata": {}, "warnings": []}).to_string();
        let run = |frames: Value| json!({"frames": frames, "sensors": [], "extras": {}});
        let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
        for (text, expected) in [
            (String::new(), "not a full run"),
            ("null".to_owned(), "not a full run"),
            (deep, "not a full run"),
            (
                r#"{"Hash": "1", "Info": {}, "Runs": [{}]}"#.to_owned(),
                "not a full run",
            ),
            (file(json!([])), "0 runs"),
            (file(json!([run(json!([{}])), run(json!([{}]))])), "2 runs"),
            (file(json!([run(json!([]))])), "no frames"),
            (
                file(json!([run(json!([{"time_s": 1e300}]))])),
                "no usable time",
            ),
        ] {
            let reason = reason(decode(text.as_bytes()));
            assert!(reason.contains(expected), "{reason}");
        }
        assert!(decode(file(json!([run(json!([{}]))])).as_bytes()).is_ok());
    }

    #[test]
    fn one_of_several_runs_becomes_a_record_of_its_own() {
        let mut session = record();
        let mut second = session.runs[0].clone();
        second.id = StreamId {
            application: "second.exe".into(),
            ..StreamId::default()
        };
        session.runs.push(second.clone());
        session.warnings = vec!["Run 1: first".into(), "Run 2: second".into(), "both".into()];
        session.metadata.insert("Hash".into(), json!("of both"));

        let selected = select(&session, 1).unwrap();
        assert_eq!(selected.runs, [second]);
        assert_eq!(selected.warnings, ["second", "both"]);
        // The checksum of the whole record is not one of this run.
        assert_eq!(selected.metadata.len(), 1);
        let again = select(&selected, 0).unwrap();
        assert!(matches!(again, Cow::Borrowed(_)));
        assert_eq!(again, selected);
        assert!(select(&session, 2).is_err());
    }

    #[test]
    fn the_description_names_what_is_private() {
        let mut session = record();
        session.title = "Two\nlines \u{202e}reversed".into();
        session.comment = "word ".repeat(1000);
        session
            .metadata
            .insert("DeviceName".into(), json!("JANE-PC"));
        session.runs[0].id.application = "game.exe".into();
        session.runs[0].id.pid = 42;
        session.runs[0].sensors[0].name = "GPU Power".into();
        let lines = describe(&session);
        for expected in [
            "Title: Two lines reversed",
            "Computer: JANE-PC",
            "Program: game.exe, process ID 42, swap chain",
            "Frames: 3 with all their timings",
            "Sensors: 1 with all their readings: GPU Power",
            "Further entries: DeviceName, OS",
            "Import notes: a note",
        ] {
            assert!(lines.iter().any(|line| line == expected), "{lines:?}");
        }
        let comment = lines.iter().find(|line| line.starts_with("Comment: "));
        let comment = comment.unwrap();
        assert!(comment.ends_with('…') && comment.len() < 200, "{comment}");
        assert!(!lines.iter().any(|line| line.starts_with("CPU")));
    }
}
