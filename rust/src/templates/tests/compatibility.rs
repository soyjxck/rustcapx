//! Optional compatibility battery. These inputs are external to the public source bundle.
//! Install both fixture folders locally and run cargo test --lib -- --ignored compatibility_.
//! Always read at run time. An explicitly selected test must fail on missing input.

use super::*;

const ROWS: &str = "OverlayEntryConfiguration_0.json";

fn folder() -> PathBuf {
    fixtures("overlay-templates")
}

fn originals() -> Vec<(String, Vec<u8>)> {
    let files = layouts(&folder(), ROWS);
    assert!(files.len() > 30, "only {} designs", files.len());
    files
}

#[test]
#[ignore = "requires fixtures/overlay-templates"]
fn compatibility_layout_text_and_values() {
    check_texts(&originals());
}

#[test]
#[ignore = "requires fixtures/overlay-templates"]
fn compatibility_layout_warnings() {
    check_warnings(&originals());
}

#[test]
#[ignore = "requires fixtures/overlay-templates"]
fn compatibility_layout_pictures() {
    check_pictures(&originals(), 101);
}

#[test]
#[ignore = "requires fixtures/overlay-templates"]
fn compatibility_layout_placeholders() {
    check_waiting(&originals());
}

#[test]
#[ignore = "requires fixtures/overlay-templates"]
fn compatibility_layout_heatmaps() {
    check_heatmaps(&originals(), "CPU Load Heatmap", 4);
}

#[test]
#[ignore = "requires fixtures/overlay-templates"]
fn compatibility_layout_scales() {
    let mut files = Vec::new();
    for name in [
        "Anime-Cherry-Blossom.json",
        "AQUALINE-GeForce-RTX.json",
        "Capture-Session.json",
        "Performance-Strip.json",
        "RTX-50-Core-Ultra-FUSION-ARL.json",
    ] {
        files.push((name.to_owned(), fs::read(folder().join(name)).unwrap()));
    }
    check_scales(&files);
}

#[test]
#[ignore = "requires fixtures/overlay-templates"]
fn compatibility_layout_layers() {
    check_layers(&originals());
}

#[test]
#[ignore = "requires fixtures/overlay-templates"]
fn compatibility_layout_history() {
    check_history(
        &folder().join("Capture-Session.json"),
        &three_runs(),
        "Run History",
        Pos2::new(10.0, 554.0),
        vec2(340.0, 116.0),
    );
}

#[test]
#[ignore = "requires fixtures/overlay-templates"]
fn compatibility_rows_and_truncated_design() {
    let rows = fs::read(folder().join(ROWS)).unwrap();
    assert!(refusal(&rows).contains("row overlay"));
    let (_, file) = originals().swap_remove(0);
    assert!(refusal(&file[..file.len() / 2]).contains("no valid JSON"));
}

#[test]
#[ignore = "requires fixtures/starter-designs"]
fn compatibility_starter_profiles() {
    check_starters(&fixtures("starter-designs"), 11);
}

#[test]
#[ignore = "requires fixtures/starter-designs"]
fn compatibility_starter_core_bars() {
    check_starter_bars(
        &fixtures("starter-designs"),
        &[
            ("vertical-thread-strip.json", "#FF4297FF", "Load"),
            ("vertical-clock-deck.json", "#FFD060FF", "Clock"),
            ("hybrid-thread-deck.json", "#27DDEAFF", "Load"),
            ("core-types-compact.json", "#B6F52AFF", "Load"),
            ("turquoise-wide.json", "#41EBD3FF", "Load"),
        ],
    );
}
