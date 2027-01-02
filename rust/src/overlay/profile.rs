//! Layout-only import and export. A layout cannot enable an integration or
//! supply a path, command, hook, executable, format string or hardware setting.
//! The chosen monitor belongs to one PC, so no file carries it either way.
use super::layout::{Item, Layout, Metric, Rgb};
use crate::templates::{self, Template};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::io::Read;

const FORMAT: &str = "rustcapx-layout";
const PREVIOUS_FORMAT: &str = "rustcap-layout";
const PREVIEW_FORMAT: &str = "capframex-rust-layout";
const MAX_BYTES: u64 = 2 * 1024 * 1024;
const MAX_ROWS: usize = 1024;

#[derive(Debug)]
pub enum Design {
    Tiles(Template),
    Editable(Profile),
}

#[derive(Debug)]
pub struct Profile {
    pub layout: Layout,
    pub visible: usize,
    /// None for an editable Rust design. Some(n) for the legacy row converter.
    pub omitted: Option<usize>,
}

#[derive(Serialize, Deserialize)]
struct Document {
    format: String,
    version: u32,
    layout: Layout,
}

pub fn encode(layout: &Layout) -> Result<Vec<u8>> {
    let document = Document {
        format: FORMAT.to_owned(),
        version: 1,
        layout: portable(layout),
    };
    Ok(serde_json::to_vec_pretty(&document)?)
}

/// The layout with every value in its range and without the monitor of a PC.
fn portable(layout: &Layout) -> Layout {
    Layout {
        monitor: None,
        ..layout.normalized()
    }
}

/// Probe only the top-level tags before choosing a parser. Keep the legacy row
/// converter independent of the tile renderer. Only tile designs decode embedded PNGs.
#[derive(Deserialize)]
struct Header {
    format: Option<serde::de::IgnoredAny>,
    #[serde(rename = "OverlayEntries", alias = "overlayEntries")]
    entries: Option<serde::de::IgnoredAny>,
    root: Option<serde::de::IgnoredAny>,
}

// Invalid names can contain paths or private labels. Report where to look
// without echoing arbitrary input through the desktop or the host error API.
fn invalid(kind: &str, error: serde_json::Error) -> anyhow::Error {
    anyhow::anyhow!(
        "Invalid {kind} at line {} column {}",
        error.line(),
        error.column()
    )
}

pub fn decode(reader: impl Read) -> Result<Design> {
    let mut data = Vec::new();
    reader.take(MAX_BYTES + 1).read_to_end(&mut data)?;
    ensure!(
        data.len() <= MAX_BYTES as usize,
        "Overlay designs are limited to 2 MiB"
    );
    let bytes = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data);
    let h: Header = serde_json::from_slice(bytes).map_err(|e| invalid("overlay JSON", e))?;
    ensure!(
        h.root.is_none() || h.entries.is_none(),
        "Ambiguous overlay type"
    );
    if h.root.is_some() {
        return templates::read(bytes).map(Design::Tiles);
    }
    if h.entries.is_some() {
        let file: Rows =
            serde_json::from_slice(bytes).map_err(|e| invalid("CapFrameX overlay entries", e))?;
        return convert(file.entries).map(Design::Editable);
    }
    ensure!(
        h.format.is_some(),
        "Expected an exported layout, overlay entries or a tile design"
    );
    let file: Document =
        serde_json::from_slice(bytes).map_err(|e| invalid("editable overlay design", e))?;
    ensure!(
        matches!(
            file.format.as_str(),
            FORMAT | PREVIOUS_FORMAT | PREVIEW_FORMAT
        ) && file.version == 1,
        "Unsupported overlay design format or version"
    );
    let layout = portable(&file.layout);
    let visible = layout.items.iter().filter(|item| item.show).count();
    Ok(Design::Editable(Profile {
        layout,
        visible,
        omitted: None,
    }))
}

