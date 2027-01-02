//! Original layouts, invalid inputs and optional upstream compatibility checks, drawn offline.

mod compatibility;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::{fs, io};

use crate::overlay::paint::Artboard;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use epaint::textures::TexturesDelta;
use epaint::{ClippedShape, PathShape, Primitive, TextShape};
use epaint::{Color32, Pos2, Rect, Shape, TextureId, Vec2, vec2};
use serde_json::{Value, json};

use super::design::{MAX_BYTES, MAX_NODES};
use super::picture::tests::{embed, file, stored};
use super::{MAX_SCALE, MIN_SCALE, Template, read};
use crate::core_readings::Values;
use crate::model::{Frame, Metrics, Sample, SensorTrack};
use crate::overlay::{Averages, HudMode, Layout, Readout, fonts, host::HostHud};

const ROWS: &str = "rows.json";

const RED: &str = "#FF0000FF";
const BLUE: &str = "#0000FF";

/// What a template says about averages.
const LATEST: &str =
    "Averages over several seconds show the latest reading, because older ones are not kept.";
/// What it says about a group of cores that does not adapt to the CPU.
const FIXED_GROUP: &str = "Some groups of CPU cores keep the number of cores from the design.";
/// What it says about a chart with both frame times and display times.
const TWO_CLOCKS: &str = "The two curves use the most recent row for each clock. Their points can refer to different frames.";

/// A page to draw templates on.
struct Stage(Artboard);

/// What a template left on the page.
struct Painted {
    /// The room it took.
    rect: Rect,
    /// Everything that can be seen, from the back to the front.
    shapes: Vec<ClippedShape>,
    /// The textures that the page loaded and freed.
    textures: TexturesDelta,
}

impl Stage {
    fn new() -> Self {
        Self(Artboard::default())
    }

    /// Draws a template at the top left.
    fn show(&self, template: &Template, values: &Readout, scale: f32) -> Painted {
        self.show_below(0.0, template, values, scale)
    }

    /// Draws a template at the left, this far below the top. Fails if anything would reach the
    /// screen without a place or outside the room of the template.
    fn show_below(&self, top: f32, template: &Template, values: &Readout, scale: f32) -> Painted {
        let page = Rect::from_min_size(Pos2::ZERO, Vec2::splat(40_000.0));
        let mut rect = Rect::NOTHING;
        let output = self.0.draw(1., page, |painter| {
            rect = template.draw(painter, Pos2::new(0., top), values, scale);
        });

        let shapes: Vec<ClippedShape> = output
            .shapes
            .iter()
            .filter(|clipped| clipped.shape.visual_bounding_rect().is_positive())
            .cloned()
            .collect();
        for clipped in &shapes {
            assert!(
                rect.expand(0.1).contains_rect(clipped.clip_rect),
                "{} paints outside its room",
                template.name
            );
        }
        for clipped in output.primitives {
            let Primitive::Mesh(mesh) = clipped.primitive else {
                panic!("{} needs a GPU", template.name);
            };
            let is_placed = mesh.vertices.iter().all(|vertex| vertex.pos.is_finite());
            assert!(is_placed, "{} has a vertex nowhere", template.name);
        }
        Painted {
            rect,
            shapes,
            textures: output.textures_delta,
        }
    }
}

impl Painted {
    fn text_shapes(&self) -> impl Iterator<Item = &TextShape> {
        self.shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                Shape::Text(text) => Some(text),
                _ => None,
            })
    }

    fn texts(&self) -> Vec<&str> {
        self.text_shapes().map(|text| text.galley.text()).collect()
    }

    /// The texts of each line, two spaces apart. A line is what shares its middle.
    fn lines(&self) -> Vec<String> {
        let mut lines: Vec<(f32, String)> = Vec::new();
        for text in self.text_shapes() {
            let middle = text.pos.y + 0.5 * text.galley.size().y;
            let text = text.galley.text();
            match lines.last_mut() {
                Some((known, line)) if (*known - middle).abs() < 1.0 => {
                    line.push_str("  ");
                    line.push_str(text);
                }
                _ => lines.push((middle, text.to_owned())),
            }
        }
        lines.into_iter().map(|(_, line)| line).collect()
    }

    /// How many circles are filled and how many are only drawn around.
    fn circles(&self) -> [usize; 2] {
        let mut counts = [0; 2];
        for clipped in &self.shapes {
            if let Shape::Circle(circle) = &clipped.shape {
                counts[usize::from(circle.fill == Color32::TRANSPARENT)] += 1;
            }
        }
        counts
    }

    /// The place of a text that is there once.
    fn place(&self, wanted: &str) -> Rect {
        let mut found = self
            .text_shapes()
            .filter(|text| text.galley.text() == wanted);
        let text = found
            .next()
            .unwrap_or_else(|| panic!("no {wanted:?} in {:?}", self.texts()));
        assert!(found.next().is_none(), "{wanted:?} is there twice");
        Rect::from_min_size(text.pos, text.galley.size())
    }

    /// The rectangles filled with a color.
    fn fills(&self, color: &str) -> Vec<Rect> {
        let color = Color32::from_hex(color).unwrap();
        let filled = |clipped: &ClippedShape| match &clipped.shape {
            Shape::Rect(shape) if shape.fill == color => Some(shape.rect),
            _ => None,
        };
        self.shapes.iter().filter_map(filled).collect()
    }

    /// The cells of a heat map in the room below its title: the place of each and how strong it is.
    /// None is one that is only an outline.
    fn cells(&self, room: Rect) -> Vec<(Rect, Option<u8>)> {
        let room = room.expand(0.1);
        let cell = |clipped: &ClippedShape| match &clipped.shape {
            Shape::Rect(shape) if room.contains_rect(shape.rect) => {
                let is_filled = shape.fill != Color32::TRANSPARENT;
                Some((shape.rect, is_filled.then_some(shape.fill.a())))
            }
            _ => None,
        };
        self.shapes.iter().filter_map(cell).collect()
    }

    /// How many placeholders for missing values there are.
    fn missing(&self) -> usize {
        let texts = self.text_shapes();
        texts.filter(|text| text.galley.text() == "--").count()
    }

    /// The pictures: the place of each, the part of it that shows there, and its tint.
    fn pictures(&self) -> Vec<(Rect, Rect, Color32)> {
        let corners = self
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                Shape::Mesh(mesh) => Some((mesh.vertices[0], mesh.vertices[3])),
                _ => None,
            });
        corners
            .map(|(first, last)| {
                let place = Rect::from_min_max(first.pos, last.pos);
                let part = Rect::from_min_max(first.uv, last.uv);
                (place, part, first.color)
            })
            .collect()
    }

    /// How many pictures the page loaded. The default texture holds the fonts.
    fn loaded(&self) -> usize {
        self.textures
            .set
            .iter()
            .filter(|(id, _)| *id != TextureId::default())
            .count()
    }

    /// Chart lines and arcs.
    fn paths(&self) -> Vec<&PathShape> {
        let paths = self
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                Shape::Path(path) => Some(path),
                _ => None,
            });
        paths.collect()
    }
}

/// A steady 125 FPS over the last 240 frames and a little less on average, two completed runs, and
/// a value for everything.
fn readout() -> Readout {
    Readout {
        fps: Some(125.0),
        average: Averages {
            fps: Some(118.4),
            ..Averages::default()
        },
        p1: Some(96.2),
        p02_fps: Some(88.7),
        gpu_pct: Some(97.0),
        gpu_c: Some(64.0),
        gpu_hotspot_c: Some(77.0),
        gpu_w: Some(287.0),
        gpu_fan_rpm: Some(1450.0),
        gpu_fan_pct: Some(38.0),
        vram_c: Some(82.0),
        vram_total_gb: Some(16.0),
        ram_total_gb: Some(64.0),
        cpu_pct: Some(41.0),
        elapsed_s: 75.0,
        recording: true,
        intervals_ms: vec![8.0; 240],
        history: vec![
            run(9000, [120.4, 97.1, 90.8]),
            run(9000, [118.9, 95.0, 88.2]),
        ],
        cores: hybrid(),
        ..Default::default()
    }
}

/// The readings of single cores, from sensors with these names, kinds and values. CapFrameX records
/// them like this.
fn cores<'a, N: Into<String>>(
    sensors: impl IntoIterator<Item = (N, &'a str, Option<f64>)>,
) -> Values {
    let tracks: Vec<SensorTrack> = sensors
        .into_iter()
        .enumerate()
        .map(|(index, (name, kind, value))| {
            let unit = match kind {
                "Load" => "%",
                "Clock" => "MHz",
                _ => "°C",
            };
            SensorTrack {
                key: format!("/intelcpu/0/{}/{index}", kind.to_lowercase()),
                name: name.into(),
                kind: kind.to_owned(),
                unit: unit.to_owned(),
                samples: vec![Sample { time_s: 0.0, value }],
            }
        })
        .collect();
    Values::from_tracks(&tracks)
}

/// A CPU with 8 P-cores of two threads each, 16 E-cores and 4 LP-E cores, half busy. The clock of a
/// core tells its number, from 4001 to 4028 MHz.
fn hybrid() -> Values {
    let mut sensors = Vec::new();
    let mut number = 0_u32;
    for (core_type, count, threads) in [("P", 8, 2), ("E", 16, 1), ("LPE", 4, 1)] {
        for _ in 0..count {
            number += 1;
            let core = format!("Core #{number} {core_type}");
            for thread in 1..=threads {
                let name = if threads > 1 {
                    format!("{core} Thread #{thread}")
                } else {
                    core.clone()
                };
                sensors.push((name, "Load", Some(50.0)));
            }
            sensors.push((core, "Clock", Some(4000.0 + f64::from(number))));
        }
    }
    cores(sensors)
}

/// A CPU without core types, whose cores have these loads.
fn loads(values: impl IntoIterator<Item = Option<f64>>) -> Readout {
    let sensors = (1..)
        .zip(values)
        .map(|(core, value)| (format!("Core #{core}"), "Load", value));
    Readout {
        cores: cores(sensors),
        ..Readout::default()
    }
}

/// Such a CPU with so many cores, all of them half busy.
fn busy(count: usize) -> Readout {
    loads(vec![Some(50.0); count])
}

/// A run of so many frames with these rates: average, P1 and 1% low.
fn run(valid: usize, [avg_fps, p1_fps, low1_fps]: [f64; 3]) -> Metrics {
    Metrics {
        valid,
        avg_fps,
        p1_fps,
        low1_fps,
        ..Metrics::default()
    }
}

/// Only completed runs.
fn completed(history: Vec<Metrics>) -> Readout {
    Readout {
        history,
        ..Readout::default()
    }
}

/// Only frames.
fn frames(intervals_ms: Vec<f64>) -> Readout {
    Readout {
        intervals_ms,
        ..Readout::default()
    }
}

/// Frames, and the times between those of them that reached the screen.
fn displayed(intervals_ms: Vec<f64>, display_intervals_ms: Vec<f64>) -> Readout {
    Readout {
        display_intervals_ms,
        ..frames(intervals_ms)
    }
}

fn fixtures(directory: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../fixtures")
        .join(directory)
}

fn folder() -> PathBuf {
    fixtures("synthetic/layouts")
}

fn starters() -> PathBuf {
    fixtures("synthetic/designs")
}

/// The legacy rows use a separate decoder. They live alongside the canvas layouts.
fn layouts(folder: &Path, rows: &str) -> Vec<(String, Vec<u8>)> {
    let mut designs = Vec::new();
    for entry in fs::read_dir(folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display())) {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.ends_with(".json") && name != rows {
            designs.push((name, fs::read(&path).unwrap()));
        }
    }
    designs.sort();
    designs
}

fn samples() -> Vec<(String, Vec<u8>)> {
    let files = layouts(&folder(), ROWS);
    for name in ["heat.json", "history.json", "strip.json"] {
        assert!(files.iter().any(|(file, _)| file == name), "missing {name}");
    }
    files
}

/// An element and everything in it.
fn elements(node: &Value) -> Vec<&Value> {
    let children = node["children"].as_array().into_iter().flatten();
    let mut found = vec![node];
    found.extend(children.flat_map(elements));
    found
}

/// Pictures and their canvas coordinates, including the padding of enclosing panels.
fn pictures(node: &Value, corner: Pos2) -> Vec<(Rect, &Value)> {
    let length = |node: &Value, field: &str| node[field].as_f64().unwrap_or(0.0) as f32;
    let inside = corner + Vec2::splat(length(node, "padding"));
    let mut found = Vec::new();
    for child in node["children"].as_array().into_iter().flatten() {
        let corner = inside + vec2(length(child, "x"), length(child, "y"));
        if child["type"] == "image" {
            let size = vec2(length(child, "width"), length(child, "height"));
            found.push((Rect::from_min_size(corner, size), child));
        }
        found.extend(pictures(child, corner));
    }
    found
}

/// The size in the header of an embedded PNG file, whose first 24 bytes are 32 characters.
fn dimensions(uri: &str) -> Vec2 {
    let (_, data) = uri.split_once(',').unwrap();
    let start = STANDARD.decode(&data[..32]).unwrap();
    let side = |at: usize| u32::from_be_bytes(start[at..at + 4].try_into().unwrap()) as f32;
    vec2(side(16), side(20))
}

/// A gray picture of this size, as a design holds it.
fn picture([width, height]: [u32; 2]) -> String {
    let rows = vec![0; ((1 + width) * height) as usize];
    let header = [width, height, 8, 0, 0];
    embed(&file(header, &[(b"IDAT", stored(&rows))]))
}

/// A design of 400 x 300 with these elements on its canvas.
fn design(children: Value) -> Value {
    json!({
        "version": 1,
        "name": "Test",
        "theme": { "text": "#FFFFFFFF", "accent": "#00FF00FF", "fontSize": 14, "titleSize": 12 },
        "root": {
            "type": "panel", "layout": "canvas", "background": false, "padding": 0,
            "width": 400, "height": 300, "children": children,
        },
    })
}

