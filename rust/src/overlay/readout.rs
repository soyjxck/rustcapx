//! Measurements shared by the editor, imported templates and the external HUD.
use super::Readout;
use crate::{
    analysis,
    model::{Frame, Metrics, Run, SensorTrack, Timing},
    sensors,
};

/// Frame rates of a completed run in the order of [`RATES`]. None is one that is not available.
type Rates = [Option<f64>; 3];
/// Names of the [`Rates`]. The run history of a tile design shows the same three.
pub(super) const RATES: [&str; 3] = ["Avg FPS", "P1", "1% low"];

/// Metrics hold a number for every rate, also for one that takes more frames than the run has.
fn rates(run: &Metrics) -> Rates {
    let rate = |fps: f64, frames: usize| {
        let is_available = run.valid >= frames && fps.is_finite() && fps > 0.;
        is_available.then_some(fps)
    };
    [
        rate(run.avg_fps, 1),
        rate(run.p1_fps, Metrics::INTERVALS_FOR_1_PCT),
        rate(run.low1_fps, Metrics::INTERVALS_FOR_1_PCT),
    ]
}

/// Distinguish the adapters enumerated by our collector and by FrameView.
/// The native collector uses a PCI address, e.g. /gpu-nvidia/0000:03:00.0/load/0.
fn adapter(track: &SensorTrack) -> Option<&str> {
    if track.key.starts_with("/gpu-") {
        // Device indices are local to a vendor. AMD 0 and NVIDIA 0 may
        // both exist in a single recording.
        let mut parts = track.key[1..].split('/');
        let vendor = parts.next()?;
        let device = parts.next().filter(|s| !s.is_empty())?;
        return Some(&track.key[..2 + vendor.len() + device.len()]);
    }
    let token = track.name.split_whitespace().next()?;
    let first = token.get(..3)?;
    if first.eq_ignore_ascii_case("gpu") && token[3..].bytes().all(|c| c.is_ascii_digit()) {
        Some(token)
    } else {
        None
    }
}

fn latest(track: &SensorTrack) -> Option<f64> {
    track.samples.last()?.value.filter(|v| v.is_finite())
}

/// Filter a short *copy* of the current samples. Selecting a source never
/// starts a provider or removes tracks from the stored record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum GpuFeed {
    #[default]
    Auto,
    Nvml,
    Hwinfo,
    RustBurner,
    Windows,
}

impl GpuFeed {
    pub(crate) const ALL: [Self; 5] = [
        Self::Auto,
        Self::Nvml,
        Self::Hwinfo,
        Self::RustBurner,
        Self::Windows,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automatic",
            Self::Nvml => "NVIDIA",
            Self::Hwinfo => "HWiNFO",
            Self::RustBurner => "RustBurner",
            Self::Windows => "Windows",
        }
    }

    pub(crate) fn filter(self, samples: &mut Vec<SensorTrack>) {
        let prefix = match self {
            Self::Auto => return,
            Self::Nvml => "/gpu-nvidia/",
            Self::Hwinfo => "/gpu-hwinfo/",
            Self::RustBurner => "/gpu-rustburner/",
            Self::Windows => "/gpu-windows/",
        };
        samples.retain(|track| {
            if let Some(source) = adapter(track) {
                return source.starts_with(prefix);
            }
            // Unidentified imported sensors are available only in Auto. They
            // cannot supply a missing temperature for a known adapter.
            let name = track.name.to_ascii_lowercase();
            !name.contains("gpu")
                && !name.contains("vram")
                && !track.key.to_ascii_lowercase().contains("gpu")
        });
    }
}

/// Remove only the adapter label and the suffix added by recording::add_shared.
/// Keep the sensor number so Fan 2 never silently stands in for Fan 1.
fn gpu_quantity(name: &str) -> &str {
    let name = name.strip_suffix(" (hwinfo)").unwrap_or(name);
    if let Some((token, rest)) = name.split_once(' ')
        && let Some(index) = token.strip_prefix("gpu")
        && index.bytes().all(|b| b.is_ascii_digit())
    {
        return rest;
    }
    name
}

/// PCI addresses, HWiNFO ordinals and Windows LUIDs may describe the same
/// device. Never fill holes in one with another device's readings. Keep a
/// live choice stable among equal providers while it still reports data.
fn choose_gpu<'a>(tracks: &'a [SensorTrack], previous: Option<&str>) -> Option<&'a str> {
    tracks
        .iter()
        .rev()
        .filter_map(|track| {
            let key = adapter(track)?;
            let value = latest(track)?;
            let priority = if key.starts_with("/gpu-hwinfo/i") {
                0
            } else if key.starts_with("/gpu-windows/") {
                1
            } else if key.starts_with("/gpu-hwinfo/") {
                2
            } else {
                3
            };
            let load = if sensors::is_gpu_load(track) && (0.0..=100.).contains(&value) {
                value
            } else {
                -1.
            };
            Some((key, (priority, Some(key) == previous), load))
        })
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)))
        .map(|choice| choice.0)
}

