//! Live tools are granted independently at server startup. No tool argument selects a
//! process, an executable, a sensor provider or a destination for the recording.

use super::labels;
use crate::model::{Run, SensorTrack, Session, Timing};
use crate::native_capture::{NativeCapture, NoNativeEvents};
use crate::{analysis, telemetry};
use serde_json::{Map, Value, json};
use std::time::{Duration, Instant};

const START: &str = "rustcapx_start_capture";
const STOP: &str = "rustcapx_stop_capture";
const STATUS: &str = "rustcapx_get_capture_status";
const SNAPSHOT: &str = "rustcapx_get_live_sensor_snapshot";
const MAX_SECONDS: u64 = 300;
const MAX_SENSORS: usize = 256;

pub(super) struct Live {
    pid: Option<u32>,
    // Keep the original process handle for the whole grant. If it was unavailable at
    // startup or the process exits, a different process reusing its ID never qualifies.
    target_alive: Option<Box<dyn Fn() -> bool + Send>>,
    sensors: bool,
    recording: Option<Recording>,
    // Keep the last outcome available to repeated polls, but hand over the data only once.
    last: Value,
    completed: Option<Session>,
}

struct Recording {
    // Dropping the connection also drops the native handle and ends its trace.
    handle: NativeCapture,
    began: Instant,
    duration: Duration,
    stopping: bool,
}

impl Live {
    pub(super) fn new(pid: Option<u32>, sensors: bool) -> Self {
        let pid = pid.filter(|&id| id != 0);
        #[cfg(all(windows, not(test)))]
        let target_alive = pid.and_then(|id| {
            let alive = crate::native_capture::pin_target(id).ok()?;
            Some(Box::new(alive) as Box<dyn Fn() -> bool + Send>)
        });
        // Unit tests never open a process. Unsupported platforms fail closed as well.
        #[cfg(any(not(windows), test))]
        let target_alive = None;
        Self {
            pid,
            target_alive,
            sensors,
            recording: None,
            last: json!({"state": "idle"}),
            completed: None,
        }
    }

    pub(super) fn list(&self) -> Vec<Value> {
        let mut tools = Vec::new();
        if self.pid.is_some() {
            tools.push(tool(
                START,
                "Start a native frame capture",
                "Record DXGI and Direct3D 9 Present calls for the process running at grant time. \
                 The timer stops the capture even without further requests. Poll \
                 rustcapx_get_capture_status for completion before starting another capture.",
            ));
            tools.push(tool(
                STOP,
                "Stop the current frame capture",
                "Request an early stop. Delivery of the last events can take a few seconds. \
                 Poll rustcapx_get_capture_status until completed or failed.",
            ));
            tools.push(tool(
                STATUS,
                "Check frame capture progress",
                "Return idle, recording, stopping, completed or failed. The preview covers \
                 recent frames of one active swap chain, with times in seconds and Present FPS. \
                 Completion makes the recording available in memory through rustcapx_list_sessions \
                 and reports event losses and the reason the capture ended.",
            ));
        }
        if self.sensors {
            tools.push(tool(
                SNAPSHOT,
                "Read live system sensors",
                "Sample system-wide CPU, RAM and GPU readings on Windows for about a second. \
                 Missing values are null. Sampling ends with this request and is independent \
                 of frame capture.",
            ));
        }
        tools
    }

    pub(super) fn call(&mut self, name: &str, args: &Map<String, Value>) -> Result<Value, String> {
        if name != START && !args.is_empty() {
            return Err("This tool takes no arguments".into());
        }
        match (name, self.pid) {
            (START, Some(pid)) => self.start(pid, duration(args)?),
            (STATUS, Some(_)) => Ok(self.status(false)),
            (STOP, Some(_)) => Ok(self.status(true)),
            (SNAPSHOT, _) if self.sensors => snapshot(),
            _ => Err("Unknown or disabled live tool".into()),
        }
    }

    pub(super) fn take_session(&mut self, id: usize) -> Option<Session> {
        let session = self.completed.take()?;
        self.last["session"] = json!(id);
        Some(session)
    }

