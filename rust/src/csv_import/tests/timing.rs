use super::*;
use crate::model::FrameKind;

fn readings(run: &Run, key: &str) -> Vec<Option<f64>> {
    let track = run.sensors.iter().find(|track| track.key == key).unwrap();
    assert_eq!(track.unit, "ms");
    assert_eq!(
        track.samples.iter().map(|s| s.time_s).collect::<Vec<_>>(),
        times(run)
    );
    track.samples.iter().map(|s| s.value).collect()
}

#[test]
fn input_events_and_instrumented_starts_never_fill_in_pc_latency() {
    for prefix in ["", "Ms"] {
        let session = import(&format!(
            "{HEADER},FrameType,MsPCLatency,{prefix}AllInputToPhotonLatency,\
             {prefix}ClickToPhotonLatency,{prefix}InstrumentedLatency\n\
             Game.exe,7,0xA1,DXGI,0,100,10,5,11,Application,NA,21,20,16\n\
             Game.exe,7,0xA1,DXGI,0,100,0,5,12,AMD FSR-FG,32,0,NA,17\n\
             Game.exe,7,0xA1,DXGI,0,100.01,10,5,13,Unknown,0,21,20,NA\n\
             Game.exe,7,0xA1,DXGI,0,100.02,10,5,14,Repeated,NA,21,20,16\n"
        ));
        let run = only_run(&session);
        assert_eq!(times(run), [0.0, 0.0, 0.01, 0.02]);
        assert_eq!(run.sensors.len(), 3);
        assert_eq!(FrameKind::of(&run.frames[1]), FrameKind::Generated);
        assert_eq!(FrameKind::of(&run.frames[2]), FrameKind::Unknown);
        assert_eq!(FrameKind::of(&run.frames[3]), FrameKind::Repeated);
        assert_eq!(
            run.frames.iter().map(|f| f.latency_ms).collect::<Vec<_>>(),
            [None, Some(32.), None, None]
        );
        let csv = &session.metadata["csv"];
        assert_eq!(csv["layout"], "PresentMon");
        assert_eq!(csv["fields"]["latency_ms"], "MsPCLatency");
        assert_eq!(csv["fields"]["until_displayed_ms"], "MsUntilDisplayed");
        assert_eq!(csv["left_out"], json!([]));
        for (suffix, expected) in [
            (
                "AllInputToPhotonLatency",
                [Some(21.), None, Some(21.), Some(21.)],
            ),
            (
                "ClickToPhotonLatency",
                [Some(20.), None, Some(20.), Some(20.)],
            ),
            (
                "InstrumentedLatency",
                [Some(16.), Some(17.), None, Some(16.)],
            ),
        ] {
            let header = format!("{prefix}{suffix}");
            let key = header.to_ascii_lowercase();
            assert_eq!(csv["tracks"][key.as_str()], header);
            assert_eq!(readings(run, &key), expected);
        }
        let mut bytes = Vec::new();
        crate::session_json::write(&mut bytes, &session).unwrap();
        let saved = crate::session_json::read(&bytes[..]).unwrap();
        assert_eq!(saved.metadata["csv"], *csv);
        for track in &run.sensors {
            assert!(only_run(&saved).sensors.contains(track));
        }
    }
}