fn average(frames: &[Frame], read: impl Fn(&Frame) -> Option<f64>) -> Option<f64> {
    let (sum, count) = frames
        .iter()
        .filter_map(read)
        .filter(|x| x.is_finite())
        .fold((0., 0usize), |(sum, count), n| (sum + n, count + 1));
    (count != 0 && sum.is_finite()).then(|| sum / count as f64)
}

/// Keep the headline rate responsive while leaving the longer sample available
/// to the percentile and stutter metrics. Include the whole crossing interval,
/// so a single hitch of a second or longer cannot disappear from the rate.
fn recent_fps(intervals: &[f64]) -> Option<f64> {
    let mut elapsed_ms = 0.;
    let mut count = 0;
    for &interval in intervals.iter().rev() {
        elapsed_ms += interval;
        count += 1;
        if elapsed_ms >= 1000. {
            break;
        }
    }
    (count > 0).then(|| 1000. * f64::from(count) / elapsed_ms)
}

/// Prefer measured display changes for smoothness. This decision does not
/// infer frame generation from a multiplier, bursts or a game name. Never
/// splice a Present interval into a hole in the display series.
fn smoothness(
    out: &mut Readout,
    frames: &[Frame],
    present: &[f64],
) -> Option<analysis::HudMetrics> {
    let now = frames.last()?.time_s;
    let mut displayed = Vec::new();
    let mut half_second_ms = 0.;
    let mut half_second_rows = 0_u32;
    let mut recent_rows = 0;
    let mut recent_display = 0;
    let mut latency_ms = 0.;
    let mut instrumented = 0;
    for frame in frames {
        let age = now - frame.time_s;
        if !age.is_finite() || age < 0. {
            continue;
        }
        if age <= 1. {
            recent_rows += 1;
            if let Some(value) = frame.latency_ms.filter(|v| v.is_finite() && *v > 0.) {
                latency_ms += value;
                instrumented += 1;
            }
        }
        let Some(ms) = frame.display_ms.filter(|&ms| analysis::is_interval(ms)) else {
            continue;
        };
        if frame.dropped == Some(true) {
            continue;
        }
        displayed.push(ms);
        if age <= 1. {
            recent_display += 1;
        }
        if age <= 0.5 {
            out.display_age_ms = age * 1000.;
            half_second_ms += ms;
            half_second_rows += 1;
        }
    }
    // Instrumentation often covers only part of the stream. Missing,
    // zero and non-finite values count against coverage, never as zero ms.
    if instrumented > 0 && 5 * instrumented >= 2 * recent_rows && latency_ms.is_finite() {
        out.latency_ms = Some(latency_ms / f64::from(instrumented));
    }
    let fresh = half_second_rows != 0;
    if fresh {
        out.display_ms = Some(half_second_ms / f64::from(half_second_rows));
        out.display_intervals_ms = displayed[displayed.len().saturating_sub(240)..].to_vec();
    }
    // Require 95% coverage both over the rolling window and in the latest
    // second. A mostly complete history must not hide a new reporting gap.
    if fresh
        && displayed.len() >= 8
        && displayed.len() * 20 >= frames.len() * 19
        && recent_display * 20 >= recent_rows * 19
    {
        out.stats_timing = Timing::Display;
        analysis::hud_metrics(&displayed)
    } else {
        analysis::hud_metrics(present)
    }
}

/// OnlineMetricService uses the signed sample farthest from zero in the last
/// half second. A tie goes to the newer sample, even if the sign has changed.
fn peak_animation_error(frames: &[Frame]) -> Option<f64> {
    let now = frames.last()?.time_s;
    frames
        .iter()
        .filter(|frame| (0.0..=0.5).contains(&(now - frame.time_s)))
        .filter_map(|frame| frame.animation_ms.filter(|v| v.is_finite()))
        .max_by(|a, b| a.abs().total_cmp(&b.abs()))
        .map(|value| value.clamp(-1000., 1000.))
}

impl Readout {
    /// The latest `count` completed runs, oldest first, each with its number and rates. If there are
    /// fewer, the runs still to come fill the rest, without a rate.
    pub(super) fn latest_runs(&self, count: usize) -> Vec<(usize, Rates)> {
        let first = self.history.len().saturating_sub(count);
        (first..first + count)
            .map(|index| (index + 1, self.history.get(index).map_or([None; 3], rates)))
            .collect()
    }

    /// The caller supplies recent frames and latest samples. No system APIs are involved. The
    /// history stays empty: only the caller knows which runs belong together.
    pub fn recent(
        run: Option<&Run>,
        tracks: &[SensorTrack],
        elapsed_s: f64,
        recording: bool,
    ) -> Self {
        Self::recent_frames(
            run.map_or(&[], |r| r.frames.as_slice()),
            tracks,
            elapsed_s,
            recording,
        )
    }