    fn start(&mut self, pid: u32, duration: Duration) -> Result<Value, String> {
        if self.recording.is_some() || self.completed.is_some() {
            return Err("Check rustcapx_get_capture_status before starting another capture".into());
        }
        if self.target_alive.as_ref().is_none_or(|alive| !alive()) {
            let message = "The granted process was unavailable at startup or has exited. \
                           Live capture requires a running process on Windows.";
            self.last = json!({"state": "failed", "diagnostic": message});
            return Err(message.into());
        }
        // Native errors can include a process name. Return only our own diagnostics.
        let handle = NativeCapture::start(pid, duration).map_err(|_| {
            let message = "Native capture could not start. Check that the granted process is \
                           running on Windows and this account already has ETW access.";
            self.last = json!({"state": "failed", "diagnostic": message});
            message.to_owned()
        })?;
        self.recording = Some(Recording {
            handle,
            began: Instant::now(),
            duration,
            stopping: false,
        });
        Ok(json!({"state": "recording", "duration_s": duration.as_secs()}))
    }

    fn status(&mut self, stop: bool) -> Value {
        let Some(recording) = &mut self.recording else {
            return self.last.clone();
        };
        if stop && !recording.stopping {
            recording.handle.stop();
            recording.stopping = true;
        }
        if let Some(result) = recording.handle.try_finish() {
            self.recording = None;
            self.finish(result);
            return self.last.clone();
        }
        let elapsed = recording.began.elapsed();
        let stopping = recording.stopping || elapsed >= recording.duration;
        json!({
            "state": if stopping { "stopping" } else { "recording" },
            "duration_s": recording.duration.as_secs(),
            "elapsed_s": elapsed.as_secs_f64(),
            "events_received": recording.handle.has_events(),
            "preview": recording.handle.preview().filter(|run| Some(run.id.pid) == self.pid)
                .as_ref().map(preview),
        })
    }

    fn finish(&mut self, result: anyhow::Result<Session>) {
        if let Err(error) = &result
            && let Some(silent) = error.downcast_ref::<NoNativeEvents>()
        {
            self.last = json!({
                "state": "failed",
                "diagnostic": "The trace finished without any DXGI or Direct3D 9 Present events.",
                "covered_s": silent.covered_s,
            });
        } else if let Ok(session) = result
            && !session.runs.is_empty()
            && session.runs.iter().all(|run| Some(run.id.pid) == self.pid)
        {
            self.last = completion(&session);
            self.completed = Some(session);
        } else {
            self.last = json!({
                "state": "failed",
                "diagnostic": "No usable capture. Check that the process was presenting \
                    through DXGI or Direct3D 9 and that the trace could finish.",
            });
        }
    }
}

fn duration(args: &Map<String, Value>) -> Result<Duration, String> {
    if args.len() == 1
        && let Some(seconds) = args.get("duration_s").and_then(Value::as_u64)
        && (1..=MAX_SECONDS).contains(&seconds)
    {
        return Ok(Duration::from_secs(seconds));
    }
    Err(format!(
        "Pass only duration_s, an integer from 1 to {MAX_SECONDS}"
    ))
}

fn tool(name: &str, title: &str, description: &str) -> Value {
    let mut schema = json!({
        "type": "object", "properties": {}, "required": [], "additionalProperties": false,
    });
    if name == START {
        schema["properties"]["duration_s"] = json!({
            "type": "integer", "minimum": 1, "maximum": MAX_SECONDS,
            "description": "Maximum recording time in seconds",
        });
        schema["required"] = json!(["duration_s"]);
    }
    json!({
        "name": name, "title": title, "description": description,
        "inputSchema": schema,
        "annotations": {
            "readOnlyHint": matches!(name, STATUS | SNAPSHOT),
            "destructiveHint": false,
            "idempotentHint": name != START,
            "openWorldHint": false,
        },
    })
}

fn preview(run: &Run) -> Value {
    json!({
        "frames": run.frames.len(),
        "last_frame_s": run.frames.last().map(|frame| frame.time_s),
        "avg_fps": analysis::analyze(run, Timing::Present, None).map(|metrics| metrics.avg_fps),
    })
}

fn completion(session: &Session) -> Value {
    let capture = session.metadata.get("capture").unwrap_or(&Value::Null);
    let end = capture["end"].as_str().filter(|reason| {
        matches!(
            *reason,
            "complete" | "stopped" | "frame limit" | "trace session ended" | "process exited"
        )
    });
    json!({
        "state": "completed",
        "runs": session.runs.len(),
        "frames": session.runs.iter().map(|run| run.frames.len()).sum::<usize>(),
        "duration_s": capture["duration_s"].as_f64(),
        "covered_s": capture["covered_s"].as_f64(),
        "end": end,
        "diagnostics": {
            "warnings": session.warnings.len(),
            "events_lost": capture["events_lost"].as_u64(),
            "buffers_lost": capture["buffers_lost"].as_u64(),
            "loss_notices": capture["loss_notices"].as_u64(),
            "results_unreadable": capture["results_unreadable"].as_u64(),
            "returns_without_start": capture["returns_without_start"].as_u64(),
            "results": capture["results"].as_str().filter(|value|
                matches!(*value, "recorded" | "missing" | "unavailable")),
        },
    })
}

