use super::*;

fn profile(content: Value) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("preferences.json");
    fs::write(&path, content.to_string()).unwrap();
    (dir, path)
}

fn call(prefs: &mut Preferences, name: &str, args: Value) -> Result<Value, String> {
    prefs.call(name, args.as_object().unwrap())
}

#[test]
fn read_only_exposes_only_visual_defaults_and_rejects_direct_writes() {
    let (_dir, path) = profile(json!({"private": "secret"}));
    let mut prefs = Preferences::new(path.clone(), false).unwrap();
    let tools = prefs.list();
    assert_eq!(tools.len(), 2);
    assert!(
        tools
            .iter()
            .all(|tool| tool["annotations"]["readOnlyHint"] == true)
    );
    assert_eq!(
        call(&mut prefs, GET, json!({})).unwrap(),
        json!({
            "appearance": "dark", "target_fps": 120.0
        })
    );
    let hud = call(&mut prefs, OVERLAY, json!({})).unwrap();
    assert_eq!(hud["panel"], "#17191C"); // The desktop starts with Graphite.
    assert!(hud.get("monitor").is_none());
    assert!(call(&mut prefs, GET, json!({"path": "secret"})).is_err());
    assert!(call(&mut prefs, SET, json!({"appearance": "light"})).is_err());
    assert!(call(&mut prefs, EDIT, json!({"width": 80})).is_err());
    assert_eq!(fs::read(path).unwrap(), prefs.snapshot);
}

#[test]
fn partial_edits_survive_reopen_and_preserve_private_and_unknown_fields() {
    let original = json!({
        "target": 144, "duration_s": 40, "future": {"private": "secret"},
        "layout": {
            "monitor": {"id": "secret id", "name": "secret label"},
            "graph": {"style": "bars", "future": "secret graph"},
            "future": "secret layout",
            "items": [
                {"metric": "fps", "show": true, "future": "secret item"},
                {"metric": "gpu_load", "color": "#012345"}
            ]
        }
    });
    let (_dir, path) = profile(original.clone());
    let mut prefs = Preferences::new(path.clone(), true).unwrap();
    assert_eq!(prefs.list().len(), 4);
    assert_eq!(prefs.list()[3]["annotations"]["readOnlyHint"], false);
    let settings = json!({"appearance": "light", "target_fps": 165.5});
    assert_eq!(call(&mut prefs, SET, settings.clone()).unwrap(), settings);
    let hud = call(
        &mut prefs,
        EDIT,
        json!({
            "arrangement": "strip", "panel": "#ab12cd", "anchor": "bottom",
            "offset": [-32, 10], "scale": 1.25, "headline": false,
            "graph": {"target_fps": 120, "frames": 90},
            "items": [
                {"metric": "gpu_load", "show": true, "color": null},
                {"metric": "fps", "color": "#1070a0"},
                {"metric": "frame_time", "show": true}
            ]
        }),
    )
    .unwrap();
    assert!(!hud.to_string().contains("secret"));
    assert_eq!(hud["panel"], "#AB12CD");
    assert_eq!(hud["graph"]["style"], "bars");
    assert_eq!(hud["graph"]["target_fps"], 120.0);
    assert_eq!(hud["graph"]["frames"], 90);
    assert_eq!(hud["items"][0], json!({"metric": "gpu_load", "show": true}));
    assert_eq!(
        hud["items"][1],
        json!({"metric": "fps", "show": true, "color": "#1070A0"})
    );
    assert_eq!(hud["items"][2]["show"], true);
    let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for key in [
        "/duration_s",
        "/future",
        "/layout/monitor",
        "/layout/graph/future",
        "/layout/future",
    ] {
        assert_eq!(saved.pointer(key), original.pointer(key));
    }
    assert_eq!(saved["layout"]["items"][1]["future"], "secret item");
    let mut reopened = Preferences::new(path, false).unwrap();
    assert_eq!(call(&mut reopened, GET, json!({})).unwrap(), settings);
    assert_eq!(call(&mut reopened, OVERLAY, json!({})).unwrap(), hud);
}

