//! Local tile designs. Generate the same versioned JSON accepted by the public
//! importer and draw with the same renderer as an imported design. These use
//! no original renderer assets, device queries or configuration files.
use crate::templates::{self, Template};
use anyhow::Result;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Eq, PartialEq, clap::ValueEnum)]
pub enum Dashboard {
    Pacing,
    Display,
    Graphics,
    Cooling,
    Resources,
    Processors,
    Series,
}

const SURFACE: &str = "#17191CEC";
const LIGHT: &str = "#FFFFFFFF";
const LABEL: &str = "#B6BABFFF";
const PRIMARY: &str = "#FFFFFFFF";
const SECONDARY: &str = "#B6BABFFF";
const WARM: &str = "#FFC253FF";
const WIDTH: u32 = 440;
const GAP: u32 = 4;
const PAD: u32 = 10;
const CELL: u32 = (WIDTH - 2 * GAP) / 3;
const ROW: u32 = 64;

impl Dashboard {
    pub(super) const ALL: [Self; 7] = [
        Self::Pacing,
        Self::Display,
        Self::Graphics,
        Self::Cooling,
        Self::Resources,
        Self::Processors,
        Self::Series,
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Pacing => "Frame pacing",
            Self::Display => "Display cadence",
            Self::Graphics => "GPU vitals",
            Self::Cooling => "GPU cooling",
            Self::Resources => "Memory and clocks",
            Self::Processors => "Processor activity",
            Self::Series => "Benchmark series",
        }
    }

    pub(super) fn hint(self) -> &'static str {
        match self {
            Self::Pacing => {
                "Frame times, current rate and 1% low. The low needs at least 100 frames."
            }
            Self::Display => {
                "Display intervals and instrumented PC latency need a compatible recording. Native Windows capture supplies Present times only."
            }
            Self::Graphics => "GPU activity, temperature, power and rate. Needs a sensor feed.",
            Self::Cooling => {
                "Select HWiNFO for hot spot, memory temperature or measured RPM. NVIDIA fan target is a requested percentage."
            }
            Self::Resources => {
                "Memory use and clock readings. A dash means no reading is available."
            }
            Self::Processors => {
                "Choose Logical CPU loads before capturing, or open a recording with individual processor readings."
            }
            Self::Series => "Completed benchmark runs and the median of the usable results.",
        }
    }

    pub fn template(self) -> Result<Template> {
        let (height, tiles) = match self {
            Self::Pacing => (
                ROW + GAP + 108,
                vec![
                    metric(0, 0, "fpsCurrent", "Current", "FPS", 1, PRIMARY),
                    metric(1, 0, "fps1pctLow", "1% low", "FPS", 1, SECONDARY),
                    metric(2, 0, "frametimeCurrent", "Last frame", "ms", 2, WARM),
                    tile(
                        0,
                        ROW + GAP,
                        WIDTH,
                        108,
                        json!({
                            "type": "chart", "title": "Frame time", "unit": "ms", "gridLines": true,
                            "series": "frametimes", "color": PRIMARY, "height": 88, "width": WIDTH - 2 * PAD,
                        }),
                    ),
                ],
            ),
            Self::Display => (
                ROW + GAP + 108,
                vec![
                    metric(0, 0, "fpsCurrent", "Present rate", "FPS", 1, PRIMARY),
                    metric(1, 0, "displayTime", "Mean display", "ms", 2, SECONDARY),
                    metric(2, 0, "pcLatency", "PC latency", "ms", 2, WARM),
                    tile(
                        0,
                        ROW + GAP,
                        WIDTH,
                        108,
                        json!({
                            "type": "chart", "title": "Display intervals", "unit": "ms", "gridLines": true,
                            "series": "displaytimes", "color": SECONDARY, "height": 88, "width": WIDTH - 2 * PAD,
                        }),
                    ),
                ],
            ),
            Self::Graphics => (
                ROW + GAP + 54,
                vec![
                    metric(0, 0, "fpsCurrent", "Current", "FPS", 1, PRIMARY),
                    metric(1, 0, "gpuTemp", "GPU temperature", "°C", 0, SECONDARY),
                    metric(2, 0, "gpuPower", "GPU power", "W", 1, WARM),
                    bar(ROW + GAP, "gpuLoad", "GPU load", PRIMARY),
                ],
            ),
            Self::Cooling => (
                ROW * 2 + GAP,
                vec![
                    metric(0, 0, "gpuTemp", "GPU core", "°C", 0, PRIMARY),
                    metric(1, 0, "gpuHotSpot", "GPU hot spot", "°C", 0, WARM),
                    metric(2, 0, "vramTemp", "GPU memory", "°C", 0, SECONDARY),
                    metric(0, 1, "gpuPower", "GPU power", "W", 1, PRIMARY),
                    metric(1, 1, "gpuFan", "Fan speed", "RPM", 0, WARM),
                    metric(2, 1, "gpuFanPercent", "Fan target", "%", 0, SECONDARY),
                ],
            ),
            Self::Resources => (
                ROW * 2 + GAP,
                vec![
                    metric(0, 0, "vramUsed", "VRAM in use", "GB", 1, PRIMARY),
                    metric(1, 0, "ramUsed", "RAM in use", "GB", 1, SECONDARY),
                    metric(2, 0, "ramLoad", "RAM load", "%", 0, WARM),
                    metric(0, 1, "gpuClock", "GPU core", "MHz", 0, PRIMARY),
                    metric(1, 1, "gpuMemoryClock", "GPU memory", "MHz", 0, SECONDARY),
                    metric(2, 1, "cpuClock", "CPU clock", "MHz", 0, WARM),
                ],
            ),
            Self::Processors => (
                ROW + GAP + 136,
                vec![
                    metric(0, 0, "fpsCurrent", "Current", "FPS", 1, PRIMARY),
                    metric(1, 0, "cpuLoad", "Total CPU load", "%", 0, SECONDARY),
                    metric(2, 0, "cpuClock", "CPU clock", "MHz", 0, WARM),
                    tile(
                        0,
                        ROW + GAP,
                        WIDTH,
                        136,
                        json!({
                            "type": "heatmap", "title": "Processor load", "keys": ["role:cpu-loads/1"],
                            "unit": "%", "digits": 0, "min": 0, "max": 100, "color": PRIMARY, "size": 12,
                            "width": WIDTH - 2 * PAD, "height": 116, "gap": 2,
                        }),
                    ),
                ],
            ),
            Self::Series => (
                ROW + GAP + 176,
                vec![
                    metric(0, 0, "fpsCurrent", "Current", "FPS", 1, PRIMARY),
                    metric(1, 0, "fpsP1", "P1", "FPS", 1, SECONDARY),
                    metric(2, 0, "fps1pctLow", "1% low", "FPS", 1, WARM),
                    tile(
                        0,
                        ROW + GAP,
                        WIDTH,
                        176,
                        json!({
                            "type": "runHistory", "key": "runHistoryTable", "title": "Completed runs",
                            "runs": 4, "width": WIDTH - 2 * PAD, "height": 156, "size": 13,
                            "color": PRIMARY, "labelColor": LABEL,
                        }),
                    ),
                ],
            ),
        };
        let design = json!({
            "version": 1, "name": self.name(),
            "theme": { "text": LIGHT, "accent": PRIMARY, "fontSize": 13, "titleSize": 12 },
            "root": { "type": "panel", "layout": "canvas", "background": false, "padding": 0,
                      "width": WIDTH, "height": height, "children": tiles },
        });
        templates::read(serde_json::to_vec(&design)?.as_slice())
    }
}