    pub(crate) fn recent_frames(
        rows: &[Frame],
        tracks: &[SensorTrack],
        elapsed_s: f64,
        recording: bool,
    ) -> Self {
        Self::collect(rows, tracks, elapsed_s, recording, choose_gpu(tracks, None))
    }

    pub(crate) fn live(
        run: Option<&Run>,
        tracks: &[SensorTrack],
        elapsed_s: f64,
        recording: bool,
        preferred: &mut Option<String>,
    ) -> Self {
        let selected = choose_gpu(tracks, preferred.as_deref());
        if selected.is_some() && selected != preferred.as_deref() {
            *preferred = selected.map(str::to_owned);
        }
        Self::collect(
            run.map_or(&[], |r| r.frames.as_slice()),
            tracks,
            elapsed_s,
            recording,
            selected,
        )
    }

    fn collect(
        rows: &[Frame],
        tracks: &[SensorTrack],
        elapsed_s: f64,
        recording: bool,
        selected: Option<&str>,
    ) -> Self {
        let mut out = Self {
            cores: crate::core_readings::Values::from_tracks(tracks),
            elapsed_s,
            recording,
            ..Default::default()
        };
        if !rows.is_empty() {
            let frames = &rows[rows.len().saturating_sub(1500)..];
            let mut intervals: Vec<_> = frames
                .iter()
                .filter_map(|f| f.present_ms)
                .filter(|&x| analysis::is_interval(x))
                .collect();
            out.fps = recent_fps(&intervals);
            if let Some(stats) = smoothness(&mut out, frames, &intervals) {
                let m = stats.metrics;
                out.stutter_pct = Some(m.stutter_pct.abs());
                if m.valid >= Metrics::INTERVALS_FOR_1_PCT {
                    out.p1 = Some(m.p1_fps);
                    out.low1_fps = Some(m.low1_fps);
                }
                out.p02_fps = stats.p02_fps;
                out.low02_fps = stats.low02_fps;
                if m.valid >= Metrics::INTERVALS_FOR_01_PCT {
                    out.low01_fps = Some(m.low01_fps);
                    out.p01_fps = Some(m.p01_fps);
                }
            }
            // Some capture sources fill unsupported busy-time columns with zeroes.
            // Count genuine idle intervals when the provider has any activity.
            out.cpu_busy_ms =
                average(frames, |f| f.cpu_busy_ms.filter(|x| *x >= 0.)).filter(|x| *x > 0.);
            out.gpu_busy_ms =
                average(frames, |f| f.gpu_busy_ms.filter(|x| *x >= 0.)).filter(|x| *x > 0.);
            out.animation_ms = peak_animation_error(frames);
            if intervals.len() > 240 {
                intervals.drain(..intervals.len() - 240);
            }
            out.intervals_ms = intervals;
        }

        for t in tracks {
            if let Some(key) = adapter(t)
                && Some(key) != selected
            {
                continue;
            }
            let Some(val) = latest(t) else {
                continue;
            };
            let name = t.name.to_ascii_lowercase();
            let key = t.key.to_ascii_lowercase();
            let gpu = adapter(t).is_some()
                || key.contains("gpu")
                || name.contains("gpu")
                || name.contains("vram");
            if gpu && selected.is_some() && adapter(t).is_none() {
                continue;
            }
            let cpu = name.contains("cpu")
                && !name.contains("logical")
                && !name.contains('#')
                && !key.starts_with("/cpu-logical/");
            let memory = name.contains("memory") || name.contains("ram");
            let unit = t.unit.to_ascii_lowercase();
            let gigabytes = match unit.as_str() {
                "gb" | "gib" => Some(val),
                "mb" | "mib" => Some(val / 1024.),
                _ => None,
            };
            if gpu {
                let quantity = gpu_quantity(&name);
                if sensors::is_gpu_load(t) && (0.0..=100.).contains(&val) {
                    out.gpu_pct = out.gpu_pct.or(Some(val));
                } else if unit == "w" && sensors::is_gpu_power(t) && val >= 0. {
                    out.gpu_w = out.gpu_w.or(Some(val));
                } else if unit == "°c" {
                    let slot = match quantity {
                        "hot spot" | "hotspot" | "hot spot temperature" | "hotspot temperature" => {
                            &mut out.gpu_hotspot_c
                        }
                        "memory"
                        | "memory junction"
                        | "memory temperature"
                        | "memory junction temperature"
                        | "vram" => &mut out.vram_c,
                        "core" | "temperature" | "core temperature" | "gpu" | "temp" => {
                            &mut out.gpu_c
                        }
                        _ => continue,
                    };
                    slot.get_or_insert(val);
                } else if matches!(
                    quantity,
                    "fan" | "fan 1" | "fan1" | "fan speed" | "fan target"
                ) && val >= 0.
                {
                    if unit == "rpm" && quantity != "fan target" {
                        out.gpu_fan_rpm.get_or_insert(val);
                    } else if unit == "%"
                        && (!key.starts_with("/gpu-rustburner/") || quantity == "fan target")
                    {
                        out.gpu_fan_pct.get_or_insert(val);
                    }
                } else if unit == "mhz" && val >= 0. {
                    if memory {
                        out.gpu_memory_mhz = out.gpu_memory_mhz.or(Some(val));
                    } else if name.contains("core") || name.contains("clock") {
                        out.gpu_mhz = out.gpu_mhz.or(Some(val));
                    }
                } else if matches!(quantity, "memory total" | "vram total") && val > 0. {
                    out.vram_total_gb = out.vram_total_gb.or(gigabytes);
                } else if matches!(quantity, "memory" | "memory load" | "vram load")
                    && unit == "%"
                    && (0.0..=100.).contains(&val)
                {
                    out.vram_pct.get_or_insert(val);
                } else if memory
                    && !quantity.contains("shared")
                    && (name.contains("used")
                        || matches!(quantity, "memory allocated" | "memory dedicated"))
                    && val >= 0.
                {
                    out.vram_gb = out.vram_gb.or(gigabytes);
                }
            } else if cpu {
                match unit.as_str() {
                    "%" if (0.0..=100.).contains(&val)
                        && !name.contains("core")
                        && !name.contains("max") =>
                    {
                        out.cpu_pct = out.cpu_pct.or(Some(val))
                    }
                    "w" if val >= 0. && !name.contains("limit") => {
                        out.cpu_w = out.cpu_w.or(Some(val))
                    }
                    "°c" => out.cpu_c = out.cpu_c.or(Some(val)),
                    "mhz" if val >= 0. => out.cpu_mhz = out.cpu_mhz.or(Some(val)),
                    _ => (),
                }
            } else if memory && !name.contains("swap") {
                if name.contains("total") && val > 0. {
                    out.ram_total_gb = out.ram_total_gb.or(gigabytes);
                }
                if name.contains("used") && val >= 0. {
                    out.ram_gb = out.ram_gb.or(gigabytes);
                }
                if unit == "%" && (0.0..=100.).contains(&val) {
                    out.ram_pct = out.ram_pct.or(Some(val));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Sample;
    fn sensor(device: &str, name: &str, kind: &str, unit: &str, value: Option<f64>) -> SensorTrack {
        SensorTrack {
            key: format!("/gpu-nvidia/{device}/{kind}/0"),
            name: name.into(),
            unit: unit.into(),
            kind: kind.into(),
            samples: vec![Sample { time_s: 0., value }],
        }
    }
    #[test]
    fn animation_uses_the_latest_signed_peak_in_half_a_second() {
        let row = |time_s, animation_ms| Frame {
            time_s,
            animation_ms,
            ..Default::default()
        };
        let frames = [
            row(0., Some(100.)),
            row(0.5, Some(4.)),
            row(0.7, Some(-4.)),
            row(0.8, Some(f64::NAN)),
            row(1., Some(2.)),
            row(2., None),
            row(3., Some(-1800.)),
        ];
        assert_eq!(peak_animation_error(&frames[..2]), Some(100.));
        let out = Readout::recent_frames(&frames[..5], &[], 1., true);
        assert_eq!(out.animation_ms, Some(-4.));
        assert_eq!(peak_animation_error(&frames[..6]), None);
        assert_eq!(peak_animation_error(&frames), Some(-1000.));
        assert_eq!(peak_animation_error(&[]), None);
    }

    #[test]
    fn windows_3d_utilization_selects_one_adapter_for_load_and_dedicated_memory() {
        let reading = |luid: u32, metric: &str, name: &str, unit: &str, value: f64| SensorTrack {
            key: format!("/gpu-windows/luid_0x00000000_0x{luid:08x}_phys_0/{metric}/0"),
            name: name.into(),
            unit: unit.into(),
            kind: metric.into(),
            samples: vec![Sample {
                time_s: 0.,
                value: Some(value),
            }],
        };
        let mut tracks = vec![
            reading(1, "load", "GPU 3D Engine", "%", 5.),
            reading(1, "data", "GPU Dedicated Memory Used", "GB", 1.),
            reading(7, "load", "GPU1 3D Engine", "%", 92.),
            reading(7, "data", "GPU1 Dedicated Memory Used", "GB", 17.),
        ];
        let out = Readout::recent(None, &tracks, 0., true);
        assert_eq!(
            (out.gpu_pct, out.vram_gb, out.gpu_w),
            (Some(92.), Some(17.), None)
        );
        tracks[3].samples[0].value = None;
        let out = Readout::recent(None, &tracks, 0., true);
        assert_eq!((out.gpu_pct, out.vram_gb), (Some(92.), None));
    }

    #[test]
    fn a_discrete_card_keeps_its_own_power_even_when_the_igpu_or_windows_is_busier() {
        let gpu = |id: &str, load: f64, watts: f64| {
            let mut pct = sensor(id, "GPU Core", "Load", "%", Some(load));
            let mut power = sensor(id, "GPU Power", "Power", "W", Some(watts));
            pct.key = format!("/gpu-hwinfo/{id}/load/core");
            power.key = format!("/gpu-hwinfo/{id}/power/power");
            [pct, power]
        };
        let mut windows = sensor("0", "GPU 3D Engine", "Load", "%", Some(78.));
        windows.key = "/gpu-windows/luid_1/load/0".into();
        let mut tracks = vec![windows];
        tracks.extend(gpu("i0", 38., 12.));
        tracks.extend(gpu("1", 22., 140.));
        let mut selected = None;
        let out = Readout::live(None, &tracks, 0., true, &mut selected);
        assert_eq!((out.gpu_pct, out.gpu_w), (Some(22.), Some(140.)));
        tracks.extend(gpu("2", 39., 90.));
        tracks[3].samples[0].value = None;
        let out = Readout::live(None, &tracks, 1., true, &mut selected);
        assert_eq!((out.gpu_pct, out.gpu_w), (None, Some(140.)));
        tracks.push(sensor("0", "GPU Core", "Load", "%", Some(20.)));
        let out = Readout::live(None, &tracks, 2., true, &mut selected);
        assert_eq!((out.gpu_pct, out.gpu_w), (Some(20.), None));
        tracks.last_mut().unwrap().samples[0].value = None;
        let out = Readout::live(None, &tracks, 3., true, &mut selected);
        assert_eq!((out.gpu_pct, out.gpu_w), (Some(39.), Some(90.)));
    }

    #[test]
    fn different_vendors_can_both_call_their_first_card_zero() {
        let mut other = sensor("0", "GPU Core", "Temperature", "°C", Some(80.));
        other.key = "/gpu-amd/0/temperature/0".into();
        let tracks = [
            other,
            sensor("0", "GPU Core", "Load", "%", Some(82.)),
            sensor("0", "GPU Power", "Power", "W", Some(285.)),
        ];
        let out = Readout::recent(None, &tracks, 1., true);
        assert_eq!(
            (out.gpu_pct, out.gpu_w, out.gpu_c),
            (Some(82.), Some(285.), None)
        );
    }

    #[test]
    fn readings_belong_to_one_card_and_exclude_limits_and_fans() {
        let tracks = [
            sensor("i", "GPU Core", "Load", "%", Some(10.)),
            sensor("i", "GPU Core", "Temperature", "°C", Some(85.)),
            sensor("i", "GPU Power", "Power", "W", Some(16.)),
            sensor("d", "GPU1 Fan", "Control", "%", Some(99.)),
            sensor("d", "GPU1 Power Limit", "Power", "W", Some(450.)),
            sensor("d", "GPU1 Core", "Load", "%", Some(85.)),
            sensor("d", "GPU1 Power", "Power", "W", Some(280.)),
            sensor("d", "GPU1 Core", "Temperature", "°C", None),
            sensor("d", "GPU1 Core", "Clock", "MHz", Some(2580.)),
            sensor("d", "GPU1 Memory", "Clock", "MHz", Some(10100.)),
            sensor("d", "GPU1 Memory Used", "Data", "MiB", Some(7168.)),
        ];
        let out = Readout::recent(None, &tracks, 3., true);
        assert_eq!(
            (out.gpu_pct, out.gpu_w, out.gpu_c),
            (Some(85.), Some(280.), None)
        );
        assert_eq!(
            (out.vram_gb, out.gpu_mhz, out.gpu_memory_mhz),
            (Some(7.), Some(2580.), Some(10100.))
        );
    }
    #[test]
    fn rustburner_fan_speed_and_shared_memory_never_fill_target_or_vram() {
        let track = |name: &str, kind: &str, unit: &str, val: f64| {
            let mut t = sensor("0", name, kind, unit, Some(val));
            t.key = format!("/gpu-rustburner/amd-1-0/{kind}/0");
            t
        };
        let mut readings = vec![
            sensor("0", "GPU Power", "Power", "W", Some(320.)),
            track("GPU Fan Speed", "Fan", "%", 48.),
            track("GPU Shared Memory Used", "Data", "GB", 3.),
            track("GPU Hot Spot", "Temperature", "°C", 74.),
            track("GPU Fan", "Fan", "RPM", 1200.),
        ];
        GpuFeed::RustBurner.filter(&mut readings);
        let shown = Readout::recent(None, &readings, 1., false);
        assert_eq!(
            (shown.gpu_fan_pct, shown.vram_gb, shown.gpu_w),
            (None, None, None)
        );
        assert_eq!(
            (shown.gpu_hotspot_c, shown.gpu_fan_rpm),
            (Some(74.), Some(1200.))
        );
        readings.push(track("GPU Fan Target", "Control", "%", 55.));
        let shown = Readout::recent(None, &readings, 1., false);
        assert_eq!(shown.gpu_fan_pct, Some(55.));
    }

    #[test]
    fn an_explicit_gpu_feed_keeps_cpu_and_can_leave_gpu_values_missing() {
        let nvml = sensor("7", "GPU Fan Target", "Control", "%", Some(103.));
        let mut other = sensor("3", "GPU Hot Spot (HWiNFO)", "Temperature", "°C", Some(81.));
        other.key = "/gpu-hwinfo/3/temperature/1".into();
        let mut cpu = sensor("0", "CPU Total", "Load", "%", Some(42.));
        cpu.key = "/cpu/0/load/0".into();
        let sources = vec![nvml, other, cpu];
        for (feed, target, hotspot) in [
            (GpuFeed::Auto, Some(103.), None),
            (GpuFeed::Nvml, Some(103.), None),
            (GpuFeed::Hwinfo, None, Some(81.)),
            (GpuFeed::Windows, None, None),
        ] {
            let mut tracks = sources.clone();
            feed.filter(&mut tracks);
            let shown = Readout::recent(None, &tracks, 1., false);
            assert_eq!((shown.gpu_fan_pct, shown.gpu_hotspot_c), (target, hotspot));
            assert_eq!((shown.cpu_pct, shown.gpu_fan_rpm), (Some(42.), None));
        }
    }

    #[test]
    fn memory_temperature_and_fans_do_not_replace_core_readings() {
        let mut tracks = vec![
            sensor(
                "d",
                "GPU1 Memory Junction (HWiNFO)",
                "Temperature",
                "°C",
                Some(70.),
            ),
            sensor(
                "d",
                "GPU1 Hot Spot (HWiNFO)",
                "Temperature",
                "°C",
                Some(78.),
            ),
            sensor("d", "GPU1 Memory Controller", "Load", "%", Some(91.)),
            sensor("d", "GPU1 Fan 2", "Fan", "RPM", Some(1750.)),
            sensor("d", "GPU1 Fan 1", "Fan", "RPM", Some(0.)),
            sensor("d", "GPU1 Fan", "Control", "%", Some(0.)),
            sensor("d", "GPU1 Memory Total", "Data", "MiB", Some(24576.)),
            sensor("d", "GPU1 Memory", "Load", "%", Some(31.)),
            sensor("i", "GPU Core", "Temperature", "°C", Some(48.)),
        ];
        let mut system = sensor("d", "RAM Total", "Data", "GB", Some(64.));
        system.key = "/ram/data/1".into();
        tracks.push(system);
        let reading = Readout::recent(None, &tracks, 0., true);
        assert_eq!((reading.gpu_c, reading.gpu_pct), (None, None));
        assert_eq!(
            (reading.vram_c, reading.gpu_hotspot_c),
            (Some(70.), Some(78.))
        );
        assert_eq!(
            (reading.gpu_fan_rpm, reading.gpu_fan_pct),
            (Some(0.), Some(0.))
        );
        assert_eq!(
            (reading.vram_total_gb, reading.vram_pct),
            (Some(24.), Some(31.))
        );
        assert_eq!((reading.ram_total_gb, reading.ram_gb), (Some(64.), None));
        tracks[4].samples[0].value = None;
        let stale = Readout::recent(None, &tracks, 0., true);
        assert_eq!(stale.gpu_fan_rpm, None);
    }

    #[test]
    fn short_samples_have_no_false_low_and_sparse_latency_is_unavailable() {
        let run = Run {
            frames: vec![
                Frame {
                    present_ms: Some(10.),
                    latency_ms: Some(15.),
                    gpu_busy_ms: Some(6.),
                    ..Default::default()
                },
                Frame {
                    present_ms: Some(10.),
                    latency_ms: None,
                    gpu_busy_ms: Some(8.),
                    ..Default::default()
                },
                Frame {
                    present_ms: None,
                    latency_ms: Some(0.),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let out = Readout::recent(Some(&run), &[], 3., true);
        assert_eq!(out.fps, Some(100.));
        assert_eq!(out.p1, None);
        assert_eq!(
            (out.low1_fps, out.low01_fps, out.p01_fps),
            (None, None, None)
        );
        assert_eq!(
            (out.latency_ms, out.gpu_busy_ms, out.cpu_busy_ms),
            (None, Some(7.), None)
        );
        assert!(out.history.is_empty());
    }

    #[test]
    fn pc_latency_uses_the_latest_second_and_includes_exactly_forty_percent() {
        let mut rows: Vec<_> = [
            (0., Some(500.)),
            (1., Some(14.)),
            (1.1, Some(0.)),
            (1.3, Some(f64::NAN)),
            (1.5, None),
            (2., Some(20.)),
        ]
        .into_iter()
        .map(|(time_s, latency_ms)| Frame {
            time_s,
            latency_ms,
            ..Default::default()
        })
        .collect();
        let read = |frames: &[Frame]| Readout::recent_frames(frames, &[], 500., false).latency_ms;
        assert_eq!(read(&rows), Some(17.));
        rows[1].latency_ms = Some(f64::INFINITY);
        assert_eq!(read(&rows), None);
        rows.push(Frame {
            time_s: 3.1,
            ..Default::default()
        });
        assert_eq!(read(&rows), None);
    }

    #[test]
    fn display_stats_keep_the_present_rate_and_graph_independent() {
        let frames: Vec<_> = (0..1000)
            .map(|index| Frame {
                time_s: f64::from(index) / 100.,
                present_ms: Some(if index % 2 == 0 { 1. } else { 19. }),
                display_ms: Some(8.),
                ..Default::default()
            })
            .collect();
        let out = Readout::recent_frames(&frames, &[], 10., true);
        assert_eq!(out.stats_timing, Timing::Display);
        assert_eq!(out.fps, Some(100.));
        assert_eq!(out.intervals_ms.last(), Some(&19.));
        assert_eq!(out.display_intervals_ms, vec![8.; 240]);
        assert_eq!(out.stutter_pct, Some(0.));
        for value in [
            out.p1,
            out.low1_fps,
            out.p02_fps,
            out.low02_fps,
            out.p01_fps,
            out.low01_fps,
        ] {
            assert_eq!(value, Some(125.));
        }
    }

    #[test]
    fn display_coverage_checks_the_whole_window_and_current_second_without_imputation() {
        let mut rows: Vec<_> = (0..1000)
            .map(|index| Frame {
                time_s: f64::from(index) / 100.,
                present_ms: Some(10.),
                display_ms: Some(8.),
                ..Default::default()
            })
            .collect();
        let read = |frames: &[Frame]| Readout::recent_frames(frames, &[], 10., true);
        assert_eq!(read(&rows[..7]).stats_timing, Timing::Present);
        assert_eq!(read(&rows[..8]).stats_timing, Timing::Display);
        for frame in &mut rows[..50] {
            frame.dropped = Some(true);
        }
        let boundary = read(&rows);
        assert_eq!(boundary.stats_timing, Timing::Display);
        assert_eq!(boundary.p1, Some(125.));
        assert_eq!(boundary.low01_fps, None);
        rows[50].display_ms = Some(f64::NAN);
        assert_eq!(read(&rows).stats_timing, Timing::Present);
        for frame in &mut rows[..51] {
            frame.dropped = None;
            frame.display_ms = Some(8.);
        }
        for frame in &mut rows[990..] {
            frame.display_ms = None;
        }
        let incomplete = read(&rows);
        assert_eq!(incomplete.stats_timing, Timing::Present);
        assert_eq!(incomplete.p1, Some(100.));
        assert_eq!(incomplete.display_ms, Some(8.));
        assert_eq!(incomplete.low01_fps, Some(100.));
        // The last row after a time jump has no display change.
        rows[999].time_s = 10.5;
        let stale = read(&rows);
        assert_eq!(stale.display_ms, None);
        assert_eq!(stale.stats_timing, Timing::Present);
    }

    #[test]
    fn percentile_and_low_use_the_full_sample_even_when_the_graph_is_shorter() {
        let mut rows = vec![
            Frame {
                present_ms: Some(8.),
                ..Default::default()
            };
            501
        ];
        rows[0].present_ms = Some(87.);
        rows[1].present_ms = None;
        let small = Readout::recent_frames(&rows[..500], &[], 3., false);
        assert_eq!((small.p02_fps, small.low02_fps), (None, None));
        let out = Readout::recent_frames(&rows, &[], 4., false);
        let intervals = rows.iter().filter_map(|f| f.present_ms).collect::<Vec<_>>();
        assert_eq!(
            out.p02_fps,
            Some(analysis::percentiles_fps(&intervals, &[0.002]).unwrap()[0])
        );
        assert_eq!(out.low02_fps, analysis::low_average_fps(&intervals, 0.002));
        assert_ne!(out.p02_fps, out.low02_fps);
        assert_eq!((out.p01_fps, out.low01_fps), (None, None));
        assert_eq!(out.intervals_ms, vec![8.; 240]);
    }

    #[test]
    fn display_readings_have_their_own_clock_and_never_fill_gaps_with_present() {
        let mut rows = vec![
            Frame {
                present_ms: Some(16.),
                ..Default::default()
            };
            1501
        ];
        rows[0].display_ms = Some(500.);
        rows[1].display_ms = Some(8.);
        rows[1].dropped = Some(true);
        rows[2].display_ms = Some(0.);
        rows[3].display_ms = Some(f64::NAN);
        let native = Readout::recent_frames(&rows, &[], 1., true);
        assert_eq!(native.display_ms, None);
        assert!(native.display_intervals_ms.is_empty());
        for row in &mut rows[4..244] {
            row.display_ms = Some(10.);
        }
        rows[1500].display_ms = Some(24.);
        let out = Readout::recent_frames(&rows, &[], 20., false);
        assert_eq!(out.display_ms, Some(2424. / 241.));
        assert_eq!(out.display_intervals_ms.len(), 240);
        assert_eq!(out.display_intervals_ms[239], 24.);
        assert_eq!(out.intervals_ms, vec![16.; 240]);
    }

    #[test]
    fn stale_display_values_expire_even_if_present_keeps_advancing() {
        let rows: Vec<_> = [
            (0., Some(70.)),
            (1., Some(8.)),
            (1.2, Some(10.)),
            (1.5, None),
            (1.8, None),
        ]
        .into_iter()
        .map(|(time_s, display_ms)| Frame {
            time_s,
            display_ms,
            present_ms: Some(12.),
            ..Default::default()
        })
        .collect();
        let out = Readout::recent_frames(&rows[..4], &[], 1.5, false);
        assert_eq!(out.display_ms, Some(9.));
        assert!((out.display_age_ms - 300.).abs() < 1e-6);
        assert_eq!(out.display_intervals_ms, [70., 8., 10.]);
        let stale = Readout::recent_frames(&rows, &[], 1.8, false);
        assert!(stale.display_ms.is_none() && stale.display_intervals_ms.is_empty());
        assert!(stale.fps.is_some());
    }

    #[test]
    fn headline_fps_tracks_a_change_without_shortening_the_lows_window() {
        let rows: Vec<_> = (0..1500)
            .map(|i| Frame {
                present_ms: Some(if i < 1440 { 1000. / 120. } else { 25. }),
                ..Default::default()
            })
            .collect();
        let out = Readout::recent_frames(&rows, &[], 13.5, true);
        assert_eq!(out.fps, Some(40.));
        assert_eq!(out.p1, Some(40.));
        assert_eq!(out.low01_fps, Some(40.));
        assert_eq!(out.intervals_ms.len(), 240);
        assert_eq!(recent_fps(&[]), None);
        assert_eq!(recent_fps(&[10., 2000.]), Some(0.5));
    }

    #[test]
    fn idle_frames_contribute_only_to_busy_columns_with_a_signal() {
        let mut rows = vec![
            Frame {
                present_ms: Some(10.),
                cpu_busy_ms: Some(0.),
                gpu_busy_ms: Some(0.),
                ..Default::default()
            };
            3
        ];
        let out = Readout::recent_frames(&rows, &[], 0.03, true);
        assert_eq!((out.cpu_busy_ms, out.gpu_busy_ms), (None, None));
        rows[1].gpu_busy_ms = Some(5.);
        let out = Readout::recent_frames(&rows, &[], 0.03, true);
        assert_eq!((out.cpu_busy_ms, out.gpu_busy_ms), (None, Some(5. / 3.)));
    }
    fn completed(valid: usize) -> Metrics {
        Metrics {
            valid,
            avg_fps: 120.,
            p1_fps: 90.,
            low1_fps: 80.,
            ..Default::default()
        }
    }
    #[test]
    fn a_completed_run_only_has_the_rates_its_frames_can_tell() {
        for (frames, expected) in [
            (0, [None, None, None]),
            (1, [Some(120.), None, None]),
            (99, [Some(120.), None, None]),
            (100, [Some(120.), Some(90.), Some(80.)]),
        ] {
            assert_eq!(rates(&completed(frames)), expected, "{frames}");
        }
        let broken = Metrics {
            avg_fps: f64::NAN,
            p1_fps: 0.,
            low1_fps: f64::INFINITY,
            ..completed(5000)
        };
        assert_eq!(rates(&broken), [None, None, None]);
    }
    #[test]
    fn the_latest_runs_keep_their_numbers_and_runs_to_come_have_no_rates() {
        let runs = |completed_runs: usize| {
            let out = Readout {
                history: vec![completed(1000); completed_runs],
                ..Default::default()
            };
            out.latest_runs(3)
                .into_iter()
                .map(|(number, rates)| (number, rates[0].is_some()))
                .collect::<Vec<_>>()
        };
        assert_eq!(runs(0), [(1, false), (2, false), (3, false)]);
        assert_eq!(runs(2), [(1, true), (2, true), (3, false)]);
        assert_eq!(runs(5), [(3, true), (4, true), (5, true)]);
    }
}
