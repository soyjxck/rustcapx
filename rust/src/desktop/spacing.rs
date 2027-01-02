//! Inspect uneven frame delivery at the user's chosen reference rate.
use super::{
    Desktop,
    analytics::{beside, decimal, detail, note, stats, wrap},
    input::commit_field,
    language::Language,
    records::{Analysis, AnalysisKey, timing_label},
    settings::rate_text,
    ui::*,
};
use crate::{
    analysis::{self, Consistency},
    model::Window,
    plots,
};
use gpui::{Context, Div, Role, div, prelude::*};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Plot {
    #[default]
    Changes,
    Error,
    Trend,
}

#[derive(Clone, Copy)]
struct Change {
    before_ms: f64,
    after_ms: f64,
    time_s: f64,
    step_ms: f64,
}

struct Details {
    key: AnalysisKey,
    summary: Consistency,
    biggest: Vec<Change>,
}

struct Trace {
    key: AnalysisKey,
    plot: Plot,
    samples: std::sync::Arc<[(f64, f64)]>,
}

#[derive(Default)]
pub(super) struct Spacing {
    plot: Plot,
    interactive: plots::Interactive,
    trace: Option<Trace>,
    details: Option<Details>,
}

fn details(a: &Analysis) -> Option<Details> {
    let values = a.samples.spacing(a.key.range);
    let mut biggest = Vec::with_capacity(6);
    let mut previous = None;
    for (index, &(time_s, after_ms)) in a.samples.iter().enumerate() {
        if a.key.range.is_some_and(|r| !r.contains(time_s)) {
            previous = None;
            continue;
        }
        if a.samples.gap_before(index) {
            previous = None;
        }
        if let Some(before_ms) = previous {
            let step_ms = analysis::absolute_step(before_ms, after_ms);
            if step_ms > 0. {
                let position = biggest.partition_point(|v: &Change| v.step_ms >= step_ms);
                if position < 5 {
                    biggest.insert(
                        position,
                        Change {
                            time_s,
                            before_ms,
                            after_ms,
                            step_ms,
                        },
                    );
                    biggest.truncate(5);
                }
            }
        }
        previous = Some(after_ms);
    }
    let summary = analysis::consistency(&values, a.key.target)?;
    Some(Details {
        key: a.key,
        summary,
        biggest,
    })
}