#[test]
fn cpu_to_display_and_input_to_present_keep_their_own_endpoints() {
    let session = import(
        "Application,ProcessID,SwapChainAddress,CPUStartTime,FrameTime,CPUBusy,\
         DisplayLatency,DisplayedTime,msSinceInput,ClickToPhotonLatency\n\
         Game.exe,7,0xA1,0,10,3,24,8,6,NA\n\
         Game.exe,7,0xA1,10,10,0,25,9,0,0\n",
    );
    let run = only_run(&session);
    assert_eq!(readings(run, "displaylatency"), [Some(24.), Some(25.)]);
    assert_eq!(readings(run, "mssinceinput"), [Some(6.), None]);
    assert!(run.frames.iter().all(|frame| frame.latency_ms.is_none()));
    assert_eq!(run.frames[0].until_displayed_ms, Some(21.));
    assert_eq!(run.frames[1].until_displayed_ms, None);
    assert!(!run.sensors.iter().any(|t| t.key == "clicktophotonlatency"));
    let csv = &session.metadata["csv"];
    assert_eq!(
        csv["tracks"]["clicktophotonlatency"],
        "ClickToPhotonLatency"
    );
    assert_eq!(csv["fields"]["display_ms"], "DisplayedTime");
    assert_eq!(
        csv["fields"]["until_displayed_ms"],
        "DisplayLatency - CPUBusy"
    );
    assert!(csv["fields"].get("latency_ms").is_none());
}

#[test]
fn streams_and_input_columns_do_not_borrow_each_others_measurements() {
    let session = import(
        "Application,ProcessID,SwapChainAddress,TimeInSeconds,MsBetweenPresents,\
         ClickToPhotonLatency,MsClickToPhotonLatency,MsPCLatency,Latency\n\
         Game.exe,7,0xA1,1.0,10,12,NA,NA,99\n\
         Game.exe,7,0xB2,1.1,10,NA,17,31,99\n\
         Game.exe,7,0xA1,1.01,10,NA,13,NA,99\n",
    );
    let [first, second] = &session.runs[..] else {
        panic!("expected two streams")
    };
    assert_eq!(readings(first, "clicktophotonlatency"), [Some(12.), None]);
    assert_eq!(readings(first, "msclicktophotonlatency"), [None, Some(13.)]);
    assert!(first.frames.iter().all(|f| f.latency_ms.is_none()));
    assert_eq!(second.sensors.len(), 1);
    assert_eq!(readings(second, "msclicktophotonlatency"), [Some(17.)]);
    assert_eq!(second.frames[0].latency_ms, Some(31.));
    assert_eq!(session.metadata["csv"]["left_out"], json!(["Latency"]));
}

#[test]
fn an_impossible_display_difference_does_not_erase_the_recorded_latency() {
    let session = import(
        "Application,ProcessID,SwapChainAddress,TimeInSeconds,MsBetweenPresents,\
         DisplayLatency,CPUBusy\nGame.exe,7,0xA1,1.0,10,8,9\n",
    );
    let run = only_run(&session);
    assert_eq!(readings(run, "displaylatency"), [Some(8.)]);
    assert_eq!(run.frames[0].until_displayed_ms, None);
    assert!(
        session.metadata["csv"]["fields"]
            .get("until_displayed_ms")
            .is_none()
    );
}

#[test]
fn frameview_simulation_steps_do_not_establish_frame_origin_or_cadence() {
    // FrameView burst with separate simulation, present, display and PC timings.
    let session = import(
        "Application,ProcessID,SwapChainAddress,TimeInSeconds,MsBetweenSimulationStart,\
         MsBetweenPresents,MsBetweenDisplayChange,MsPCLatency,Frame Gen Multiplier\n\
         Game.exe,7,0xA1,88.148069,3.522,0.318,3.518,39.344,6\n\
         Game.exe,7,0xA1,88.148255,3.522,0.186,3.516,42.860,6\n\
         Game.exe,7,0xA1,88.148410,3.522,0.155,3.518,46.378,6\n",
    );
    let run = only_run(&session);
    assert_eq!(readings(run, "msbetweensimulationstart"), [Some(3.522); 3]);
    assert_eq!(
        intervals(run),
        [Some(318.0 / 1000.0), Some(0.186), Some(0.155)]
    );
    assert_eq!(run.frames[1].display_ms, Some(3.516));
    assert_eq!(run.frames[1].latency_ms, Some(42.86));
    assert!(run.frames.iter().all(|frame| frame.frame_type.is_none()));
    let csv = &session.metadata["csv"];
    assert_eq!(csv["layout"], "FrameView");
    assert_eq!(csv["tracks"]["framegenmultiplier"], "Frame Gen Multiplier");
    assert_eq!(csv["fields"]["display_ms"], "MsBetweenDisplayChange");
    assert_eq!(csv["fields"]["present_ms"], "MsBetweenPresents");
}