fn tile(x: u32, y: u32, width: u32, height: u32, widget: Value) -> Value {
    json!({
        "type": "panel", "background": true, "color": SURFACE, "radius": 6, "clip": true,
        "x": x, "y": y, "frameWidth": width, "frameHeight": height,
        "padding": PAD, "children": [widget],
    })
}

fn metric(
    column: u32,
    row: u32,
    key: &str,
    label: &str,
    unit: &str,
    digits: u8,
    color: &str,
) -> Value {
    tile(
        column * (CELL + GAP),
        row * (ROW + GAP),
        CELL,
        ROW,
        json!({
            "type": "metric", "key": key, "label": label, "digits": digits, "unit": unit,
            "valueSize": 21, "valueColor": color, "unitSize": 12, "unitColor": LABEL,
            "labelPosition": "top", "labelColor": LABEL, "size": 12, "width": CELL - 2 * PAD,
        }),
    )
}

fn bar(y: u32, key: &str, label: &str, color: &str) -> Value {
    tile(
        0,
        y,
        WIDTH,
        54,
        json!({
            "type": "bar", "key": key, "label": label, "unit": "%", "min": 0, "max": 100,
            "digits": 0, "color": color, "trackColor": "#2B4057FF", "height": 8,
            "width": WIDTH - 2 * PAD,
        }),
    )
}
