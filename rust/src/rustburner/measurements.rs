//! Only numbers and predefined labels cross into a recording. A missing or
//! impossible reading leaves a gap in its own series.
use super::{Batch, Problem};
use crate::model::{Sample, SensorTrack};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Vendor {
    Nvidia,
    Intel,
    Amd,
}

impl Vendor {
    fn label(self) -> &'static str {
        match self {
            Self::Nvidia => "nvidia",
            Self::Intel => "intel",
            Self::Amd => "amd",
        }
    }
}

#[derive(Deserialize)]
struct Frame {
    vendor: Vendor,
    bus: Option<u32>,
    poll_ms: u64,
    sample: Reading,
}

#[derive(Deserialize)]
struct Reading {
    index: u32,
    time_ms: i64,
    #[serde(default)]
    system: Host,
    core_mhz: Option<u32>,
    memory_mhz: Option<u32>,
    video_mhz: Option<u32>,
    gpu_c: Option<f64>,
    hotspot_c: Option<f64>,
    memory_c: Option<f64>,
    load_pct: Option<u32>,
    memory_load_pct: Option<u32>,
    encoder_pct: Option<u32>,
    decoder_pct: Option<u32>,
    power_w: Option<f64>,
    #[serde(default)]
    chip_only: bool,
    voltage_mv: Option<f64>,
    #[serde(default)]
    fan_pct: Vec<Option<u32>>,
    #[serde(default)]
    fan_target_pct: Vec<Option<u32>>,
    #[serde(default)]
    fan_rpm: Vec<Option<u32>>,
    vram_used: Option<u64>,
    vram_total: Option<u64>,
    #[serde(default)]
    shared_memory: bool,
}

#[derive(Default, Deserialize)]
struct Host {
    sampled_at_ms: Option<i64>,
    cpu_load_pct: Option<f64>,
    cpu_clock_mhz: Option<f64>,
    cpu_temp_c: Option<f64>,
    cpu_power_w: Option<f64>,
    ram_used_bytes: Option<u64>,
    ram_total_bytes: Option<u64>,
}

struct Metrics {
    prefix: String,
    time_s: f64,
    tracks: Vec<SensorTrack>,
}

impl Metrics {
    fn add(&mut self, id: usize, name: &str, kind: &str, unit: &str, value: Option<f64>) {
        let Some(value) = value else { return };
        let range = match unit {
            "%" => 0.0..=100.0,
            "MHz" => 0.0..=100_000.0,
            "°C" => -273.15..=300.0,
            "V" => 0.0..=10.0,
            "W" => 0.0..=20_000.0,
            "RPM" => 0.0..=100_000.0,
            "GB" => 0.0..=1_048_576.0,
            _ => return,
        };
        if !range.contains(&value) {
            return;
        }
        self.tracks.push(SensorTrack {
            key: format!("{}/{}/{id}", self.prefix, kind.to_ascii_lowercase()),
            name: name.into(),
            kind: kind.into(),
            unit: unit.into(),
            samples: vec![Sample {
                time_s: self.time_s,
                value: Some(value),
            }],
        });
    }

    fn memory(&mut self, name: &str, used: Option<u64>, total: Option<u64>, host: bool) {
        let Some((used, total)) = used
            .zip(total)
            .filter(|&(u, t)| t > 0 && u <= t && t <= 1 << 50)
        else {
            return;
        };
        let gb = |v: u64| Some(v as f64 / (1u64 << 30) as f64);
        self.add(0, &format!("{name} Used"), "Data", "GB", gb(used));
        self.add(1, &format!("{name} Total"), "Data", "GB", gb(total));
        if host {
            self.add(
                0,
                "RAM Usage",
                "Load",
                "%",
                Some(100.0 * used as f64 / total as f64),
            );
        }
    }
}