/// The transparent panel that designs put around every widget.
fn tile([x, y, width, height]: [i32; 4], widget: Value) -> Value {
    json!({
        "type": "panel", "background": true, "color": "#00000000", "padding": 0, "clip": true,
        "x": x, "y": y, "frameWidth": width, "frameHeight": height, "children": [widget],
    })
}

fn load(design: &Value) -> Template {
    read(design.to_string().as_bytes()).unwrap()
}

/// Loads a design of one widget in a tile.
fn load_tile(place: [i32; 4], widget: Value) -> Template {
    load(&design(json!([tile(place, widget)])))
}

/// The run history of a public design in a tile of this size at 10, 20. The fields replace its own.
fn run_history([width, height]: [i32; 2], fields: Value) -> Template {
    let mut widget = json!({
        "type": "runHistory", "key": "runHistoryTable", "title": "Run History", "runs": 3,
        "width": width, "height": height, "size": 13, "color": RED, "labelColor": BLUE,
    });
    for (name, value) in fields.as_object().unwrap() {
        widget[name] = value.clone();
    }
    load_tile([10, 20, width, height], widget)
}

/// So many placeholders for the loads of all cores in two columns, like those of the starter
/// profiles.
fn strip(count: usize) -> Value {
    let bar = |place: usize| {
        json!({
            "type": "bar", "key": format!("role:cpu-loads/{place}"), "label": format!("C{place}"),
            "showValue": false, "orientation": "vertical", "height": 40, "color": RED,
            "trackColor": BLUE,
        })
    };
    let bars: Vec<Value> = (1..=count).map(bar).collect();
    json!({
        "type": "panel", "layout": "grid", "columns": 2, "gap": 4, "background": false,
        "children": bars,
    })
}

/// Where the cells of [`heatmap`] go, below its title.
const CELLS: Rect = Rect::from_min_max(Pos2::new(10.0, 36.0), Pos2::new(330.0, 80.0));

/// A heat map with so many placeholders for the loads of all cores, as the public designs have them,
/// in a tile of 320 x 60 at 10, 20. The fields replace its own.
fn heatmap(count: usize, fields: Value) -> Template {
    let keys: Vec<String> = (1..=count)
        .map(|place| format!("avg:10:role:cpu-loads/{place}"))
        .collect();
    let mut widget = json!({
        "type": "heatmap", "keys": keys, "title": "LOADS", "unit": "%", "min": 0, "max": 100,
        "width": 320, "height": 60, "size": 10, "gap": 2, "color": RED,
    });
    for (name, value) in fields.as_object().unwrap() {
        widget[name] = value.clone();
    }
    load_tile([10, 20, 320, 60], widget)
}

/// The place that rectangles take together.
fn around<'a>(places: impl IntoIterator<Item = &'a Rect>) -> Rect {
    let places = places.into_iter();
    places.fold(Rect::NOTHING, |all, place| all.union(*place))
}

/// Why a file is refused.
fn refusal(file: &[u8]) -> String {
    read(file).unwrap_err().to_string()
}

fn refused(design: &Value) -> String {
    refusal(design.to_string().as_bytes())
}

/// The parts of the warning about what a template leaves out.
fn left_out(template: &Template) -> Vec<&str> {
    let mut lists = template
        .warnings
        .iter()
        .filter_map(|warning| warning.strip_prefix("Left out: ")?.strip_suffix('.'));
    lists
        .next()
        .map_or(Vec::new(), |list| list.split(", ").collect())
}

#[track_caller]
fn assert_close(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 0.6,
        "{actual} instead of {expected}"
    );
}

/// What a value of [`readout`] looks like in a layout file.
fn written(element: &Value) -> String {
    let format = element["format"].as_str().unwrap_or("%.0f");
    let decimals: usize = format[2..3].parse().unwrap();
    let number = |value: f64| format!("{value:.decimals$}");
    let key = element["key"].as_str().unwrap();
    if let Some(core) = key.strip_prefix("role:cpu-clocks|") {
        let (core_type, place) = core.split_once('/').unwrap();
        let before = match core_type {
            "P" => 0.0,
            "E" => 8.0,
            _ => 24.0,
        };
        return number(4000.0 + before + place.parse::<f64>().unwrap());
    }
    match key {
        "fps" => number(118.4),
        "fpsP1" => number(96.2),
        "fpsP0dot2" => number(88.7),
        "fpsCurrent" | "fps1pctLow" => number(125.0),
        "frametime" => number(1000.0 / 118.4),
        "frametimeCurrent" => number(8.0),
        "stuttering" => number(0.0),
        "gpuLoad" => number(97.0),
        "gpuTemp" => number(64.0),
        "gpuHotSpot" => number(77.0),
        "gpuPower" => number(287.0),
        "gpuFan" => number(1450.0),
        "vramTemp" => number(82.0),
        "vramTotal" => number(16.0),
        "cpuLoad" => number(41.0),
        // In GHz.
        "cpuPCoreClock" => number(4.008),
        "cpuECoreClock" => number(4.024),
        "captureTimer" => number(75.0),
        "captureStatus" => "Recording".to_owned(),
        "gpuName" | "gpuNameShort" => "GPU".to_owned(),
        "cpuName" | "cpuNameShort" => "CPU".to_owned(),
        key if key.ends_with("%2Fpower%2FGPU%20Power") => number(287.0),
        _ => "--".to_owned(),
    }
}

#[test]
fn layout_files_show_static_text_and_available_values() {
    check_texts(&samples());
}

fn check_texts(files: &[(String, Vec<u8>)]) {
    let stage = Stage::new();
    for (name, file) in files {
        let template = read(file.as_slice()).unwrap_or_else(|error| panic!("{name}: {error}"));
        let design: Value = serde_json::from_slice(file).unwrap();
        let root = &design["root"];
        let side = |side: &str| root[side].as_f64().unwrap() as f32;
        assert_eq!(template.name, design["name"], "{name}");
        assert_eq!(
            template.size(),
            vec2(side("width"), side("height")),
            "{name}"
        );

        let painted = stage.show(&template, &readout(), 1.0);
        let texts = painted.texts();
        let mut charts = 0;
        for element in elements(root) {
            let expected = match element["type"].as_str().unwrap() {
                "text" => element["text"].as_str().unwrap().replace('●', "•"),
                "metric" => written(element),
                "bar" | "gauge" if element["showValue"] != false => {
                    match written(element).as_str() {
                        "--" => "--".to_owned(),
                        value => format!("{value} {}", element["unit"].as_str().unwrap()),
                    }
                }
                "chart" => {
                    charts += 1;
                    continue;
                }
                "runHistory" => "2 runs".to_owned(),
                _ => continue,
            };
            assert!(
                texts.contains(&expected.as_str()),
                "{name}: no {expected:?} for {element} in {texts:?}"
            );
        }
        assert!(painted.paths().len() >= charts, "{name}: a chart is empty");
    }
}

#[test]
fn layout_files_keep_their_elements_and_report_substitutions() {
    check_warnings(&samples());
}

fn check_warnings(files: &[(String, Vec<u8>)]) {
    for (name, file) in files {
        let template = read(file.as_slice()).unwrap();
        let warnings = &template.warnings;
        assert!(left_out(&template).is_empty(), "{name}: {warnings:?}");

        // What differs is said once, and only where it does.
        let design: Value = serde_json::from_slice(file).unwrap();
        let elements = elements(&design["root"]);
        let has_heatmap = elements.iter().any(|element| element["type"] == "heatmap");
        let has_clocks = elements.iter().any(|element| {
            let key = element["key"].as_str().unwrap_or_default();
            key.starts_with("role:cpu-clocks|")
        });
        for (note, applies) in [(LATEST, has_heatmap), (FIXED_GROUP, has_clocks)] {
            let notes = warnings.iter().filter(|warning| *warning == note);
            assert_eq!(notes.count(), usize::from(applies), "{name}: {warnings:?}");
        }

        // It tells neither a key nor the data of a picture.
        let everything = format!("{template:?}");
        for foreign in ["base64", "data:image", "role:cpu", "%2F", "gpuTemp"] {
            assert!(!everything.contains(foreign), "{name} keeps {foreign}");
        }
    }
}

#[test]
fn layout_files_reuse_and_fit_their_embedded_images() {
    check_pictures(&samples(), 2);
}

fn check_pictures(files: &[(String, Vec<u8>)], minimum: usize) {
    let stage = Stage::new();
    let mut count = 0;
    for (name, file) in files {
        let template = read(file.as_slice()).unwrap();
        let design: Value = serde_json::from_slice(file).unwrap();
        let expected = pictures(&design["root"], Pos2::ZERO);
        let painted = stage.show(&template, &readout(), 1.0);
        let shown = painted.pictures();
        assert_eq!(shown.len(), expected.len(), "{name}");
        count += shown.len();

        let mut unique_images = BTreeSet::new();
        for ((place, part, tint), (room, element)) in shown.into_iter().zip(expected) {
            let uri = element["dataUri"].as_str().unwrap();
            unique_images.insert(uri);
            assert_eq!(tint, Color32::WHITE, "{name}");
            assert!(place.center().distance(room.center()) <= 1.0, "{name}");

            // It fills its room in one direction at least, up to the rounding to whole pixels.
            let gap = room.size() - place.size();
            assert!(gap.min_elem().abs() <= 1.0, "{name}: {gap:?}");
            let fit = element["fit"].as_str().unwrap();
            assert!(fit == "contain" || gap.max_elem() <= 1.0, "{name}: {gap:?}");
            // All of it, with what is cut off, has the shape of the file.
            let growth = place.size() / part.size() / dimensions(uri);
            let error = (growth.x / growth.y - 1.0).abs();
            let rounding = 1.5 / place.size().min_elem();
            assert!(fit == "stretch" || error < rounding, "{name}: {growth:?}");
        }

        // A file is loaded once for all elements that show it, and not again for the next page.
        assert_eq!(painted.loaded(), unique_images.len(), "{name}");
        let again = stage.show(&template, &readout(), 1.0);
        assert_eq!(again.loaded(), 0, "{name}");
    }
    assert!(count >= minimum, "only {count} pictures");
}

#[test]
fn layout_files_wait_for_values_without_orphan_units() {
    check_waiting(&samples());
}

fn check_waiting(files: &[(String, Vec<u8>)]) {
    let stage = Stage::new();
    for (name, file) in files {
        let template = read(file.as_slice()).unwrap();
        let painted = stage.show(&template, &Readout::default(), 1.0);
        let texts = painted.texts();
        assert!(texts.contains(&"--"), "{name}: {texts:?}");
        assert!(!texts.iter().any(|text| text.contains("NaN")), "{name}");
        // A unit without a number says nothing.
        let has_unit = texts.contains(&"FPS") && !has_text(file, "FPS");
        assert!(!has_unit, "{name}: {texts:?}");
    }
}

#[test]
fn starter_profiles_render_with_and_without_readings() {
    check_starters(&starters(), 4);
}

fn check_starters(folder: &Path, minimum: usize) {
    let stage = Stage::new();
    let mut count = 0;
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let template = read(fs::File::open(&path).unwrap())
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        for values in [readout(), Readout::default()] {
            let painted = stage.show(&template, &values, 1.0);
            assert!(!painted.texts().is_empty(), "{}", path.display());
        }
        count += 1;
    }
    assert!(count >= minimum, "only {count} profiles");
}

/// Whether a design has this as static text.
fn has_text(file: &[u8], text: &str) -> bool {
    let design: Value = serde_json::from_slice(file).unwrap();
    let mut elements = elements(&design["root"]).into_iter();
    elements.any(|element| element["text"] == text || element["label"] == text)
}

#[test]
fn it_takes_its_size_times_the_scale() {
    let stage = Stage::new();
    let template = load_tile([0, 0, 100, 20], json!({ "type": "text", "text": "Hello" }));
    assert_eq!(template.size(), vec2(400.0, 300.0));
    for (scale, used) in [
        (0.5, 0.5),
        (1.25, 1.25),
        (0.0, MIN_SCALE),
        (-3.0, MIN_SCALE),
        (1e30, MAX_SCALE),
        (f32::NEG_INFINITY, MIN_SCALE),
        (f32::INFINITY, MAX_SCALE),
        (f32::NAN, 1.0),
    ] {
        let painted = stage.show(&template, &readout(), scale);
        assert_close(painted.rect.width(), 400.0 * used);
        assert_close(painted.rect.height(), 300.0 * used);
    }

    // It starts where the page is.
    let top = stage.show(&template, &readout(), 1.0);
    let below = stage.show_below(70.0, &template, &readout(), 1.0);
    assert_eq!(below.rect.min, Pos2::new(0.0, 70.0));
    let moved = below.place("Hello").min - top.place("Hello").min;
    assert_close(moved.x, 0.0);
    assert_close(moved.y, 70.0);
}

#[test]
fn text_and_lines_survive_extreme_scales() {
    check_scales(&samples());
}

fn check_scales(files: &[(String, Vec<u8>)]) {
    let stage = Stage::new();
    for (name, file) in files {
        let template = read(file.as_slice()).unwrap_or_else(|e| panic!("{name}: {e}"));
        for scale in [MIN_SCALE, 0.3, MAX_SCALE] {
            stage.show(&template, &readout(), scale);
        }
    }
}

#[test]
fn layout_files_are_far_from_painting_too_much() {
    check_layers(&samples());
}

fn check_layers(files: &[(String, Vec<u8>)]) {
    let mut hud = HostHud::default();
    // Frame times that jump make the longest lines.
    let mut values = readout();
    values.intervals_ms = [4.0, 30.0].repeat(120);
    values.display_intervals_ms = values.intervals_ms.clone();
    for (name, file) in files {
        let template = read(file.as_slice()).unwrap();
        for scale in [0.5, 1.0, 2.0] {
            let design = Some((&template, scale));
            hud.render_at(&Layout::default(), &values, 1.0, design, HudMode::Live)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            let layers = hud.layers();
            assert!(layers < 4.0, "{name} at {scale}: {layers}");
        }
    }
}

