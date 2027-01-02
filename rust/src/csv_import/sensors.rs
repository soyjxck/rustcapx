//! The hardware readings in the rows of FrameView and MangoHud logs.
//!
//! Keys, names and kinds are those under which the original CapFrameX imports them, which follow
//! its own captures. The readings of the single processors, the clocks of the core types, the
//! capacity of the battery and the frame generation multiplier are not imported there.

use super::row::cell;
use crate::model::{Sample, SensorTrack};
use csv::StringRecord;
use std::collections::BTreeMap;
use std::{iter, mem};

/// The longest time without a sample while the readings stay the same.
const REPEAT_S: f64 = 0.1;

/// A column with readings.
#[derive(Debug, Clone)]
pub(super) struct SensorColumn {
    pub column: usize,
    /// The header in lower case and without spaces, which differ between versions of FrameView.
    pub(super) key: String,
    /// Without the graphics card for a column of `gpu`.
    name: String,
    kind: &'static str,
    unit: &'static str,
    /// The graphics card of a numbered column.
    gpu: Option<u32>,
}

/// The columns with readings. Power that was measured with a PCAT comes before what drivers report.
pub(super) fn columns(names: &[String]) -> Vec<SensorColumn> {
    let mut columns: Vec<SensorColumn> = Vec::new();
    for (column, header) in names.iter().enumerate() {
        let key: String = header
            .chars()
            .filter(|letter| !letter.is_whitespace())
            .collect::<String>()
            .to_lowercase();
        let is_new = columns.iter().all(|known| known.key != key);
        let Some((name, kind, unit, gpu)) = describe(&key).filter(|_| is_new) else {
            continue;
        };
        columns.push(SensorColumn {
            column,
            key,
            name,
            kind,
            unit,
            gpu,
        });
    }
    columns.sort_by_key(|column| column.key != "pcatpowertotal(w)");
    columns
}

/// MangoHud logging.cpp writes these readings with each sample. Keep its own
/// units and one clock per row, including samples where only one metric changed.
/// https://github.com/flightlessmango/MangoHud/blob/master/src/logging.cpp
pub(super) fn mango_columns(names: &[String]) -> Vec<SensorColumn> {
    let mut result = Vec::<SensorColumn>::new();
    for (column, raw) in names.iter().enumerate() {
        let key = raw.trim().to_ascii_lowercase();
        let (name, kind, unit) = match key.as_str() {
            "cpu_load" => ("CPU Total", "Load", "%"),
            "cpu_power" => ("CPU Package", "Power", "W"),
            "gpu_load" => ("GPU Core", "Load", "%"),
            "cpu_temp" => ("CPU Package", "Temperature", "°C"),
            "gpu_temp" => ("GPU Core", "Temperature", "°C"),
            "gpu_core_clock" => ("GPU Core", "Clock", "MHz"),
            "gpu_mem_clock" => ("GPU Memory", "Clock", "MHz"),
            "gpu_vram_used" => ("GPU Memory Used", "Data", "GiB"),
            "gpu_power" => ("GPU Power", "Power", "W"),
            "ram_used" => ("Memory Used", "Data", "GiB"),
            "swap_used" => ("Swap Used", "Data", "GiB"),
            "process_rss" => ("Process Resident Memory", "Data", "GiB"),
            "cpu_mhz" => ("CPU Average", "Clock", "MHz"),
            _ => continue,
        };
        if !result.iter().any(|other| other.key == key) {
            result.push(SensorColumn {
                column,
                key,
                name: name.into(),
                kind,
                unit,
                gpu: None,
            });
        }
    }
    result
}

