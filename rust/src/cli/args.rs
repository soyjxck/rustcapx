//! The grammar of the command line: commands, options and how their values are read.

use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use clap::builder::PossibleValue;
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::Serialize;

use crate::capture::MAX_DURATION;
use crate::model::{Timing, Window};

const OVERVIEW: &str = "\
Examples:
  rustcapx-cli analyze run.json
  rustcapx-cli analyze run.json --pacing 120 --json
  rustcapx-cli compare before.json after.json --timing display
  rustcapx-cli compare before.json after.json --pacing 120
  rustcapx-cli pace --fps 120 --work-ms 4,7,12,3 --frames 120
  rustcapx-cli trim run.json --keep 10..70 --output run-cut.json
  rustcapx-cli export run-cut.json --format html --output run-cut.html

'rustcapx-cli help <COMMAND>' explains a command and all of its options.
Exit codes: 0 done, 1 the command failed, 2 the command line is not valid.";

const ANALYZE_HELP: &str = "\
Figures:
  P1, P0.1          frame rate that 1 % or 0.1 % of the frames stay below
  1% low, 0.1% low  average frame rate of the slowest 1 % or 0.1 % of the frames
  P99, P99.9        frame time that 99 % or 99.9 % of the frames do not exceed
  Stutters          frames that take more than 2.5 times the moving average up to and including them
  Stutter %         share of the time that these frames take
  Missing           frames without a value for the chosen timing

Examples:
  rustcapx-cli analyze run.json
  rustcapx-cli analyze run.json --timing display --range 10..70
  rustcapx-cli analyze session.json --run 2 --sensors=power
  rustcapx-cli analyze session.json --aggregate --json";

const COMPARE_EXAMPLES: &str = "\
Examples:
  rustcapx-cli compare before.json after.json
  rustcapx-cli compare amd.json nvidia.json --aggregate --range 5..65

A capture with several runs can be compared with itself: 'rustcapx-cli compare session.json'.";

const TRIM_EXAMPLES: &str = "\
Examples:
  rustcapx-cli trim run.json --keep 10..70 --output run-cut.json
  rustcapx-cli trim run.json --remove ..5 --output run-without-start.json
  rustcapx-cli trim session.json --run 1,3 --remove 30..35 --output session-cut.json";

const MERGE_EXAMPLES: &str = "\
Examples:
  rustcapx-cli merge run1.json run2.json run3.json --output session.json
  rustcapx-cli merge run1.json run2.json --title \"New driver, 1440p\" --output session.json";

const IMPORT_EXAMPLES: &str = "\
Examples:
  rustcapx-cli import FrameView_Log.csv --output frameview.json
  rustcapx-cli import session.json --archive --output complete.rustcapx.json";

const ATTACH_EXAMPLES: &str = "\
Examples:
  rustcapx-cli attach run.json sensors.csv --output joined.json
  rustcapx-cli attach group.json board.csv --run 2 --offset -2.5 --output with-power.json";

const EXPORT_EXAMPLES: &str = "\
Examples:
  rustcapx-cli export run.json --format html --output run.html
  rustcapx-cli export session.json --format csv --timing display --output results.csv
  rustcapx-cli export session.json --format frames --run 2 --output run2-frames.csv
  rustcapx-cli export session.json --format sensors --run 1 --output sensors.csv";

const LIST_EXAMPLES: &str = "\
Examples:
  rustcapx-cli list
  rustcapx-cli list D:\\Captures --details";

const CAPTURE_EXAMPLES: &str = "\
Examples:
  rustcapx-cli capture --native --pid 4242 --duration 60 --output run.json
  rustcapx-cli capture --presentmon C:\\Tools\\PresentMon.exe --pid 4242 --duration 60 --sensors --output pm.json
  rustcapx-cli capture --try-native-first --presentmon C:\\Tools\\PresentMon.exe --pid 4242 --duration 60 --output auto.json";