#[test]
fn a_metric_puts_its_label_where_the_design_wants_it() {
    let stage = Stage::new();
    let show = |position: &str, align: Value| {
        let widget = json!({
            "type": "metric", "key": "gpuPower", "label": "POWER", "unit": "W", "format": "%.0f",
            "valueSize": 22, "labelSize": 10, "unitSize": 11,
            "labelPosition": position, "align": align,
        });
        let painted = stage.show(&load_tile([100, 50, 200, 60], widget), &readout(), 1.0);
        let texts = painted.texts().len();
        let label = (position != "none").then(|| painted.place("POWER"));
        (texts, label, painted.place("287"), painted.place("W"))
    };

    // The value is large, its unit small beside it, and both share their middle.
    let (texts, label, value, unit) = show("top", Value::Null);
    let label = label.unwrap();
    assert_eq!(texts, 3);
    assert_close(label.left(), 100.0);
    assert_close(value.left(), 100.0);
    assert!(label.top() >= 50.0 && label.bottom() <= value.top());
    assert!(value.bottom() <= 110.0);
    assert!(unit.left() > value.right() && unit.height() < value.height());
    assert_close(unit.center().y, value.center().y);

    let (_, label, value, unit) = show("bottom", json!("right"));
    let label = label.unwrap();
    assert!(value.bottom() <= label.top());
    assert_close(label.right(), 300.0);
    assert_close(unit.right(), 300.0);

    // With the label at the left the value goes to the right without being told.
    let (_, label, value, unit) = show("left", Value::Null);
    let label = label.unwrap();
    assert_close(label.left(), 100.0);
    assert_close(unit.right(), 300.0);
    assert_close(label.center().y, value.center().y);

    let (texts, _, value, unit) = show("none", json!("center"));
    assert_eq!(texts, 2);
    assert_close(value.left() - 100.0, 300.0 - unit.right());
}

#[test]
fn a_missing_value_has_no_unit_and_a_missing_second_one_no_room() {
    let stage = Stage::new();
    let widget = |second: &str| {
        json!({
            "type": "metric", "key": "gpuTemp", "label": "GPU", "unit": "°C", "format": "%.0f",
            "secondaryKey": second, "secondaryUnit": "%", "secondaryDigits": 1,
        })
    };
    let both = load_tile([0, 0, 300, 80], widget("gpuLoad"));
    let painted = stage.show(&both, &readout(), 1.0);
    assert_eq!(painted.texts(), ["GPU", "64", "°C", " / ", "97.0", "%"]);

    let one = Readout {
        gpu_c: Some(64.0),
        ..Readout::default()
    };
    let painted = stage.show(&both, &one, 1.0);
    assert_eq!(painted.texts(), ["GPU", "64", "°C", " / ", "--"]);

    // A supported but unavailable secondary measurement gets a placeholder.
    let mut clock_widget = widget("gpuClock");
    clock_widget["secondaryUnit"] = json!("MHz");
    let clock = load_tile([0, 0, 300, 80], clock_widget);
    assert_eq!(
        stage.show(&clock, &one, 1.0).texts(),
        ["GPU", "64", "°C", " / ", "--"]
    );
    let with_clock = Readout {
        gpu_mhz: Some(2580.),
        ..one
    };
    assert_eq!(
        stage.show(&clock, &with_clock, 1.0).texts(),
        ["GPU", "64", "°C", " / ", "2580.0", "MHz"]
    );

    // An unknown metric should not consume space at all.
    let painted = stage.show(
        &load_tile([0, 0, 300, 80], widget("unsupportedReading")),
        &readout(),
        1.0,
    );
    assert_eq!(painted.texts(), ["GPU", "64", "°C"]);

    for broken in [f64::NAN, f64::INFINITY, 1e300] {
        let values = Readout {
            gpu_c: Some(broken),
            ..Readout::default()
        };
        assert_eq!(
            stage.show(&both, &values, 1.0).texts(),
            ["GPU", "--", " / ", "--"]
        );
    }
}

#[test]
fn a_value_shrinks_into_its_tile() {
    let widget = json!({
        "type": "metric", "key": "gpuPower", "labelPosition": "none", "valueSize": 40,
    });
    let template = load_tile([10, 10, 45, 60], widget);
    let painted = Stage::new().show(&template, &readout(), 1.0);
    let value = painted.place("287");
    assert!(value.width() <= 45.5 && value.width() > 35.0, "{value:?}");
}

#[test]
fn statistics_come_from_the_frames() {
    let stage = Stage::new();
    let shown = |key: &str, values: &Readout| {
        let widget = json!({ "type": "metric", "key": key, "format": "%.1f" });
        let painted = stage.show(&load_tile([0, 0, 200, 60], widget), values, 1.0);
        painted.texts().join(" ")
    };

    // One second at 125 FPS follows two at 50.
    let faster = frames([vec![20.0; 100], vec![8.0; 125]].concat());
    assert_eq!(shown("fpsCurrent", &faster), "125.0");
    assert_eq!(shown("metric/Framerate", &faster), "125.0");
    assert_eq!(shown("frametimeCurrent", &faster), "8.0");
    // The average belongs to the readout, which may know more frames.
    assert_eq!(shown("fps", &faster), "--");
    assert_eq!(shown("fps", &readout()), "118.4");

    // The slowest of a hundred frames took 20 ms. With one frame less there is no 1 %.
    let slow = frames([vec![10.0; 99], vec![20.0]].concat());
    assert_eq!(shown("fps1pctLow", &slow), "50.0");
    let too_few = frames([vec![10.0; 98], vec![20.0]].concat());
    assert_eq!(shown("fps1pctLow", &too_few), "--");
    // The percentile is another figure and belongs to the readout.
    assert_eq!(shown("fpsP1", &slow), "--");

    // 50 of 1000 ms.
    let stutter = frames([vec![10.0; 60], vec![50.0], vec![10.0; 35]].concat());
    assert_eq!(shown("stuttering", &stutter), "5.0");
}

/// What a tile with this key shows, with one decimal.
fn tile_text(stage: &Stage, key: &str, values: &Readout) -> String {
    let widget = json!({ "type": "metric", "key": key, "format": "%.1f" });
    let painted = stage.show(&load_tile([0, 0, 200, 60], widget), values, 1.0);
    painted.texts().join(" ")
}

#[test]
fn an_average_tile_is_not_the_current_rate() {
    let stage = Stage::new();
    // 1,200 frames at 120 FPS, then two seconds at 60: 1,320 frames in 12 s.
    let mut time_s = 0.0;
    let rows: Vec<Frame> = [vec![1000.0 / 120.0; 1200], vec![1000.0 / 60.0; 120]]
        .concat()
        .into_iter()
        .map(|ms| {
            time_s += ms / 1000.0;
            Frame {
                time_s,
                present_ms: Some(ms),
                ..Default::default()
            }
        })
        .collect();
    let values = Readout::recent_frames(&rows, &[], time_s, false);
    for (average, current) in [
        ("fps", "fpsCurrent"),
        ("metric/OnlineAverage", "metric/Framerate"),
    ] {
        assert_eq!(tile_text(&stage, current, &values), "60.0");
        assert_eq!(tile_text(&stage, average, &values), "110.0");
    }
    assert_eq!(tile_text(&stage, "frametimeCurrent", &values), "16.7");
    assert_eq!(tile_text(&stage, "frametime", &values), "9.1");
}

#[test]
fn display_times_and_the_rarest_frames_come_from_the_readout() {
    let stage = Stage::new();
    let values = Readout {
        display_ms: Some(11.26),
        p02_fps: Some(71.24),
        low02_fps: Some(64.9),
        ..Readout::default()
    };
    // Plenty of frames do not tell what the readout leaves open.
    let unmeasured = frames(vec![8.0; 2000]);
    for (key, saved, expected, recent) in [
        ("displayTime", "metric/DisplayTime", "11.3", None),
        ("fpsP0dot2", "metric/OnlineP0dot2", "71.2", Some("P0.2")),
        (
            "fps0dot2pctLow",
            "metric/Online0dot2PercentLow",
            "64.9",
            Some("0.2% low"),
        ),
    ] {
        let recent = recent.map(|name| format!("Only the most recent frames count for {name}."));
        let notes = Vec::from_iter(recent);
        for key in [key, saved] {
            let widget = json!({ "type": "metric", "key": key, "format": "%.1f" });
            let template = load_tile([0, 0, 200, 60], widget);
            assert_eq!(template.warnings, notes, "{key}");
            let shown = [&values, &unmeasured].map(|values| {
                let painted = stage.show(&template, values, 1.0);
                painted.texts().join(" ")
            });
            assert_eq!(shown, [expected, "--"], "{key}");
        }
    }
}

#[test]
fn the_gpu_busy_deviation_compares_with_the_frame_time() {
    let stage = Stage::new();
    let frames = |count: usize, fps: Option<f64>, gpu_busy_ms: Option<f64>| {
        let frame = Frame {
            present_ms: fps.map(|fps| 1000.0 / fps),
            gpu_busy_ms,
            cpu_busy_ms: gpu_busy_ms.map(|ms| 0.5 * ms),
            ..Frame::default()
        };
        vec![frame; count]
    };
    let shown = |key: &str, mut rows: Vec<Frame>| {
        let mut time_s = 0.0;
        for row in &mut rows {
            time_s += row.present_ms.filter(|ms| ms.is_finite()).unwrap_or(10.0) / 1000.0;
            row.time_s = time_s;
        }
        let values = Readout::recent_frames(&rows, &[], time_s, false);
        tile_text(&stage, key, &values)
    };
    let deviation = |rows: Vec<Frame>| shown("gpuActiveDeviation", rows);
    // A frame takes 10 ms.
    assert_eq!(deviation(frames(200, Some(100.0), Some(8.0))), "20.0");
    assert_eq!(deviation(frames(200, Some(100.0), Some(11.0))), "10.0");
    for (fps, gpu_busy_ms) in [
        (None, Some(8.0)),
        (Some(100.0), None),
        (Some(0.0), Some(8.0)),
    ] {
        assert_eq!(deviation(frames(200, fps, gpu_busy_ms)), "--");
    }

    // The GPU limits every frame, first at 120 FPS and then at 60. That is no CPU limit.
    let change = [
        frames(1500, Some(120.0), Some(8.2)),
        frames(300, Some(60.0), Some(16.4)),
    ]
    .concat();
    assert_eq!(deviation(change.clone()), "1.6");
    // The busy times are averages over the same 20 seconds.
    assert_eq!(shown("gpuActiveTime", change.clone()), "9.6");
    assert_eq!(shown("cpuActiveTime", change.clone()), "4.8");
    assert_eq!(shown("frametime", change), "9.7");
}

#[test]
fn a_bar_fills_with_its_value() {
    let stage = Stage::new();
    let load = |gpu_pct: Option<f64>| Readout {
        gpu_pct,
        ..Readout::default()
    };
    let bar = json!({
        "type": "bar", "key": "gpuLoad", "label": "GPU", "unit": "%", "min": 0, "max": 100,
        "height": 10, "digits": 0, "color": RED, "trackColor": BLUE,
    });
    let across = load_tile([20, 10, 200, 60], bar);
    let painted = stage.show(&across, &load(Some(25.0)), 1.0);
    assert_eq!(painted.texts(), ["GPU", "25 %"]);
    let (track, filled) = (painted.fills(BLUE)[0], painted.fills(RED)[0]);
    assert_close(track.width(), 200.0);
    assert_close(track.height(), 10.0);
    assert_close(filled.width(), 50.0);
    assert_close(filled.left(), track.left());
    assert!(painted.place("GPU").bottom() <= track.top());

    let painted = stage.show(&across, &load(Some(250.0)), 1.0);
    assert_close(painted.fills(RED)[0].width(), 200.0);
    for nothing in [None, Some(-5.0), Some(f64::NAN)] {
        let painted = stage.show(&across, &load(nothing), 1.0);
        assert!(painted.fills(RED).is_empty());
        assert_eq!(painted.fills(BLUE).len(), 1);
    }

    let bar = json!({
        "type": "bar", "key": "gpuLoad", "label": "", "showValue": false, "height": 80,
        "orientation": "vertical", "color": RED, "trackColor": BLUE,
    });
    let painted = stage.show(&load_tile([20, 10, 30, 80], bar), &load(Some(25.0)), 1.0);
    assert!(painted.texts().is_empty());
    let (track, filled) = (painted.fills(BLUE)[0], painted.fills(RED)[0]);
    assert_close(track.height(), 80.0);
    assert_close(filled.height(), 20.0);
    assert_close(filled.bottom(), track.bottom());

    // A range that makes no sense fills nothing.
    let bar = json!({
        "type": "bar", "key": "gpuLoad", "min": 100, "max": 100, "color": RED, "trackColor": BLUE,
    });
    let painted = stage.show(&load_tile([0, 0, 90, 60], bar), &load(Some(100.0)), 1.0);
    assert!(painted.fills(RED).is_empty());
}

#[test]
fn a_gauge_has_a_ring_and_an_arc_on_it() {
    let stage = Stage::new();
    let gauge = json!({
        "type": "gauge", "key": "cpuLoad", "label": "CPU", "unit": "%", "diameter": 80,
        "thickness": 8, "startAngle": 180, "sweepAngle": 180, "min": 0, "max": 100,
    });
    let template = load_tile([0, 0, 100, 100], gauge);
    let half = Readout {
        cpu_pct: Some(50.0),
        ..Readout::default()
    };
    let painted = stage.show(&template, &half, 1.0);
    assert_eq!(painted.texts(), ["50 %", "CPU"]);
    let paths = painted.paths();
    assert_eq!(paths.len(), 2);
    // From the left over the top. Half of it ends there, 36 above the middle at 50, 40.
    let end = *paths[1].points.last().unwrap();
    assert_close(end.x, 50.0);
    assert_close(end.y, 4.0);

    let painted = stage.show(&template, &Readout::default(), 1.0);
    assert_eq!(painted.texts(), ["--", "CPU"]);
    assert_eq!(painted.paths().len(), 1);
}