#[test]
fn rejects_mixed_unsafe_or_invalid_changes_without_echoing_text_or_writing() {
    let (_dir, path) = profile(json!({}));
    let mut prefs = Preferences::new(path.clone(), true).unwrap();
    for (tool, args) in [
        (SET, json!({})),
        (SET, json!({"appearance": "light", "presentmon": "secret"})),
        (SET, json!({"secret": true})),
        (SET, json!({"show_hud_recording": true})),
        (SET, json!({"target_fps": 1001})),
        (SET, json!({"appearance": "secret"})),
        (EDIT, json!({"monitor": {"id": "secret"}})),
        (EDIT, json!({"offset": [0, 4001]})),
        (EDIT, json!({"labels": "secret"})),
        (EDIT, json!({"scale": 0.49})),
        (EDIT, json!({"graph": {"target_fps": 501}})),
        (EDIT, json!({"graph": {"frames": 30, "secret": true}})),
        (EDIT, json!({"items": [{"metric": "fps", "secret": true}]})),
        (EDIT, json!({"items": [{"metric": "secret"}]})),
        (
            EDIT,
            json!({"items": [{"metric": "fps"}, {"metric": "fps"}]}),
        ),
    ] {
        let error = call(&mut prefs, tool, args).unwrap_err();
        assert!(!error.contains("secret"));
        assert_eq!(fs::read(&path).unwrap(), b"{}");
    }
}

#[test]
fn conflicts_include_unexposed_fields_and_deletion() {
    let (_dir, path) = profile(json!({}));
    let mut prefs = Preferences::new(path.clone(), true).unwrap();
    let other = br#"{"unknown":"secret"}"#;
    fs::write(&path, other).unwrap();
    assert_eq!(
        call(&mut prefs, SET, json!({"target_fps": 90})).unwrap_err(),
        CHANGED
    );
    assert_eq!(fs::read(&path).unwrap(), other);
    fs::remove_file(&path).unwrap();
    assert!(call(&mut prefs, EDIT, json!({"headline": false})).is_err());
    assert!(!path.exists());
}

#[test]
fn only_an_existing_bounded_desktop_profile_can_be_granted() {
    let (dir, path) = profile(json!({"duration_s": 0}));
    assert!(Preferences::new(path.clone(), true).is_err());
    fs::write(&path, vec![b' '; MAX_BYTES as usize + 1]).unwrap();
    assert!(Preferences::new(path, true).is_err());
    let other = dir.path().join("capture.json");
    fs::write(&other, "{}").unwrap();
    assert!(Preferences::new(other, true).is_err());
}

#[test]
fn editing_a_missing_layout_keeps_the_desktop_palette_and_is_repeatable() {
    let (_dir, path) = profile(json!({}));
    let mut prefs = Preferences::new(path.clone(), true).unwrap();
    let mut expected = call(&mut prefs, OVERLAY, json!({})).unwrap();
    expected["anchor"] = json!("top_right");
    for _ in 0..2 {
        assert_eq!(
            call(&mut prefs, EDIT, json!({"anchor": "top_right"})).unwrap(),
            expected
        );
    }
    let mut reopened = Preferences::new(path, false).unwrap();
    assert_eq!(call(&mut reopened, OVERLAY, json!({})).unwrap(), expected);
}

#[test]
fn ambiguous_stored_metrics_cannot_silently_lose_unknown_item_data() {
    let (_dir, path) = profile(json!({"layout": {"items": [
        {"metric": "fps", "custom": 1}, {"metric": "fps", "custom": 2}
    ]}}));
    let mut prefs = Preferences::new(path.clone(), true).unwrap();
    let before = fs::read(&path).unwrap();
    let edit = json!({"items": [{"metric": "fps", "show": true}]});
    assert!(call(&mut prefs, EDIT, edit).is_err());
    assert_eq!(fs::read(path).unwrap(), before);
}

#[test]
fn busy_writer_preserves_snapshot_and_allows_a_retry() {
    let (_dir, path) = profile(json!({"unknown":45}));
    let mut prefs = Preferences::new(path.clone(), true).unwrap();
    let guard = storage::lock_preferences(&path).unwrap();
    assert!(call(&mut prefs, SET, json!({"target_fps":99})).is_err());
    assert_eq!(fs::read(&path).unwrap(), prefs.snapshot);
    drop(guard);
    call(&mut prefs, SET, json!({"target_fps":99})).unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(saved["target"], 99);
    assert_eq!(saved["unknown"], 45);
}

#[test]
fn edits_must_fit_the_profile_read_limit_after_serialization() {
    let (_dir, path) = profile(json!({"extra":"x".repeat(MAX_BYTES as usize-20)}));
    let original = fs::read(&path).unwrap();
    let mut prefs = Preferences::new(path.clone(), true).unwrap();
    assert!(call(&mut prefs, SET, json!({"target_fps": 120})).is_err());
    assert_eq!(fs::read(path).unwrap(), original);
}