/// RustCapX CLI — Record, analyze, edit and export frame times
///
/// Results go to standard output, notes and progress to standard error. The captures a command
/// reads stay unchanged. A command that writes needs the name of a new file and refuses one that
/// exists. Only 'capture' starts another program, the PresentMon executable you name.
#[derive(Debug, Parser)]
#[command(name = "rustcapx-cli", version, after_help = OVERVIEW)]
pub(super) struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub(super) enum Command {
    /// Show the frame rate, frame time and stutter results of a capture
    ///
    /// Every run has results of its own. A capture can hold benchmark runs made one after another,
    /// but also separate streams recorded at the same time, so their frames are only pooled with
    /// --aggregate.
    #[command(after_help = ANALYZE_HELP)]
    Analyze(AnalyzeArgs),

    /// Compare the runs of one or more captures
    ///
    /// Every run is a row of its own, in the order of the files. Changes are relative to the first
    /// row.
    #[command(after_help = COMPARE_EXAMPLES)]
    Compare(CompareArgs),

    /// Simulate a frame limit or measure the timer in this CLI process
    ///
    /// Repeated work durations or one recorded column represent serial work. The
    /// simulation assumes ideal sleep and never changes a running game's FPS.
    /// Use --probe for a short sleep test without a game, GPU or telemetry.
    #[command(after_help = super::pace::EXAMPLES)]
    Pace(super::pace::PaceArgs),

    /// Save a part of a capture as a new file
    ///
    /// Every run is cut on its own timeline. Runs left out with --run are not copied.
    #[command(after_help = TRIM_EXAMPLES)]
    Trim(TrimArgs),

    /// Collect the runs of several captures in one new file
    ///
    /// The runs stay separate, in the order of the files. 'rustcapx-cli analyze --aggregate' pools them when
    /// you want one result.
    #[command(after_help = MERGE_EXAMPLES)]
    Merge(MergeArgs),

    /// Save the log of another program as a new capture
    ///
    /// Reads what every command reads: RustCapX and CapFrameX captures and the CSV logs of PresentMon, OCAT,
    /// FrameView and MangoHud. The default JSON format also opens in the original CapFrameX.
    #[command(after_help = IMPORT_EXAMPLES)]
    Import(ImportArgs),

    /// Add a timed sensor or power log to a run and save a new capture
    ///
    /// Use UTF-8 CSV with time_s or time_ms and columns such as "GPU Power [W]".
    /// Long form uses time_s,key,name,unit,value. Other runs in the file are retained.
    #[command(after_help = ATTACH_EXAMPLES)]
    Attach(AttachArgs),

    /// Write the results or frames of a capture for other programs
    #[command(after_help = EXPORT_EXAMPLES)]
    Export(ExportArgs),

    /// List the capture files of a folder
    #[command(after_help = LIST_EXAMPLES)]
    List(ListArgs),

    /// Preview, share or receive one run through an existing local folder
    ///
    /// No account or network connection is used by rustcapx-cli. A folder managed
    /// by another program may upload a copy. Writing requires --apply.
    #[command(after_help = super::share::EXAMPLES)]
    Share(super::share::ShareArgs),

    /// Record a running process with native DXGI and Direct3D 9 tracing or PresentMon on Windows
    ///
    /// Both backends need ETW tracing rights. rustcapx-cli never requests elevation. Native tracing only
    /// measures DXGI and Direct3D 9 Present calls. A trusted PresentMon 2 console can also provide
    /// display timing and may see Vulkan or OpenGL presentations. It may report the runtime as Other.
    ///
    /// Ctrl+C ends the recording early and saves what was recorded so far. A second Ctrl+C discards
    /// it.
    #[command(after_help = CAPTURE_EXAMPLES)]
    Capture(CaptureArgs),
}

fn pacing_target(text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|n| (1.0..=1000.0).contains(n))
        .ok_or_else(|| "Choose a reference frame rate between 1 and 1000 FPS".to_owned())
}

#[derive(Debug, Args)]
pub(super) struct AnalyzeArgs {
    /// Capture to read
    #[arg(value_name = "FILE")]
    pub file: PathBuf,

    #[command(flatten)]
    pub selection: Selection,

    /// Also summarize the sensors, or only those whose name or type contains TEXT
    #[arg(long, value_name = "TEXT", require_equals = true)]
    pub sensors: Option<Option<String>>,

    /// Report frame spacing and missed budgets per run at a reference FPS (1–1000).
    /// This option only analyzes existing data. It never sets a frame limiter.
    #[arg(long, value_name="FPS", value_parser=pacing_target)]
    pub pacing: Option<f64>,

