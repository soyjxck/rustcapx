//! The report: one HTML file that needs nothing but itself.
//!
//! It has no script, loads nothing and links only to its own sections. A content security policy
//! makes the browser hold it to that. All charts are drawn here and every one has its numbers in a
//! table, so the page also works in print, in a mail and with a screen reader.

use super::GENERATOR;
use super::chart::{self, Group, Timeline};
use super::labels::shorten;
use super::markup::Markup;
use super::numbers::{NONE, amount, count, decimals_for, fixed, share};
use super::plot::{self, Histogram, Slice};
use super::style::STYLE;
use super::summary::{Kind, RunSummary, Sensor, Source, Stats, Summary};
use crate::analysis::StutterRule;
use crate::model::{Metrics, Timing};
use chrono::NaiveDate;

/// Runs with charts and tables of their own. More would make a file that no browser likes to open.
const MAX_DETAILED: usize = 40;

/// Rows of the table below a chart over time, and stretches of it with numbers under the pointer.
const MAX_SLICES: usize = 60;

/// Characters of a list of run numbers in a sentence.
const MAX_LISTED: usize = 80;

const HEAD: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="light dark">
<meta name="referrer" content="no-referrer">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>"#;

// Embed the same SVG as the site. Reports must work without a network or companion files.
const BRAND: &str = concat!(
    r##"<a class="skip" href="#results">Skip to the results</a>
<header class="wrap">
<p class="brand">"##,
    include_str!("../mark.svg"),
    "RustCapX <span>Frame time report</span></p>\n<h1>",
);

pub(super) fn render(summary: &Summary) -> String {
    let source = summary.source();
    let several = summary.runs.len() > 1;
    let mut page = Markup::default();
    page.raw(HEAD)
        .text(format_args!("{}: frame time report", summary.title))
        .raw("</title>\n<style>")
        .raw(STYLE)
        .raw("</style>\n</head>\n<body>\n")
        .raw(BRAND)
        .text(&summary.title)
        .raw("</h1>\n");
    introduce(&mut page, summary, &source);
    page.raw("</header>\n<main id=\"results\" class=\"wrap\" tabindex=\"-1\">\n");
    if summary.runs.is_empty() {
        page.raw("<section><p>This record has no runs.</p></section>\n");
    }
    if several {
        compare(&mut page, summary);
    }
    let top_ms = axis_end(&summary.runs);
    for run in summary.runs.iter().take(MAX_DETAILED) {
        let source = Source::of(run.timing);
        detail(&mut page, run, &source, top_ms, &summary.runs);
    }
    if summary.runs.len() > MAX_DETAILED {
        page.raw("<section><p>Charts and tables are shown for the first ")
            .text(MAX_DETAILED)
            .raw(" of ")
            .text(count(summary.runs.len()))
            .raw(" runs. The comparison lists all of them.</p></section>\n");
    }
    define(&mut page, &source);
    disclose(&mut page, summary);
    page.raw("</main>\n<footer class=\"wrap\"><p>Made with ")
        .text(GENERATOR)
        .raw(". This page works offline. It runs no scripts and loads nothing.</p></footer>\n")
        .raw("</body>\n</html>\n");
    page.finish()
}

/// What the record is about, and the way to its runs.
fn introduce(page: &mut Markup, summary: &Summary, source: &Source) {
    if summary.is_synthetic() {
        if summary.runs.iter().all(|r| r.synthetic) {
            page.raw("<p class=\"notice\"><strong>Synthetic data.</strong> All runs are examples or simulations. They do not measure a game.</p>\n");
        } else {
            page.raw("<p class=\"notice\"><strong>Includes synthetic data.</strong> Runs marked synthetic are examples or simulations. Compare measured runs separately.</p>\n");
        }
    }
    let system = summary.system.iter();
    let system = system.map(|(name, value)| (*name, Some(value.clone())));
    facts(
        page,
        [
            ("Captured", captured(summary)),
            ("Processor", summary.cpu.clone()),
            ("Graphics card", summary.gpu.clone()),
        ]
        .into_iter()
        .chain(system)
        .chain([(
            "Timing",
            Some(format!("{}, the {}", source.name, source.interval)),
        )]),
    );
    page.raw("<p class=\"muted\">")
        .text(source.meaning)
        .raw("</p>\n");
    if summary.runs.len() > 1 {
        page.raw("<nav aria-label=\"Runs\"><ul>");
        for run in summary.runs.iter().take(MAX_DETAILED) {
            page.raw("<li>");
            link(page, run);
            page.raw("</li>");
        }
        page.raw("</ul></nav>\n");
    }
}