/// Name, kind, unit and graphics card of a reading.
fn describe(key: &str) -> Option<(String, &'static str, &'static str, Option<u32>)> {
    let (name, kind, unit) = match key {
        "pcatpowertotal(w)" => ("GPU Power (PCAT)", "Power", "W"),
        "nvpwr(w)(api)" | "amdpwr(w)(api)" => ("GPU Power", "Power", "W"),
        "nv-total-usbcpwr(w)(api)" => ("GPU Board Power (excl. USB-C)", "Power", "W"),
        "gpuonlypwr(w)(api)" => ("GPU Chip Power", "Power", "W"),
        "cpuclk(mhz)" => ("CPU Average", "Clock", "MHz"),
        "cpuutil(%)" | "cpuutil%" => ("CPU Total", "Load", "%"),
        "cpupackagetemp(c)" | "cputemp(c)" => ("CPU Package", "Temperature", "°C"),
        "cpupackagepower(w)" | "cpupackagepower(watts)" => ("CPU Package", "Power", "W"),
        "e-corepower(w)" => ("E-Core Power", "Power", "W"),
        "p-corepower(w)" => ("P-Core Power", "Power", "W"),
        "e-coreclk(mhz)" => ("E-Core Clock", "Clock", "MHz"),
        "p-coreclk(mhz)" => ("P-Core Clock", "Clock", "MHz"),
        "batterypercentage" => ("Charge Level", "Level", "%"),
        "batterydrainrate(w)" => ("Discharge Rate", "Power", "W"),
        "currentbatterycapacity(wh)" => ("Remaining Capacity", "Energy", "Wh"),
        "totalbatterycapacity(wh)" => ("Fully-Charged Capacity", "Energy", "Wh"),
        "framegenmultiplier" => ("Frame Gen Multiplier", "Factor", "x"),
        // Of SilkHz: the part of an interval that the pacer waited.
        "wait_ms" => ("Pacing Wait", "Time", "ms"),
        _ => {
            if let Some(core) = key.strip_prefix("cpucoreutil%[") {
                let core: u32 = core.strip_suffix(']')?.parse().ok()?;
                return Some((format!("CPU Logical Core {core}"), "Load", "%", None));
            }
            let (gpu, name, kind, unit) = describe_gpu(key)?;
            return Some((name.to_owned(), kind, unit, Some(gpu)));
        }
    };
    Some((name.to_owned(), kind, unit, None))
}

/// The columns that FrameView has for every graphics card, such as `gpu0util(%)`.
fn describe_gpu(key: &str) -> Option<(u32, &'static str, &'static str, &'static str)> {
    let rest = key.strip_prefix("gpu")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let gpu = rest[..digits].parse().ok()?;
    let (name, kind, unit) = match &rest[digits..] {
        "clk" | "clk(mhz)" => ("Core", "Clock", "MHz"),
        "memclk" | "memclk(mhz)" | "memclock" | "memclock(mhz)" => ("Memory", "Clock", "MHz"),
        "util" | "util(%)" => ("Core", "Load", "%"),
        "temp" | "temp(c)" | "temp(°c)" => ("Core", "Temperature", "°C"),
        _ => return None,
    };
    Some((gpu, name, kind, unit))
}

impl SensorColumn {
    /// The reading in a row, None if there is none. The error is a text that is no reading.
    pub fn read<'row>(&self, row: &'row StringRecord) -> Result<Option<f64>, &'row str> {
        let Some(text) = cell(row, self.column) else {
            return Ok(None);
        };
        match text.parse::<f64>() {
            // FrameView writes the drain with a minus. CapFrameX has a rate of discharge above 0.
            Ok(value) if value.is_finite() && self.key == "batterydrainrate(w)" => {
                Ok(Some(0.0 - value))
            }
            Ok(value) if value.is_finite() => Ok(Some(value)),
            _ => Err(text),
        }
    }

    /// The finished track. None if there was not a single reading.
    ///
    /// Only the readings of the `primary` graphics card are named like those of a CapFrameX
    /// capture, the others have their number.
    pub fn track(&self, samples: Vec<Sample>, primary: Option<u32>) -> Option<SensorTrack> {
        if samples.iter().all(|sample| sample.value.is_none()) {
            return None;
        }
        let name = match self.gpu {
            Some(gpu) if primary == Some(gpu) => format!("GPU {}", self.name),
            Some(gpu) => format!("GPU{gpu} {}", self.name),
            None => self.name.clone(),
        };
        Some(SensorTrack {
            key: self.key.clone(),
            name,
            kind: self.kind.to_owned(),
            unit: self.unit.to_owned(),
            samples,
        })
    }
}