    /// Also show one result over the frames of all selected runs
    ///
    /// Meant for repeated runs of one application; runs of different applications are refused. So
    /// are streams that one recording holds side by side, such as two processes of a browser or two
    /// swap chains of a game, unless --run names them.
    #[arg(long)]
    pub aggregate: bool,

    /// Print JSON instead of tables
    ///
    /// The names of the numbers end in their unit, as in avg_fps, p99_ms and stutter_pct.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub(super) struct CompareArgs {
    /// Captures to compare; the first one is the baseline
    #[arg(value_name = "FILE", required = true)]
    pub files: Vec<PathBuf>,

    #[command(flatten)]
    pub selection: Selection,

    /// Compare frame spacing and budget misses at a reference FPS (1–1000).
    /// Each run has its own cadence, so the rows stay separate.
    #[arg(long, value_name="FPS", value_parser=pacing_target, conflicts_with="aggregate")]
    pub pacing: Option<f64>,

    /// Pool the selected runs of each capture into one row
    ///
    /// Follows the rules of 'rustcapx-cli analyze --aggregate'.
    #[arg(long)]
    pub aggregate: bool,

    /// Print JSON instead of a table
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub(super) struct TrimArgs {
    /// Capture to read
    #[arg(value_name = "FILE")]
    pub file: PathBuf,

    #[command(flatten)]
    pub part: Part,

    #[command(flatten)]
    pub runs: Runs,

    /// New capture file, ending in .json
    #[arg(short, long, value_name = "FILE")]
    pub output: PathBuf,
}

/// What `trim` does with a part of a run; clap requires exactly one of the two.
#[derive(Debug, Args)]
#[group(required = true, multiple = false)]
pub(super) struct Part {
    /// Keep only this part of each run, in seconds: 10..70, 10.. or ..70
    #[arg(long, value_name = "START..END")]
    pub keep: Option<Span>,

    /// Remove this part of each run and keep the rest
    ///
    /// A run that loses its middle becomes two runs, because the frames around the gap did not
    /// follow each other.
    #[arg(long, value_name = "START..END")]
    pub remove: Option<Span>,
}

#[derive(Debug, Args)]
pub(super) struct MergeArgs {
    /// Capture whose runs come first
    #[arg(value_name = "FILE")]
    pub first: PathBuf,

    /// Captures whose runs follow
    // With one list of at least two, clap would refuse files on both sides of an option.
    #[arg(value_name = "FILE", required = true)]
    pub others: Vec<PathBuf>,

    /// Title of the new capture [default: the name of the new file]
    #[arg(long, value_name = "TEXT")]
    pub title: Option<String>,

    /// New capture file, ending in .json
    #[arg(short, long, value_name = "FILE")]
    pub output: PathBuf,
}

#[derive(Debug, Args)]
pub(super) struct ImportArgs {
    /// Log or capture to read
    #[arg(value_name = "FILE")]
    pub file: PathBuf,

    /// Keep a single run or stream in the output, counting from 1
    #[arg(long, value_parser = run_number)]
    pub run: Option<usize>,

    /// Keep the full RustCapX session, including individual sensor clocks.
    #[arg(long)]
    pub archive: bool,

    /// New capture file, ending in .json
    #[arg(short, long, value_name = "FILE")]
    pub output: PathBuf,
}

#[derive(Debug, Args)]
pub(super) struct AttachArgs {
    /// Capture to read
    #[arg(value_name = "FILE")]
    pub file: PathBuf,

    /// Time-stamped sensor or power CSV
    #[arg(value_name = "LOG")]
    pub log: PathBuf,

    /// Run number, required when the input has multiple runs
    #[arg(long, value_parser=run_number)]
    pub run: Option<usize>,

    /// Seconds from the first frame to log time zero, negative for an earlier start
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    pub offset: f64,

    /// Keep the full RustCapX session, including individual sensor clocks.
    #[arg(long)]
    pub archive: bool,

    /// New capture file, ending in .json
    #[arg(short, long, value_name = "FILE")]
    pub output: PathBuf,
}

#[derive(Debug, Args)]
pub(super) struct ExportArgs {
    /// Capture to read
    #[arg(value_name = "FILE")]
    pub file: PathBuf,

