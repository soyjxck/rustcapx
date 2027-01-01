//! Contracts exercised by the legacy SessionCaptureData.LineWise enumerator.
//! The separate tools/verify_legacy.py probe also executes the original reader.
use rustcapx::model::{Frame, Run, Session};
use rustcapx::session_json;

fn recording() -> Session {
    Session {
        title: "Compatibility".into(),
        runs: vec![Run {
            frames: (0..3)
                .map(|i| Frame {
                    time_s: i as f64 * 0.010,
                    present_ms: Some(10.0),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[test]
fn legacy_row_reader_can_index_every_channel_when_only_presents_are_known() {
    let session = recording();
    let mut bytes = Vec::new();
    session_json::write(&mut bytes, &session).unwrap();
    let parsed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let data = &parsed["Runs"][0]["CaptureData"];
    for key in [
        "TimeInSeconds",
        "MsBetweenPresents",
        "MsInPresentAPI",
        "MsBetweenDisplayChange",
        "MsUntilRenderComplete",
        "MsUntilDisplayed",
        "QPCTime",
        "PresentMode",
        "AllowsTearing",
        "SyncInterval",
        "Dropped",
        "PcLatency",
        "AnimationError",
        "GpuActive",
        "CpuActive",
    ] {
        assert_eq!(
            data[key].as_array().map(Vec::len),
            Some(3),
            "missing or truncated {key}"
        );
    }
    // The legacy charts use zero-filled latency and busy arrays for unsupported
    // channels. The native gap map must prevent these from becoming observations.
    for key in ["PcLatency", "GpuActive", "CpuActive"] {
        assert!(
            data[key]
                .as_array()
                .unwrap()
                .iter()
                .all(|v| v.as_f64() == Some(0.0)),
            "{key}"
        );
    }
    assert_eq!(
        data["AnimationError"],
        serde_json::json!(["NaN", "NaN", "NaN"])
    );
    let decoded = session_json::read(&bytes[..]).unwrap();
    for frame in &decoded.runs[0].frames {
        assert_eq!(frame.present_ms, Some(10.0));
        assert!(frame.latency_ms.is_none() && frame.animation_ms.is_none());
        assert!(frame.gpu_busy_ms.is_none() && frame.cpu_busy_ms.is_none());
        assert!(
            frame.dropped.is_none() && frame.tearing.is_none() && frame.sync_interval.is_none()
        );
    }
}

#[test]
fn channel_measurements_are_not_shifted_into_another_run() {
    let mut session = recording();
    let mut other = session.runs[0].clone();
    other.frames[1].gpu_busy_ms = Some(6.5);
    session.runs.push(other);
    let mut bytes = Vec::new();
    session_json::write(&mut bytes, &session).unwrap();
    let read = session_json::read(&bytes[..]).unwrap();
    let busy = read
        .runs
        .iter()
        .flat_map(|r| r.frames.iter().map(|f| f.gpu_busy_ms))
        .collect::<Vec<_>>();
    assert_eq!(busy, [None, None, None, None, Some(6.5), None]);
}