#[derive(Deserialize)]
struct Rows {
    #[serde(rename = "OverlayEntries", alias = "overlayEntries")]
    entries: Vec<Row>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Row {
    #[serde(alias = "identifier")]
    identifier: Option<String>,
    #[serde(alias = "showOnOverlay")]
    show_on_overlay: Option<bool>,
    #[serde(alias = "isEntryEnabled")]
    is_entry_enabled: Option<bool>,
    #[serde(alias = "showGraph")]
    show_graph: Option<bool>,
    #[serde(alias = "color")]
    color: Option<String>,
}

fn convert(rows: Vec<Row>) -> Result<Profile> {
    ensure!(
        rows.len() <= MAX_ROWS,
        "Too many rows in this overlay design"
    );
    let mut items = Vec::<Item>::new();
    let mut omitted = 0;
    for row in rows {
        if row.show_on_overlay != Some(true) || row.is_entry_enabled == Some(false) {
            continue;
        }
        let Some(metric) = row.identifier.as_deref().and_then(metric) else {
            omitted += 1;
            continue;
        };
        let color = row.color.and_then(|s| {
            let raw = s.trim().trim_start_matches('#');
            let rgb = if raw.len() == 8 { raw.get(2..)? } else { raw };
            Rgb::try_from(format!("#{rgb}")).ok()
        });
        if items.iter().any(|i| i.metric == metric) {
            omitted += 1;
            continue;
        }
        items.push(Item {
            metric,
            show: true,
            color,
        });
        if row.show_graph == Some(true)
            && metric == Metric::FrameTime
            && !items.iter().any(|i| i.metric == Metric::Graph)
        {
            items.push(Item {
                metric: Metric::Graph,
                show: true,
                color,
            });
        }
    }
    let visible = items.len();
    items
        .first()
        .context("This design has no visible rows that the editor can display")?;
    let layout = Layout {
        items,
        headline: false,
        ..Default::default()
    }
    .normalized();
    Ok(Profile {
        layout,
        visible,
        omitted: Some(omitted),
    })
}

fn metric(name: &str) -> Option<Metric> {
    use Metric::*;
    Some(match name {
        "CaptureTimer" => Capture,
        // The HUD has no averages. The review in the desktop says that they become live rows.
        "Framerate" | "OnlineAverage" => Fps,
        "Frametime" | "OnlineFrameTimeAverage" => FrameTime,
        "OnlineP1" => P1,
        "OnlineP0dot1" => P01,
        "OnlineP0dot2" => P02,
        "Online0dot2PercentLow" => Low02,
        "DisplayTime" => DisplayTime,
        "Online1PercentLow" => Low1,
        "Online0dot1PercentLow" => Low01,
        "OnlineStutteringPercentage" => Stuttering,
        "OnlineCpuActiveTimeAverage" => CpuBusy,
        "OnlineGpuActiveTimeAverage" => GpuBusy,
        "OnlinePcLatency" => Latency,
        "OnlineAnimationError" => AnimationError,
        "/ram/data/0" => Ram,
        "/amdcpu/0/load/0" | "/intelcpu/0/load/0" | "/cpu/0/load/0" => CpuLoad,
        "/amdcpu/0/power/0" | "/intelcpu/0/power/0" => CpuPower,
        _ => {
            let mut parts = name.strip_prefix('/')?.split('/');
            let card = parts.next()?;
            if !matches!(card, "gpu-nvidia" | "gpu-amd" | "nvidiagpu" | "atigpu")
                || parts.next()? != "0"
            {
                return None;
            }
            match (parts.next()?, parts.next()?, parts.next()) {
                ("load", "0", None) => GpuLoad,
                ("power", "0", None) => GpuPower,
                ("temperature", "0", None) => GpuTemp,
                ("clock", "0", None) => GpuClock,
                ("clock", "4", None) if card == "gpu-nvidia" => MemoryClock,
                ("data", "3", None) if card == "gpu-nvidia" => Vram,
                _ => return None,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::super::monitors::simulated::monitor;
    use super::*;

    #[test]
    fn new_layouts_name_rustcapx_and_previous_preview_layouts_still_open() {
        let layout = Layout {
            scale: 1.5,
            ..Default::default()
        };
        let bytes = encode(&layout).unwrap();
        let mut json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["format"], "rustcapx-layout");
        for format in ["rustcap-layout", "capframex-rust-layout"] {
            json["format"] = format.into();
            json["version"] = 1.into();
            let Design::Editable(loaded) = decode(json.to_string().as_bytes()).unwrap() else {
                panic!("the previous layout lost its editor");
            };
            assert_eq!(loaded.layout, layout);
            assert_eq!(encode(&loaded.layout).unwrap(), bytes);
            json["version"] = 2.into();
            assert!(decode(json.to_string().as_bytes()).is_err());
        }
    }

    #[test]
    fn malformed_layout_errors_identify_a_location_without_echoing_input() {
        for (json, kind) in [
            ("{\n\"PRIVATE\":", "overlay JSON"),
            (
                "{\n\"OverlayEntries\":\"PRIVATE\"}",
                "CapFrameX overlay entries",
            ),
            (
                "{\n\"format\":\"PRIVATE\", \"version\":\"PRIVATE\"}",
                "editable overlay design",
            ),
        ] {
            let error = decode(json.as_bytes()).unwrap_err().to_string();
            assert!(
                error.starts_with(&format!("Invalid {kind} at line 2 column ")),
                "{error}"
            );
            assert!(!error.contains("PRIVATE"));
        }
    }

    #[test]
    fn a_design_never_carries_the_monitor_of_a_pc() {
        let other = monitor("DELL U2720Q", [-3840, 0], [3840, 2160], 1.5);
        let layout = Layout {
            monitor: Some(other.choice()),
            scale: 1.5,
            ..Default::default()
        };
        let encoded = String::from_utf8(encode(&layout).unwrap()).unwrap();
        assert!(!encoded.contains("DELL") && !encoded.contains("DISPLAY"));

        // Not even one that somebody wrote into the file.
        let layout = serde_json::to_string(&layout).unwrap();
        assert!(layout.contains("DELL U2720Q"));
        let data = format!(r#"{{"format":"{FORMAT}","version":1,"layout":{layout}}}"#);
        let Design::Editable(profile) = decode(data.as_bytes()).unwrap() else {
            panic!()
        };
        assert_eq!(profile.layout.monitor, None);
        assert_eq!(profile.layout.scale, 1.5);
    }

    #[test]
    fn the_legacy_row_file_is_a_previewable_subset() {
        check_row_profile(include_bytes!(
            "../../../fixtures/synthetic/layouts/rows.json"
        ));
    }

    #[test]
    #[ignore = "requires fixtures/overlay-templates"]
    fn compatibility_row_profile() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../fixtures/overlay-templates/OverlayEntryConfiguration_0.json");
        check_row_profile(&std::fs::read(path).unwrap());
    }

    fn check_row_profile(input: &[u8]) {
        let Design::Editable(profile) = decode(input).unwrap() else {
            panic!()
        };
        assert!(profile.omitted.unwrap() > 0);
        assert!(profile.visible >= 8);
        for metric in [
            Metric::Fps,
            Metric::FrameTime,
            Metric::GpuLoad,
            Metric::GpuPower,
            Metric::Latency,
        ] {
            assert!(profile.layout.shows(metric));
        }
        let encoded = encode(&profile.layout).unwrap();
        assert!(!String::from_utf8_lossy(&encoded).contains("ValueFormat"));
        let Design::Editable(copy) = decode(&encoded[..]).unwrap() else {
            panic!()
        };
        assert!(copy.omitted.is_none());
        assert_eq!(copy.layout, profile.layout);
    }

    #[test]
    fn hidden_entries_unknown_formats_and_paths_are_not_applied() {
        let data=br##"{"OverlayEntries":[
            {"Identifier":"Framerate","ShowOnOverlay":false},
            {"Identifier":"OnlineP1","IsEntryEnabled":false,"ShowOnOverlay":true},
            {"Identifier":"Frametime","Color":"FF54E0B1","ShowOnOverlay":true,"ShowGraph":true,"ValueFormat":"ignore"},
            {"Identifier":"/gpu-nvidia/0/clock/22","ShowOnOverlay":true}
        ],"presentmon":"unexpected.exe"}"##;
        let Design::Editable(p) = decode(&data[..]).unwrap() else {
            panic!()
        };
        assert_eq!(p.visible, 2);
        assert_eq!(p.omitted, Some(1));
        assert_eq!(p.layout.items[0].color, Some(Rgb([84, 224, 177])));
        assert!(p.layout.shows(Metric::Graph) && !p.layout.shows(Metric::Fps));
        assert!(!String::from_utf8_lossy(&encode(&p.layout).unwrap()).contains(".exe"));
        assert!(decode(&b"{\"OverlayEntries\":[]}"[..]).is_err());
        assert!(decode(&b"{\"format\":\"unrelated\",\"version\":1,\"layout\":{}}"[..]).is_err());
    }

    #[test]
    fn an_imported_layout_brings_its_pixel_orbit_and_run_history_within_their_limits() {
        let read = |layout: &str| {
            let data = format!(r#"{{"format":"{FORMAT}","version":1,"layout":{layout}}}"#);
            let Design::Editable(profile) = decode(data.as_bytes()).unwrap() else {
                panic!()
            };
            profile.layout
        };
        // Files from before these settings leave both off.
        let layout = read("{}");
        assert!(!layout.pixel_orbit.enabled && !layout.shows(Metric::History));

        let layout = read(
            r#"{
                "items": [{ "metric": "history", "show": true }],
                "history_runs": 99,
                "pixel_orbit": { "enabled": true, "interval_s": 1 }
            }"#,
        );
        let orbit = layout.pixel_orbit;
        assert!(orbit.enabled && layout.shows(Metric::History));
        assert_eq!((orbit.interval_s, orbit.radius_px), (10, 6));
        assert_eq!(layout.history_runs, 10);
    }
}