    /// What to write
    #[arg(short, long, value_enum)]
    pub format: Format,

    /// Include cleaned labels, the date and hardware in HTML, JSON or CSV summaries
    #[arg(long)]
    pub include_labels: bool,

    /// Frame times the results are based on [default: present]
    #[arg(long, value_enum, value_name = "TIMING")]
    pub timing: Option<Timing>,

    #[command(flatten)]
    pub runs: Runs,

    /// New file
    #[arg(short, long, value_name = "FILE")]
    pub output: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(super) enum Format {
    /// Report for a web browser
    Html,
    /// Results for a spreadsheet, one row for every run
    Csv,
    /// Results for other programs
    Json,
    /// Every recorded frame of one run, as CSV. Click-to-photon, input and instrumented latencies
    /// are in sensors
    Frames,
    /// All sensor samples of one run and the latencies that frames leaves out, as CSV
    Sensors,
}

#[derive(Debug, Args)]
pub(super) struct ListArgs {
    /// Folder to look in
    #[arg(value_name = "FOLDER", default_value = ".")]
    pub folder: PathBuf,

    /// Open every file and show what it holds, which takes a while in a large folder
    #[arg(long)]
    pub details: bool,

    /// Print JSON instead of text
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
#[command(group(clap::ArgGroup::new("sensor_source").multiple(true).args(["sensors", "hwinfo", "logical_cpu", "rustburner"])))]
pub(super) struct CaptureArgs {
    /// PresentMon 2 console executable to run
    #[arg(
        long,
        value_name = "EXE",
        required_unless_present = "native",
        conflicts_with = "native"
    )]
    pub presentmon: Option<PathBuf>,

    /// Experimental DXGI and Direct3D 9 Present start and return capture without an external console
    #[arg(long, required_unless_present = "presentmon")]
    pub native: bool,

    /// Start natively. If no native events arrive in four seconds (or the requested duration,
    /// if shorter), drain the trace and retry with the specified PresentMon console if still
    /// empty. Late native frames are kept as a shorter recording. A PresentMon retry starts
    /// a fresh recording for the full duration from its first frame.
    /// The native wait and switch are outside that recording. Trace errors do not trigger a retry.
    #[arg(long, requires = "presentmon", conflicts_with_all = ["native", "pc_latency"])]
    pub try_native_first: bool,

    /// Include read-only CPU, RAM and available GPU sensors
    #[arg(long)]
    pub sensors: bool,

    /// Read an existing HWiNFO shared memory feed. Never starts HWiNFO.
    #[arg(long)]
    pub hwinfo: bool,

    /// Use the indicated RustBurner GPU and its CPU and RAM feed. Requires sharing in RustBurner.
    #[arg(long, value_name="GPU", conflicts_with_all=["sensors", "hwinfo"], value_parser=clap::value_parser!(u32).range(0..=31))]
    pub rustburner: Option<u32>,

    /// Sample up to 128 logical processors using Windows counters, at most once a second
    #[arg(long)]
    pub logical_cpu: bool,

    /// Request a 250 to 5000 ms interval [default: 500, logical CPU minimum: 1000]
    #[arg(long, value_name="MS", requires="sensor_source", value_parser=clap::value_parser!(u64).range(250..=5000))]
    pub sensor_ms: Option<u64>,

    /// ID of the process to record, as Task Manager shows it under Details
    #[arg(long, value_name = "PID", value_parser = clap::value_parser!(u32).range(1..))]
    pub pid: u32,

    /// Seconds from the start of native tracing, or from the first PresentMon frame
    #[arg(long, value_name = "SECONDS", value_parser = duration)]
    pub duration: Duration,

    /// Also record the PC latency, which only some games report
    #[arg(long, requires = "presentmon", conflicts_with = "native")]
    pub pc_latency: bool,

