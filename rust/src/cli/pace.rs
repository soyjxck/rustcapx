use std::path::PathBuf;

use super::{Source, announce_saved, args::run_number, ensure_new_capture, print, print_json};
use crate::{
    pace_lab::{MAX_FRAMES, Summary, Trial, Work, parse_rate, probe_with_policy},
    pacer::Policy,
    storage,
};
use anyhow::{Result, ensure};
use clap::Args;
use serde::Serialize;

pub(super) const EXAMPLES: &str = "\
Examples:
  rustcapx-cli pace --fps 100 --work-ms 5,7,13,8 --frames 100 --output ideal.rustcapx.json
  rustcapx-cli pace --fps 100 --policy strict --work-ms 4,25,4,4 --samples --json
  rustcapx-cli pace --fps 120 --capture run.csv --run 1 --column gpu --start 2 --frames 50 --json
  rustcapx-cli pace --fps 60000/1001 --probe 60 --json --samples";

#[derive(Debug, Args)]
#[command(group(clap::ArgGroup::new("input").required(true).args(["work_ms", "capture", "probe"])))]
pub(super) struct PaceArgs {
    /// Limit in frames per second, from 1 to 1000. Accepts 60000/1001.
    #[arg(long, value_parser=parse_rate)]
    fps: f64,
    /// Cadence follows a grid, balanced restarts after stalls, strict enforces minimum spacing
    #[arg(long, value_enum, default_value = "cadence")]
    policy: Policy,
    /// Model this sequence of positive work times in milliseconds
    #[arg(long, value_delimiter = ',')]
    work_ms: Vec<f64>,
    /// Read one contiguous sequence from a recording
    #[arg(long, value_name = "FILE", requires = "column")]
    capture: Option<PathBuf>,
    /// Work duration column. Present includes any waits in the original run.
    #[arg(long, requires = "capture", value_enum)]
    column: Option<Work>,
    /// Run number in the file, starting at 1 (default 1)
    #[arg(long,requires="capture",value_parser=run_number)]
    run: Option<usize>,
    /// First row in the selected run, starting at 1 (default 1)
    #[arg(long,requires="capture",value_parser=run_number)]
    start: Option<usize>,
    /// Up to 60000 simulated frames. Repeats --work-ms or takes this many recorded rows.
    #[arg(long,conflicts_with="probe",value_parser=run_number)]
    frames: Option<usize>,
    /// Sleep and measure N real releases in this process, up to 10 seconds of planned waits
    #[arg(long, value_name="N",value_parser=run_number)]
    probe: Option<usize>,
    /// Save the simulated work and paced intervals as two synthetic runs in a new JSON archive
    #[arg(long, conflicts_with = "probe", value_name = "FILE")]
    output: Option<PathBuf>,
    /// Include the per-frame measurements in JSON
    #[arg(long, requires = "json")]
    samples: bool,
    /// Print JSON instead of text
    #[arg(long)]
    json: bool,
}

fn model(args: &PaceArgs) -> Result<Trial> {
    if let (Some(path), Some(column)) = (&args.capture, args.column) {
        let input = Source::open(path, &[args.run.unwrap_or(1)])?;
        let run = &input.session.runs[0];
        let start = args.start.unwrap_or(1) - 1;
        let n = args
            .frames
            .unwrap_or_else(|| run.frames.len().saturating_sub(start));
        return Trial::from_recording(args.fps, args.policy, run, column, start, n);
    }
    let n = args.frames.unwrap_or(args.work_ms.len());
    ensure!(
        (1..=MAX_FRAMES).contains(&n),
        "Choose 1 to {MAX_FRAMES} frames"
    );
    ensure!(
        n >= args.work_ms.len(),
        "Use at least as many frames as the supplied work durations"
    );
    let work: Vec<f64> = args.work_ms.iter().copied().cycle().take(n).collect();
    Trial::with_policy(args.fps, &work, args.policy)
}

