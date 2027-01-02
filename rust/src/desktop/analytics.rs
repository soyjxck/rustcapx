use super::{Desktop, Page, language::Language, list, records::*, ui::*};
use crate::{
    analysis,
    model::{Metrics, Timing, Window},
    plots, sensors,
};
use gpui::{Context, Div, div, prelude::*};
use std::{rc::Rc, sync::Arc};

#[path = "../curves.rs"]
pub mod curves;
#[path = "../report.rs"]
pub mod report;
#[path = "../synchronization.rs"]
pub mod synchronization;

mod delivery;
mod insights;
mod table;

pub(super) struct Comparison {
    keys: Vec<Selection>,
    language: Language,
    timing: Timing,
    metrics: Vec<(String, Option<Metrics>)>,
    fallback: usize,
    caution: usize,
}

#[derive(Default, Clone, Copy, Eq, PartialEq)]
enum CompareView {
    #[default]
    Summary,
    Budgets,
    Curves,
    Report,
}

#[derive(Default, Clone, Copy, Eq, PartialEq)]
enum AnalysisView {
    #[default]
    Pacing,
    Consistency,
    Insights,
    Sync,
}

#[derive(Default)]
pub(super) struct Charts {
    mode: CompareView,
    pub(super) budgets: super::budgets::Budgets,
    compare_revision: u64,
    run_revision: u64,
    curves: curves::Curves,
    report: report::Report,
    analysis_view: AnalysisView,
    fit_intervals: bool,
    hide_budget: bool,
    intervals: plots::Interactive,
    sensor_chart: plots::Interactive,
    choosing: Option<Chooser>,
    notes: bool,
    methods: bool,
    pub(super) spacing: super::spacing::Spacing,
    inspector: synchronization::Inspector,
    sensor_data: SensorCache,
    insights: Option<crate::insights::Report>,
}

#[derive(Default)]
struct SensorCache {
    track: Option<usize>,
    choosing: bool,
    smooth_s: f64,
    plotted_s: f64,
    series: Arc<[(f64, f64)]>,
    range: Option<crate::model::Window>,
    summaries: Vec<Option<sensors::SensorSummary>>,
}