#[test]
fn a_single_core_shows_in_metrics_bars_and_gauges() {
    let stage = Stage::new();
    let values = Readout {
        cores: cores([
            ("Core #1 P", "Clock", Some(5400.0)),
            ("Core #2 P", "Clock", Some(5300.0)),
            ("Core #1 P Thread #1", "Load", Some(25.0)),
            ("Core #1 P Thread #2", "Load", Some(50.0)),
            ("Core #3 E", "Temperature", Some(61.0)),
        ]),
        ..Readout::default()
    };
    let sensor = "sensor:Some%20CPU%2Ftemperature%2FCore%20%233%20E";
    for (widget, expected) in [
        // The unit is that of the sensor, whatever the design says about it.
        (
            json!({ "type": "metric", "key": "role:cpu-clocks|P/2", "label": "X", "unit": "W" }),
            vec!["X", "5300", "MHz"],
        ),
        // Unless the design converts the value.
        (
            json!({
                "type": "metric", "key": "role:cpu-clocks/1", "valueScale": 0.001, "unit": "GHz",
                "format": "%.1f",
            }),
            vec!["5.4", "GHz"],
        ),
        (
            json!({ "type": "metric", "key": "cpuLoad", "secondaryKey": "role:cpu-loads/1" }),
            vec!["--", " / ", "25", "%"],
        ),
        // The second load is one of the first core, which "C2" would deny.
        (
            json!({ "type": "bar", "key": "role:cpu-loads/2", "label": "C2" }),
            vec!["2", "50 %"],
        ),
        (
            json!({ "type": "bar", "key": "role:cpu-loads|P/2", "label": "Main" }),
            vec!["Main", "50 %"],
        ),
        (
            json!({ "type": "gauge", "key": sensor, "label": "E1", "diameter": 60 }),
            vec!["61 °C", "E1"],
        ),
        // This CPU has no third load, and nothing takes its place.
        (
            json!({ "type": "bar", "key": "role:cpu-loads/3" }),
            vec!["--"],
        ),
    ] {
        let painted = stage.show(&load_tile([0, 0, 200, 90], widget), &values, 1.0);
        assert_eq!(painted.texts(), expected);
    }
}

#[test]
fn core_types_are_not_guessed() {
    let stage = Stage::new();
    // Sixteen cores, but nobody says which of them are P-cores.
    let clocks = (1..=16).map(|core| (format!("Core #{core}"), "Clock", Some(5000.0)));
    let plain = Readout {
        cores: cores(clocks),
        ..Readout::default()
    };
    for (key, untyped, typed) in [
        ("role:cpu-clocks/1", "5000", "4001"),
        ("role:cpu-clocks|P/1", "--", "4001"),
        ("role:cpu-clocks|E/1", "--", "4009"),
        ("role:cpu-clocks|LPE/4", "--", "4028"),
        // The highest clock of each type.
        ("cpuPCoreClock", "--", "4008"),
        ("cpuECoreClock", "--", "4024"),
    ] {
        let template = load_tile([0, 0, 200, 60], json!({ "type": "metric", "key": key }));
        for (values, expected) in [(&plain, untyped), (&readout(), typed)] {
            let painted = stage.show(&template, values, 1.0);
            assert_eq!(painted.texts()[0], expected, "{key}");
        }
    }
}

#[test]
fn a_silent_core_does_not_pass_for_an_idle_one() {
    let stage = Stage::new();
    let bar = json!({
        "type": "bar", "key": "role:cpu-loads/1", "showValue": false, "height": 60,
        "orientation": "vertical", "color": RED, "trackColor": BLUE,
    });
    let bar = load_tile([20, 10, 12, 60], bar);
    let gauge = json!({
        "type": "gauge", "key": "role:cpu-loads/1", "showValue": false, "diameter": 60,
    });
    let gauge = load_tile([0, 0, 60, 60], gauge);
    for (load, marks, fills) in [(Some(50.0), 0, 1), (Some(0.0), 0, 0), (None, 1, 0)] {
        let values = loads([load]);
        let painted = stage.show(&bar, &values, 1.0);
        assert_eq!(painted.texts(), vec!["--"; marks]);
        assert_eq!(painted.fills(RED).len(), fills);
        assert_eq!(painted.fills(BLUE).len(), 1);

        // The arc on the ring is there only for a value above zero.
        let painted = stage.show(&gauge, &values, 1.0);
        assert_eq!(painted.texts(), vec!["--"; marks]);
        assert_eq!(painted.paths().len(), 1 + fills);
    }
}

#[test]
fn a_group_of_bars_has_one_for_every_core() {
    let stage = Stage::new();
    for (own, rows) in [(2, 1), (4, 2)] {
        let template = load_tile([10, 20, 300, 140], strip(own));
        assert!(template.warnings.is_empty(), "{:?}", template.warnings);
        // While there are no readings, those of the design stay.
        let waiting = stage.show(&template, &Readout::default(), 1.0);
        assert_eq!((waiting.fills(BLUE).len(), waiting.missing()), (own, own));
        let place = around(&waiting.fills(BLUE));
        assert_close(place.left(), 10.0);
        assert_close(place.width(), 300.0);

        for count in [2, 3, 5, 8, 16, 32, 128, 200] {
            let painted = stage.show(&template, &busy(count), 1.0);
            let bars = painted.fills(BLUE);
            // As many as the CPU has, but never more than a group can have.
            assert_eq!(bars.len(), count.min(128), "{count} cores");
            assert_eq!(painted.fills(RED).len(), count.min(128), "{count} cores");
            assert_eq!(painted.missing(), 0, "{count} cores");

            // They share the place that the design gave to its own, side by side and all alike.
            let shared = around(&bars);
            assert!((shared.min - place.min).length() < 0.1, "{shared:?}");
            assert!((shared.max - place.max).length() < 0.1, "{shared:?}");
            let lefts = bars.iter().filter(|bar| bar.left() < 10.1);
            assert_eq!(lefts.count(), rows, "{count} cores");
            for pair in bars.windows(2) {
                assert!((pair[0].size() - pair[1].size()).length() < 0.1);
                let is_beside = pair[0].right() < pair[1].left();
                assert!(is_beside || pair[0].bottom() < pair[1].top());
            }
        }
    }
}

#[test]
fn the_bars_of_a_group_are_numbered_and_keep_their_places() {
    let stage = Stage::new();
    let template = load_tile([10, 20, 300, 140], strip(2));
    let numbers: Vec<String> = (1..=16).map(|number: u32| number.to_string()).collect();
    assert_eq!(stage.show(&template, &busy(16), 1.0).texts(), numbers);

    // A core that is silent stays where it is, unless no other one comes after it.
    let half = Some(50.0);
    let painted = stage.show(&template, &loads([half, None, half, half, None]), 1.0);
    assert_eq!(painted.texts(), ["1", "--", "2", "3", "4"]);
    let (bars, filled) = (painted.fills(BLUE), painted.fills(RED));
    let expected = [0, 2, 3].map(|index| bars[index].left());
    let lefts: Vec<f32> = filled.iter().map(|bar| bar.left()).collect();
    assert_eq!(lefts, expected);
}

#[test]
fn a_group_that_has_no_room_keeps_the_places_of_its_design() {
    let stage = Stage::new();
    let bars = |change: &dyn Fn(usize, &mut Value)| {
        let mut group = strip(3);
        let bars = group["children"].as_array_mut().unwrap();
        for (index, bar) in bars.iter_mut().enumerate() {
            change(index, bar);
        }
        load_tile([10, 20, 300, 140], group)
    };
    let shown = |template: &Template| stage.show(template, &busy(16), 1.0).fills(BLUE).len();

    // With a number at each bar, with bars across, and with a bar that is wider than the others.
    for template in [
        bars(&|_, bar| bar["showValue"] = json!(true)),
        bars(&|_, bar| bar["orientation"] = json!("horizontal")),
        bars(&|index, bar| bar["colSpan"] = json!(1 + index % 2)),
    ] {
        assert_eq!(template.warnings, [FIXED_GROUP]);
        assert_eq!(shown(&template), 3);
    }
    // These stand for the cores they name, and not for all of them.
    for template in [
        bars(&|index, bar| {
            bar["key"] = json!(format!("role:cpu-loads/{}", 2 * index + 1));
        }),
        bars(&|index, bar| {
            let role = ["cpu-loads", "cpu-loads", "cpu-clocks"][index];
            bar["key"] = json!(format!("role:{role}/{}", index + 1));
        }),
        bars(&|index, bar| {
            let sensor = "sensor:Some%20CPU%2Fload%2FCore%20%23";
            bar["key"] = json!(format!("{sensor}{}", index + 1));
        }),
    ] {
        let mut warnings = template.warnings.iter();
        assert!(!warnings.any(|warning| warning == FIXED_GROUP));
        assert_eq!(shown(&template), 3);
    }
}

#[test]
fn the_starter_profiles_show_every_core() {
    check_starter_bars(
        &starters(),
        &[
            ("loads.json", "#45CD9BFF", "Load"),
            ("clocks.json", "#AF93E8FF", "Clock"),
        ],
    );
}

fn check_starter_bars(folder: &Path, profiles: &[(&str, &str, &str)]) {
    let stage = Stage::new();
    for &(name, color, kind) in profiles {
        let file = fs::File::open(folder.join(name)).unwrap();
        let template = read(file).unwrap();
        for count in [6, 16, 24] {
            let value = if kind == "Load" { 60.0 } else { 3000.0 };
            let sensors = (1..=count).map(|core| (format!("Core #{core}"), kind, Some(value)));
            let values = Readout {
                cores: cores(sensors),
                ..Readout::default()
            };
            // Nothing else has a value that could fill a bar.
            let painted = stage.show(&template, &values, 1.0);
            assert_eq!(painted.fills(color).len(), count, "{name}");
        }
    }
}

#[test]
fn a_heat_map_has_a_cell_for_every_core() {
    let stage = Stage::new();
    let template = heatmap(8, json!({}));
    for (count, rows) in [
        (0, 1),
        (3, 1),
        (8, 1),
        (16, 1),
        (17, 2),
        (24, 2),
        (32, 2),
        (33, 3),
        (128, 8),
        (200, 8),
    ] {
        let painted = stage.show(&template, &busy(count), 1.0);
        let cells = painted.cells(CELLS);
        // Those of the design are there until the first reading comes.
        let (expected, missing) = if count == 0 { (8, 8) } else { (count, 0) };
        assert_eq!(cells.len(), expected.min(128), "{count} cores");
        assert_eq!(painted.missing(), missing, "{count} cores");

        // They fill the room below the title from the left, row by row.
        let places: Vec<Rect> = cells.iter().map(|(place, _)| *place).collect();
        let shared = around(&places);
        assert!((shared.min - CELLS.min).length() < 0.1, "{shared:?}");
        assert!((shared.max - CELLS.max).length() < 0.1, "{shared:?}");
        let lefts = places.iter().filter(|place| place.left() < 10.1);
        assert_eq!(lefts.count(), rows, "{count} cores");
        for pair in places.windows(2) {
            let is_beside = pair[0].right() < pair[1].left();
            assert!(is_beside || pair[0].bottom() < pair[1].top());
        }
    }
}

#[test]
fn a_cell_gets_stronger_with_its_load() {
    let stage = Stage::new();
    let template = heatmap(8, json!({}));
    let half = Some(50.0);
    let steps = [0.0, 25.0, 50.0, 100.0].map(Some);
    let values = loads(steps.into_iter().chain([None, half, None, half]));
    let painted = stage.show(&template, &values, 1.0);
    // Two missing ones are marked. An idle core is there, but faint.
    assert_eq!(painted.texts(), ["LOADS", "100 %", "0", "--", "--"]);
    let strengths = painted.cells(CELLS).into_iter();
    let strengths: Vec<Option<u8>> = strengths.map(|(_, strength)| strength).collect();
    let [idle, quarter, busy, full] = [0, 1, 2, 3].map(|index| strengths[index].unwrap());
    assert!(0 < idle && idle < quarter && quarter < busy && busy < full);
    assert_eq!(full, 255);
    assert_eq!(strengths[4..], [None, Some(busy), None, Some(busy)]);

    // The range may be another one. What is beyond its ends looks like them.
    let narrow = heatmap(8, json!({ "min": 20, "max": 80, "unit": "" }));
    let values = loads([10.0, 20.0, 50.0, 80.0, 90.0].map(Some));
    let painted = stage.show(&narrow, &values, 1.0);
    assert_eq!(painted.texts()[..3], ["LOADS", "80 %", "20"]);
    let strengths = painted.cells(CELLS).into_iter();
    let strengths: Vec<Option<u8>> = strengths.map(|(_, strength)| strength).collect();
    assert_eq!(strengths, [idle, idle, busy, full, full].map(Some));

    // One that makes no sense says nothing about its cells.
    let broken = heatmap(8, json!({ "min": 100, "max": 100 }));
    let painted = stage.show(&broken, &loads([Some(100.0); 8]), 1.0);
    assert_eq!(painted.texts(), ["LOADS"]);
    let cells = painted.cells(CELLS);
    assert!(cells.iter().all(|(_, strength)| *strength == Some(idle)));
}

#[test]
fn a_heat_map_keeps_core_types_apart_that_the_sensors_tell() {
    let stage = Stage::new();
    let template = heatmap(8, json!({}));
    let painted = stage.show(&template, &readout(), 1.0);
    let names = ["P-Cores", "E-Cores", "LP-E Cores"].map(|name| painted.place(name));
    let cells = painted.cells(CELLS);
    // 16 threads of P-cores, 16 E-cores and 4 LP-E cores in three rows: 6 + 6 + 2 columns.
    assert_eq!(cells.len(), 36);
    let mut start = 0;
    for (name, count) in names.iter().zip([16, 16, 4]) {
        let block = cells[start..start + count].iter();
        let block = around(block.map(|(place, _)| place));
        assert_close(block.left(), name.left());
        assert!(name.bottom() <= block.top() + 0.6, "{name:?} in {block:?}");
        start += count;
        // More space than between two cells of a block.
        if let Some((next, _)) = cells.get(start) {
            assert_close(next.left() - block.right(), 6.0);
        }
    }

    // Fewer cores than the design has get blocks as well.
    let small = [("Core #1 P", 50.0), ("Core #2 E", 0.0), ("Core #3 E", 0.0)];
    let values = Readout {
        cores: cores(small.map(|(name, load)| (name, "Load", Some(load)))),
        ..Readout::default()
    };
    let painted = stage.show(&template, &values, 1.0);
    assert_eq!(painted.texts()[3..], ["P-Cores", "E-Cores"]);
    assert_eq!(painted.cells(CELLS).len(), 3);

    // One core without a type is enough to have none.
    let load = Some(50.0);
    let sensors = [("Core #1 P", "Load", load), ("Core #2", "Load", load)];
    let values = Readout {
        cores: cores(sensors),
        ..Readout::default()
    };
    let painted = stage.show(&heatmap(2, json!({})), &values, 1.0);
    assert_eq!(painted.texts(), ["LOADS", "100 %", "0"]);
    assert_eq!(painted.cells(CELLS).len(), 2);
}