fn report(
    args: &PaceArgs,
    mode: &str,
    summary: &Summary,
    samples: &[impl Serialize],
) -> Result<()> {
    #[derive(Serialize)]
    struct Report<'a, T> {
        mode: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        column: Option<Work>,
        summary: &'a Summary,
        #[serde(skip_serializing_if = "Option::is_none")]
        frames: Option<&'a [T]>,
    }
    for warning in &summary.warnings {
        super::warn(warning);
    }
    if args.json {
        return print_json(&Report {
            mode,
            column: args.column,
            summary,
            frames: args.samples.then_some(samples),
        });
    }
    let description = match args.column {
        Some(column) => format!(
            "Simulation using {} as serial work. Original waits may be included.",
            column.label()
        ),
        None if args.probe.is_some() => {
            "CLI timer probe. Windows scheduling can delay a release.".into()
        }
        None => "Simulation using serial work and ideal waits.".into(),
    };
    print(&format!(
        "{description}\n{} mode, {} frames at a target of {:.4} FPS ({:.4} ms)\nEffective rate      {:>10.3} FPS\nMean wait           {:>10.3} ms\nShortest interval   {:>10.4} ms\nShort intervals     {:>10} (more than {:.0} µs below target)\nP99 frame interval  {:>10.3} ms\nP99 lateness        {:>10.3} ms\nWorst lateness      {:>10.3} ms\nSkipped slots       {:>10}\n",
        summary.policy.label(),
        summary.samples,
        summary.target_fps,
        summary.budget_ms,
        summary.effective_fps,
        summary.mean_wait_ms,
        summary.min_interval_ms,
        summary.short_intervals,
        summary.spacing_tolerance_ms * 1000.,
        summary.p99_interval_ms,
        summary.p99_late_ms,
        summary.peak_late_ms,
        summary.skipped_slots
    ))
}

pub(super) fn execute(args: &PaceArgs) -> Result<()> {
    if let Some(n) = args.probe {
        let (summary, samples) = probe_with_policy(args.fps, n, args.policy)?;
        return report(args, "timer_probe", &summary, &samples);
    }
    if let Some(path) = &args.output {
        ensure_new_capture(path)?;
    }
    let trial = model(args)?;
    if let Some(path) = &args.output {
        let data = trial.comparison();
        storage::save_archive(path, &data)?;
        announce_saved(path, &data);
    }
    report(args, "simulation", &trial.summary, &trial.frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::{Cli, Command};
    use clap::Parser;

    fn parse(s: &str) -> PaceArgs {
        let Command::Pace(a) = Cli::try_parse_from(s.split_whitespace()).unwrap().command else {
            panic!()
        };
        a
    }

    #[test]
    fn explicit_source_and_safe_probe_bounds() {
        for tail in [
            "",
            "--probe 2 --work-ms 1",
            "--probe 2 --output result.json",
            "--probe 0",
            "--capture x",
            "--work-ms 1 --start 1",
            "--probe 1 --samples",
            "--capture x --column gpu --run 0",
        ] {
            assert!(
                Cli::try_parse_from(
                    format!("rustcapx-cli pace --fps 120 {tail}").split_whitespace()
                )
                .is_err(),
                "{tail}"
            );
        }
        assert!(execute(&parse("rustcapx-cli pace --fps 60 --probe 601")).is_err());
    }

    #[test]
    fn simulate_repeating_trace_and_reopen_both_runs() {
        let mut args = parse("rustcapx-cli pace --fps 100 --work-ms 2,5 --frames 5");
        let trial = model(&args).unwrap();
        assert_eq!(
            trial.frames.iter().map(|f| f.work_ms).collect::<Vec<_>>(),
            [2., 5., 2., 5., 2.]
        );
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("comparison.rustcapx.json");
        storage::save_archive(&path, &trial.comparison()).unwrap();
        args.work_ms.clear();
        args.capture = Some(path);
        args.column = Some(Work::Present);
        args.run = Some(2);
        let again = model(&args).unwrap();
        assert_eq!(again.frames[1].work_ms, 10.);
        assert_eq!(again.summary.samples, 5);
        args.start = Some(2);
        assert!(model(&args).is_err());
    }
}