    /// New capture file, ending in .json
    #[arg(short, long, value_name = "FILE")]
    pub output: PathBuf,
}

/// The part of a capture that `analyze` and `compare` evaluate.
#[derive(Debug, Args)]
pub(super) struct Selection {
    /// Frame times to evaluate
    ///
    /// With frame generation the presents come in bursts that look like stutters, so display suits
    /// such captures better. A run whose labels do not tell generated frames apart is measured by
    /// present instead of application, and the result says so.
    #[arg(long, value_enum, value_name = "TIMING", default_value_t)]
    pub timing: Timing,

    /// Evaluate only this part of each run, in seconds: 10..70, 10.. or ..70
    ///
    /// Both ends belong to the part and count on the run's own timeline, which 'rustcapx-cli analyze' shows.
    #[arg(long, value_name = "START..END")]
    pub range: Option<Span>,

    #[command(flatten)]
    pub runs: Runs,
}

#[derive(Debug, Args)]
pub(super) struct Runs {
    /// Use only this run, counted from 1; for several, repeat it or write 1,3
    #[arg(long = "run", value_name = "N", value_delimiter = ',', value_parser = run_number)]
    pub numbers: Vec<usize>,
}

impl ValueEnum for Timing {
    fn value_variants<'a>() -> &'a [Self] {
        &[Self::Present, Self::Display, Self::Application]
    }

    fn to_possible_value(&self) -> Option<PossibleValue> {
        let meaning = match self {
            Self::Present => "Time between two presents, generated frames included",
            Self::Display => "Time between two frames on the display",
            Self::Application => "Time between two frames the application rendered itself",
        };
        Some(PossibleValue::new(timing_name(*self)).help(meaning))
    }
}

pub(super) fn timing_name(timing: Timing) -> &'static str {
    match timing {
        Timing::Present => "present",
        Timing::Display => "display",
        Timing::Application => "application",
    }
}

/// A part of a run in seconds of its own timeline. An end that is not given is open.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub(super) struct Span {
    pub start_s: Option<f64>,
    pub end_s: Option<f64>,
}

impl From<Span> for Window {
    fn from(span: Span) -> Self {
        Self {
            start_s: span.start_s.unwrap_or(f64::NEG_INFINITY),
            end_s: span.end_s.unwrap_or(f64::INFINITY),
        }
    }
}

impl FromStr for Span {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        const FORM: &str = "write START..END in seconds, for example 10..70, 10.. or ..70.5";
        let time = |text: &str| match text.trim() {
            "" => Ok(None),
            text => match text.parse::<f64>() {
                Ok(seconds) if seconds.is_finite() && seconds >= 0.0 => Ok(Some(seconds)),
                _ => Err(format!("'{text}' is not a time; {FORM}")),
            },
        };
        // A third dot is a typing error: "0...5" would otherwise end after half a second.
        let (start_s, end_s) = match text.split_once("..") {
            Some((start, end)) if !end.starts_with('.') => (time(start)?, time(end)?),
            _ => return Err(FORM.into()),
        };
        match (start_s, end_s) {
            (None, None) => Err(FORM.into()),
            (Some(start), Some(end)) if start >= end => {
                Err("the start has to lie before the end".into())
            }
            _ => Ok(Self { start_s, end_s }),
        }
    }
}

pub(super) fn run_number(text: &str) -> Result<usize, String> {
    match text.trim().parse::<usize>() {
        Ok(number) if number > 0 => Ok(number),
        _ => Err("runs are counted 1, 2, 3 and so on".into()),
    }
}