fn snapshot() -> Result<Value, String> {
    let recorder = telemetry::Recorder::start_at(Instant::now(), Duration::from_secs(1), true)
        .map_err(|_| "Could not start system sensors. Live sensors require Windows.".to_owned())?;
    // CPU and GPU counters need two reads at least one second apart. Keep just the
    // latest sample, including gaps, and stop the workers before returning.
    std::thread::sleep(Duration::from_millis(1250));
    let tracks = recorder.latest();
    let (_, warnings) = recorder.finish_with_warnings();
    Ok(sensor_rows(&tracks, warnings.len()))
}

fn sensor_rows(tracks: &[SensorTrack], warnings: usize) -> Value {
    let rows: Vec<_> = tracks
        .iter()
        .take(MAX_SENSORS)
        .map(|track| {
            json!({
                "name": labels::sensor_name(&track.name),
                "kind": labels::listed(&track.kind, labels::KINDS),
                "unit": labels::listed(&track.unit, labels::UNITS),
                "value": track.samples.last().and_then(|sample| sample.value),
            })
        })
        .collect();
    json!({"sensors": rows, "warnings": warnings, "truncated": tracks.len() > MAX_SENSORS})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Frame, Sample, StreamId};

    #[test]
    fn grants_are_independent_and_never_selectable_by_a_caller() {
        let args = Map::new();
        for pid in [None, Some(0)] {
            let mut live = Live::new(pid, false);
            assert!(live.list().is_empty());
            for name in [START, STOP, STATUS, SNAPSHOT] {
                assert!(live.call(name, &args).is_err());
            }
        }
        let mut sensors = Live::new(None, true);
        assert_eq!(sensors.list().len(), 1);
        assert_eq!(sensors.list()[0]["name"], SNAPSHOT);
        assert!(sensors.call(STATUS, &args).is_err());
        let mut capture = Live::new(Some(123), false);
        assert_eq!(capture.list().len(), 3);
        assert!(capture.call(SNAPSHOT, &args).is_err());
        assert_eq!(capture.call(STATUS, &args).unwrap()["state"], "idle");
        assert_eq!(capture.call(STOP, &args).unwrap()["state"], "idle");
        assert!(capture.take_session(17).is_none());

        let mut both = Live::new(Some(123), true);
        let tools = both.list();
        assert_eq!(tools.len(), 4);
        for tool in tools {
            let name = tool["name"].as_str().unwrap();
            let schema = &tool["inputSchema"];
            assert_eq!(schema["additionalProperties"], false);
            assert_eq!(
                tool["annotations"]["readOnlyHint"],
                matches!(name, STATUS | SNAPSHOT)
            );
            if name == START {
                assert_eq!(schema["required"], json!(["duration_s"]));
                assert_eq!(schema["properties"]["duration_s"]["maximum"], MAX_SECONDS);
            } else {
                assert_eq!(schema["properties"], json!({}));
                let extra = json!({"pid": 123});
                assert!(both.call(name, extra.as_object().unwrap()).is_err());
            }
        }
        assert!(both.call("cfx_start_capture", &args).is_err());
    }

    #[test]
    fn only_a_bounded_integer_duration_is_accepted() {
        for args in [
            json!({}),
            json!({"duration_s": null}),
            json!({"duration_s": true}),
            json!({"duration_s": -1}),
            json!({"duration_s": 0}),
            json!({"duration_s": 1.5}),
            json!({"duration_s": "10"}),
            json!({"duration_s": MAX_SECONDS + 1}),
            json!({"duration_s": 5, "pid": 123}),
            json!({"duration_s": 5, "output": "a.json"}),
            json!({"duration_s": 5, "sensors": true}),
        ] {
            assert!(duration(args.as_object().unwrap()).is_err());
        }
        for seconds in [1, MAX_SECONDS] {
            let args = json!({"duration_s": seconds});
            assert_eq!(
                duration(args.as_object().unwrap()).unwrap().as_secs(),
                seconds
            );
        }
    }

    #[test]
    fn an_unavailable_target_is_never_reopened_by_number() {
        let mut live = Live::new(Some(123), false);
        let args = json!({"duration_s": 1});
        assert!(live.call(START, args.as_object().unwrap()).is_err());
        live.target_alive = Some(Box::new(|| false));
        assert!(live.call(START, args.as_object().unwrap()).is_err());
        assert_eq!(live.call(STATUS, &Map::new()).unwrap()["state"], "failed");
        assert!(live.take_session(17).is_none());
    }

    fn fixture(pid: u32) -> Session {
        let run = Run {
            id: StreamId {
                pid,
                application: "private.exe".into(),
                ..StreamId::default()
            },
            frames: vec![
                Frame::default(),
                Frame {
                    time_s: 0.01,
                    present_ms: Some(10.0),
                    ..Frame::default()
                },
            ],
            ..Run::default()
        };
        let mut session = Session {
            runs: vec![run],
            warnings: vec!["private warning".into()],
            ..Session::default()
        };
        session.metadata.insert(
            "capture".into(),
            json!({
                "end": "stopped", "covered_s": 0.02, "events_lost": 2, "buffers_lost": "private"
            }),
        );
        session
    }

    #[test]
    fn completion_is_reported_repeatedly_and_delivered_once() {
        let mut live = Live::new(Some(123), false);
        let session = fixture(123);
        let recent = preview(&session.runs[0]);
        assert_eq!(recent["frames"], 2);
        assert_eq!(recent["avg_fps"], 100.0);
        assert!(!recent.to_string().contains("private"));
        live.finish(Ok(session.clone()));
        let status = live.call(STATUS, &Map::new()).unwrap();
        assert_eq!(status["state"], "completed");
        assert_eq!(status["end"], "stopped");
        assert_eq!(status["diagnostics"]["warnings"], 1);
        assert_eq!(status["diagnostics"]["events_lost"], 2);
        assert!(status["diagnostics"]["buffers_lost"].is_null());
        assert!(!status.to_string().contains("private"));
        assert_eq!(live.take_session(17), Some(session));
        let mut assigned = status;
        assigned["session"] = json!(17);
        assert_eq!(live.call(STOP, &Map::new()).unwrap(), assigned);
        assert_eq!(live.call(STATUS, &Map::new()).unwrap(), assigned);
        assert!(live.take_session(17).is_none());
    }

    #[test]
    fn failures_and_unexpected_processes_never_publish_data() {
        let mut live = Live::new(Some(123), false);
        let mut mixed = fixture(123);
        mixed.runs.extend(fixture(456).runs);
        for result in [
            Err(anyhow::anyhow!("private.exe")),
            Ok(mixed),
            Ok(Session::default()),
        ] {
            live.finish(result);
            let status = live.call(STATUS, &Map::new()).unwrap();
            assert_eq!(status["state"], "failed");
            assert!(!status.to_string().contains("private"));
            assert!(live.take_session(17).is_none());
        }
    }

    #[test]
    fn a_silent_trace_reports_only_the_time_and_a_fixed_explanation() {
        let mut live = Live::new(Some(123), false);
        live.finish(Err(NoNativeEvents {
            covered_s: 1.5,
            reason: "private.exe".into(),
        }
        .into()));
        let status = live.call(STATUS, &Map::new()).unwrap();
        assert_eq!(status["state"], "failed");
        assert_eq!(status["covered_s"], 1.5);
        assert!(!status.to_string().contains("private"));
        assert!(live.take_session(17).is_none());
    }

    #[test]
    fn snapshots_withhold_keys_and_preserve_gaps() {
        let mut track = SensorTrack {
            key: "private".into(),
            name: "GPU Core".into(),
            kind: "Load".into(),
            unit: "%".into(),
            samples: vec![Sample {
                time_s: 0.,
                value: Some(42.),
            }],
        };
        let first = sensor_rows(std::slice::from_ref(&track), 0);
        assert_eq!(first["sensors"][0]["value"], 42.);
        assert!(!first.to_string().contains("private"));
        track.samples.push(Sample {
            time_s: 1.,
            value: None,
        });
        track.name = "private".into();
        let response = sensor_rows(&vec![track; MAX_SENSORS + 1], 1);
        assert!(response["sensors"][0]["value"].is_null());
        assert!(!response.to_string().contains("private"));
        assert_eq!(response["sensors"].as_array().unwrap().len(), MAX_SENSORS);
        assert_eq!(response["truncated"], true);
    }
}