#[test]
fn a_heat_map_of_certain_readings_has_no_others() {
    let stage = Stage::new();
    let sensor = "avg:10:sensor:Some%20CPU%2Fload%2FCore%20%23";
    let keys = json!([format!("{sensor}1"), format!("{sensor}3")]);
    let template = heatmap(0, json!({ "keys": keys }));
    let foreign = "Sensors of the PC it was saved on are replaced by those of this PC.";
    assert_eq!(template.warnings, [foreign, LATEST]);
    let painted = stage.show(&template, &busy(16), 1.0);
    assert_eq!(painted.cells(CELLS).len(), 2);

    // Any reading will do. One that a readout does not have gets no value.
    let keys = json!(["gpuLoad", "secret", "role:gpu-fans/1"]);
    let template = heatmap(0, json!({ "keys": keys }));
    assert_eq!(
        template.warnings,
        [
            "Left out: 1 sensor group reading.",
            "No live data for: other readings.",
        ]
    );
    let painted = stage.show(&template, &readout(), 1.0);
    let cells = painted.cells(CELLS);
    assert!(matches!(cells[..], [(_, Some(_)), (_, None)]), "{cells:?}");
}

#[test]
fn unsupported_groups_are_left_out_as_before() {
    let metric = |key: &str| json!({ "type": "metric", "key": key });
    let template = load(&design(json!([
        { "type": "text", "text": "x" },
        metric("role:cpu-secrets/1"),
        metric("sensor:Some%20CPU%2Ffan%2FCore%20%231"),
        { "type": "heatmap", "keys": ["avg:10:role:gpu-fans/1"] },
        { "type": "heatmap", "keys": [] },
        { "type": "heatmap", "keys": null },
        { "type": "heatmap" },
    ])));
    assert_eq!(
        template.warnings,
        ["Left out: 2 CPU core readings, 4 heat maps."]
    );
    assert_eq!(Stage::new().show(&template, &readout(), 1.0).texts(), ["x"]);
}

#[test]
fn an_average_is_the_latest_reading_and_says_so_once() {
    let stage = Stage::new();
    let metric = |key: &str| json!({ "type": "metric", "key": key });
    let template = load(&design(json!([
        tile([0, 0, 100, 40], metric("avg:1:cpuLoad")),
        tile([0, 50, 100, 40], metric("avg:3600:role:cpu-clocks/2")),
        { "type": "heatmap", "y": 100, "keys": ["avg:10:cpuLoad", "avg:10:gpuLoad"] },
    ])));
    assert_eq!(template.warnings, [LATEST]);
    let painted = stage.show(&template, &readout(), 1.0);
    assert_eq!(painted.texts()[..3], ["41", "4002", "MHz"]);

    // Nothing else is an average.
    for key in [
        "avg:0:cpuLoad",
        "avg:3601:cpuLoad",
        "avg:+5:cpuLoad",
        "avg:1.5:cpuLoad",
        "avg::cpuLoad",
        "avg:10:",
        "avg:10",
        "avg:10:avg:10:cpuLoad",
    ] {
        let template = load_tile([0, 0, 200, 60], metric(key));
        assert_eq!(
            template.warnings,
            ["No live data for: other readings."],
            "{key}"
        );
        assert_eq!(stage.show(&template, &readout(), 1.0).texts(), ["--"]);
    }
}

#[test]
fn a_heat_map_keeps_only_as_many_keys_as_a_group_has() {
    let stage = Stage::new();
    let template = heatmap(0, json!({ "keys": vec!["gpuLoad"; 100_000] }));
    let painted = stage.show(&template, &readout(), 1.0);
    assert_eq!(painted.cells(CELLS).len(), 128);

    // Without a height of its own it is as high as its cells need: two rows of 12 here.
    let keys: Vec<String> = (1..=24)
        .map(|place: u32| format!("role:cpu-loads/{place}"))
        .collect();
    let mut design = design(json!([
        { "type": "heatmap", "keys": keys, "size": 10, "gap": 2 },
    ]));
    design["root"].as_object_mut().unwrap().remove("height");
    assert_close(load(&design).size().y, 10.0 * (1.6 + 2.0 * 1.1) + 2.0);
}

#[test]
fn layout_heat_maps_show_every_thread() {
    check_heatmaps(&samples(), "Worker activity", 1);
}

fn check_heatmaps(files: &[(String, Vec<u8>)], title: &str, expected: usize) {
    let stage = Stage::new();
    let values = loads((1..=16).map(|core: u32| Some(6.0 * f64::from(core))));
    let mut count = 0;
    for (name, file) in files {
        let design: Value = serde_json::from_slice(file).unwrap();
        let mut tiles = design["root"]["children"].as_array().unwrap().iter();
        let is_heatmap = |map: &Value| map["type"] == "heatmap";
        let Some(tile) = tiles.find(|tile| is_heatmap(&tile["children"][0]["children"][0])) else {
            continue;
        };
        count += 1;

        // The room of its cells, below the title.
        let map = &tile["children"][0]["children"][0];
        let length = |node: &Value, field: &str| node[field].as_f64().unwrap() as f32;
        let corner = Pos2::new(length(tile, "x"), length(tile, "y"));
        let corner = corner + Vec2::splat(length(tile, "padding"));
        let size = vec2(length(map, "width"), length(map, "height"));
        let room = Rect::from_min_size(corner, size);
        let room = room.with_min_y(room.top() + 1.6 * length(map, "size"));

        let template = read(file.as_slice()).unwrap();
        let painted = stage.show(&template, &values, 1.0);
        assert!(painted.place(title).bottom() <= room.top());
        assert!(painted.texts().contains(&"100 %"), "{name}");
        // The number of threads can exceed the number of placeholders.
        let cells = painted.cells(room);
        assert_eq!(cells.len(), 16, "{name}");
        for pair in cells.windows(2) {
            let [(first, weak), (second, strong)] = [pair[0], pair[1]];
            assert!(first.right() < second.left() && weak < strong, "{name}");
        }
        assert!((cells[15].0.max - room.max).length() < 0.1, "{name}");

        // On a CPU that tells its core types they are apart.
        let painted = stage.show(&template, &readout(), 1.0);
        assert_eq!(painted.cells(room).len(), 36, "{name}");
        for core_type in ["P-Cores", "E-Cores", "LP-E Cores"] {
            assert!(painted.texts().contains(&core_type), "{name}");
        }
    }
    assert_eq!(count, expected);
}

#[test]
fn sensors_of_a_saved_design_are_those_of_this_pc() {
    let stage = Stage::new();
    let values = Readout {
        gpu_mhz: Some(2580.0),
        gpu_memory_mhz: Some(1313.0),
        vram_gb: Some(9.0),
        vram_pct: Some(56.0),
        cpu_c: Some(71.0),
        cpu_w: Some(88.0),
        cpu_mhz: Some(5225.0),
        ram_gb: Some(21.0),
        ram_pct: Some(66.0),
        ..readout()
    };
    for (sensor, expected) in [
        ("temperature%2FGPU%20Core", "64"),
        ("temperature%2FGPU%20Hot%20Spot", "77"),
        ("fan%2FGPU%20Fan%201", "1450"),
        ("control%2FGPU%20Fan", "38"),
        ("clock%2FGPU%20Core", "2580"),
        ("clock%2FGPU%20Memory", "1313"),
        ("data%2FGPU%20Memory%20Dedicated", "9"),
        ("data%2FGPU%20Memory%20Total", "16"),
        ("load%2FGPU%20Memory", "56"),
        ("temperature%2FGPU%20Memory%20Junction", "82"),
        ("temperature%2FCPU%20Package", "71"),
        ("temperature%2FCPU%20Package%20%28Tctl%2FTdie%29", "71"),
        ("power%2FCPU%20Package", "88"),
        ("clock%2FCPU%20Max", "5225"),
        ("clock%2FCPU%20P%20Max", "4008"),
        ("clock%2FCPU%20E%20Max", "4024"),
        ("data%2FRAM%20Used", "21"),
        ("data%2FRAM%20Total", "64"),
        ("load%2FMemory", "66"),
        // These only sound like them.
        ("fan%2FGPU%20Fan%202", "--"),
        ("load%2FGPU%20Memory%20Controller", "--"),
        ("clock%2FCPU%20Max%20Effective", "--"),
        ("data%2FRAM%20Game%20Used", "--"),
    ] {
        let key = format!("sensor:Some%20Model%2F{sensor}");
        let template = load_tile([0, 0, 200, 60], json!({ "type": "metric", "key": key }));
        let painted = stage.show(&template, &values, 1.0);
        assert_eq!(painted.texts(), [expected], "{sensor}");
    }
}

#[test]
fn a_chart_draws_its_lines_inside_and_labels_them() {
    let stage = Stage::new();
    let chart = json!({
        "type": "chart", "title": "PACING", "unit": "ms", "height": 90, "gridLines": true,
        "lines": [
            { "series": "frametimes", "kind": "value", "color": RED },
            { "series": "frametimes", "kind": "stutter", "factor": 2.5, "label": "Limit" },
        ],
    });
    let template = load_tile([10, 20, 300, 90], chart);
    let values = frames([vec![10.0; 60], vec![40.0], vec![10.0; 60]].concat());
    let painted = stage.show(&template, &values, 1.0);

    let paths = painted.paths();
    assert_eq!(paths.len(), 2);
    let room = Rect::from_min_size(Pos2::new(10.0, 20.0), vec2(300.0, 90.0));
    for path in &paths {
        assert_eq!(path.points.len(), 121);
        assert!(path.points.iter().all(|point| room.contains(*point)));
    }
    // The spike of 40 ms is above the limit of 25, which is above the 10 ms of the rest.
    let (spike, limit) = (paths[0].points[60].y, paths[1].points[60].y);
    assert!(spike < limit && limit < paths[0].points[0].y);

    assert_eq!(painted.texts(), ["PACING", "Limit", "20", "40"]);
}

#[test]
fn a_chart_without_a_grid_shows_the_ends_of_its_scale() {
    let stage = Stage::new();
    let chart = |series: &str, unit: &str| {
        let chart = json!({
            "type": "chart", "series": series, "unit": unit, "height": 80, "currentValue": true,
        });
        load_tile([0, 0, 300, 80], chart)
    };
    // Steady frames of 8 ms in a scale of a fifth around them.
    let painted = stage.show(&chart("frametimes", "ms"), &readout(), 1.0);
    assert_eq!(painted.texts(), ["8.0 ms", "7.2ms", "8.8ms"]);
    // Rates start at zero.
    for series in ["framerates", "framespersecond"] {
        let painted = stage.show(&chart(series, "FPS"), &readout(), 1.0);
        assert_eq!(painted.texts(), ["125 FPS", "0FPS", "156FPS"]);
        let points = &painted.paths()[0].points;
        assert_close(points[0].y, points[points.len() - 1].y);
    }
    // Display times have a scale of their own.
    let template = chart("displaytimes", "ms");
    let painted = stage.show(&template, &displayed(vec![8.0; 240], vec![16.0; 120]), 1.0);
    assert_eq!(painted.texts(), ["16.0 ms", "14.4ms", "17.6ms"]);
    assert_eq!(painted.paths()[0].points.len(), 120);
    // They can be missing at the moment, but the design is fine.
    assert!(template.warnings.is_empty(), "{:?}", template.warnings);
    let painted = stage.show(&template, &readout(), 1.0);
    assert_eq!(painted.texts(), ["--"]);
    assert!(painted.paths().is_empty());
}

#[test]
fn a_chart_of_display_times_takes_nothing_from_the_frames() {
    let stage = Stage::new();
    let chart = json!({
        "type": "chart", "title": "SCREEN", "unit": "ms", "height": 90, "currentValue": true,
        "lines": [
            { "series": "displaytimes", "kind": "value" },
            { "series": "displaytimes", "kind": "stutter", "factor": 2 },
        ],
    });
    let template = load_tile([10, 20, 300, 90], chart);
    assert!(template.warnings.is_empty(), "{:?}", template.warnings);

    // The frames have another pace, another spike and another end.
    let presented = [vec![5.0; 30], vec![90.0], vec![4.0; 60]].concat();
    let shown = [vec![20.0; 40], vec![70.0], vec![20.0; 9]].concat();
    let painted = stage.show(&template, &displayed(presented.clone(), shown), 1.0);
    assert_eq!(painted.texts(), ["SCREEN", "20.0 ms", "20.0ms", "70.0ms"]);
    let paths = painted.paths();
    let [times, limits] = [0, 1].map(|index| &paths[index].points);
    assert_eq!((times.len(), limits.len()), (50, 50));
    // The limit is twice the usual 20 ms. On a scale up to the spike, 40 ms are two fifths.
    let (steady, spike) = (times[0].y, times[40].y);
    for limit in limits {
        let share = (steady - limit.y) / (steady - spike);
        assert!((share - 0.4).abs() < 0.01, "{share}");
    }

    // Frames do not fill in for missing display times, and one of these is no line yet.
    for (values, newest) in [
        (frames(presented), "--"),
        (displayed(vec![5.0; 90], vec![16.0]), "16.0 ms"),
    ] {
        let painted = stage.show(&template, &values, 1.0);
        assert_eq!(painted.texts(), ["SCREEN", newest]);
        assert!(painted.paths().is_empty());
    }

    // The value stays missing beside a line of frames, too.
    let chart = json!({
        "type": "chart", "unit": "ms", "height": 90, "currentValue": true,
        "lines": [{ "series": "displaytimes" }, { "series": "frametimes" }],
    });
    let template = load_tile([10, 20, 300, 90], chart);
    let painted = stage.show(&template, &frames(vec![10.0; 60]), 1.0);
    assert_eq!(painted.texts(), ["--", "9.0ms", "11.0ms"]);
    assert_eq!(painted.paths().len(), 1);

    // Nor the other way round. Without a value above it, the empty plot has the mark.
    let chart = json!({ "type": "chart", "series": "frametimes", "height": 90 });
    let template = load_tile([10, 20, 300, 90], chart);
    let painted = stage.show(&template, &displayed(vec![], vec![16.0; 60]), 1.0);
    assert_eq!(painted.texts(), ["--"]);
    assert!(painted.paths().is_empty());
    assert_close(painted.place("--").center().x, 160.0);
}