#[test]
fn only_the_two_recorded_afmf_spellings_allow_a_shared_present() {
    for (label, expected) in [
        ("AMD_AFMF", Some(10.)),
        ("AMD AFMF", Some(10.)),
        ("unknown AFMF mode", None),
    ] {
        let session = import(&format!(
            "{CPU_HEADER},FrameType\n\
             Game.exe,7,0xA1,0,10,4,6,Application\n\
             Game.exe,7,0xA1,10,0,0,0,{label}\n\
             Game.exe,7,0xA1,10,10,4,6,Application\n"
        ));
        assert_eq!(only_run(&session).frames[2].present_ms, expected);
    }
}

#[test]
fn negative_duplicate_and_invalid_input_measurements_are_diagnosed() {
    let text = format!(
        "{HEADER},MsClickToPhotonLatency\n{},-1\n{},7\n",
        row(1.),
        row(1.01)
    );
    let session = import(&text);
    assert_eq!(
        readings(only_run(&session), "msclicktophotonlatency"),
        [None, Some(7.)]
    );
    assert_warnings(&session, &["below 0: 1, the first in line 2", "only 2"]);
    assert!(
        failure(&text.replace(",-1", ",inf"))
            .contains("Line 2: MsClickToPhotonLatency is not finite")
    );
    assert!(
        failure(&format!(
            "{HEADER},MsClickToPhotonLatency,msclicktophotonlatency\n"
        ))
        .contains("two columns named")
    );
}

#[test]
fn newer_cpu_intervals_are_separate_from_measured_present_intervals() {
    for column in ["FrameTime", "FrameTimeApp", "MsBetweenAppStart"] {
        let session = import(&format!(
            "Application,ProcessID,SwapChainAddress,CPUStartTime,{column},MsCPUBusy\n\
             Game.exe,7,0xA1,0,20,4\n\
             Game.exe,7,0xA1,20,20,12\n\
             Game.exe,7,0xA1,40,20,4\n"
        ));
        let run = only_run(&session);
        assert_eq!(readings(run, &column.to_ascii_lowercase()), [Some(20.); 3]);
        assert_eq!(intervals(run), [None, Some(28.), Some(12.)]);
        assert_eq!(
            session.metadata["csv"]["fields"]["present_ms"],
            "CPUStartTime + MsCPUBusy"
        );
        assert!(run.frames.iter().all(|f| f.frame_type.is_none()));
    }
}

#[test]
#[ignore = "requires original CSVs under fixtures/recordings"]
fn real_frameview_captures_keep_every_simulation_and_pc_measurement() {
    for (file, count, simulation, pc) in [
        (
            "FrameView_AmdRyzen9850X3D_Trimmed.csv",
            150,
            533.883,
            6522.545,
        ),
        ("FrameView_RtxSparkN1X_Trimmed.csv", 149, 846.933, 9951.859),
        (
            "FrameView_Stalker2-Win64-Shipping.exe_2026_11_01T112546_Log.csv",
            3652,
            19986.259,
            105873.920,
        ),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../fixtures/recordings")
            .join(file);
        let session = read(std::fs::File::open(path).unwrap()).unwrap();
        let run = only_run(&session);
        assert_eq!(run.frames.len(), count);
        let steps = readings(run, "msbetweensimulationstart");
        assert!((steps.into_iter().map(Option::unwrap).sum::<f64>() - simulation).abs() < 1e-6);
        assert!(
            (run.frames
                .iter()
                .map(|f| f.latency_ms.unwrap())
                .sum::<f64>()
                - pc)
                .abs()
                < 1e-6
        );
        assert!(run.frames.iter().all(|f| f.frame_type.is_none()));
    }
}