impl Charts {
    pub fn reset_run(&mut self) {
        self.run_revision = self.run_revision.wrapping_add(1);
        self.choosing = None;
        self.notes = false;
        self.intervals = Default::default();
        self.sensor_chart = Default::default();
        self.sensor_data = SensorCache::default();
        self.insights = None;
        self.spacing = Default::default();
        self.fit_intervals = false;
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Chooser {
    Recording,
    Run,
}

pub(super) fn decimal(n: Option<f64>, decimals: usize) -> String {
    n.filter(|v| v.is_finite())
        .map_or_else(|| "—".into(), |n| format!("{n:.decimals$}"))
}
pub(super) fn wrap() -> Div {
    row().flex_wrap().gap(px(8.))
}
/// Cards or groups of values that stand side by side. They begin and end together, whatever they
/// hold.
pub(super) fn beside() -> Div {
    wrap().items_stretch()
}
pub(super) fn note(text: impl Into<String>, p: Palette) -> Div {
    label(text, 12., p.muted)
}
/// In a wide window the value stays beside its title.
pub(super) fn detail(title: impl Into<String>, value: impl Into<String>, p: Palette) -> Div {
    row()
        .max_w(px(560.))
        .gap(px(10.))
        .justify_between()
        .child(note(title, p))
        .child(label(value, 13., p.text))
}
/// Keep the help text with the value and unit. Comparing present times to CPU or GPU
/// time produces a percentage in Insights, while Analysis shows the duration in ms.
pub(super) fn stats(
    cells: [(&'static str, String, &'static str, &'static str); 4],
    lang: Language,
    p: Palette,
) -> Div {
    let [a, b, c, d] = cells.map(|(name, value, unit, hint)| {
        let summary = format!("{} {value} {unit}", lang.text(name));
        col()
            .flex_1()
            .min_w_0()
            .px(px(23.))
            .gap(px(3.))
            .border_l_1()
            .border_color(p.text.opacity(if p.dark { 0.42 } else { 0.32 }))
            .child(label(lang.text(name), 13., p.muted))
            .child(
                row()
                    .flex_wrap()
                    .gap(px(6.))
                    .items_baseline()
                    .child(label(value, 28., p.text).font_weight(gpui::FontWeight::SEMIBOLD))
                    .when(!unit.is_empty(), |row| row.child(label(unit, 16., p.muted))),
            )
            .id(name)
            .debug_selector(|| format!("metric-{name}"))
            .reads(gpui::Role::Group, summary)
            .aria_description(lang.text(hint))
            .tooltip(tip(lang.text(hint)))
    });
    // Wrap in pairs at narrow widths. Clip the leading divider on each row so
    // the two layouts share a single continuous glass surface.
    let pair = || div().flex().flex_1().min_w(px(334.)).items_stretch();
    glass::metrics(p).w_full().flex_none().py(px(12.)).child(
        div().overflow_hidden().child(
            div()
                .flex()
                .flex_wrap()
                .gap_y(px(16.))
                .ml(px(-1.))
                .child(pair().child(a).child(b))
                .child(pair().child(c).child(d)),
        ),
    )
}

fn timing_selector(timing: Timing, lang: Language, cx: &mut Context<Desktop>) -> Div {
    let p = colors(cx);
    let frost = if p.dark { p.text } else { p.panel };
    let mut choices = wrap()
        .gap(px(4.))
        .p(px(2.))
        .rounded(px(13.))
        .bg(frost.opacity(if p.dark { 0.05 } else { 0.22 }))
        .border_1()
        .border_color(frost.opacity(if p.dark { 0.12 } else { 0.58 }));
    for (t, hint) in [
        (
            Timing::Present,
            "Intervals between Present calls, including generated events when recorded.",
        ),
        (
            Timing::Display,
            "Measured display changes only. Availability depends on the capture source.",
        ),
        (
            Timing::Application,
            "Application timestamps where labels distinguish them. Otherwise uses present intervals.",
        ),
    ] {
        choices = choices.child(
            choice(
                timing_label(t),
                lang.text(timing_label(t)),
                t == timing,
                true,
                cx,
                move |s| s.prefs.timing = t,
            )
            .h(px(26.))
            .px(px(10.))
            .text_size(px(13.))
            .rounded(px(10.))
            .bg(frost.opacity(if p.dark { 0.04 } else { 0.42 }))
            .border_color(frost.opacity(if p.dark { 0.12 } else { 0.56 }))
            .when(t == timing, |b| {
                b.bg(frost.opacity(if p.dark { 0.12 } else { 0.72 }))
                    .border_color(frost.opacity(if p.dark { 0.24 } else { 0.94 }))
                    .text_color(p.rose)
            })
            .tooltip(tip(lang.text(hint))),
        );
    }
    wrap()
        .gap(px(13.))
        .child(label(lang.text("Timing"), 13., p.muted))
        .child(choices)
}

/// Leaves out the middle of a name where text is drawn without a layout. The end tells recordings
/// of one game apart.
pub(super) fn shorten(name: &str, start: usize, end: usize) -> String {
    let length = name.chars().count();
    if length <= start + end + 1 {
        return name.to_owned();
    }
    let first: String = name.chars().take(start).collect();
    let last: String = name.chars().skip(length - end).collect();
    format!("{first}…{last}")
}

fn source(a: &Analysis) -> Timing {
    if a.key.timing == Timing::Application && !a.separated {
        Timing::Present
    } else {
        a.key.timing
    }
}
const FALLBACK: &str =
    "This run cannot separate application and generated frames. Showing present intervals.";
const NO_INTERVALS: &str = "No usable intervals for this selection";
fn budget_label(a: &Analysis, lang: Language) -> String {
    lang.message(
        "{}  ·  {} ms target  ·  1 µs allowance",
        [
            lang.text(timing_label(source(a))).into(),
            format!("{:.3}", 1000. / a.key.target),
        ],
    )
}
impl Desktop {
    /// Open the diagnostics for the selected run without starting a capture.
    pub fn show_insights(&mut self) {
        self.select_page(Page::Analysis);
        self.charts.analysis_view = AnalysisView::Insights;
    }

    /// Open the per-present inspector without activating a recording source.
    pub fn show_sync(&mut self) {
        self.select_page(Page::Analysis);
        self.charts.analysis_view = AnalysisView::Sync;
    }
    /// Show the recorded delivery pattern and compare it with a reference period.
    pub fn show_consistency(&mut self) {
        self.select_page(Page::Analysis);
        self.charts.analysis_view = AnalysisView::Consistency;
    }
    /// Open the graphs of the current record or pinned runs.
    pub fn show_graphs(&mut self) {
        self.select_page(Page::Compare);
        self.charts.mode = CompareView::Curves;
    }
    /// Compare the same reference period across selected runs.
    pub fn show_budgets(&mut self) {
        self.select_page(Page::Compare);
        self.charts.mode = CompareView::Budgets;
    }

    /// Set the reference used in analysis and comparisons for this session.
    pub fn set_reference_fps(&mut self, fps: f64) -> anyhow::Result<()> {
        anyhow::ensure!((1.0..=1000.0).contains(&fps), "Choose 1 to 1000 FPS");
        self.prefs.target = fps;
        Ok(())
    }
    /// Open the aggregation and outlier report.
    pub fn show_report(&mut self) {
        self.select_page(Page::Compare);
        self.charts.mode = CompareView::Report;
    }

    pub(super) fn run_select(&mut self, cx: &mut Context<Self>) -> Div {
        let p = colors(cx);
        let lang = self.prefs.language;
        let record = self.selected();
        let run = &record.data.runs[self.current.run];
        let pinned = self.pins.contains(&self.current);
        let names = record_names(&self.records, lang);
        let runs = run_labels(&record.data);
        let place = self.records.iter().position(|r| r.id == record.id);
        let mut picker = wrap();
        for (id, mode, title) in [
            (
                "choose-record",
                Chooser::Recording,
                &names[place.expect("selection refers to an open record")],
            ),
            ("choose-run", Chooser::Run, &runs[self.current.run]),
        ] {
            let open = self.charts.choosing == Some(mode);
            picker = picker.child(
                list::named(id, title, open, true, cx, move |s| {
                    s.charts.choosing = (!open).then_some(mode)
                })
                .aria_expanded(open)
                .child(
                    icon(
                        if open { "\u{e70e}" } else { "\u{e70d}" },
                        11.,
                        if open { p.on_selected } else { p.text },
                    )
                    .flex_none()
                    .ml(px(12.)),
                )
                .tooltip(super::library::library_tip(title.clone(), p))
                // Both of them and the next button fit side by side in the smallest window.
                .max_w(gpui::relative(0.42)),
            );
        }
        picker = picker.child(latch(
            "pin-current",
            if pinned {
                lang.text("Pinned")
            } else {
                lang.text("+ Compare")
            },
            pinned,
            true,
            cx,
            |s| s.pin(s.current),
        ));
        // The short English example title already includes its synthetic marker.
        // Keep the explicit warning for imports with truncated names and other locales.
        if run.is_synthetic() && (!record.example || lang != Language::English) {
            picker = picker.child(label(lang.text("Synthetic"), 12., p.gold));
        }
        if record.unsaved {
            picker = picker.child(label(lang.text("Unsaved"), 12., p.blue));
        }
        let warnings = &record.data.warnings;
        if !warnings.is_empty() {
            let title = if warnings.len() == 1 {
                lang.text("1 import note").to_string()
            } else {
                lang.message("{} import notes", [warnings.len().to_string()])
            };
            picker = picker.child(fold("record-notes", title, self.charts.notes, cx, |s| {
                s.charts.notes = !s.charts.notes
            }));
        }
        let mut head = col().gap(px(7.)).child(picker);
        if let Some(which) = self.charts.choosing {
            head = head.child(self.choices(which, names, runs, cx));
        }
        if self.charts.notes {
            for warning in warnings.iter().take(12) {
                head = head.child(label(warning, 12., p.gold));
            }
        }
        head
    }

    /// The recordings that are open or the runs of the current one.
    fn choices(
        &self,
        which: Chooser,
        names: Vec<String>,
        runs: Vec<String>,
        cx: &mut Context<Self>,
    ) -> list::List {
        let lang = self.prefs.language;
        let (title, choices): (_, Vec<(Selection, String, String)>) = match which {
            Chooser::Recording => {
                let records = self.records.iter().zip(names).rev().map(|(r, mut name)| {
                    let selection = Selection {
                        record: r.id,
                        run: primary(&r.data),
                    };
                    let mut tip = name.clone();
                    if let Some(path) = &r.path {
                        tip.push_str(&format!("\n{}", path.display()));
                    }
                    if r.example {
                        name.push_str(lang.text("  ·  Includes synthetic data"));
                    }
                    (selection, name, tip)
                });
                ("Recordings", records.collect())
            }
            Chooser::Run => {
                let runs = runs.into_iter().enumerate().map(|(run, label)| {
                    let selection = Selection {
                        run,
                        ..self.current
                    };
                    (selection, label.clone(), label)
                });
                ("Runs", runs.collect())
            }
        };
        let current = move |choice: &Selection, app: &Self| {
            choice.record == app.current.record
                && (which == Chooser::Recording || choice.run == app.current.run)
        };
        let at = choices
            .iter()
            .position(|(choice, ..)| current(choice, self));
        let choices: Rc<[_]> = choices.into();
        let picked = choices.clone();
        let pick = Rc::new(move |app: &mut Self, index: usize| {
            app.charts.choosing = None;
            app.select(picked[index].0);
        });
        let by_key = pick.clone();
        list::list(
            ("analysis-choices", which as usize),
            lang.text(title),
            choices.len(),
            (list::CHOICE, 7),
            cx,
            move |app, index, _, cx| {
                let (choice, name, tip) = choices.get(index)?;
                let (active, pick) = (current(choice, app), pick.clone());
                let act = move |app: &mut Self| pick(app, index);
                Some(list::choice(
                    index,
                    name,
                    tip.clone(),
                    active,
                    true,
                    cx,
                    act,
                ))
            },
        )
        .at(at.unwrap_or(0))
        .popup()
        .on_key("enter", move |app, index| by_key(app, index))
        .on_key("escape", |app, _| app.charts.choosing = None)
    }

    fn range_bar(&self, cx: &mut Context<Self>) -> Div {
        let Some(w) = self.range else { return div() };
        let lang = self.prefs.language;
        let mut bar = wrap().child(label(
            format!(
                "{:.3} – {:.3} s   ·   {:.3} s",
                w.start_s,
                w.end_s,
                w.end_s - w.start_s
            ),
            13.,
            colors(cx).accent,
        ));
        for (exclude, title) in [(false, "Keep selection"), (true, "Exclude selection")] {
            let help = lang.text(if exclude {
                "Open a copy without the selected interval. The original stays unchanged."
            } else {
                "Open a copy of just the selected interval. The original stays unchanged."
            });
            bar = bar.child(
                button(title, lang.text(title), false, true, cx, move |s| {
                    s.jobs.push(Job::Cut(
                        s.selected().data.clone(),
                        s.current.run,
                        w,
                        exclude,
                    ))
                })
                .aria_description(help)
                .tooltip(tip(help)),
            );
        }
        bar.child(button(
            "range-clear",
            lang.text("Clear"),
            false,
            true,
            cx,
            |s| s.range = None,
        ))
    }
    pub(super) fn focus_pacing(&mut self, w: Window) {
        self.charts.analysis_view = AnalysisView::Pacing;
        self.range = Some(w);
        self.scroll_to_top();
    }
    pub(super) fn analysis_page(&mut self, cx: &mut Context<Self>) -> Div {
        let p = colors(cx);
        let lang = self.prefs.language;
        let mut page = col().gap(px(14.)).child(self.run_select(cx));
        let session = Arc::clone(&self.selected().data);
        let run = &session.runs[self.current.run];
        let mut tabs = wrap().gap(px(10.));
        for (mode, title) in [
            (AnalysisView::Pacing, "Pacing"),
            (AnalysisView::Consistency, "Consistency"),
            (AnalysisView::Sync, "Sync & latency"),
            (AnalysisView::Insights, "Insights"),
        ] {
            tabs = tabs.child(tab(
                title,
                lang.text(title),
                mode == self.charts.analysis_view,
                true,
                cx,
                move |s| s.charts.analysis_view = mode,
            ));
        }
        if matches!(
            self.charts.analysis_view,
            AnalysisView::Pacing | AnalysisView::Consistency
        ) {
            tabs = if self.simulated_pair() {
                tabs.child(label(lang.text("Simulated · Present"), 12., p.blue))
            } else {
                tabs.child(timing_selector(self.prefs.timing, lang, cx))
            };
        }
        let duration = run
            .frames
            .first()
            .zip(run.frames.last())
            .map(|(f, l)| l.time_s - f.time_s);
        page = page.child(tabs.child(label(
            lang.message(
                "{} rows  ·  {} s",
                [run.frames.len().to_string(), decimal(duration, 2)],
            ),
            13.,
            p.muted,
        )));
        if self.charts.analysis_view == AnalysisView::Insights {
            let report = self
                .charts
                .insights
                .get_or_insert_with(|| crate::insights::report(run));
            return page.child(insights::show(report, lang, self.charts.methods, cx));
        }
        if self.range.is_some() {
            page = page.child(self.range_bar(cx));
        }
        if self.charts.analysis_view == AnalysisView::Sync {
            return page.child(synchronization::show(
                &mut self.charts.inspector,
                run,
                self.range,
                self.charts.run_revision,
                lang,
                cx,
            ));
        }
        let key = AnalysisKey {
            selection: self.current,
            timing: self.selected_timing(),
            range: self.range,
            target: self.prefs.target,
        };
        if self.analysis.as_ref().is_none_or(|a| a.key != key) {
            self.analysis = Some(Analysis::for_run(key, run, self.analysis.as_ref()));
        }
        let a = self.analysis.as_ref().expect("analysis initialized above");

        if source(a) != key.timing {
            page = page.child(label(lang.text(FALLBACK), 13., p.gold));
        }
        if source(a) == Timing::Present && a.pattern.caution() {
            let mut warning = wrap()
                .child(label(a.pattern.reason(), 13., p.gold))
                .child(note(
                    lang.text("Present timing can overstate visible stutter."),
                    p,
                ));
            warning = if a.pattern.display_intervals > 0 {
                warning.child(button(
                    "switch-display",
                    lang.text("Use display timing"),
                    false,
                    true,
                    cx,
                    |s| s.prefs.timing = Timing::Display,
                ))
            } else {
                warning.child(note(
                    lang.text("No display intervals were measured here."),
                    p,
                ))
            };
            page = page.child(warning);
        }
        let Some(m) = &a.metrics else {
            return page.child(delivery::show(a, run, lang, p)).child(
                card(p)
                    .child(heading(lang.text(NO_INTERVALS), p))
                    .child(note(
                        lang.text("Check the time range and timing source."),
                        p,
                    ))
                    .child(button(
                        "all-presents",
                        lang.text("Show all presents"),
                        false,
                        true,
                        cx,
                        |s| {
                            s.prefs.timing = Timing::Present;
                            s.range = None;
                        },
                    )),
            );
        };
        if self.charts.analysis_view == AnalysisView::Consistency {
            return page.child(self.charts.spacing.show(a, lang, cx));
        }
        if let Some(warning) = m.sample_warning() {
            page = page.child(label(lang.text(warning), 13., p.gold));
        }
        page = page.child(stats(
            [
                ("Average FPS", decimal(Some(m.avg_fps), 1), "fps", "Valid intervals divided by their total duration in seconds."),
                ("P1 FPS", decimal(Some(m.p1_fps), 1), "fps", "First percentile of frame rates. The 1% low average instead uses the slowest 1% of intervals."),
                ("P99 frame time", decimal(Some(m.p99_ms), 2), "ms", "99th percentile of interval lengths. Longer intervals mean slower frames."),
                ("Stutter time", decimal(Some(m.stutter_pct), 2), "%", "Share of measured time in stuttering intervals"),
            ],
            lang,
            p,
        ));
        let controls = wrap()
            .gap(px(12.))
            .child(label(lang.text("Frame times"), 20., p.text).font_weight(gpui::FontWeight::SEMIBOLD))
            .child(label(lang.text(timing_label(source(a))), 12., p.accent))
            .child(note(lang.text("Drag to select  ·  Double-click to reset"), p))
            .child(latch(
                "budget-line",
                lang.message("Budget  {} ms", [format!("{:.2}",1000. / key.target)]),
                !self.charts.hide_budget,
                true,
                cx,
                |s| s.charts.hide_budget = !s.charts.hide_budget,
            ).tooltip(tip(lang.text("Show the interval at the target FPS as a horizontal line. This does not limit the game."))))
            .child(latch(
                "fit-y",
                lang.text("Fit Y"),
                self.charts.fit_intervals,
                true,
                cx,
                |s| s.charts.fit_intervals = !s.charts.fit_intervals,
            ).tooltip(tip(lang.text("Fit the vertical scale to the selected frame times."))))
            .child(self.range_controls(cx));
        let chart = plots::frame_times(
            &mut self.charts.intervals,
            a.samples.clone(),
            self.range,
            (!self.charts.hide_budget).then_some((1000. / key.target, p.red)),
            self.charts.fit_intervals,
            cx,
            |s, range| s.range = range,
        );
        let mut summary = wrap().child(label(
            lang.message(
                "{} valid intervals   ·   Mean {} ms   ·   Max {} ms",
                [
                    m.valid.to_string(),
                    format!("{:.2}", m.mean_ms),
                    format!("{:.2}", m.max_ms),
                ],
            ),
            13.,
            p.muted,
        ));
        if m.missing > 0 {
            summary = summary.child(label(
                lang.message("{} unavailable", [m.missing.to_string()]),
                12.,
                p.gold,
            ));
        }
        page = page
            .child(
                card(p)
                    .px(px(18.))
                    .py(px(12.))
                    .gap(px(8.))
                    .child(controls)
                    .child(chart)
                    .child(summary.mt(px(4.))),
            )
            .child(delivery::show(a, run, lang, p));
        let mut distribution = card(p)
            .min_w(px(290.))
            .flex_1()
            .child(heading(lang.text("Distribution"), p))
            .child(plots::distribution(&a.bins, a.slower, p.blue, 168.));
        if a.slower > 0
            && let Some((_, end_ms, _)) = a.bins.last()
        {
            distribution = distribution.child(note(
                lang.message(
                    "Slower: {} of {} intervals, {} ms or longer",
                    [
                        a.slower.to_string(),
                        m.valid.to_string(),
                        decimal(Some(*end_ms), 2),
                    ],
                ),
                p,
            ));
        }
        page = page.child(
            beside().mt(px(18.)).child(distribution).child(
                card(p)
                    .min_w(px(240.))
                    .flex_1()
                    .child(heading(lang.text("Pacing details"), p))
                    .child(detail(
                        lang.text("1% low average"),
                        format!("{:.1} fps", m.low1_fps),
                        p,
                    ))
                    .child(detail(
                        lang.text("0.1% low average"),
                        format!("{:.1} fps", m.low01_fps),
                        p,
                    ))
                    .child(detail(
                        lang.text("P99.9 frame time"),
                        format!("{:.2} ms", m.p999_ms),
                        p,
                    ))
                    .child(detail(
                        lang.text("Standard deviation"),
                        format!("{:.2} ms", m.stddev_ms),
                        p,
                    ))
                    .child(detail(
                        lang.text("Stutter count"),
                        m.stutter_count.to_string(),
                        p,
                    )),
            ),
        );
        let mut budget = card(p)
            .child(heading(lang.text("Frame budget"), p))
            .child(super::spacing::reference(key.target, lang, cx))
            .child(note(budget_label(a, lang), p));
        let stat = |name: &'static str, v, unit: &str| {
            let row = detail(lang.text(name), format!("{} {unit}", decimal(v, 2)), p).id(name);
            let hint = match name {
                "CPU busy" => "Mean elapsed time from the start of CPU work to Present.",
                "GPU busy" => "Mean time the GPU spent working on each frame.",
                "GPU efficiency" => "Average FPS per 10 watts of measured graphics power.",
                "Mean frame-to-frame change" => {
                    "Mean absolute difference between adjacent intervals. Gaps break the sequence."
                }
                "Mean absolute error" => {
                    "Mean distance from the target interval. Early and late frames both count."
                }
                "Frames over budget" => "Share of intervals more than 1 µs above the target.",
                "Time over budget" => "Share of total time spent in over-budget intervals.",
                "Frames over by >10%" => "Share of intervals more than 10% above the target.",
                _ => return row,
            };
            row.tooltip(tip(lang.text(hint)))
        };
        if let Some(b) = &a.target {
            budget = budget.child(
                beside()
                    .gap_x(px(32.))
                    .child(
                        col()
                            .min_w(px(240.))
                            .flex_1()
                            .child(stat("Frames over budget", Some(b.over_pct), "%"))
                            .child(stat("Time over budget", Some(b.over_time_pct), "%"))
                            .child(stat("Frames over by >10%", Some(b.major_pct), "%")),
                    )
                    .child(
                        col()
                            .min_w(px(240.))
                            .flex_1()
                            .child(stat("Mean absolute error", Some(b.error_ms), "ms"))
                            .child(stat("Mean frame-to-frame change", b.step_ms, "ms"))
                            .child(stat("GPU efficiency", a.efficiency, "fps/10 W"))
                            .children(a.power_sensor.as_ref().map(|sensor| {
                                note(lang.message("Power from {}", [sensor.clone()]), p)
                            })),
                    ),
            );
        }
        let d = &a.diagnostics;
        let mut details = card(p)
            .child(heading(lang.text("Capture details"), p))
            .child(stat("CPU busy", d.cpu_busy_ms, "ms"))
            .child(stat("GPU busy", d.gpu_busy_ms, "ms"));
        for msg in d.insights().iter().take(4) {
            details = details.child(note(msg.to_string(), p));
        }
        for line in [&session.gpu, &session.cpu, &session.comment] {
            if !line.trim().is_empty() {
                details = details.child(note(line, p));
            }
        }
        page.child(budget).child(details)
    }

    pub(super) fn compare_page(&mut self, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let mut page = col().gap(px(14.));
        let mut controls = wrap();
        if self.pacer.comparing {
            controls = controls
                .child(label(lang.text("Simulated · Present"), 13., p.blue))
                .child(note(
                    lang.text("Comparing work alone with the paced result."),
                    p,
                ))
                .child(button(
                    "back-pacer",
                    lang.text("Back to pacer"),
                    false,
                    true,
                    cx,
                    |s| s.navigate(Page::Pacer),
                ))
                .child(button(
                    "stop-comparing",
                    lang.text("Return to normal comparison"),
                    false,
                    true,
                    cx,
                    |s| s.pacer.comparing = false,
                ));
        } else {
            controls = if self.pins.is_empty() && self.simulated_pair() {
                controls.child(label(lang.text("Simulated · Present"), 13., p.blue))
            } else {
                controls.child(timing_selector(self.prefs.timing, lang, cx))
            };
            controls = controls
                .child(button(
                    "combine-pins",
                    lang.text("Combine pinned"),
                    false,
                    self.pins.len() >= 2,
                    cx,
                    |s| {
                        let parts = s
                            .pins
                            .iter()
                            .filter_map(|k| s.find(k.record).map(|r| (Arc::clone(&r.data), k.run)))
                            .collect();
                        s.jobs.push(Job::Merge(parts));
                    },
                ))
                .child(button(
                    "clear-pins",
                    lang.text("Clear pins"),
                    false,
                    !self.pins.is_empty(),
                    cx,
                    |s| s.pins.clear(),
                ));
        }
        let use_record = self.pacer.comparing || self.pins.is_empty();
        let keys = if use_record {
            (0..self.selected().data.runs.len().min(32))
                .map(|run| Selection {
                    record: self.current.record,
                    run,
                })
                .collect()
        } else {
            self.pins.clone()
        };
        let timing = if self.pacer.comparing || use_record && self.simulated_pair() {
            Timing::Present
        } else {
            self.prefs.timing
        };
        if self
            .comparison
            .as_ref()
            .is_none_or(|c| c.keys != keys || c.timing != timing || c.language != lang)
        {
            self.charts.compare_revision = self.charts.compare_revision.wrapping_add(1);
            let mut fallback = 0;
            let mut caution = 0;
            let metrics = keys
                .iter()
                .zip(comparison_labels(&self.records, &keys, self.prefs.language))
                .filter_map(|(&s, name)| {
                    let run = self.find(s.record)?.data.runs.get(s.run)?;
                    let actual = analysis::effective_timing(run, timing);
                    fallback += usize::from(actual != timing);
                    if actual == Timing::Present
                        && analysis::presentation_pattern(run, None).caution()
                    {
                        caution += 1;
                    }
                    Some((name, analysis::analyze(run, timing, None)))
                })
                .collect();
            self.comparison = Some(Comparison {
                language: lang,
                keys: keys.clone(),
                timing,
                metrics,
                fallback,
                caution,
            });
        }

        let mut modes = wrap();
        for (mode, title) in [
            (CompareView::Summary, "Summary"),
            (CompareView::Budgets, "Frame pacing"),
            (CompareView::Curves, "Graphs"),
            (CompareView::Report, "Report & outliers"),
        ] {
            modes = modes.child(tab(
                title,
                lang.text(title),
                self.charts.mode == mode,
                true,
                cx,
                move |s| s.charts.mode = mode,
            ));
        }
        page = page.child(controls).child(modes);
        if use_record && self.selected().data.runs.len() > 32 {
            page = page.child(note(
                lang.text("Showing the first 32 runs. Pin others below."),
                p,
            ));
        }
        let c = self.comparison.as_ref().unwrap();
        if let Some(warning) = c
            .metrics
            .iter()
            .filter_map(|(_, m)| m.as_ref())
            .min_by_key(|m| m.valid)
            .and_then(Metrics::sample_warning)
        {
            page = page.child(label(
                lang.message("Shortest sample · {}", [lang.text(warning).to_string()]),
                13.,
                p.gold,
            ));
        }
        if c.caution > 0 {
            let warning = lang.message(
                "{} runs show bursts or frame generation. For visible stutter, compare measured display intervals.",
                [c.caution.to_string()],
            );
            page = page.child(label(warning, 13., p.gold));
        }
        if c.fallback > 0 && c.fallback == c.keys.len() {
            page = page.child(label(
                lang.text("All selected runs lack separate application timing. Values use present intervals."),
                13.,
                p.gold,
            ));
        }
        if c.fallback > 0 && c.fallback < c.keys.len() {
            let explanation = lang.message(
                "{} of {} runs lack separate application timing. Choose a common timing or change the selection below.",
                [c.fallback.to_string(),c.keys.len().to_string()]
            );
            let present = button(
                "common-present",
                lang.text("Use present timing"),
                false,
                true,
                cx,
                |s| s.prefs.timing = Timing::Present,
            );
            let display = button(
                "common-display",
                lang.text("Use display timing"),
                false,
                true,
                cx,
                |s| s.prefs.timing = Timing::Display,
            );
            page = page.child(
                card(p)
                    .child(heading(lang.text("Different timing sources"), p))
                    .child(note(explanation, p))
                    .child(wrap().child(present).child(display)),
            );
        } else if self.charts.mode != CompareView::Summary {
            let sources = keys
                .iter()
                .filter_map(|s| {
                    self.records
                        .iter()
                        .find(|r| r.id == s.record)
                        .map(|r| (Arc::clone(&r.data), s.run))
                })
                .collect::<Vec<_>>();
            let runs = sources
                .iter()
                .zip(&c.metrics)
                .map(|((data, idx), (label, _))| (label.as_str(), &data.runs[*idx]))
                .collect::<Vec<_>>();

            let revision = self.charts.compare_revision;
            page = page.child(match self.charts.mode {
                CompareView::Budgets => self.charts.budgets.show(
                    super::budgets::View {
                        sources: &sources,
                        lang,
                        metrics: &c.metrics,
                        timing,
                        revision,
                    },
                    self.prefs.target,
                    &mut self.jobs,
                    &keys,
                    cx,
                ),
                CompareView::Curves => {
                    curves::show(&mut self.charts.curves, &runs, timing, revision, lang, cx)
                }
                CompareView::Report => report::show(
                    &mut self.charts.report,
                    &runs,
                    timing,
                    revision,
                    &sources,
                    lang,
                    cx,
                ),
                CompareView::Summary => unreachable!(),
            });
        } else {
            let rows = c
                .metrics
                .iter()
                .filter_map(|(name, m)| m.as_ref().map(|v| (name.as_str(), v.avg_fps, v.p1_fps)))
                .collect::<Vec<_>>();
            page = page
                .child(
                    card(p)
                        .child(heading(lang.text("Average and P1 FPS"), p))
                        .child(note(
                            if use_record {
                                lang.text(
                                    "Current record · Choose pins below to compare across records.",
                                )
                            } else {
                                lang.text("Pinned runs · Full runs, one series per row.")
                            },
                            p,
                        ))
                        .child(if rows.is_empty() {
                            note(lang.text("No intervals in this timing mode."), p)
                        } else {
                            plots::comparison(&rows, p)
                        }),
                )
                .child(table::show(&c.metrics, lang, p));
        }
        let mut choices = list::column("compare-choices", 360.);
        let names = record_names(&self.records, self.prefs.language);
        let mut i = 0usize;
        for (r, name) in self.records.iter().zip(names).rev() {
            let mut title = wrap().child(label(&name, 14., p.text));
            if r.example {
                title = title.child(label(lang.text("Includes synthetic data"), 12., p.gold));
            }
            choices = choices.child(title);
            for (run_id, run) in run_labels(&r.data).into_iter().enumerate() {
                let sel = Selection {
                    record: r.id,
                    run: run_id,
                };
                let whole = format!("{name}\n{run}");
                let pinned = self.pins.contains(&sel);
                let mut item = wrap().child(
                    list::named(("compare-pin", i), &run, pinned, true, cx, move |s| {
                        s.pin(sel)
                    })
                    .aria_label(whole.clone())
                    .tooltip(super::library::library_tip(whole, p)),
                );
                if self.pins.iter().skip(1).any(|v| *v == sel) {
                    item = item.child(button(
                        ("baseline", i),
                        lang.text("Use as baseline"),
                        false,
                        true,
                        cx,
                        move |s| {
                            s.pacer.comparing = false;
                            s.pins.retain(|v| *v != sel);
                            s.pins.insert(0, sel);
                        },
                    ));
                }
                choices = choices.child(item);
                i += 1;
            }
        }
        page.child(
            card(p)
                .child(heading(lang.text("Select runs"), p))
                .child(choices),
        )
    }

    fn copy_sensor(&mut self, all: bool, cx: &mut Context<Self>) {
        let run = &self.selected().data.runs[self.current.run];
        let result = if all {
            crate::sensor_export::summary_tsv(&run.sensors, &self.charts.sensor_data.summaries)
        } else {
            let Some(track) = run.sensors.get(self.sensor_index) else {
                return;
            };
            let mut bytes = Vec::new();
            crate::sensor_export::samples(
                &mut bytes,
                std::slice::from_ref(track),
                self.range,
                b'\t',
            )
            .and_then(|_| Ok(String::from_utf8(bytes)?))
        };
        match result {
            Ok(tsv) => {
                cx.write_clipboard(
                    gpui::ClipboardKind::Standard,
                    gpui::ClipboardItem::new_string(tsv),
                );
                self.inform(
                    self.prefs
                        .language
                        .text("Copied sensor data as a tab-separated table."),
                );
            }
            Err(e) => self.fail(e),
        }
    }

    pub(super) fn sensors_page(&mut self, cx: &mut Context<Self>) -> Div {
        let lang = self.prefs.language;
        let p = colors(cx);
        let mut page = col().gap(px(14.)).child(self.run_select(cx));
        let session = Arc::clone(&self.selected().data);
        let run = &session.runs[self.current.run];
        if run.sensors.is_empty() {
            let text = lang.text(
                "Import a power log below or enable hardware sampling before your next capture.",
            );
            page = page.child(
                card(p)
                    .child(heading(lang.text("No sensor samples in this run"), p))
                    .child(note(text, p)),
            );
        } else {
            self.sensor_index = self.sensor_index.min(run.sensors.len() - 1);
            let mut controls = wrap();
            for (title, seconds) in [("Raw", 0.), ("1 s", 1.), ("5 s", 5.), ("10 s", 10.)] {
                controls = controls.child(choice(
                    title,
                    lang.text(title),
                    self.charts.sensor_data.smooth_s == seconds,
                    true,
                    cx,
                    move |s| s.charts.sensor_data.smooth_s = seconds,
                ));
            }
            let track = &run.sensors[self.sensor_index];
            let cached = &mut self.charts.sensor_data;
            if cached.track != Some(self.sensor_index) || cached.plotted_s != cached.smooth_s {
                cached.track = Some(self.sensor_index);
                cached.plotted_s = cached.smooth_s;
                let readings = if cached.smooth_s > 0. {
                    sensors::moving_average(track, cached.smooth_s)
                } else {
                    sensors::series(track)
                };
                cached.series = readings
                    .into_iter()
                    .map(|s| (s.time_s, s.value.unwrap_or(f64::NAN)))
                    .collect();
            }

            let title = format!("{}  ·  {}  {}", track.name, track.kind, track.unit);
            let choose = button(
                "change-track",
                lang.text("Change sensor  ▾"),
                cached.choosing,
                run.sensors.len() > 1,
                cx,
                |s| s.charts.sensor_data.choosing = !s.charts.sensor_data.choosing,
            )
            .aria_expanded(cached.choosing);
            let mut plot = card(p).child(wrap().child(heading(title, p)).child(choose));
            if cached.choosing {
                let pick = |s: &mut Self, index: usize| {
                    s.sensor_index = index;
                    s.charts.sensor_data.choosing = false;
                };
                let chooser = list::list(
                    "sensor-choices",
                    lang.text("Sensors"),
                    run.sensors.len(),
                    (list::CHOICE, 6),
                    cx,
                    move |s, index, _, cx| {
                        let t = s.selected().data.runs[s.current.run].sensors.get(index)?;
                        let name = format!("{}  ·  {}  {}  ·  {}", t.name, t.kind, t.unit, t.key);
                        let (active, tip) = (s.sensor_index == index, name.clone());
                        let act = move |s: &mut Self| pick(s, index);
                        Some(list::choice(index, &name, tip, active, true, cx, act))
                    },
                );
                plot = plot.child(
                    chooser
                        .at(self.sensor_index)
                        .popup()
                        .on_key("enter", pick)
                        .on_key("escape", |s, _| s.charts.sensor_data.choosing = false),
                );
            }
            plot = plot.child(controls.child(note(
                lang.text("Moving average · Gaps stay unfilled · Drag to select"),
                p,
            )));
            if cached.series.is_empty() {
                plot = plot.child(note(lang.text("No available readings."), p));
            } else {
                self.charts.sensor_chart.style(&track.unit, p.blue, 225.);
                plot = plot.child(self.charts.sensor_chart.show(
                    "sensor-chart",
                    cached.series.clone(),
                    self.range,
                    cx,
                    |s, range| s.range = range,
                ));
            }
            page = page.child(plot.child(note(&track.key, p)));
            if self.range.is_some() {
                page = page.child(self.range_bar(cx));
            }
            let cached = &mut self.charts.sensor_data;
            if cached.range != self.range || cached.summaries.len() != run.sensors.len() {
                cached.range = self.range;
                cached.summaries = crate::sensor_export::summarize(run, self.range);
            }
            let mut readings = card(p).child(
                wrap()
                    .child(heading(lang.text("Readings"), p))
                    .child(note(
                        if self.range.is_some() {
                            lang.text("Selected interval")
                        } else {
                            lang.text("Full run")
                        },
                        p,
                    ))
                    .child(note(
                        match run.sensors.len() {
                            1 => lang.text("1 sensor").to_owned(),
                            count => lang.message("{} sensors", [count.to_string()]),
                        },
                        p,
                    ))
                    .child(button_with_context(
                        "sensor-table",
                        lang.text("Copy table"),
                        false,
                        true,
                        cx,
                        |s, cx| s.copy_sensor(true, cx),
                    ))
                    .child(button_with_context(
                        "sensor-samples",
                        lang.text("Copy samples"),
                        false,
                        true,
                        cx,
                        |s, cx| s.copy_sensor(false, cx),
                    )),
            );
            if let Some(stats) = cached.summaries[self.sensor_index] {
                let mut text = lang.message(
                    "Coverage {}%  ·  Longest gap {} s",
                    [
                        format!("{:.1}", 100. * stats.coverage),
                        format!("{:.3}", stats.longest_gap_s),
                    ],
                );
                if let Some(energy) = stats.energy_j {
                    text.push_str(&lang.message("  ·  Energy {} J", [format!("{energy:.2}")]));
                }
                if let Some(limit) = stats.gpu_load_limit_pct {
                    text.push_str(&lang.message(
                        "  ·  GPU load ≥97% in {}% of valid readings",
                        [format!("{limit:.0}")],
                    ));
                }

                readings = readings.child(note(text, p));
            }
            page = page.child(readings.child(table::sensors(
                run.sensors.len(),
                self.sensor_index,
                lang,
                cx,
            )));
        }

        let offset = crate::desktop::input::commit_field(
            "log-offset",
            self.power_offset.to_string(),
            (lang.text("Offset (s)"), "0"),
            120.,
            cx,
            |s, v| {
                if let Some(offset) = s.typed_number(&v, -86400.0..=86400.) {
                    s.power_offset = offset;
                }
            },
        );
        let attach = button_with_context(
            "attach-csv",
            lang.text("Choose CSV…"),
            false,
            true,
            cx,
            |s, cx| {
                // The log belongs to the run that is open now, not to one that opens meanwhile.
                let (data, run) = (s.selected().data.clone(), s.current.run);
                let offset = s.power_offset;
                s.pick(crate::platform::Pick::Data, cx, move |s, path| {
                    s.jobs.push(Job::Attach(data, run, path, offset));
                });
            },
        );
        let settings = button(
            "sensor-settings",
            lang.text("Settings"),
            false,
            true,
            cx,
            |s| s.navigate(Page::Settings),
        );
        let help = lang.text("Align a CSV sensor log with this run. A positive offset shifts the log later. A copy opens for review.");
        page.child(
            card(p)
                .child(heading(lang.text("Attach a power log"), p))
                .child(note(help, p))
                .child(
                    wrap()
                        .child(note(lang.text("Offset (s)"), p))
                        .child(offset)
                        .child(attach)
                        .child(settings),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Appearance;
    use gpui::{Modifiers, MouseButton, point};

    #[cfg(debug_assertions)]
    #[test]
    fn the_glass_metrics_wrap_as_two_equal_pairs_in_a_narrow_window() {
        let mut test = gpui::TestAppContext::builder()
            .with_seed(0)
            .with_text_system(gpui_platform_windows::text_system().unwrap())
            .build();
        let (app, mut view) = test.add_window_view(|_, _| {
            let mut app = Desktop::default();
            app.select_page(crate::desktop::Page::Analysis);
            app
        });
        for mode in [Appearance::Dark, Appearance::Light] {
            app.update(&mut test, |app, cx| {
                app.prefs.appearance = mode;
                cx.notify();
            });
            for width in [740., 1300.] {
                view.simulate_resize(gpui::size(px(width), px(820.)));
                test.run_until_parked_with_frame();
                let [first, second, third, fourth] = [
                    "metric-Average FPS",
                    "metric-P1 FPS",
                    "metric-P99 frame time",
                    "metric-Stutter time",
                ]
                .map(|name| view.debug_bounds(name).unwrap());
                assert_eq!(first.top(), second.top());
                assert_eq!(third.top(), fourth.top());
                assert!(first.right() <= second.left() && third.right() <= fourth.left());
                assert!(fourth.right() <= px(width));
                if width < 800. {
                    assert!(first.bottom() < third.top());
                    assert_eq!(first.left(), third.left());
                    assert_eq!(second.right(), fourth.right());
                } else {
                    assert_eq!(first.top(), third.top());
                    assert!(second.right() <= third.left());
                }
            }
        }
        test.quit();
    }

    #[test]
    fn translated_analysis_controls_and_help_use_the_same_names() {
        for lang in Language::ALL {
            for key in [
                "Fit Y",
                "Copy table",
                "Reset offsets",
                "Create combined record",
                "Average FPS",
                "Adaptive SD",
                "Frames over budget",
                "Mean frame-to-frame change",
                "Show as FPS",
                "Standard deviation of FPS from the 500 ms moving average.",
                "Open a copy without the selected interval. The original stays unchanged.",
            ] {
                if lang != Language::English {
                    assert_ne!(lang.text(key), key, "{lang:?}: {key}");
                }
            }
            for (hint, button) in [
                (
                    "Only pairs within the selection count. Inspect opens one second of context on the pacing chart.",
                    "Inspect",
                ),
                (
                    "PC latency uses game markers and excludes mouse and monitor delay. The mean requires positive, finite samples on at least 40% of these rows. Open Sync & latency to inspect individual readings.",
                    "Sync & latency",
                ),
            ] {
                assert!(
                    lang.text(hint).contains(lang.text(button)),
                    "{lang:?}: {hint}"
                );
            }
        }
    }

    #[gpui::test]
    fn opening_native_views_preserves_the_recording_and_starts_no_jobs(
        cx: &mut gpui::TestAppContext,
    ) {
        let app = cx.new(|_| Desktop::default());
        app.update(cx, |app, cx| {
            let current = app.current;
            let recording = app.selected().data.clone();
            for (mode, language) in [Appearance::Dark, Appearance::Light]
                .into_iter()
                .flat_map(|mode| Language::ALL.map(|language| (mode, language)))
            {
                app.prefs.language = language;
                begin_frame(Palette::new(mode), cx);
                for view in [
                    AnalysisView::Pacing,
                    AnalysisView::Consistency,
                    AnalysisView::Sync,
                    AnalysisView::Insights,
                ] {
                    app.charts.analysis_view = view;
                    let _ = app.analysis_page(cx);
                }
                for view in [
                    CompareView::Summary,
                    CompareView::Curves,
                    CompareView::Budgets,
                    CompareView::Report,
                ] {
                    app.charts.mode = view;
                    let _ = app.compare_page(cx);
                }
                let _ = app.sensors_page(cx);
            }
            assert_eq!(app.current, current);
            assert!(Arc::ptr_eq(&recording, &app.selected().data));
            assert!(app.charts.insights.is_some());
            assert!(!app.jobs.busy() && !app.live.busy());
        });
    }

    /// Isolate the native chart so input is driven entirely by GPUI's test window.
    #[derive(Default)]
    struct Probe {
        plot: plots::Interactive,
        range: Option<Window>,
    }

    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
            let p = Palette::new(Appearance::Dark);
            begin_frame(p, cx);
            self.plot.style("ms", p.accent, 200.);
            let values = Arc::from([(0., 10.), (5., 12.), (10., 15.)]);
            div().w(px(502.)).child(self.plot.show(
                "native-timeline",
                values,
                self.range,
                cx,
                |s, range| s.range = range,
            ))
        }
    }

    #[gpui::test]
    fn native_drag_is_committed_on_release_and_double_click_clears_it(
        cx: &mut gpui::TestAppContext,
    ) {
        let (probe, mut window) = cx.add_window_view(|_, _| Probe::default());
        cx.run_until_parked_with_frame();
        let start = point(px(168.), px(90.));
        let end = point(px(368.), px(90.));
        let modifiers = Modifiers::default();
        window.simulate_mouse_move(start, None, modifiers);
        window.simulate_mouse_down(start, MouseButton::Left, modifiers);
        window.simulate_mouse_move(end, MouseButton::Left, modifiers);
        assert!(cx.read(|cx| probe.read(cx).range).is_none());
        window.simulate_mouse_up(end, MouseButton::Left, modifiers);
        assert_eq!(
            cx.read(|cx| probe.read(cx).range),
            Some(Window {
                start_s: 2.5,
                end_s: 7.5
            })
        );
        window.simulate_event(gpui::MouseDownEvent {
            button: MouseButton::Left,
            click_count: 2,
            position: start,
            modifiers,
            first_mouse: false,
        });
        window.simulate_mouse_up(start, MouseButton::Left, modifiers);
        assert!(cx.read(|cx| probe.read(cx).range).is_none());
    }

    #[gpui::test]
    fn escape_abandons_a_drag(cx: &mut gpui::TestAppContext) {
        let (probe, mut window) = cx.add_window_view(|_, _| Probe::default());
        cx.run_until_parked_with_frame();
        let (start, end) = (point(px(168.), px(90.)), point(px(368.), px(90.)));
        let modifiers = Modifiers::default();
        window.simulate_mouse_move(start, None, modifiers);
        window.simulate_mouse_down(start, MouseButton::Left, modifiers);
        window.simulate_mouse_move(end, MouseButton::Left, modifiers);
        window.simulate_keystrokes("escape");
        window.simulate_mouse_up(end, MouseButton::Left, modifiers);
        assert!(cx.read(|cx| probe.read(cx).range).is_none());
    }
}