#[test]
fn lines_of_two_clocks_end_together_on_one_scale_of_time() {
    let stage = Stage::new();
    let chart = json!({
        "type": "chart", "unit": "ms", "height": 90,
        "lines": [
            { "series": "frametimes", "label": "Frames" },
            { "series": "displaytimes", "label": "Screen" },
        ],
    });
    let template = load_tile([10, 20, 300, 90], chart);
    assert_eq!(template.warnings, [TWO_CLOCKS]);

    // A frame takes 10 ms and every second one is shown. Either clock may reach back further.
    for (count, shown_count) in [(100, 25), (20, 50)] {
        let values = displayed(vec![10.0; count], vec![20.0; shown_count]);
        let painted = stage.show(&template, &values, 1.0);
        assert_eq!(painted.texts(), ["Screen", "Frames", "10.0ms", "20.0ms"]);
        let paths = painted.paths();
        let [presented, shown] = [0, 1].map(|index| &paths[index].points);
        assert_eq!((presented.len(), shown.len()), (count, shown_count));
        let pairs = presented.iter().rev().step_by(2).zip(shown.iter().rev());
        for (frame, change) in pairs {
            assert_close(change.x, frame.x);
            assert!(change.y < frame.y);
        }
    }

    let mut behind = displayed(vec![10.; 100], vec![20.; 25]);
    behind.display_age_ms = 100.;
    let painted = stage.show(&template, &behind, 1.);
    let paths = painted.paths();
    let present = &paths[0].points;
    let display = &paths[1].points;
    assert_close(display.last().unwrap().x, present[present.len() - 11].x);

    // The legend tells which one is missing. Without any data the only mark is in the plot.
    for (values, lines, expected) in [
        (
            frames(vec![20.0; 60]),
            1,
            vec!["Screen --", "Frames", "18.0ms", "22.0ms"],
        ),
        (
            displayed(vec![], vec![20.0; 60]),
            1,
            vec!["Screen", "Frames --", "18.0ms", "22.0ms"],
        ),
        (Readout::default(), 0, vec!["Screen", "Frames", "--"]),
    ] {
        let painted = stage.show(&template, &values, 1.0);
        assert_eq!(painted.texts(), expected);
        assert_eq!(painted.paths().len(), lines);
    }

    // In charts of their own there is nothing to line up.
    let chart = |series: &str| json!({ "type": "chart", "series": series, "height": 90 });
    let apart = load(&design(json!([
        tile([0, 0, 300, 90], chart("frametimes")),
        tile([0, 100, 300, 90], chart("displaytimes")),
    ])));
    assert!(apart.warnings.is_empty(), "{:?}", apart.warnings);
}

#[test]
fn a_chart_takes_any_frames() {
    let stage = Stage::new();
    let charts: Vec<Value> = ["frametimes", "framerates", "framespersecond"]
        .iter()
        .zip(0..)
        .map(|(series, index)| {
            let lines = json!([
                { "series": series },
                { "series": "frametimes", "kind": "stutter", "factor": 1e300 },
            ]);
            let chart = json!({
                "type": "chart", "lines": lines, "height": 90, "gridLines": index % 2 == 0,
            });
            tile([0, 100 * index, 300, 90], chart)
        })
        .collect();
    let template = load(&design(Value::Array(charts)));
    let lines = json!([
        { "series": "displaytimes" },
        { "series": "displaytimes", "kind": "stutter", "factor": 1e300 },
        { "series": "frametimes" },
    ]);
    let chart = json!({ "type": "chart", "lines": lines, "height": 90 });
    let screen = load_tile([0, 0, 300, 90], chart);
    let broken = [f64::NAN, f64::INFINITY, -5.0, 0.0, 1e300];
    for (intervals, paths) in [
        (vec![], 0),
        (broken.to_vec(), 0),
        (vec![16.0], 0),
        // The same moment as far as pixels go, many times.
        (vec![1e-6; 300], 4),
        (
            [vec![1e-6; 50], vec![86_400_000.0], vec![1e-6; 50]].concat(),
            4,
        ),
        ([broken.to_vec(), vec![10.0, 30.0, 0.1, 9.9]].concat(), 4),
        (vec![8.0; 100_000], 4),
    ] {
        let count = intervals.len();
        let painted = stage.show(&template, &frames(intervals.clone()), 1.0);
        assert!(painted.paths().len() <= paths, "{count} frames");
        assert!(paths == 0 || !painted.paths().is_empty(), "{count} frames");

        // The same as display times, beside three frames that always have a line.
        let values = displayed(vec![16.0; 3], intervals);
        let painted = stage.show(&screen, &values, 1.0);
        let lines = painted.paths();
        assert!((1..=3).contains(&lines.len()), "{count} display times");
        assert!(lines.iter().all(|line| line.points.len() <= 2048));
    }
}

#[test]
fn a_run_history_lists_the_runs_and_their_medians() {
    let stage = Stage::new();
    let values = three_runs();
    let painted = stage.show(&run_history([340, 116], json!({})), &values, 1.0);
    assert_eq!(
        painted.lines(),
        [
            "Run History  3 runs",
            "Run  Avg FPS  P1  1% Low  Δ P1",
            "1  140.0  90.0  80.0  -10.0%",
            "2  150.0  100.0  90.0  0.0%",
            "3  145.3  130.0  100.0  +30.0%",
            "Median  145.3  100.0  90.0",
        ]
    );
    assert_eq!(painted.circles(), [3, 0]);

    // The numbers of a column end below each other, those of the last one with the tile.
    let right = |text: &str| painted.place(text).right();
    assert_close(right("140.0"), right("150.0"));
    assert_close(right("-10.0%"), 350.0);
    assert_close(painted.place("Median").left(), 10.0);

    // The newest run stands out.
    let color = |wanted: &str| {
        let mut texts = painted.text_shapes();
        let text = texts.find(|text| text.galley.text() == wanted).unwrap();
        text.galley.job.sections[0].format.color
    };
    assert_eq!(color("130.0"), Color32::WHITE);
    assert!(color("140.0").a() < 255);

    check_history(
        &folder().join("history.json"),
        &values,
        "Trial log",
        Pos2::new(16.0, 46.0),
        vec2(344.0, 120.0),
    );
}

fn three_runs() -> Readout {
    completed(vec![
        run(2000, [140.0, 90.0, 80.0]),
        run(2000, [150.0, 100.0, 90.04]),
        run(2000, [145.26, 130.0, 100.0]),
    ])
}

fn check_history(path: &Path, values: &Readout, title: &str, at: Pos2, size: Vec2) {
    let stage = Stage::new();
    let file = fs::File::open(path).unwrap();
    let painted = stage.show(&read(file).unwrap(), values, 1.0);
    let room = Rect::from_min_size(at, size).expand(0.1);
    for text in [title, "3 runs", "Δ P1", "+30.0%", "Median"] {
        assert!(room.contains_rect(painted.place(text)), "{text}");
    }
}

#[test]
fn a_run_history_without_runs_says_so() {
    let stage = Stage::new();
    let table = run_history([340, 116], json!({}));
    let painted = stage.show(&table, &Readout::default(), 1.0);
    assert_eq!(
        painted.lines(),
        [
            "Run History  No runs yet",
            "Run  Avg FPS  P1  1% Low  Δ P1",
            "1  --  --  --  --",
            "2  --  --  --  --",
            "3  --  --  --  --",
            "Median  --  --  --",
        ]
    );
    assert_eq!(painted.circles(), [0, 3]);

    // One run alone has no median and nothing to differ from.
    let one = completed(vec![run(2000, [140.0, 90.0, 80.0])]);
    let painted = stage.show(&table, &one, 1.0);
    let lines = painted.lines();
    assert_eq!(lines[0], "Run History  1 run");
    assert_eq!(lines[2], "1  140.0  90.0  80.0  --");
    assert_eq!(lines[3], "2  --  --  --  --");
    assert_eq!(lines[5], "Median  --  --  --");
    assert_eq!(painted.circles(), [1, 2]);
}

#[test]
fn a_run_history_shows_only_what_the_frames_tell() {
    // An average needs a frame, one in a hundred needs a hundred of them.
    let values = completed(vec![
        run(99, [60.0, 50.0, 45.0]),
        run(100, [64.0, 52.0, 46.0]),
        run(5000, [f64::NAN, f64::INFINITY, -1.0]),
        run(5000, [0.0, 1e300, 40.0]),
        run(0, [60.0, 50.0, 45.0]),
    ]);
    let table = run_history([340, 160], json!({ "runs": 5 }));
    let painted = Stage::new().show(&table, &values, 1.0);
    assert_eq!(
        painted.lines()[2..],
        [
            "1  60.0  --  --  --",
            "2  64.0  52.0  46.0  --",
            "3  --  --  --  --",
            "4  --  --  40.0  --",
            "5  --  --  --  --",
            "Median  62.0  --  43.0",
        ]
    );
}

#[test]
fn a_run_history_keeps_the_newest_runs() {
    let stage = Stage::new();
    let steady = |fps: f64| run(2000, [fps, fps, fps]);
    let values = completed([100.0, 110.0, 120.0, 130.0, 140.0].map(steady).to_vec());
    let newest = "5  140.0  140.0  140.0  +16.7%";
    let medians = "Median  120.0  120.0  120.0";
    let painted = stage.show(&run_history([340, 116], json!({})), &values, 1.0);
    assert_eq!(painted.lines()[0], "Run History  5 runs");
    assert_eq!(
        painted.lines()[2..],
        [
            "3  120.0  120.0  120.0  0.0%",
            "4  130.0  130.0  130.0  +8.3%",
            newest,
            medians,
        ]
    );
    assert_eq!(painted.circles(), [5, 0]);

    // In a tile that is too low for the rows of its design as well.
    for (height, expected) in [
        (80, vec![newest, medians]),
        (60, vec![newest]),
        (40, Vec::new()),
    ] {
        let painted = stage.show(&run_history([340, height], json!({})), &values, 1.0);
        assert_eq!(painted.lines()[2..], expected, "{height}");
    }
}

#[test]
fn a_run_history_keeps_its_numbers_apart() {
    let stage = Stage::new();
    let values = completed(vec![
        run(2000, [12_345.6, 60.0, 50.0]),
        run(2000, [999_999.9, 99_999.9, 45.0]),
        run(2000, [7.5, 61.0, 1e8]),
    ]);
    for width in [30, 64, 130, 200, 272, 380] {
        let painted = stage.show(&run_history([width, 116], json!({})), &values, 1.0);
        let room = Rect::from_min_size(Pos2::new(10.0, 20.0), vec2(width as f32, 116.0));
        let room = room.expand(0.1);
        let places: Vec<Rect> = painted
            .text_shapes()
            .map(|text| Rect::from_min_size(text.pos, text.galley.size()))
            .collect();
        for place in &places {
            assert!(room.contains_rect(*place), "{width}: {place:?}");
        }
        for pair in places.windows(2) {
            let is_beside = (pair[0].center().y - pair[1].center().y).abs() < 1.0;
            assert!(!is_beside || pair[0].right() < pair[1].left(), "{width}");
        }
    }
}

#[test]
fn a_run_history_has_the_rows_and_columns_of_its_design() {
    let stage = Stage::new();
    for (runs, rows) in [
        (json!(0), 1),
        (json!(-5), 1),
        (json!(2.9), 2),
        (Value::Null, 3),
        (json!(1e300), 20),
    ] {
        let mut design = design(json!([{ "type": "runHistory", "runs": runs, "size": 8 }]));
        design["root"].as_object_mut().unwrap().remove("height");
        let template = load(&design);
        assert_close(template.size().y, 8.0 * (4.7 + 1.4 * rows as f32));
        // The other lines are the count, the captions and the medians.
        let painted = stage.show(&template, &Readout::default(), 1.0);
        assert_eq!(painted.lines().len(), rows + 3, "{runs}");
    }

    let plain = run_history([340, 116], json!({ "result": false, "deviation": false }));
    assert_eq!(plain.warnings, ["The run history marks no outliers."]);
    let one = completed(vec![run(2000, [140.0, 90.0, 80.0])]);
    assert_eq!(
        stage.show(&plain, &one, 1.0).lines()[1..],
        [
            "Run  Avg FPS  P1  1% Low",
            "1  140.0  90.0  80.0",
            "2  --  --  --",
            "3  --  --  --",
        ]
    );
}