/// When the record was captured, from the first to the last day of its runs.
fn captured(summary: &Summary) -> Option<String> {
    let days = || summary.runs.iter().filter_map(|run| run.captured);
    let (first, last) = days().min().zip(days().max()).or_else(|| {
        let day = summary.captured?;
        Some((day, day))
    })?;
    Some(if first == last {
        date(first)
    } else {
        format!("{} to {}", date(first), date(last))
    })
}

fn date(day: NaiveDate) -> String {
    day.format("%-d %B %Y").to_string()
}

/// Something that every run has to say for itself, since the runs of a combined record differ in
/// it. `None` if they agree, and then the head of the page says it.
fn own<T: PartialEq>(
    run: &RunSummary,
    runs: &[RunSummary],
    of: fn(&RunSummary) -> Option<T>,
    shown: fn(T) -> String,
) -> Option<String> {
    let differ = runs.windows(2).any(|pair| of(&pair[0]) != of(&pair[1]));
    differ.then(|| of(run).map_or_else(|| NONE.to_owned(), shown))
}

/// Pairs of a name and a value. A pair without a value is left out.
fn facts(page: &mut Markup, facts: impl IntoIterator<Item = (&'static str, Option<String>)>) {
    page.raw("<dl class=\"facts\">");
    for (name, value) in facts {
        if let Some(value) = value {
            page.raw("<div><dt>")
                .raw(name)
                .raw("</dt><dd>")
                .text(value)
                .raw("</dd></div>");
        }
    }
    page.raw("</dl>\n");
}

/// The number of a run as a link to its section, and its name.
fn link(page: &mut Markup, run: &RunSummary) {
    if run.position <= MAX_DETAILED {
        page.raw("<a")
            .attr("href", format_args!("#run-{}", run.number))
            .raw(">Run ")
            .text(run.number)
            .raw("</a>");
    } else {
        page.raw("Run ").text(run.number);
    }
}

/// All runs side by side.
fn compare(page: &mut Markup, summary: &Summary) {
    let mixed = summary.mixed();
    let measured: Vec<(&RunSummary, &Metrics)> = summary
        .runs
        .iter()
        .filter_map(|run| Some((run, run.metrics.as_ref()?)))
        .collect();
    page.raw("<section id=\"comparison\" aria-labelledby=\"comparison-title\">\n")
        .raw("<h2 id=\"comparison-title\">Comparison</h2>\n<p>")
        .text(if mixed {
            "Rankings and relative changes are unavailable because these runs use different clocks."
                .to_owned()
        } else {
            verdict(&measured)
        })
        .raw("</p>\n");
    let generated: Vec<String> = measured
        .iter()
        .filter(|(run, _)| run.timing != Timing::Application && run.pattern.caution())
        .map(|(run, _)| run.number.to_string())
        .collect();
    if !generated.is_empty() {
        page.raw("<p class=\"notice\">Signs of frame generation in ")
            .raw(if generated.len() == 1 {
                "run "
            } else {
                "runs "
            })
            .text(shorten(&generated.join(", "), MAX_LISTED))
            .raw(". Generated frames count in these rates.</p>\n");
    }

    if !mixed && measured.len() > 1 {
        if let Some(note) = measured
            .iter()
            .map(|(_, m)| *m)
            .min_by_key(|m| m.valid)
            .and_then(Metrics::sample_warning)
        {
            page.raw("<p class=\"notice\">Shortest sample · ")
                .text(note)
                .raw("</p>\n");
        }
        let shown = &measured[..measured.len().min(MAX_DETAILED)];
        let groups: Vec<Group> = shown
            .iter()
            .map(|(run, metrics)| Group {
                title: format!("Run {}", run.number),
                name: run.name(),
                rates: [metrics.avg_fps, metrics.low1_fps, metrics.low01_fps],
            })
            .collect();
        page.raw("<figure class=\"card\"><figcaption><h3 id=\"rates\">Frame rates</h3><p>")
            .raw(
                "Longer is faster. The closer the lows come to the average, the steadier the run.",
            );
        if shown.len() < measured.len() {
            page.raw(" The chart shows the first ")
                .text(shown.len())
                .raw(" runs with results.");
        }
        page.raw("</p></figcaption>\n<ul class=\"legend\">")
            .raw(r#"<li><svg viewBox="0 0 20 12" aria-hidden="true"><path class="average" d="M4 0h12v12H4z"/></svg>Average</li>"#)
            .raw(r#"<li><svg viewBox="0 0 20 12" aria-hidden="true"><path class="low" d="M4 0h12v12H4z"/></svg>1% low average</li>"#)
            .raw(r#"<li><svg viewBox="0 0 20 12" aria-hidden="true"><path class="lowest" d="M4 0h12v12H4z"/></svg>0.1% low average</li>"#)
            .raw("</ul>\n");
        let description = format!(
            "Bar chart with the average, 1% low and 0.1% low frame rate of {}. {}",
            amount(groups.len(), "run"),
            verdict(&measured)
        );
        plotted(
            page,
            "Frame rates",
            chart::comparison("rates", &description, &groups),
        );
        page.raw("</figure>\n");
    }

    let first = summary.runs.first().and_then(|run| run.metrics.as_ref());
    let rows = summary.runs.iter().map(|run| {
        let mut name = Markup::default();
        link(&mut name, run);
        if mixed {
            name.raw(" (").text(Source::of(run.timing).name).raw(")");
        }
        if let Some(text) = run.name() {
            name.raw(" <span class=\"name\">").text(text).raw("</span>");
        }
        let metrics = run.metrics.as_ref();
        let number = |of: fn(&Metrics) -> f64, decimals: usize| {
            Cell::Number(metrics.map_or_else(|| NONE.to_owned(), |m| fixed(of(m), decimals)))
        };
        let change = if mixed {
            NONE.to_owned()
        } else if run.position > 1 {
            change(first, metrics)
        } else {
            "baseline".to_owned()
        };
        vec![
            Cell::Piece(name),
            number(|m| m.avg_fps, 1),
            Cell::Number(change),
            number(|m| m.p1_fps, 1),
            number(|m| m.low1_fps, 1),
            number(|m| m.low01_fps, 1),
            number(|m| m.p99_ms, 2),
            Cell::Number(metrics.map_or_else(|| NONE.to_owned(), |m| percent(m.stutter_pct))),
            Cell::Number(
                run.length_s
                    .map_or_else(|| NONE.to_owned(), |s| fixed(s, 1)),
            ),
        ]
    });
    page.raw("<div class=\"card\">");
    table(
        page,
        "All runs",
        &[
            "Run",
            "Average FPS",
            "Against baseline",
            "P1 FPS",
            "1% low FPS",
            "0.1% low FPS",
            "P99 ms",
            "Stutter time",
            "Length s",
        ],
        rows,
    );
    page.raw("</div>\n</section>\n");
}

/// The result of a comparison in a sentence.
fn verdict(measured: &[(&RunSummary, &Metrics)]) -> String {
    let rate = |(_, metrics): &(&RunSummary, &Metrics)| metrics.avg_fps;
    let slowest = measured.iter().min_by(|a, b| rate(a).total_cmp(&rate(b)));
    // The first of equals, as for the slowest.
    let fastest = measured.iter().rev();
    let fastest = fastest.max_by(|a, b| rate(a).total_cmp(&rate(b)));
    let (Some(slowest), Some(fastest)) = (slowest, fastest) else {
        return "No run has a valid interval of this timing.".to_owned();
    };
    if measured.len() == 1 {
        return format!(
            "Only run {} has valid intervals of this timing.",
            fastest.0.number
        );
    }
    let ahead = 100.0 * (rate(fastest) / rate(slowest) - 1.0);
    if ahead < 0.05 {
        return format!("All runs average {} FPS.", fixed(rate(fastest), 1));
    }
    format!(
        "Run {} is the fastest with {} FPS on average, {}% more than run {} with {} FPS.",
        fastest.0.number,
        fixed(rate(fastest), 1),
        fixed(ahead, 1),
        slowest.0.number,
        fixed(rate(slowest), 1)
    )
}

/// The average frame rate against that of the first run, with its sign.
fn change(first: Option<&Metrics>, metrics: Option<&Metrics>) -> String {
    let change = first
        .zip(metrics)
        .map(|(first, metrics)| 100.0 * (metrics.avg_fps / first.avg_fps - 1.0));
    match change.filter(|change| change.is_finite()) {
        Some(change) if change >= 0.05 => format!("+{}%", fixed(change, 1)),
        Some(change) => format!("{}%", fixed(change, 1)),
        None => NONE.to_owned(),
    }
}

/// Everything about one of the runs.
fn detail(page: &mut Markup, run: &RunSummary, source: &Source, top_ms: f64, runs: &[RunSummary]) {
    let several = runs.len() > 1;
    let id = format!("run-{}", run.number);
    page.raw("<section")
        .attr("id", &id)
        .attr("aria-labelledby", format_args!("{id}-title"))
        .raw(">\n<h2")
        .attr("id", format_args!("{id}-title"))
        .raw(">");
    if several || run.number != 1 {
        page.raw("Run ").text(run.number);
        if let Some(name) = run.name() {
            page.raw(" <span>").text(name).raw("</span>");
        }
    } else {
        page.raw("Results");
    }
    page.raw("</h2>\n");

    let recorded = match run.length_s {
        Some(length_s) => format!(
            "{} in {} s",
            amount(run.frames, "frame"),
            fixed(length_s, 1)
        ),
        None => amount(run.frames, "frame"),
    };
    facts(
        page,
        [
            ("Timing", Some(source.name.to_owned())),
            ("Captured", own(run, runs, |run| run.captured, date)),
            (
                "Processor",
                own(run, runs, |run| run.cpu.clone(), |cpu| cpu),
            ),
            (
                "Graphics card",
                own(run, runs, |run| run.gpu.clone(), |gpu| gpu),
            ),
            ("Program", run.application.clone()),
            ("Recorded", Some(recorded)),
            ("Graphics API", run.runtime.clone()),
            ("Present mode", kinds(&run.present_modes, run.frames)),
            ("Frame types", kinds(&run.frame_types, run.frames)),
        ],
    );

    if let Some(metrics) = &run.metrics {
        if let Some(note) = metrics.sample_warning() {
            page.raw("<p class=\"notice\">").text(note).raw("</p>\n");
        }
        tiles(page, metrics);
        over_time(page, &id, run, metrics, top_ms, several);
        spread(page, &id, run, metrics);
        statistics(page, run, metrics);
    } else {
        page.raw("<p class=\"notice\">This run has no valid ")
            .raw(source.interval)
            .raw(", so it has no results. No other timing takes its place.</p>\n");
    }
    readings(page, run);
    sensors(page, run);
    page.raw("<div class=\"card\"><h3>Data quality</h3><ul class=\"notes\">");
    for note in quality(run, source) {
        page.raw("<li>").text(note).raw("</li>");
    }
    page.raw("</ul></div>\n</section>\n");
}

/// Labels with the share of the frames that carry them.
fn kinds(kinds: &[Kind], frames: usize) -> Option<String> {
    let texts: Vec<String> = kinds
        .iter()
        .map(|kind| {
            if kind.frames == frames {
                kind.name.clone()
            } else {
                format!("{} ({})", kind.name, share(kind.frames, frames))
            }
        })
        .collect();
    (!texts.is_empty()).then(|| texts.join(", "))
}

/// The results most readers look for.
fn tiles(page: &mut Markup, metrics: &Metrics) {
    let rate = |fps: f64| fixed(fps, 1);
    let tiles = [
        (
            "Average",
            rate(metrics.avg_fps),
            "FPS",
            format!("mean frame time {} ms", fixed(metrics.mean_ms, 2)),
        ),
        (
            "P1",
            rate(metrics.p1_fps),
            "FPS",
            "1% of frames are slower".to_owned(),
        ),
        (
            "1% low average",
            rate(metrics.low1_fps),
            "FPS",
            "over the slowest 1% of frames".to_owned(),
        ),
        (
            "P99 frame time",
            fixed(metrics.p99_ms, 2),
            "ms",
            "99% of frames are faster".to_owned(),
        ),
        (
            "Stutter time",
            percent(metrics.stutter_pct)
                .trim_end_matches('%')
                .to_owned(),
            "%",
            format!(
                "{}, {} ms together",
                amount(metrics.stutter_count, "frame"),
                fixed(metrics.stutter_ms, 0)
            ),
        ),
    ];
    page.raw("<dl class=\"tiles\">");
    for (name, value, unit, hint) in tiles {
        page.raw("<div class=\"card\"><dt>")
            .raw(name)
            .raw("</dt><dd class=\"figure\">")
            .text(value)
            .raw(" <span>")
            .raw(unit)
            .raw("</span></dd><dd class=\"hint\">")
            .text(hint)
            .raw("</dd></div>");
    }
    page.raw("</dl>\n");
}

/// A share of time in percent. The smallest ones do not read as none.
fn percent(value: f64) -> String {
    if value > 0.0 && value < 0.005 {
        "<0.01%".to_owned()
    } else {
        format!("{}%", fixed(value, 2))
    }
}

/// Where the frame time axis of every run ends, so that the charts can be compared.
///
/// A single hitch of a second would press everything else flat against the axis. So it ends at four
/// times the P99 at the latest, and the chart marks the frames beyond.
fn axis_end(runs: &[RunSummary]) -> f64 {
    let ends = runs
        .iter()
        .filter_map(|run| run.metrics.as_ref())
        .map(|metrics| metrics.max_ms.min(4.0 * metrics.p99_ms));
    plot::round_end(ends.fold(0.0, f64::max), 5)
}

fn over_time(
    page: &mut Markup,
    id: &str,
    run: &RunSummary,
    metrics: &Metrics,
    top_ms: f64,
    several: bool,
) {
    let id = format!("{id}-times");
    let readouts = plot::round_slices(&run.intervals, MAX_SLICES);
    let chart = Timeline {
        points: &run.intervals,
        mean_ms: metrics.mean_ms,
        top_ms,
        readouts: &readouts,
    };
    page.raw("<figure class=\"card\"><figcaption><h3")
        .attr("id", &id)
        .raw(">Frame time over the run</h3><p>Lower is faster, and a flat line means even pacing.");
    if let Some(slice_s) = chart.slice_s() {
        page.raw(" The line is the median of ")
            .text(fixed(
                slice_s,
                plot::decimals(plot::round_step(slice_s, 10)),
            ))
            .raw(" s of frames, and the band reaches from the fastest to the slowest of them.");
    }
    if several {
        page.raw(" All runs share one scale.");
    }
    page.raw("</p></figcaption>\n<ul class=\"legend\">").raw(
        r#"<li><svg viewBox="0 0 20 12" aria-hidden="true"><path class="line" d="M1 6h18"/></svg>"#,
    );
    if chart.slice_s().is_some() {
        page.raw(r#"Typical frame</li><li><svg viewBox="0 0 20 12" aria-hidden="true"><path class="band" d="M1 1h18v10H1z"/></svg>Fastest to slowest frame</li>"#);
    } else {
        page.raw("Every frame</li>");
    }
    page.raw(r#"<li><svg viewBox="0 0 20 12" aria-hidden="true"><path class="reference" d="M0 6h20"/></svg>Mean of the run</li></ul>"#)
        .raw("\n");
    let description = format!(
        "Line chart of {} times over the run. The mean is {} ms, 99% of frames stay within {} ms, \
         and the slowest takes {} ms.",
        amount(run.intervals.len(), "frame"),
        fixed(metrics.mean_ms, 2),
        fixed(metrics.p99_ms, 2),
        fixed(metrics.max_ms, 2)
    );
    plotted(
        page,
        "Frame time over the run",
        chart::frame_times(&id, &description, &chart),
    );
    let beyond = chart.beyond();
    if beyond > 0 {
        page.raw("<p>")
            .text(amount(beyond, "frame"))
            .raw(" took longer than the axis shows. Triangles above the chart mark the place, and ")
            .raw("the slowest frame took ")
            .text(fixed(metrics.max_ms, 1))
            .raw(" ms.</p>\n");
    }
    let row = |slice: &Slice| {
        vec![
            Cell::Text(chart::stretch(slice)),
            Cell::Number(count(slice.frames)),
            Cell::Number(fixed(slice.typical, 2)),
            Cell::Number(fixed(slice.fastest, 2)),
            Cell::Number(fixed(slice.slowest, 2)),
        ]
    };
    page.raw("<details><summary>Show as a table</summary>");
    table(
        page,
        "Frame times in each stretch of the run",
        &["Time", "Frames", "Typical ms", "Fastest ms", "Slowest ms"],
        readouts.iter().map(row),
    );
    page.raw("</details></figure>\n");
}

fn spread(page: &mut Markup, id: &str, run: &RunSummary, metrics: &Metrics) {
    let Some(histogram) = Histogram::of(&run.intervals, metrics) else {
        return;
    };
    let id = format!("{id}-spread");
    let frames = histogram.frames();
    let width = fixed(histogram.width_ms, plot::decimals(histogram.width_ms));
    page.raw("<figure class=\"card\"><figcaption><h3")
        .attr("id", &id)
        .raw(">Distribution of frame times</h3><p>The share of frames for every ")
        .text(&width)
        .raw(" ms. One narrow peak means even pacing. Two peaks mean that short and long frames ")
        .raw("take turns.");
    if histogram.slower > 0 {
        page.raw(" The last bar holds all frames of ")
            .text(fixed(
                histogram.end_ms(),
                plot::decimals(histogram.width_ms),
            ))
            .raw(" ms or more.");
    }
    page.raw("</p></figcaption>\n");
    let bins = histogram.bins.iter().copied().enumerate();
    let (bin, most) = bins
        .rev()
        .max_by_key(|(_, count)| *count)
        .unwrap_or_default();
    let description = format!(
        "Bar chart with the shares of {} by frame time. Most often a frame took {}, which are {} \
         of all frames.",
        amount(frames, "frame"),
        chart::step(&histogram, bin),
        share(most, frames)
    );
    plotted(
        page,
        "Distribution of frame times",
        chart::distribution(
            &id,
            &description,
            &histogram,
            (metrics.mean_ms, metrics.p99_ms),
        ),
    );
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    for (bin, held) in histogram.bins.iter().copied().enumerate() {
        if held > 0 {
            rows.push(vec![
                Cell::Text(chart::step(&histogram, bin)),
                Cell::Number(count(held)),
                Cell::Number(share(held, frames)),
            ]);
        }
    }
    if histogram.slower > 0 {
        rows.push(vec![
            Cell::Text("Slower".to_owned()),
            Cell::Number(count(histogram.slower)),
            Cell::Number(share(histogram.slower, frames)),
        ]);
    }
    page.raw("<details><summary>Show as a table</summary>");
    table(
        page,
        "Share of frames by frame time",
        &["Frame time", "Frames", "Share"],
        rows,
    );
    page.raw("</details></figure>\n");
}

/// A chart that scrolls on its own where the page is too narrow for it.
fn plotted(page: &mut Markup, name: &'static str, chart: Markup) {
    page.raw("<div class=\"scroll\" tabindex=\"0\" role=\"group\"")
        .attr("aria-label", name)
        .raw(">")
        .append(chart)
        .raw("</div>\n");
}

/// Every result of a run.
fn statistics(page: &mut Markup, run: &RunSummary, metrics: &Metrics) {
    let ms = |value: f64| format!("{} ms", fixed(value, 2));
    let fps = |value: f64| format!("{} FPS", fixed(value, 1));
    let per_10w = format!(
        "For 10 W of GPU power ({})",
        run.power_sensor().unwrap_or_default()
    );
    let mut rates = vec![
        ("Average", fps(metrics.avg_fps)),
        ("P1", fps(metrics.p1_fps)),
        ("P0.1", fps(metrics.p01_fps)),
        ("1% low average", fps(metrics.low1_fps)),
        ("0.1% low average", fps(metrics.low01_fps)),
    ];
    if let Some(efficiency) = run.fps_per_10w {
        rates.push((&per_10w, format!("{} FPS", fixed(efficiency, 2))));
    }
    let times = vec![
        ("Mean", ms(metrics.mean_ms)),
        ("P99", ms(metrics.p99_ms)),
        ("P99.9", ms(metrics.p999_ms)),
        ("Fastest frame", ms(metrics.min_ms)),
        ("Slowest frame", ms(metrics.max_ms)),
        ("Standard deviation", ms(metrics.stddev_ms)),
    ];
    let frames = vec![
        ("Stutters", count(metrics.stutter_count)),
        ("Stutter time", ms(metrics.stutter_ms)),
        ("Stutter share of time", percent(metrics.stutter_pct)),
        ("Valid intervals", count(metrics.valid)),
        ("Missing intervals", count(metrics.missing)),
        (
            "Frames marked as dropped",
            run.dropped.map_or_else(|| NONE.to_owned(), count),
        ),
    ];
    page.raw("<div class=\"card columns\">");
    for (caption, value, rows) in [
        ("Frame rate", "Rate", rates),
        ("Frame time", "Time", times),
        ("Stutter and coverage", "Value", frames),
    ] {
        let rows = rows.into_iter().map(|(name, value)| {
            let name = Cell::Text(name.to_owned());
            vec![name, Cell::Number(value)]
        });
        table(page, caption, &["Measure", value], rows);
    }
    page.raw("</div>\n");
}

/// The other measurements that came with the frames.
fn readings(page: &mut Markup, run: &RunSummary) {
    if run.readings.is_empty() {
        return;
    }
    let rows = run.readings.iter().map(|reading| {
        let mut row = vec![Cell::Text(reading.name.to_owned())];
        row.extend(values(&reading.stats, 2));
        row
    });
    page.raw("<div class=\"card\">");
    table(
        page,
        "Other measurements per frame, in ms",
        &[
            "Measurement",
            "Mean",
            "Lowest",
            "P95",
            "Highest",
            "Frames with a value",
            "Without",
        ],
        rows,
    );
    page.raw("</div>\n");
}

/// Mean, lowest value, P95 and highest value, then how many samples have a value and how many not.
fn values(stats: &Stats, decimals: usize) -> impl Iterator<Item = Cell> {
    let numbers = [stats.mean, stats.min, stats.p95, stats.max];
    let numbers = numbers.map(|value| fixed(value.unwrap_or(f64::NAN), decimals));
    let counts = [stats.valid, stats.missing].map(count);
    numbers.into_iter().chain(counts).map(Cell::Number)
}

fn sensors(page: &mut Markup, run: &RunSummary) {
    if run.sensors.is_empty() {
        return;
    }
    let row = |sensor: &Sensor| {
        let Stats { min, max, .. } = sensor.stats;
        let largest = min.unwrap_or(0.0).abs().max(max.unwrap_or(0.0).abs());
        let mut row = vec![
            Cell::Text(sensor.name.clone()),
            Cell::Text(sensor.kind.clone()),
            Cell::Text(sensor.unit.clone()),
        ];
        row.extend(values(&sensor.stats, decimals_for(largest)));
        let coverage = sensor
            .coverage
            .map(|part| format!("{}%", fixed(100.0 * part, 0)));
        row.push(Cell::Number(coverage.unwrap_or_else(|| NONE.to_owned())));
        let trend = min.zip(max);
        let trend = trend.and_then(|range| chart::trend(&sensor.trend, range));
        row.push(Cell::Piece(trend.unwrap_or_default()));
        row
    };
    page.raw("<div class=\"card\">");
    table(
        page,
        "Sensors",
        &[
            "Sensor", "Type", "Unit", "Mean", "Lowest", "P95", "Highest", "Readings", "Missing",
            "Coverage", "Trend",
        ],
        run.sensors.iter().map(row),
    );
    page.raw(
        "<p>Means and percentiles are taken over time. The trend runs from the lowest to the ",
    )
    .raw("highest value of each sensor, so its height does not compare between sensors.</p>")
    .raw("</div>\n");
}

/// What a reader has to know about the frames behind the results.
fn quality(run: &RunSummary, source: &Source) -> Vec<String> {
    let mut notes = Vec::new();
    if run.synthetic {
        notes.push("Synthetic run. These values come from an example or simulation.".to_owned());
    }
    if run.edits > 0 {
        notes.push(
            "The run was edited. It is a part of a longer recording, and its time starts anew."
                .to_owned(),
        );
    }
    if run.frames == 0 {
        notes.push("The run has no frames.".to_owned());
    }
    // Without a single valid interval there are no metrics that count the others.
    let missing = run.metrics.as_ref();
    let missing = missing.map_or(run.frames, |metrics| metrics.missing);
    if missing > 0 {
        notes.push(format!(
            "{} without a valid {}, left out and not filled in.",
            amount(missing, "frame"),
            source.interval
        ));
    }
    let (gaps, seconds) = run.gaps;
    if gaps > 0 {
        notes.push(format!(
            "{} without a valid frame, {} s in all, left open in the chart.",
            amount(gaps, "gap"),
            fixed(seconds, 1)
        ));
    }
    if run.out_of_order > 0 {
        notes.push(format!(
            "{} with an earlier time than the one before. The chart shows frames in order of time.",
            amount(run.out_of_order, "frame")
        ));
    }
    if let Some(dropped) = run.dropped
        && dropped > 0
    {
        notes.push(format!(
            "{} marked as dropped. A dropped frame never reaches the screen.",
            amount(dropped, "frame")
        ));
    }
    if run.unlabelled {
        notes.push(
            "The record does not tell generated frames from others, so this is present timing."
                .to_owned(),
        );
    }
    notes.extend(generation(run));
    if let Some(presents) = run.burst {
        notes.push(format!(
            "Presents come in bursts of about {}, as with frame generation. Present timing then \
             counts the pauses between bursts as stutter. Display timing suits such a run better.",
            fixed(presents, 1)
        ));
    }
    if notes.is_empty() {
        notes.push(match run.dropped {
            Some(_) => "No missing intervals or gaps. No drop flags were set. Some recorders leave these flags clear even when frames are dropped.".to_owned(),
            None => "No missing intervals and no gaps. The record does not say whether frames \
                     were dropped."
                .to_owned(),
        });
    }
    notes
}

/// What the record says about generated frames, and what that means for the results.
fn generation(run: &RunSummary) -> Option<String> {
    let found = match (run.generated, run.pattern.peak_reported_multiplier) {
        (Some(frames @ 1..), _) => format!(
            "Labelled as generated: {} of {} ({}).",
            count(frames),
            amount(run.frames, "frame"),
            share(frames, run.frames)
        ),
        (_, Some(multiplier)) => format!(
            "The log reports up to {}× frame generation, but not which frames were generated.",
            fixed(multiplier, 1)
        ),
        // With present timing, the next note says more about them.
        _ if run.burst.is_none() => format!(
            "Presents come in bursts of about {}, as with frame generation.",
            fixed(run.pattern.estimated_presents_per_burst?, 1)
        ),
        _ => return None,
    };
    let meaning = match run.timing {
        Timing::Application => "These results leave generated frames out.",
        Timing::Present | Timing::Display => {
            "Generated frames count like all others here, so the program itself rendered fewer."
        }
    };
    Some(format!("{found} {meaning}"))
}

/// What the numbers mean.
fn define(page: &mut Markup, source: &Source) {
    page.raw("<section id=\"definitions\" aria-labelledby=\"definitions-title\">\n")
        .raw("<h2 id=\"definitions-title\">What the numbers mean</h2>\n")
        .raw("<dl class=\"definitions\"><dt>Frame time</dt><dd>Here the ")
        .raw(source.interval)
        .raw(". ")
        .raw(source.meaning)
        .raw("</dd>")
        .raw("<dt>Average FPS</dt><dd>Frames divided by the time they took.</dd>")
        .raw("<dt>P1, P0.1</dt><dd>The frame rate that 1% or 0.1% of the frames stay below. It is ")
        .raw("a percentile of the rates of single frames, so it is not 1000 divided by the P99 ")
        .raw("frame time.</dd>")
        .raw("<dt>1% low, 0.1% low average</dt><dd>1000 divided by the mean frame time of the ")
        .raw("slowest 1% or 0.1% of the frames.</dd>")
        .raw("<dt>P99, P99.9 frame time</dt><dd>99% or 99.9% of the frames take no longer than ")
        .raw("this.</dd>")
        .raw("<dt>Standard deviation</dt><dd>How far frame times typically lie from their mean.")
        .raw("</dd>")
        .raw("<dt>Stutter</dt><dd>A frame that takes more than ")
        .text(StutterRule::default().factor)
        .raw(" times the moving average of the frames up to it. The share is one of time, not of ")
        .raw("frames.</dd>")
        .raw("<dt>Typical frame</dt><dd>The median of the frames in a stretch of time.</dd>")
        .raw("<dt>Gap</dt><dd>Time in which no valid frame was recorded. A long frame is no gap.")
        .raw("</dd>")
        .raw("<dt>Generated frames</dt><dd>Known from the labels in the record alone. PresentMon ")
        .raw("labels what a runtime or driver reports. Frames of DLSS frame generation usually read ")
        .raw("as application frames.</dd>")
        .raw(
            "<dt>P95 of a sensor</dt><dd>The value that was not exceeded for 95% of the time.</dd>",
        )
        .raw("<dt>Coverage of a sensor</dt><dd>The part of the run for which it has readings.")
        .raw("</dd></dl>\n</section>\n");
}

/// What was left out of the report.
fn disclose(page: &mut Markup, summary: &Summary) {
    page.raw("<section id=\"privacy\" aria-labelledby=\"privacy-title\">\n")
        .raw("<h2 id=\"privacy-title\">What this file leaves out</h2>\n")
        .raw("<p>This is a summary for sharing. A record can also have the following, none of which ")
        .raw("is in this file:</p>\n<ul class=\"notes\">");
    for item in summary.left_out() {
        page.raw("<li>").raw(item).raw("</li>");
    }
    page.raw("</ul>\n<p>").raw(if summary.has_labels {
        "The title and the names of programs, devices and sensors are shown without folders, \
         addresses and serial numbers. A title can say anything, though, so read it before you \
         share the file."
    } else {
        "Names, hardware and the date can be included when a report is made. This one was made \
         without them, so its sensors only have numbers."
    });
    page.raw("</p>\n");
    if summary.import_notes > 0 {
        page.raw("<p>RustCapX left ")
            .text(amount(summary.import_notes, "note"))
            .raw(" when it opened the record. Open it there to read them.</p>\n");
    }
    page.raw("</section>\n");
}

/// What a cell of a table holds.
enum Cell {
    Text(String),
    Number(String),
    Piece(Markup),
}

/// A table that scrolls on its own, also by keyboard. The first cell of a row is its heading, and a
/// column stands on the left if its first cell is text.
fn table(
    page: &mut Markup,
    caption: &'static str,
    titles: &[&'static str],
    rows: impl IntoIterator<Item = Vec<Cell>>,
) {
    let rows: Vec<Vec<Cell>> = rows.into_iter().collect();
    let first = rows.first();
    let is_text = |column: usize| {
        let cell = first.and_then(|row| row.get(column));
        matches!(cell, Some(Cell::Text(_)))
    };
    page.raw("<div class=\"scroll\" tabindex=\"0\" role=\"group\"")
        .attr("aria-label", caption)
        .raw("><table><caption>")
        .raw(caption)
        .raw("</caption><thead><tr>");
    for (column, &title) in titles.iter().enumerate() {
        page.raw("<th scope=\"col\"")
            .raw(if is_text(column) {
                " class=\"text\">"
            } else {
                ">"
            })
            .raw(title)
            .raw("</th>");
    }
    page.raw("</tr></thead><tbody>");
    for row in rows {
        page.raw("<tr>");
        for (column, cell) in row.into_iter().enumerate() {
            let is_heading = column == 0;
            page.raw(match (&cell, is_heading) {
                (_, true) => "<th scope=\"row\">",
                (Cell::Text(_), false) => "<td class=\"text\">",
                _ => "<td>",
            });
            match cell {
                Cell::Text(text) | Cell::Number(text) => page.text(text),
                Cell::Piece(piece) => page.append(piece),
            };
            page.raw(if is_heading { "</th>" } else { "</td>" });
        }
        page.raw("</tr>");
    }
    page.raw("</tbody></table></div>\n");
}