fn trace(a: &Analysis, plot: Plot) -> Vec<(f64, f64)> {
    // A missing present ends a streak. The trace must not connect its two
    // neighbours or carry pre-gap frames into the next moving average.
    let mut points = Vec::with_capacity(a.samples.len());
    let mut first = 0;
    for end in 1..=a.samples.len() {
        if end != a.samples.len() && !a.samples.gap_before(end) {
            continue;
        }
        let part = &a.samples[first..end];
        if first > 0 {
            let time = a.samples[first - 1].0 * 0.5 + part[0].0 * 0.5;
            points.push((time, f64::NAN));
        }
        match plot {
            Plot::Changes => points.extend(
                part.windows(2)
                    .map(|w| (w[1].0, analysis::absolute_step(w[0].1, w[1].1))),
            ),
            Plot::Trend => points.extend(analysis::rolling_fps(part, 500.)),
            Plot::Error => points.extend(
                part.iter()
                    .map(|&(t, ms)| (t, (ms - 1000. / a.key.target).abs())),
            ),
        }
        first = end;
    }
    points
}
pub(super) fn reference(target: f64, lang: Language, cx: &mut Context<Desktop>) -> Div {
    let p = colors(cx);
    let mut controls = wrap()
        .child(
            note(lang.text("Target FPS"), p)
                .id("target-help")
                .tooltip(tip(lang.text(
                    "Frame budget for analysis and pacing simulations. No limit is applied.",
                ))),
        )
        .child(commit_field(
            "reference-fps",
            rate_text(target),
            (lang.text("Target FPS"), "1–1000"),
            112.,
            cx,
            |s, text| {
                if let Some(rate) = s.typed_rate(&text) {
                    s.prefs.target = rate;
                }
            },
        ));
    for rate in [60usize, 90, 100, 120, 144, 165, 240, 360] {
        controls = controls.child(choice(
            ("reference", rate),
            rate.to_string(),
            target == rate as f64,
            true,
            cx,
            move |s| s.prefs.target = rate as f64,
        ));
    }
    controls.child(note(
        lang.message(
            "{} ms  ·  Analysis only",
            [format!("{:.3}", 1000. / target)],
        ),
        p,
    ))
}
fn distribution(s: &Consistency, lang: Language, p: Palette) -> Div {
    let mut table = card(p)
        .flex_1()
        .min_w(px(270.))
        .child(heading(lang.text("Frame time changes"), p));
    let pairs = s.step_counts.iter().sum::<usize>();
    if pairs == 0 {
        return table.child(note(
            lang.text("At least two adjacent valid intervals are needed."),
            p,
        ));
    }
    let labels = [
        "Under 2 ms",
        "2 to <4 ms",
        "4 to <8 ms",
        "8 to <12 ms",
        "12 ms or more",
    ];
    let labels = labels.map(|s| lang.text(s));
    let shares = s.step_counts.map(|count| count as f32 / pairs as f32);
    let counts: [String; 5] =
        std::array::from_fn(|i| format!("{}  ·  {:.2}%", s.step_counts[i], shares[i] * 100.));
    // All bars have to be equally long to be compared, so all counts take as much room as the
    // longest. A digit is the widest character in them.
    let room = counts.iter().map(|text| text.chars().count()).max();
    let room = px(room.unwrap_or_default() as f32 * 7.);
    for (i, color) in [p.green, p.blue, p.accent, p.gold, p.red]
        .into_iter()
        .enumerate()
    {
        table = table.child(
            row()
                .child(note(labels[i], p).w(px(102.)).flex_none())
                .child(
                    div()
                        .debug_selector(|| format!("spacing-bar-{i}"))
                        .flex_1()
                        .h(px(6.))
                        .rounded_full()
                        .bg(p.tile)
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(color)
                                .w(gpui::relative(shares[i])),
                        ),
                )
                .child(note(&counts[i], p).w(room).flex_none().text_right())
                .reads(Role::Row, format!("{}: {}", labels[i], counts[i])),
        );
    }
    table
}
impl Spacing {
    pub fn show(&mut self, a: &Analysis, lang: Language, cx: &mut Context<Desktop>) -> Div {
        let p = colors(cx);
        if self.details.as_ref().is_none_or(|d| d.key != a.key) {
            self.details = details(a);
        }
        let Some(d) = &self.details else {
            return note(lang.text("No usable intervals for this selection."), p);
        };
        let s = &d.summary;
        let mut page = col().child(reference(a.key.target, lang, cx)).child(stats(
            [
                (
                    "Mean frame-to-frame change",
                    decimal(s.mean_step_ms, 2),
                    "ms",
                    "Mean absolute difference between adjacent intervals. Gaps break the sequence.",
                ),
                (
                    "P99 change",
                    decimal(s.p99_step_ms, 2),
                    "ms",
                    "99th percentile of absolute differences between adjacent intervals.",
                ),
                (
                    "Frames over budget",
                    decimal(Some(s.over.frames_pct), 2),
                    "%",
                    "Share of intervals more than 1 µs above the target.",
                ),
                (
                    "Adaptive SD",
                    decimal(s.adaptive_stddev_fps, 2),
                    "fps",
                    "Standard deviation of FPS from the 500 ms moving average.",
                ),
            ],
            lang,
            p,
        ));
        let mut controls = wrap();
        for (plot, title) in [
            (Plot::Changes, "Successive change"),
            (Plot::Error, "Absolute target error"),
            (Plot::Trend, "500 ms FPS"),
        ] {
            controls = controls.child(tab(
                title,
                lang.text(title),
                self.plot == plot,
                true,
                cx,
                move |s| s.charts.spacing.plot = plot,
            ));
        }
        let needs_trace = self.trace.as_ref().is_none_or(|prev| {
            prev.plot != self.plot
                || prev.key.selection != a.key.selection
                || prev.key.timing != a.key.timing
                || (prev.plot == Plot::Error && prev.key.target != a.key.target)
        });
        if needs_trace {
            self.trace = Some(Trace {
                key: a.key,
                plot: self.plot,
                samples: trace(a, self.plot).into(),
            });
        }
        let data = &self.trace.as_ref().unwrap().samples;
        let (unit, color, help) = match self.plot {
            Plot::Changes => (
                "ms",
                p.blue,
                "A high point means two successive intervals had different lengths.",
            ),
            Plot::Error => (
                "ms",
                p.gold,
                "Distance from the reference period. Both early and late frames count.",
            ),
            Plot::Trend => (
                "fps",
                p.accent,
                "Rate over the last 500 ms of valid frame intervals.",
            ),
        };

        self.interactive.style(unit, color, 190.);
        let chart =
            self.interactive
                .show("consistency", data.clone(), a.key.range, cx, |s, range| {
                    s.range = range
                });
        page = page.child(
            card(p)
                .child(controls.child(note(lang.text(timing_label(a.key.timing)), p)))
                .child(chart)
                .child(note(
                    format!(
                        "{}  {}",
                        lang.text(help),
                        lang.text("Drag to select  ·  Double-click to reset")
                    ),
                    p,
                )),
        );
        let late = card(p)
            .flex_1()
            .min_w(px(270.))
            .child(heading(lang.text("Late frames"), p))
            .child(note(
                lang.text("Intervals up to 1 µs over budget count as on time."),
                p,
            ))
            .child(detail(
                lang.text("Frames over budget"),
                format!("{} / {}", s.over.frames, s.valid),
                p,
            ))
            .child(detail(
                lang.text("Frames over by >10%"),
                format!("{:.2}%", s.over_by_ten_pct.frames_pct),
                p,
            ))
            .child(detail(
                lang.text("Time over budget"),
                format!("{:.2}%", s.over.time_pct),
                p,
            ))
            .child(detail(
                lang.text("Total excess"),
                format!("{:.2} ms", s.excess_ms),
                p,
            ))
            .child(detail(
                lang.text("Most consecutive"),
                s.longest_over_frames.to_string(),
                p,
            ))
            .child(detail(
                lang.text("Longest streak"),
                format!("{:.2} ms", s.longest_over_ms),
                p,
            ));
        page = page.child(beside().child(distribution(s, lang, p)).child(late));
        let mut largest=card(p).child(heading(lang.text("Largest frame time changes"),p))
          .child(note(lang.text("Only pairs within the selection count. Inspect opens one second of context on the pacing chart."),p));
        if d.biggest.is_empty() {
            largest = largest.child(note(lang.text("No frame time changes in this range."), p));
        }
        for (i, sample) in d.biggest.iter().enumerate() {
            let w = Window {
                start_s: (sample.time_s - 0.5).max(a.samples.first().unwrap().0),
                end_s: (sample.time_s + 0.5).min(a.samples.last().unwrap().0),
            };
            let time = format!("{:.4} s", sample.time_s);
            let inspect = format!("{} {time}", lang.text("Inspect"));
            largest = largest.child(
                wrap()
                    .child(note(time, p))
                    .child(label(
                        format!("{:.3} → {:.3} ms", sample.before_ms, sample.after_ms),
                        13.,
                        p.text,
                    ))
                    .child(label(format!("{:.3} ms", sample.step_ms), 13., p.blue))
                    .child(
                        button(
                            ("inspect-step", i),
                            lang.text("Inspect"),
                            false,
                            true,
                            cx,
                            move |s| s.focus_pacing(w),
                        )
                        .aria_label(inspect),
                    ),
            );
        }
        let c = s.classes;

        let counts = lang.message(
            "{} regular  ·  {} slow  ·  {} stutters. Slow means below 25 FPS. Stutters exceed 2.5 times their moving baseline.",
            [c.smooth.frames.to_string(), c.slow.frames.to_string(), c.stutter.frames.to_string()]
        );
        let help = lang.text("If frames are generated, use measured display intervals to judge what reached the screen.");
        page.child(largest.child(note(counts, p)).child(note(help, p)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        desktop::records::Selection,
        model::{Frame, Run, Timing},
    };
    #[test]
    fn changes_and_moving_rates_restart_after_missing_presents() {
        let run = Run {
            frames: [Some(10.), Some(10.), None, Some(20.), Some(22.)]
                .into_iter()
                .enumerate()
                .map(|(i, ms)| Frame {
                    present_ms: ms,
                    time_s: i as f64,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let key = AnalysisKey {
            selection: Selection { record: 1, run: 0 },
            timing: Timing::Present,
            range: None,
            target: 100.,
        };
        let analysis = Analysis::for_run(key, &run, None);
        let changes = trace(&analysis, Plot::Changes);
        assert_eq!(changes[0], (1., 0.));
        assert!(changes[1].1.is_nan());
        assert_eq!(changes[2], (4., 2.));
        let trend = trace(&analysis, Plot::Trend);
        assert!(trend[2].1.is_nan());
        assert_eq!(trend[3], (3., 50.));
        assert!(trace(&analysis, Plot::Error)[2].1.is_nan());
    }

    #[cfg(debug_assertions)]
    #[test]
    fn the_bars_of_all_steps_have_the_same_length() {
        let mut test = gpui::TestAppContext::builder()
            .with_seed(0)
            .with_text_system(gpui_platform_windows::text_system().unwrap())
            .build();
        let (app, mut view) = test.add_window_view(|_, _| Desktop::default());
        for width in [940., 1300.] {
            view.simulate_resize(gpui::size(px(width), px(1600.)));
            app.update(&mut test, |app, cx| {
                app.show_consistency();
                cx.notify();
            });
            test.run_until_parked_with_frame();
            let bars = [
                "spacing-bar-0",
                "spacing-bar-1",
                "spacing-bar-2",
                "spacing-bar-3",
                "spacing-bar-4",
            ]
            .map(|bar| view.debug_bounds(bar).unwrap());
            assert!(bars[0].size.width > px(60.), "{:?}", bars[0]);
            for bar in bars {
                assert_eq!(bar.size.width, bars[0].size.width);
                assert_eq!(bar.left(), bars[0].left());
            }
        }
        test.quit();
    }
}