#[test]
fn icons_of_public_designs_are_drawn() {
    let stage = Stage::new();
    let segoe = "Segoe MDL2 Assets";
    let widget = |glyph: &str, family: &str| {
        json!({
            "type": "icon", "glyph": glyph, "family": family, "size": 28, "color": RED,
        })
    };
    let room = Rect::from_min_size(Pos2::new(40.0, 30.0), vec2(36.0, 40.0));
    for glyph in ["\u{E7F4}", "\u{E950}", "\u{EC4A}"] {
        let template = load_tile([40, 30, 36, 40], widget(glyph, segoe));
        assert!(template.warnings.is_empty());
        let painted = stage.show(&template, &readout(), 1.0);
        assert!(painted.shapes.len() >= 3, "{glyph:?}");
        for clipped in &painted.shapes {
            let drawn = clipped.shape.visual_bounding_rect();
            assert!(room.contains_rect(drawn), "{glyph:?}: {drawn:?}");
        }
    }

    // Another font may have anything in the same place.
    for (glyph, family) in [("\u{E950}", "Webdings"), ("\u{E700}", segoe)] {
        let text = json!({ "type": "text", "text": "x" });
        let template = load(&design(json!([widget(glyph, family), text])));
        assert_eq!(left_out(&template), ["1 icon"]);
    }
}

#[test]
fn a_picture_fits_into_its_tile_as_the_design_wants() {
    let stage = Stage::new();
    // Twice as wide as high, in a tile that is twice as high as wide.
    let show = |fit: Value, opacity: Value| {
        let widget = json!({
            "type": "image", "dataUri": picture([4, 2]), "width": 40, "height": 80,
            "fit": fit, "opacity": opacity,
        });
        let template = load_tile([10, 20, 40, 80], widget);
        assert!(template.warnings.is_empty(), "{:?}", template.warnings);
        let painted = stage.show(&template, &readout(), 1.0);
        assert_eq!(painted.shapes.len(), 1);
        painted.pictures()[0]
    };
    let tile = Rect::from_min_size(Pos2::new(10.0, 20.0), vec2(40.0, 80.0));
    let whole = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));

    let middle = Rect::from_min_size(Pos2::new(10.0, 50.0), vec2(40.0, 20.0));
    for fit in [json!("contain"), json!("whatever"), Value::Null] {
        let expected = (middle, whole, Color32::WHITE);
        assert_eq!(show(fit, Value::Null), expected);
    }
    // A quarter of its width is enough to fill the tile.
    let part = Rect::from_min_max(Pos2::new(0.375, 0.0), Pos2::new(0.625, 1.0));
    let (place, shown, _) = show(json!("cover"), json!(1));
    assert_eq!((place, shown), (tile, part));

    for (opacity, alpha) in [(1.0, 255), (0.5, 128), (0.0, 0), (7.0, 255), (-7.0, 0)] {
        let tint = Color32::from_white_alpha(alpha);
        assert_eq!(
            show(json!("stretch"), json!(opacity)),
            (tile, whole, tint),
            "{opacity}"
        );
    }
}

#[test]
fn a_picture_stands_on_whole_pixels_and_in_its_order() {
    let stage = Stage::new();
    let image = |x: f64| {
        json!({
            "type": "image", "dataUri": picture([10, 10]), "fit": "stretch",
            "x": x, "y": 0.25, "width": 10.5, "height": 10,
        })
    };
    let text = json!({ "type": "text", "text": "x" });
    let template = load(&design(json!([image(0.0), text, image(10.5)])));
    let painted = stage.show(&template, &readout(), 1.0);
    let order = painted.shapes.iter().map(|clipped| match &clipped.shape {
        Shape::Mesh(_) => "picture",
        Shape::Text(_) => "text",
        _ => "other",
    });
    assert_eq!(order.collect::<Vec<_>>(), ["picture", "text", "picture"]);
    let [first, second] = [0, 1].map(|index| painted.pictures()[index].0);
    // They touch at 10.5, and still do after rounding.
    assert_eq!(first, Rect::from_min_size(Pos2::ZERO, vec2(11.0, 10.0)));
    assert_eq!(second.left_top(), first.right_top());
}

#[test]
fn a_picture_that_cannot_be_shown_is_left_out_alone() {
    let stage = Stage::new();
    let check = |image: Value| {
        let text = json!({ "type": "text", "text": "x" });
        let template = load(&design(json!([image, text])));
        assert_eq!(template.warnings, ["Left out: 1 picture."], "{image}");
        assert!(!format!("{template:?}").contains("secret"));
        let painted = stage.show(&template, &readout(), 1.0);
        assert_eq!(painted.texts(), ["x"]);
        assert!(painted.pictures().is_empty());
        assert_eq!(painted.loaded(), 0);
    };
    let sound = picture([1, 1]);
    for uri in [
        // Nothing, something else than text, and text that is no picture.
        Value::Null,
        json!(true),
        json!(5),
        json!(-5),
        json!(0.5),
        json!(["secret", ["secret"]]),
        json!({ "secret": { "secret": 1 } }),
        json!(""),
        json!("secret"),
        // Neither the network nor a disk has any part in this.
        json!("https://secret.invalid/picture.png"),
        json!("file:///C:/secret.png"),
        json!("C:\\secret.png"),
        // Other formats, even with the data of a PNG file, and data of something else.
        json!(sound.replace("png", "jpeg")),
        json!(sound.replace("png", "svg+xml")),
        json!("data:image/svg+xml;utf8,<svg>secret</svg>"),
        json!("data:image/png;base64,secret"),
        json!("data:image/png;base64,c2VjcmV0"),
        json!(sound[..sound.len() - 20]),
        // A side that is too long.
        json!(picture([2049, 1])),
    ] {
        check(json!({ "type": "image", "dataUri": uri, "width": 40, "height": 40 }));
    }
    check(json!({ "type": "image", "width": 40, "height": 40 }));
    // One that is fine but has no place to show in.
    check(json!({ "type": "image", "dataUri": sound }));
    check(json!({ "type": "image", "dataUri": sound, "width": 0, "height": 40 }));
}

#[test]
fn the_pictures_of_a_design_share_their_room() {
    let stage = Stage::new();
    let image = |uri: &str| json!({ "type": "image", "dataUri": uri, "width": 9, "height": 9 });
    let small = image(&picture([1, 1]));
    // Each of these claims half of all the room there is, and holds a single pixel.
    let [huge, other] = [1, 2].map(|gray| {
        let rows = stored(&[0, gray, gray, gray, 255]);
        image(&embed(&file([2048, 2048, 8, 6, 0], &[(b"IDAT", rows)])))
    });
    let text = json!({ "type": "text", "text": "x" });
    for (images, expected, shown) in [
        (json!([text, small, small, small]), vec![], 3),
        // Broken ones count once each. What is decoded already needs no more room.
        (json!([text, huge, huge, small]), vec!["2 pictures"], 1),
        (
            json!([text, small, huge, other, small]),
            vec!["2 pictures"],
            2,
        ),
        (json!([text, huge, other, small]), vec!["3 pictures"], 0),
    ] {
        let template = load(&design(images));
        assert_eq!(left_out(&template), expected);
        let painted = stage.show(&template, &readout(), 1.0);
        assert_eq!(painted.pictures().len(), shown);
        assert_eq!(painted.loaded(), shown.min(1));
    }
}

#[test]
fn copies_of_a_template_share_its_pictures_in_every_context() {
    let widget = json!({
        "type": "image", "dataUri": picture([4, 2]), "width": 40, "height": 80,
    });
    let template = load_tile([0, 0, 40, 80], widget);
    let copy = template.clone();
    let stages = [Stage::new(), Stage::new()];
    for stage in &stages {
        assert_eq!(stage.show(&template, &readout(), 1.0).loaded(), 1);
        // Another size takes no other texture.
        for scale in [1.0, 0.5, 3.0] {
            assert_eq!(stage.show(&copy, &readout(), scale).loaded(), 0);
        }
    }
    let show = |template: &Template| {
        let painted = stages.each_ref().map(|stage| {
            let painted = stage.show(template, &readout(), 1.0);
            [painted.loaded(), painted.textures.free.len()]
        });
        assert_eq!(painted[0], painted[1]);
        painted[0]
    };
    drop(template);
    assert_eq!(show(&copy), [0, 0]);
    // The last one takes the texture with it, in both contexts.
    drop(copy);
    let other = load_tile([0, 0, 90, 90], json!({ "type": "text", "text": "x" }));
    assert_eq!(show(&other), [0, 1]);
}

#[test]
fn a_template_can_move_to_another_thread() {
    fn check<T: Send + Sync>() {}
    check::<Template>();
}

#[test]
fn elements_stand_below_each_other_or_in_a_grid() {
    let stage = Stage::new();
    let line = |text: &str, size: i32| json!({ "type": "text", "text": text, "size": size });
    let stack = json!({
        "type": "panel", "background": false, "gap": 4,
        "children": [line("first", 10), line("second", 10)],
    });
    let painted = stage.show(&load_tile([30, 0, 100, 60], stack), &readout(), 1.0);
    let (first, second) = (painted.place("first"), painted.place("second"));
    assert_close(first.left(), 30.0);
    assert_close(second.top() - first.top(), 13.3 + 4.0);

    // A root without a height gets that of its rows, whose cells are equally high.
    let cell = |color: &str, span: i32, size: i32| {
        json!({
            "type": "panel", "color": color, "colSpan": span, "padding": 5,
            "children": [line("cell", size)],
        })
    };
    let mut grid = design(json!([
        cell(RED, 1, 10),
        cell(BLUE, 1, 20),
        cell("#00FF00", 2, 10)
    ]));
    let root = grid["root"].as_object_mut().unwrap();
    root.remove("height");
    root.insert("layout".to_owned(), json!("grid"));
    root.insert("columns".to_owned(), json!(2));
    root.insert("width".to_owned(), json!(210));
    root.insert("gap".to_owned(), json!(10));
    let template = load(&grid);
    assert_eq!(template.size().x, 210.0);
    assert_close(template.size().y, 36.6 + 10.0 + 23.3);
    let painted = stage.show(&template, &readout(), 1.0);
    let [left, right, below] = [RED, BLUE, "#00FF00"].map(|color| painted.fills(color)[0]);
    assert_close(left.width(), 100.0);
    assert_close(left.height(), 36.6);
    assert_close(right.left(), 110.0);
    assert_close(right.height(), 36.6);
    assert_close(below.top(), 46.6);
    assert_close(below.width(), 210.0);
}

#[test]
fn nothing_leaves_the_panel_that_clips_it() {
    let long = json!({ "type": "text", "text": "x".repeat(400), "size": 20 });
    let template = load_tile([50, 60, 70, 20], long);
    let painted = Stage::new().show(&template, &readout(), 1.0);
    let room = Rect::from_min_size(Pos2::new(50.0, 60.0), vec2(70.0, 20.0));
    assert_eq!(painted.shapes.len(), 1);
    assert_eq!(painted.shapes[0].clip_rect, room);
}

#[test]
fn text_is_shown_without_its_tricks() {
    let stage = Stage::new();
    let texts = |text: &str| {
        let widget = json!({ "type": "text", "text": text, "size": 12 });
        let painted = stage.show(&load_tile([0, 0, 400, 300], widget), &readout(), 1.0);
        let texts = painted.texts();
        texts.into_iter().map(str::to_owned).collect::<Vec<_>>()
    };
    assert_eq!(texts("GPU  /  RTX 50 × °C"), ["GPU  /  RTX 50 × °C"]);
    assert_eq!(texts("A\u{202E}B\u{200B}C\tD\u{7}E\u{E701}"), ["ABC D E"]);
    assert_eq!(texts("one\r\ntwo\nthree"), ["one", "two", "three"]);
    // Neither one endless line nor endless lines.
    let long = texts(&"x".repeat(100_000));
    assert_eq!(long[0].chars().count(), 500);
    assert!(long[0].ends_with("x…"));
    assert_eq!(texts(&"x\n".repeat(10_000)).len(), 16);
    // Brackets and quotes in a text are no structure of the file.
    let brackets = "\"[{\\".repeat(100);
    assert_eq!(texts(&brackets), [brackets.as_str()]);

    let mut named = design(json!([tile(
        [0, 0, 9, 9],
        json!({ "type": "text", "text": "x" })
    )]));
    named["name"] = json!(" Two\nlines \u{202E}and more\n ");
    assert_eq!(load(&named).name, "Two lines and more");
    named["name"] = json!("n".repeat(1000));
    assert_eq!(load(&named).name.chars().count(), 64);
    named["name"] = json!("\u{200B}\n");
    assert_eq!(load(&named).name, "Unnamed template");
}

#[test]
fn a_format_string_only_chooses_decimals() {
    let stage = Stage::new();
    for (format, expected) in [
        ("%.0f", "64"),
        ("%.3f", "64.000"),
        ("%.99999f", "64.000000"),
        // Anything else counts for nothing, and the digits decide.
        ("%.99999999999999999999999f", "64.0"),
        ("%.-1f", "64.0"),
        ("%.2f%n", "64.0"),
        ("%s%s%s%s%n", "64.0"),
        ("{:?}", "64.0"),
        ("", "64.0"),
    ] {
        let widget = json!({ "type": "metric", "key": "gpuTemp", "format": format, "digits": 1 });
        let painted = stage.show(&load_tile([0, 0, 400, 60], widget), &readout(), 1.0);
        assert_eq!(painted.texts(), [expected], "{format}");
    }
    for (factor, expected) in [(2.0, "128"), (1e300, "--"), (-1e300, "--")] {
        let widget = json!({ "type": "metric", "key": "gpuTemp", "valueScale": factor });
        let painted = stage.show(&load_tile([0, 0, 400, 60], widget), &readout(), 1.0);
        assert_eq!(painted.texts(), [expected], "{factor}");
    }
    let clock = json!({ "type": "metric", "key": "captureTimer", "valueFormat": "duration" });
    let hours = Readout {
        elapsed_s: 3725.9,
        ..Readout::default()
    };
    let painted = stage.show(&load_tile([0, 0, 400, 60], clock), &hours, 1.0);
    assert_eq!(painted.texts(), ["1:02:05"]);
}

#[test]
fn an_unknown_key_is_neither_shown_nor_kept() {
    let stage = Stage::new();
    for key in [
        "secret".to_owned(),
        "fps\u{0}secret".to_owned(),
        "../../secret".to_owned(),
        "sensor:secret".to_owned(),
        "metric/secret".to_owned(),
        "secret".repeat(10_000),
    ] {
        let widget = json!({ "type": "metric", "key": key, "label": "X", "unit": "W" });
        let template = load_tile([0, 0, 200, 60], widget);
        assert_eq!(stage.show(&template, &readout(), 1.0).texts(), ["X", "--"]);
        assert!(!format!("{template:?}").contains("secret"));
        let warning = &template.warnings[0];
        assert!(
            [
                "No live data for: other readings.",
                "No live data for: other sensors."
            ]
            .contains(&warning.as_str())
        );
    }
}