fn duration(text: &str) -> Result<Duration, String> {
    text.parse::<f64>()
        .ok()
        .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
        .filter(|duration| !duration.is_zero() && *duration <= MAX_DURATION)
        .ok_or_else(|| {
            let most = MAX_DURATION.as_secs();
            format!("it has to be a number of seconds above 0 and up to {most}")
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use clap::error::ErrorKind;

    fn parse(line: &str) -> Result<Command, clap::Error> {
        Cli::try_parse_from(words(line)).map(|cli| cli.command)
    }

    fn span(text: &str) -> Span {
        text.parse().unwrap()
    }

    /// Splits a line at its spaces. Quotes keep those between them, as in a shell.
    fn words(line: &str) -> Vec<String> {
        let mut words = vec![String::new()];
        let mut quoted = false;
        for c in line.chars() {
            match c {
                '"' => quoted = !quoted,
                ' ' if !quoted => words.push(String::new()),
                c => words.last_mut().unwrap().push(c),
            }
        }
        words.retain(|word| !word.is_empty());
        words
    }

    #[track_caller]
    fn refusal(line: &str) -> ErrorKind {
        match parse(line) {
            Ok(command) => panic!("'{line}' was accepted: {command:?}"),
            Err(error) => error.kind(),
        }
    }

    #[track_caller]
    fn analyze(line: &str) -> AnalyzeArgs {
        match parse(line) {
            Ok(Command::Analyze(args)) => args,
            other => panic!("'{line}' is no analysis: {other:?}"),
        }
    }

    #[test]
    fn the_grammar_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn every_command_and_argument_explains_itself() {
        for command in Cli::command().get_subcommands() {
            let name = command.get_name();
            assert!(command.get_about().is_some(), "{name}");
            assert!(command.get_after_help().is_some(), "{name} has no example");
            for argument in command.get_arguments() {
                let id = argument.get_id();
                assert!(argument.get_help().is_some(), "{name}: {id}");
            }
        }
    }

    #[test]
    fn every_example_in_the_help_is_valid() {
        let cli = Cli::command();
        let mut examples = 0;
        for command in std::iter::once(&cli).chain(cli.get_subcommands()) {
            let help = command.get_after_help().unwrap().to_string();
            for line in help
                .lines()
                .filter(|line| line.starts_with("  rustcapx-cli "))
            {
                if let Err(error) = parse(line) {
                    panic!("{line}\n{error}");
                }
                examples += 1;
            }
        }
        assert!(examples >= Cli::command().get_subcommands().count());
    }

    #[test]
    fn the_help_names_the_limit_of_a_stutter() {
        let factor = crate::analysis::StutterRule::default().factor;
        assert!(ANALYZE_HELP.contains(&format!("more than {factor} times")));
    }

    #[test]
    fn nothing_runs_without_a_command() {
        assert_eq!(
            refusal("rustcapx-cli"),
            ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
        );
        assert_eq!(refusal("rustcapx-cli record"), ErrorKind::InvalidSubcommand);
    }

    #[test]
    fn analyze_takes_the_whole_capture_unless_told_otherwise() {
        let args = analyze("rustcapx-cli analyze run.json");
        assert_eq!(args.file, PathBuf::from("run.json"));
        assert_eq!(args.selection.timing, Timing::Present);
        assert_eq!(args.selection.range, None);
        assert!(args.selection.runs.numbers.is_empty());
        assert_eq!(args.sensors, None);
        assert!(!args.aggregate && !args.json);

        let args = analyze(
            "rustcapx-cli analyze run.json --timing display --range 10..70 --run 1,3 --run 4 \
             --sensors=power --aggregate --json",
        );
        assert_eq!(args.selection.timing, Timing::Display);
        assert_eq!(args.selection.range, Some(span("10..70")));
        assert_eq!(args.selection.runs.numbers, [1, 3, 4]);
        assert_eq!(args.sensors, Some(Some("power".to_owned())));
        assert!(args.aggregate && args.json);
    }

    #[test]
    fn sensors_never_swallow_the_file() {
        let args = analyze("rustcapx-cli analyze --sensors run.json");
        assert_eq!(args.sensors, Some(None));
        assert_eq!(args.file, PathBuf::from("run.json"));
    }

    #[test]
    fn runs_are_counted_from_one() {
        for number in ["0", "1,0", "-1", "two", "1.5", ""] {
            let line = format!("rustcapx-cli analyze run.json --run={number}");
            assert!(parse(&line).is_err(), "{line}");
        }
    }

    #[test]
    fn a_range_has_one_or_two_ends() {
        for (text, start_s, end_s) in [
            ("10..70", Some(10.0), Some(70.0)),
            ("0.5 .. 2.25", Some(0.5), Some(2.25)),
            ("10..", Some(10.0), None),
            ("..5", None, Some(5.0)),
        ] {
            assert_eq!(
                text.parse::<Span>(),
                Ok(Span { start_s, end_s }),
                "'{text}'"
            );
        }
        for text in [
            "", "..", "10", "10-70", "10...70", "0...5", "70..10", "5..5", "-1..5", "a..b",
            "1,5..3", "nan..5", "1..inf", "1..2..3",
        ] {
            assert!(text.parse::<Span>().is_err(), "'{text}'");
        }
    }

    #[test]
    fn an_open_end_takes_in_everything_on_its_side() {
        let later = Window::from(span("10.."));
        assert!(later.contains(10.0) && later.contains(1e9) && !later.contains(9.999));
        let earlier = Window::from(span("..5"));
        assert!(earlier.contains(5.0) && earlier.contains(-0.25) && !earlier.contains(5.001));
    }

    #[test]
    fn trim_keeps_or_removes_one_part() {
        let Ok(Command::Trim(args)) = parse("rustcapx-cli trim run.json --remove ..5 -o cut.json")
        else {
            panic!("no trim");
        };
        assert_eq!(
            (args.part.keep, args.part.remove),
            (None, Some(span("..5")))
        );
        assert_eq!(args.output, PathBuf::from("cut.json"));

        assert_eq!(
            refusal("rustcapx-cli trim run.json --output cut.json"),
            ErrorKind::MissingRequiredArgument
        );
        assert_eq!(
            refusal("rustcapx-cli trim run.json --keep 1..9 --remove 2..3 --output cut.json"),
            ErrorKind::ArgumentConflict
        );
    }

    #[test]
    fn a_command_that_writes_needs_the_name_of_its_file() {
        for line in [
            "rustcapx-cli trim run.json --keep 1..9",
            "rustcapx-cli merge a.json b.json",
            "rustcapx-cli import log.csv",
            "rustcapx-cli export run.json --format html",
            "rustcapx-cli capture --presentmon PresentMon.exe --pid 42 --duration 60",
        ] {
            assert_eq!(refusal(line), ErrorKind::MissingRequiredArgument, "{line}");
        }
    }

    #[test]
    fn import_takes_one_file() {
        let Ok(Command::Import(args)) = parse("rustcapx-cli import log.csv --output run.json")
        else {
            panic!("no import");
        };
        assert_eq!(args.file, PathBuf::from("log.csv"));
        assert_eq!(args.output, PathBuf::from("run.json"));
        assert_eq!(
            refusal("rustcapx-cli import a.csv b.csv --output run.json"),
            ErrorKind::UnknownArgument
        );
    }

    #[test]
    fn merge_takes_two_or_more_files_around_its_options() {
        let line = "rustcapx-cli merge a.json --output all.json b.json --title Both c.json";
        let Ok(Command::Merge(args)) = parse(line) else {
            panic!("no merge");
        };
        assert_eq!(args.first, PathBuf::from("a.json"));
        assert_eq!(args.others, ["b.json", "c.json"].map(PathBuf::from));
        assert_eq!(args.title.as_deref(), Some("Both"));
        assert_eq!(
            refusal("rustcapx-cli merge a.json --output all.json"),
            ErrorKind::MissingRequiredArgument
        );
    }

    #[test]
    fn compare_takes_one_or_more_files() {
        let Ok(Command::Compare(args)) = parse("rustcapx-cli compare a.json --aggregate b.json")
        else {
            panic!("no comparison");
        };
        assert_eq!(args.files, ["a.json", "b.json"].map(PathBuf::from));
        assert!(args.aggregate);
        assert_eq!(
            refusal("rustcapx-cli compare"),
            ErrorKind::MissingRequiredArgument
        );
    }

    #[test]
    fn export_knows_its_formats() {
        for (name, format) in [
            ("html", Format::Html),
            ("csv", Format::Csv),
            ("json", Format::Json),
            ("frames", Format::Frames),
            ("sensors", Format::Sensors),
        ] {
            match parse(&format!("rustcapx-cli export run.json -f {name} -o result")) {
                Ok(Command::Export(args)) => {
                    assert_eq!((args.format, args.timing), (format, None));
                }
                other => panic!("{name}: {other:?}"),
            }
        }
        assert_eq!(
            refusal("rustcapx-cli export run.json --format pdf --output result"),
            ErrorKind::InvalidValue
        );
    }

    #[test]
    fn list_looks_in_the_current_folder_by_default() {
        let Ok(Command::List(args)) = parse("rustcapx-cli list") else {
            panic!("no list");
        };
        assert_eq!(args.folder, PathBuf::from("."));
        assert!(!args.details && !args.json);
    }

    #[test]
    fn a_recording_names_its_executable_process_and_length() {
        let capture = |pid: &str, seconds: &str| {
            parse(&format!(
                "rustcapx-cli capture --presentmon tools/PresentMon.exe --pid={pid} --duration={seconds} \
                 --output run.json"
            ))
        };
        let Ok(Command::Capture(args)) = capture("4242", "2.5") else {
            panic!("no recording");
        };
        assert_eq!(args.presentmon, Some(PathBuf::from("tools/PresentMon.exe")));
        assert_eq!(
            (args.pid, args.duration),
            (4242, Duration::from_millis(2500))
        );
        assert!(!args.pc_latency && !args.try_native_first);

        for pid in ["0", "-1", "4294967296", "game.exe", ""] {
            assert!(capture(pid, "60").is_err(), "process {pid}");
        }
        for seconds in ["0", "-5", "1e-12", "86401", "1e300", "nan", "inf", "1m", ""] {
            assert!(capture("4242", seconds).is_err(), "{seconds} seconds");
        }
        for missing in [
            "--pid 42 --duration 60",
            "--presentmon PresentMon.exe --duration 60",
            "--presentmon PresentMon.exe --pid 42",
        ] {
            let line = format!("rustcapx-cli capture {missing} --output run.json");
            assert_eq!(refusal(&line), ErrorKind::MissingRequiredArgument, "{line}");
        }
    }

    #[test]
    fn capture_mode_is_explicit_and_sensors_are_opt_in() {
        let parse_capture = |extra: &str| {
            parse(&format!(
                "rustcapx-cli capture --pid 42 --duration 4 --output result.json {extra}"
            ))
        };
        let Ok(Command::Capture(args)) = parse_capture("--native") else {
            panic!("native rejected");
        };
        assert!(
            args.native
                && !args.sensors
                && !args.hwinfo
                && !args.logical_cpu
                && args.rustburner.is_none()
                && args.presentmon.is_none()
        );
        let Ok(Command::Capture(cpu)) = parse_capture("--native --logical-cpu --sensor-ms 1000")
        else {
            panic!("processor readings rejected");
        };
        assert!(cpu.logical_cpu && !cpu.hwinfo && !cpu.sensors);
        let Ok(Command::Capture(rb)) =
            parse_capture("--native --rustburner 2 --logical-cpu --sensor-ms 250")
        else {
            panic!("RustBurner-only hardware selection rejected");
        };
        assert_eq!(rb.rustburner, Some(2));
        assert!(rb.logical_cpu && !rb.sensors && !rb.hwinfo);
        assert!(parse_capture("--native --rustburner 0 --hwinfo").is_err());
        assert!(parse_capture("--native --rustburner 0 --sensors").is_err());
        assert!(parse_capture("--native --rustburner 32").is_err());
        assert!(parse_capture("--native --logical-cpu --sensors --hwinfo").is_ok());
        let Ok(Command::Capture(shared)) = parse_capture("--native --hwinfo --sensor-ms 500")
        else {
            panic!("shared-only rejected")
        };
        assert!(shared.hwinfo && !shared.sensors);
        assert!(parse_capture("--native --hwinfo --sensors --sensor-ms 500").is_ok());
        let Ok(Command::Capture(retry)) =
            parse_capture("--try-native-first --presentmon pm.exe --sensors")
        else {
            panic!("native first rejected");
        };
        assert!(retry.try_native_first && retry.sensors && !retry.native);
        assert_eq!(
            retry.presentmon.as_deref(),
            Some(std::path::Path::new("pm.exe"))
        );
        for extra in [
            "",
            "--try-native-first",
            "--native --try-native-first",
            "--try-native-first --presentmon pm.exe --pc-latency",
            "--native --presentmon pm.exe",
            "--native --pc-latency",
            "--native --sensor-ms 500",
            "--native --sensors --sensor-ms 249",
            "--native --sensors --sensor-ms 5001",
        ] {
            assert!(parse_capture(extra).is_err(), "{extra}");
        }
        assert!(parse_capture("--native --sensors --sensor-ms 250").is_ok());
    }
}