impl Reading {
    fn gpu(&self, prefix: String, time_s: f64) -> Vec<SensorTrack> {
        let mut m = Metrics {
            prefix,
            time_s,
            tracks: Vec::new(),
        };
        m.add(0, "GPU Core", "Load", "%", self.load_pct.map(f64::from));
        m.add(
            1,
            "GPU Memory Controller",
            "Load",
            "%",
            self.memory_load_pct.map(f64::from),
        );
        m.add(
            2,
            "GPU Video Encode Engine",
            "Load",
            "%",
            self.encoder_pct.map(f64::from),
        );
        m.add(
            3,
            "GPU Video Decode Engine",
            "Load",
            "%",
            self.decoder_pct.map(f64::from),
        );
        m.add(0, "GPU Core", "Clock", "MHz", self.core_mhz.map(f64::from));
        m.add(
            1,
            "GPU Memory",
            "Clock",
            "MHz",
            self.memory_mhz.map(f64::from),
        );
        m.add(
            2,
            "GPU Video",
            "Clock",
            "MHz",
            self.video_mhz.map(f64::from),
        );
        m.add(0, "GPU Core", "Temperature", "°C", self.gpu_c);
        m.add(1, "GPU Hot Spot", "Temperature", "°C", self.hotspot_c);
        m.add(2, "GPU Memory", "Temperature", "°C", self.memory_c);
        let name = if self.chip_only {
            "GPU Chip Power"
        } else {
            "GPU Power"
        };
        m.add(
            usize::from(self.chip_only),
            name,
            "Power",
            "W",
            self.power_w,
        );
        m.add(
            0,
            "GPU Core",
            "Voltage",
            "V",
            self.voltage_mv.map(|v| v / 1000.),
        );
        for (i, rpm) in self.fan_rpm.iter().enumerate() {
            let label = fan_name(i, "");
            m.add(i, &label, "Fan", "RPM", rpm.map(f64::from));
        }
        for (i, pct) in self.fan_target_pct.iter().enumerate() {
            let label = fan_name(i, " Target");
            m.add(i, &label, "Control", "%", pct.map(f64::from));
        }
        for (i, pct) in self.fan_pct.iter().enumerate() {
            let label = fan_name(i, " Speed");
            m.add(i + 32, &label, "Fan", "%", pct.map(f64::from));
        }
        let memory = if self.shared_memory {
            "GPU Shared Memory"
        } else {
            "GPU Memory"
        };
        m.memory(memory, self.vram_used, self.vram_total, false);
        m.tracks
    }
}

fn fan_name(i: usize, suffix: &str) -> String {
    if i == 0 {
        format!("GPU Fan{suffix}")
    } else {
        format!("GPU Fan {}{suffix}", i + 1)
    }
}

impl Host {
    fn tracks(&self, time_s: f64) -> Vec<SensorTrack> {
        let mut m = Metrics {
            prefix: "/cpu-rustburner/0".into(),
            time_s,
            tracks: Vec::new(),
        };
        m.add(0, "CPU Total", "Load", "%", self.cpu_load_pct);
        m.add(0, "CPU Clock", "Clock", "MHz", self.cpu_clock_mhz);
        m.add(0, "CPU Package", "Temperature", "°C", self.cpu_temp_c);
        m.add(0, "CPU Package", "Power", "W", self.cpu_power_w);
        m.prefix = "/ram-rustburner".into();
        m.memory("RAM", self.ram_used_bytes, self.ram_total_bytes, true);
        m.tracks
    }
}

#[derive(Default)]
pub(super) struct Client {
    identity: Option<(Vendor, Option<u32>, bool)>,
    last_gpu: i64,
    last_host: i64,
    host_missing: bool,
}

impl Client {
    pub(super) fn decode(
        &mut self,
        index: u32,
        bytes: &[u8],
        now: i64,
        elapsed: f64,
    ) -> Result<Batch, Problem> {
        let Frame {
            vendor,
            bus,
            poll_ms,
            sample: s,
        } = serde_json::from_slice(bytes).map_err(|_| Problem::Invalid)?;
        if s.index != index
            || s.time_ms <= 0
            || !(100..=5000).contains(&poll_ms)
            || s.fan_rpm
                .len()
                .max(s.fan_pct.len())
                .max(s.fan_target_pct.len())
                > 32
            || !elapsed.is_finite()
            || elapsed < 0.0
            || s.time_ms > now.saturating_add(250)
        {
            return Err(Problem::Invalid);
        }
        let stamp = |ts| elapsed - now.saturating_sub(ts).max(0) as f64 / 1000.;
        if now.saturating_sub(s.time_ms) > (3 * poll_ms as i64).max(2500) {
            return Err(Problem::Stale);
        }
        let identity = (vendor, bus, s.shared_memory);
        if self.identity.is_some_and(|old| old != identity) {
            return Err(Problem::Changed);
        }
        if s.time_ms < self.last_gpu {
            return Err(Problem::Stale);
        }
        self.identity = Some(identity);
        let mut batch = Batch::default();
        if s.time_ms > self.last_gpu {
            self.last_gpu = s.time_ms;
            let time = stamp(s.time_ms);
            let bus = bus.map_or_else(|| "unknown".into(), |b| b.to_string());
            let prefix = format!("/gpu-rustburner/{}-{bus}-{index}", vendor.label());
            batch.gpu = Some((time, s.gpu(prefix, time)));
        }
        // CPU and RAM are polled on their own clock. A cached host reading
        // inside several GPU packets must only appear once.
        match s.system.sampled_at_ms {
            Some(ts)
                if ts > 0 && ts <= now.saturating_add(250) && now.saturating_sub(ts) <= 3500 =>
            {
                if ts > self.last_host {
                    self.last_host = ts;
                    self.host_missing = false;
                    let time = stamp(ts);
                    batch.host = Some((time, s.system.tracks(time)));
                }
            }
            _ if self.last_host > 0 && !self.host_missing => {
                self.host_missing = true;
                batch.host = Some((elapsed, vec![]));
            }
            _ => {}
        }
        Ok(batch)
    }
}