#[test]
fn warnings_tell_what_applies_and_nothing_else() {
    let text = json!({ "type": "text", "text": "x" });
    let plain = load_tile([0, 0, 90, 90], text.clone());
    assert!(plain.warnings.is_empty(), "{:?}", plain.warnings);

    let metric = |key: &str| json!({ "type": "metric", "key": key });
    let mut everything = design(json!([
        text,
        { "type": "image", "dataUri": "data:image/png;base64,AAAA" },
        { "type": "icon", "glyph": "\u{E700}" },
        { "type": "runHistory" },
        { "type": "runHistory", "result": false },
        { "type": "hologram" },
        { "type": "bar", "key": "role:gpu-fans/1" },
        metric("cpuTemp"),
        metric("vramUsed"),
        metric("gpuDriver"),
        metric("cpuName"),
        metric("fps"),
        metric("fpsP1"),
        metric("fps1pctLow"),
        metric("sensor:Radeon%2Fpower%2FGPU%20TBP"),
    ]));
    everything["theme"]["fontFamily"] = json!("Comic\u{202E} Sans");
    everything["fullWidth"] = json!(true);
    everything["pixelShift"] = json!({ "intervalSeconds": 60, "radius": 2 });
    assert_eq!(
        load(&everything).warnings,
        [
            "Left out: 1 picture, 1 icon, 1 unknown element, 1 sensor group reading.",
            "No live data for: GPU driver.",
            "Model names are not available. Tiles show CPU instead.",
            "Only the most recent frames count for P1 and 1% low.",
            "Sensors of the PC it was saved on are replaced by those of this PC.",
            "The run history marks no outliers.",
            "The run history ends with the median of its runs, not a combined result.",
            "Text uses the font of this app instead of Comic Sans.",
            "The overlay keeps its width instead of spanning the screen.",
            "The design's pixel shift is ignored. Enable pixel orbit in the overlay editor to move the window.",
        ]
    );
}

/// How a design writes a label with each of these texts.
fn labels(texts: &[&str]) -> Template {
    let tiles = (0..).zip(texts).map(|(index, text)| {
        let widget = json!({ "type": "metric", "key": "gpuLoad", "label": text });
        tile([0, 40 * index, 200, 40], widget)
    });
    load(&design(tiles.collect()))
}

#[test]
fn labels_in_any_language_are_drawn_or_their_characters_named() {
    let latin = labels(&["P1 äöü", "Кадры", "Ελληνικά", "GPU °C"]);
    assert!(latin.fonts.is_empty() && latin.warnings.is_empty());

    for text in [
        "帧时间",
        "프레임 타임",
        "フレーム時間",
        "Tốc độ",
        "→ ①",
        "ไทย",
    ] {
        let template = labels(&["GPU", text]);
        let (_, missing) = fonts::find([text].into_iter());
        // A PC without the font says so, and any other draws the label without a word.
        let notes = Vec::from_iter((!missing.is_empty()).then(|| {
            format!("No font on this PC has these characters, so they show as squares: {missing}")
        }));
        assert_eq!(template.warnings, notes, "{text}");

        let mut hud = HostHud::default();
        let mut picture = |template: &Template| {
            let design = Some((template, 2.0));
            let layout = Layout::default();
            let frame = hud.render_at(&layout, &readout(), 1.0, design, HudMode::Live);
            frame.unwrap().pixels.to_vec()
        };
        let first = picture(&template);
        let squares = picture(&labels(&["GPU", &"\u{378}".repeat(text.chars().count())]));
        assert!(first != squares || !missing.is_empty(), "{text}");
        // Another design in between changes nothing.
        picture(&latin);
        picture(&labels(&["温度", "속도", "→"]));
        assert!(picture(&template) == first, "{text}");
    }
}

#[test]
fn a_note_tells_that_letters_do_not_join() {
    const UNJOINED: &str = "Arabic, Hebrew and Indic text is hard to read here. Its letters stand one by one from left to right.";
    for (text, applies) in [
        ("إطار", true),
        ("עברית", true),
        ("फ्रेम", true),
        ("ไทย", false),
        ("帧时间", false),
        ("GPU", false),
    ] {
        let warnings = labels(&[text, "GPU", text]).warnings;
        let notes = warnings.iter().filter(|warning| *warning == UNJOINED);
        assert_eq!(notes.count(), usize::from(applies), "{text}: {warnings:?}");
    }

    // A note repeats some of the characters, and not a whole book of them.
    let places: String = ('\u{1FC00}'..'\u{1FC40}').collect();
    let warnings = labels(&[&places]).warnings;
    let (_, named) = warnings[0].split_once("squares: ").unwrap();
    assert_eq!(named.chars().count(), 20);
}

#[test]
fn panels_and_pictures_cover_the_canvas_only_so_often() {
    // The whole canvas of 400 x 300, over and over.
    let image = json!({
        "type": "image", "dataUri": picture([4, 3]), "fit": "stretch", "width": 400, "height": 300,
    });
    let panel = json!({
        "type": "panel", "color": "#10203040", "frameWidth": 400, "frameHeight": 300,
    });
    let stack = |element: &Value, count: usize| design(Value::Array(vec![element.clone(); count]));
    for element in [&image, &panel] {
        load(&stack(element, 8));
        for count in [9, MAX_NODES - 1] {
            assert!(refused(&stack(element, count)).contains("too many large panels"));
        }
    }
    // What a panel cuts off does not count, and neither does an empty one.
    let hidden = tile([0, 0, 40, 30], image.clone());
    load(&stack(&hidden, 255));
    let clear = json!({
        "type": "panel", "color": "#00000000", "frameWidth": 400, "frameHeight": 300,
    });
    let mut clear = vec![clear; MAX_NODES - 2];
    clear.push(json!({ "type": "text", "text": "x" }));
    load(&design(Value::Array(clear)));
}

#[test]
fn no_design_keeps_the_renderer_busy_for_long() {
    let mut hud = HostHud::default();
    let mut render = |template: &Template| {
        let design = Some((template, 2.0));
        let layout = Layout::default();
        let result = hud.render_at(&layout, &readout(), 1.0, design, HudMode::Live);
        result
            .map(|frame| frame.pixels.len())
            .map_err(|error| error.to_string())
    };
    // Other widgets that fill everything, which only the picture itself can tell.
    let bar = json!({
        "type": "bar", "key": "gpuLoad", "showValue": false, "height": 300, "width": 400,
    });
    let bars = |count: usize| load(&design(Value::Array(vec![bar.clone(); count])));
    assert!(render(&bars(4)).is_ok());
    let error = render(&bars(MAX_NODES - 1)).unwrap_err();
    assert!(error.contains("covers itself too many times"), "{error}");
    // The next design is not affected.
    assert!(render(&bars(1)).is_ok());
}

#[test]
fn other_files_are_refused_without_repeating_them() {
    let rows = fs::read(folder().join(ROWS)).unwrap();
    assert!(refusal(&rows).contains("row overlay"));
    for file in ["", "hello", "{", "[1", "[1, 2", "{\"root\": secret}"] {
        let message = refusal(file.as_bytes());
        assert!(message.contains("no valid JSON"), "{file}: {message}");
        assert!(!message.contains("secret"));
    }
    assert!(refusal(b"{}").contains("no root panel"));

    let sound = design(json!([{ "type": "text", "text": "x" }]));
    let mut other = sound.clone();
    other["version"] = json!(2);
    assert!(refused(&other).contains("version 1"));
    other["version"] = Value::Null;
    assert!(refused(&other).contains("version 1"));

    let mut other = sound.clone();
    other["root"]["type"] = json!("text");
    assert!(refused(&other).contains("no panel"));

    for (field, value) in [
        ("width", json!("secret")),
        ("color", json!("secret")),
        ("color", json!("#12345")),
        ("color", json!("#+12345")),
        ("color", json!("#123456é")),
        ("children", json!({ "secret": 1 })),
        ("label", json!(["secret"])),
        ("keys", json!("secret")),
        ("keys", json!({ "secret": 1 })),
        ("keys", json!(["x", ["secret"]])),
    ] {
        let mut other = sound.clone();
        other["root"][field] = value;
        let message = refused(&other);
        assert!(message.contains("unexpected value"), "{field}: {message}");
        assert!(!message.contains("secret"), "{field}: {message}");
    }

    // A design that is cut off somewhere.
    let (_, file) = samples().swap_remove(0);
    assert!(refusal(&file[..file.len() / 2]).contains("no valid JSON"));

    // Nothing but pictures.
    let empty = design(json!([{ "type": "image" }, { "type": "icon" }]));
    assert!(refused(&empty).contains("nothing that can be drawn"));
}

#[test]
fn a_file_may_be_large_but_not_endless() {
    assert!(
        read(io::repeat(b' '))
            .unwrap_err()
            .to_string()
            .contains("larger than 2 MiB")
    );

    // Exactly as large as it may be, with the mark some editors put in front.
    let design = design(json!([{ "type": "text", "text": "x" }])).to_string();
    let mut file = b"\xEF\xBB\xBF".to_vec();
    file.extend_from_slice(design.as_bytes());
    file.resize(MAX_BYTES, b' ');
    assert_eq!(read(file.as_slice()).unwrap().name, "Test");
    file.push(b' ');
    assert!(refusal(&file).contains("larger than 2 MiB"));

    struct Broken;
    impl io::Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("unplugged"))
        }
    }
    let error = read(Broken).unwrap_err().to_string();
    assert!(error.contains("Cannot read"));
}

#[test]
fn elements_are_counted_and_may_not_nest_forever() {
    let text = json!({ "type": "text", "text": "x", "size": 14 });
    // The root counts as well.
    let many = |count: usize| design(Value::Array(vec![text.clone(); count]));
    load(&many(MAX_NODES - 1));
    assert!(refused(&many(MAX_NODES)).contains("more than 512 elements"));
    // So does every cell of a heat map.
    let cells = json!({ "type": "heatmap", "keys": vec!["gpuLoad"; 128] });
    let maps = |count: usize| design(Value::Array(vec![cells.clone(); count]));
    load(&maps(3));
    assert!(refused(&maps(4)).contains("more than 512 elements"));

    let nested = |levels: usize| {
        let deepest = text.clone();
        let panel = |inner: Value, _: usize| json!({ "type": "panel", "background": false, "children": [inner] });
        design(json!([(0..levels).fold(deepest, panel)]))
    };
    // Two levels of JSON for each, the first one in the root at the fourth level.
    load(&nested(18));
    assert!(refused(&nested(19)).contains("nested too deep"));

    for bomb in [
        "[".repeat(1_000_000),
        "{\"a\":".repeat(300_000),
        format!("[{}", "{},".repeat(5_000)),
    ] {
        assert!(refusal(bomb.as_bytes()).contains("too large or nested too deep"));
    }
}

#[test]
fn a_design_has_a_reasonable_size() {
    let sound = design(json!([{ "type": "text", "text": "x" }]));
    for side in ["width", "height"] {
        for length in [json!(0), json!(-20), json!(4097), json!(1e300)] {
            let mut other = sound.clone();
            other["root"][side] = length;
            assert!(refused(&other).contains("from 1 to 4096"), "{side}");
        }
        let mut largest = sound.clone();
        largest["root"][side] = json!(4096);
        load(&largest);
    }
}

#[test]
fn absurd_numbers_do_no_harm() {
    let stage = Stage::new();
    let fields = [
        "x",
        "y",
        "frameWidth",
        "frameHeight",
        "width",
        "height",
        "padding",
        "radius",
        "gap",
        "columns",
        "colSpan",
        "borderWidth",
        "size",
        "labelSize",
        "valueSize",
        "unitSize",
        "digits",
        "valueScale",
        "secondaryDigits",
        "secondaryScale",
        "min",
        "max",
        "diameter",
        "thickness",
        "startAngle",
        "sweepAngle",
        "lineWidth",
        "runs",
        "opacity",
    ];
    let picture = picture([2, 2]);
    for number in [
        json!(1e300),
        json!(-1e300),
        json!(0),
        json!(1e-300),
        json!(-1),
    ] {
        let kinds = [
            "text",
            "metric",
            "bar",
            "gauge",
            "heatmap",
            "chart",
            "runHistory",
            "icon",
            "image",
            "panel",
        ];
        let elements: Vec<Value> = kinds
            .iter()
            .map(|kind| {
                let mut element = json!({
                    "type": kind, "text": "x", "label": "x", "key": "gpuLoad", "unit": "%",
                    "title": "x", "glyph": "\u{E950}", "dataUri": picture,
                    "secondaryKey": "gpuTemp", "layout": "grid", "gridLines": true, "color": RED,
                    "keys": ["role:cpu-loads/1", "role:cpu-loads/2"],
                    "children": [{ "type": "text", "text": "x" }, { "type": "text", "text": "y" }],
                });
                for field in fields {
                    element[field] = number.clone();
                }
                element
            })
            .collect();
        // A group of bars, which moves together.
        let mut group = strip(4);
        for field in fields {
            group[field] = number.clone();
            for bar in group["children"].as_array_mut().unwrap() {
                bar[field] = number.clone();
            }
        }
        let elements = [elements, vec![group]].concat();
        // Once as they are and once in a tile of a sound size.
        let tiles = elements.iter().cloned();
        let tiles = tiles.map(|element| tile([10, 10, 100, 100], element));
        let all: Vec<Value> = elements.iter().cloned().chain(tiles).collect();
        let mut design = design(Value::Array(all));
        for size in ["fontSize", "titleSize", "gap"] {
            design["theme"][size] = number.clone();
        }
        let template = load(&design);
        for scale in [MIN_SCALE, 1.0, MAX_SCALE] {
            stage.show(&template, &readout(), scale);
        }
    }
}