/// The readings in the rows of one run.
///
/// FrameView reads its sensors a few times per second and repeats the last readings in every row.
/// Rows in which none of them changes are left out, except for one every [`REPEAT_S`], the last one
/// before a change and those around a pause. That loses nothing: the lines between the samples run
/// through all other rows. All sensors keep the same rows, because those of a CapFrameX record have
/// to share their times.
#[derive(Debug, Default)]
pub(super) struct Readings {
    /// The times of the rows that were kept.
    pub times: Vec<f64>,
    /// What was read in them, by column and from its first reading on. FrameView has a column for
    /// each of 64 processors, and those the PC does not have stay empty.
    columns: Vec<Vec<Option<f64>>>,
    /// The time of the last row, if it only repeats the last kept one.
    repeated_s: Option<f64>,
}

impl Readings {
    /// Adds a row. Readings that were not `polled` belong to their frames, and all of them stay.
    pub fn push(&mut self, time_s: f64, row: &[Option<f64>], polled: bool) {
        let is_near = |last_s: &f64| time_s - last_s <= REPEAT_S;
        if polled && !self.times.is_empty() && self.ends_with(row) {
            if !self.times.last().is_some_and(is_near) {
                self.finish();
            }
            if self.times.last().is_some_and(is_near) {
                // A late row does not take the place of a later one.
                self.repeated_s = Some(self.repeated_s.map_or(time_s, |last_s| last_s.max(time_s)));
                return;
            }
        }
        self.finish();
        self.times.push(time_s);
        self.columns.resize_with(row.len(), Vec::new);
        for (column, value) in self.columns.iter_mut().zip(row) {
            if value.is_some() || !column.is_empty() {
                column.push(*value);
            }
        }
    }

    /// Whether the last kept row has the same readings.
    fn ends_with(&self, row: &[Option<f64>]) -> bool {
        let last = self.columns.iter().map(|column| column.last().copied());
        last.map(Option::flatten).eq(row.iter().copied())
    }

    /// Adds the last row, if it was not kept yet.
    pub fn finish(&mut self) {
        if let Some(time_s) = self.repeated_s.take() {
            self.times.push(time_s);
            for column in &mut self.columns {
                column.extend(column.last().copied());
            }
        }
    }

    /// How many samples all columns with a reading have together.
    pub fn cells(&self) -> usize {
        let columns = self.columns.iter().filter(|column| !column.is_empty());
        self.times.len() * columns.count()
    }

    /// Takes the samples of one column out, in the order of time. None without a reading.
    pub fn take(&mut self, column: usize) -> Vec<Sample> {
        let values = self.columns.get_mut(column).map(mem::take);
        let values = values.unwrap_or_default();
        if values.is_empty() {
            return Vec::new();
        }
        let before = iter::repeat_n(None, self.times.len() - values.len());
        let mut samples: Vec<Sample> = self
            .times
            .iter()
            .zip(before.chain(values))
            .map(|(&time_s, value)| Sample { time_s, value })
            .collect();
        samples.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
        samples
    }
}

/// The graphics cards with a reading, each with its average load. A card that reports no load has
/// -1, behind an idle one.
pub(super) fn gpu_loads<'run>(
    columns: &[SensorColumn],
    runs: impl Iterator<Item = &'run Readings>,
) -> BTreeMap<u32, f64> {
    let mut loads: BTreeMap<u32, (f64, u32)> = BTreeMap::new();
    for readings in runs {
        for (column, values) in columns.iter().zip(&readings.columns) {
            let Some(gpu) = column.gpu else {
                continue;
            };
            for value in values.iter().flatten() {
                let (sum, count) = loads.entry(gpu).or_default();
                if column.kind == "Load" {
                    *sum += value;
                    *count += 1;
                }
            }
        }
    }
    loads
        .into_iter()
        .map(|(gpu, (sum, count))| {
            let load = if count == 0 {
                -1.0
            } else {
                sum / f64::from(count)
            };
            (gpu, load)
        })
        .collect()
}
