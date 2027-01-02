//! The run-wide evidence stays independent of chart zoom and target FPS.
use super::*;
use crate::insights::Report;

pub(super) fn show(
    report: &Report,
    lang: Language,
    methods: bool,
    cx: &mut Context<Desktop>,
) -> Div {
    let p = colors(cx);
    let limit = &report.limit;
    let pacing = &report.pacing;
    let title = match limit.indication {
        "possible_gpu_limit" => lang.text("Possible GPU limit"),
        "possible_cpu_limit" => lang.text("Possible CPU limit"),
        "insufficient" => lang.text("Too few matched CPU and GPU readings"),
        "withheld" => lang.text("Hardware limit unknown"),
        _ => lang.text("No clear CPU or GPU limit"),
    };
    let mut diagnostics = card(p).child(
        wrap()
            .child(heading(title, p))
            .child(label(
                if report.rows == report.total_rows {
                    lang.text("Full run")
                } else {
                    lang.text("Opening segment")
                },
                13.,
                p.blue,
            ))
            .child(note(
                lang.message(
                    "{} rows  ·  {} s",
                    [report.rows.to_string(), decimal(report.span_s, 2)],
                ),
                p,
            )),
    );
    if limit.windows > 0 {
        let coverage=lang.message(
            "{} of {} present intervals have both busy times. {} of {} seconds have enough coverage.",
            [limit.paired_frames.to_string(), limit.present_intervals.to_string(),
            limit.covered_windows.to_string(), limit.windows.to_string()],
        );
        diagnostics = diagnostics.child(note(coverage, p));
        if limit.covered_windows > 0 && limit.indication != "withheld" {
            diagnostics = diagnostics.child(note(
                lang.message(
                    "Seconds meeting the limit criteria  ·  CPU {}  ·  GPU {}",
                    [limit.cpu_windows.to_string(), limit.gpu_windows.to_string()],
                ),
                p,
            ));
        }
    }
    for &msg in &report.caveats {
        diagnostics = diagnostics.child(label(lang.text(msg), 13., p.gold));
    }
    if !report.recommendations.is_empty() {
        diagnostics = diagnostics.child(heading(lang.text("What to test next"), p));
        for &suggestion in &report.recommendations {
            diagnostics = diagnostics.child(label(lang.text(suggestion), 13., p.text));
        }
    }
    diagnostics = diagnostics.child(wrap().child(fold(
        "methods",
        lang.text("How these checks work"),
        methods,
        cx,
        |s| s.charts.methods = !s.charts.methods,
    )));
    if methods {
        for &method in report.methods {
            diagnostics = diagnostics.child(note(lang.text(method), p));
        }
    }
    let mut result = col()
        .child(stats(
            [
                (
                    "CPU busy",
                    decimal(limit.cpu_busy_pct, 1),
                    "%",
                    "CPU time divided by present time on matched rows",
                ),
                (
                    "GPU busy",
                    decimal(limit.gpu_busy_pct, 1),
                    "%",
                    "GPU time divided by present time on matched rows",
                ),
                (
                    "Stutters",
                    pacing
                        .stutters
                        .map_or_else(|| "—".into(), |n| n.to_string()),
                    "",
                    "Intervals over 2.5 times the moving baseline",
                ),
                (
                    "Stutter time",
                    decimal(pacing.stutter_time_pct, 2),
                    "%",
                    "Share of measured time in stuttering intervals",
                ),
            ],
            lang,
            p,
        ))
        .child(diagnostics);
    let mut frame = card(p).child(
        wrap()
            .child(heading(lang.text("Frame pacing"), p))
            .child(label(lang.text(timing_label(pacing.timing)), 12., p.blue))
            .child(note(
                lang.message(
                    "{} intervals  ·  {} ms median",
                    [pacing.valid.to_string(), decimal(pacing.median_ms, 2)],
                ),
                p,
            )),
    );
    if let Some(threshold) = pacing.step_threshold_ms {
        let message=lang.message(
            "{} of {} adjacent pairs changed by at least {} ms. Stutters exceed 2.5 times the moving baseline.",
            [pacing.large_steps.to_string(),pacing.adjacent_pairs.to_string(),format!("{threshold:.2}")],
        );
        frame = frame.child(note(message, p));
    } else {
        frame = frame.child(note(
            lang.text("Insufficient reliable intervals to assess pacing."),
            p,
        ));
    }
    if let Some(spike) = &pacing.worst {
        let t = spike.time_s;
        frame = frame.child(
            wrap()
                .child(label(
                    lang.message(
                        "Longest stutter  ·  {} ms at {} s",
                        [format!("{:.2}", spike.interval_ms), format!("{t:.3}")],
                    ),
                    13.,
                    p.text,
                ))
                .child(button(
                    "inspect-spike",
                    lang.text("Inspect ±1 s"),
                    false,
                    true,
                    cx,
                    move |s| {
                        s.range = Some(Window {
                            start_s: t - 1.,
                            end_s: t + 1.,
                        });
                        s.show_sync();
                        s.scroll_to_top();
                    },
                )),
        );
    }
    result = result.child(frame);
    if !report.correlations.is_empty() {
        let caption=lang.text("Positive values mean higher readings coincided with slower frames. Negative values mean they coincided with faster frames.");
        let requirement = lang
            .text("Spearman rho requires at least 20 paired seconds covering half the timeline.");
        let mut correlations = card(p)
            .child(heading(lang.text("Correlations with present time"), p))
            .child(note(caption, p))
            .child(note(requirement, p));
        for (i, c) in report.correlations.iter().enumerate() {
            let mut line = wrap();
            if let Some(index) = c.track_index {
                line = line.child(button(
                    ("correlation", i),
                    lang.message(
                        "Track {}  ·  {}",
                        [(index + 1).to_string(), lang.text(c.channel).to_string()],
                    ),
                    false,
                    true,
                    cx,
                    move |s| {
                        s.sensor_index = index;
                        s.range = None;
                        s.navigate(Page::Sensors);
                    },
                ));
            } else {
                line = line.child(label(lang.text(c.channel), 13., p.text));
            }
            let text = if let Some(rho) = c.spearman_rho {
                format!("ρ {rho:+.2}")
            } else if c.status == "little_variation" {
                lang.text("Too little variation").into()
            } else {
                lang.text("Insufficient overlap").into()
            };
            correlations = correlations.child(line.child(label(text, 13., p.text)).child(note(
                lang.message("{} paired seconds", [c.paired_seconds.to_string()]),
                p,
            )));
        }
        result = result.child(correlations);
    }
    result
}
#[cfg(test)]
mod tests {
    use crate::desktop::Desktop;
    use crate::model::{Frame, Run, Session};

    #[test]
    fn desktop_translates_report_descriptions_without_changing_the_evidence() {
        use crate::desktop::language::Language;
        let report = crate::insights::report(&Run::default());
        for &source in report.methods.iter().chain(&report.caveats) {
            assert_eq!(Language::English.text(source), source);
            for lang in [Language::German, Language::French, Language::Spanish] {
                assert_ne!(lang.text(source), source);
            }
        }
    }

    #[gpui::test]
    fn report_is_lazy_reused_and_invalidated_by_run_changes(cx: &mut gpui::TestAppContext) {
        use crate::desktop::ui::{Palette, begin_frame};
        use gpui::prelude::*;
        let desktop = cx.new(|_| Desktop::default());
        desktop.update(cx, |app, cx| {
            begin_frame(Palette::new(app.prefs.appearance), cx);
            let run = |count| Run {
                frames: (0..count)
                    .map(|i| Frame {
                        time_s: i as f64 / 100.,
                        present_ms: Some(10.),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            };
            app.insert(
                Session {
                    runs: vec![run(300), run(200)],
                    ..Default::default()
                },
                None,
                false,
                false,
            );
            assert!(app.charts.insights.is_none());
            app.show_insights();
            let _ = app.analysis_page(cx);
            let cached = app.charts.insights.as_mut().unwrap();
            assert_eq!(cached.rows, 300);
            cached.caveats.push("cached");
            let _ = app.analysis_page(cx);
            assert!(
                app.charts
                    .insights
                    .as_ref()
                    .unwrap()
                    .caveats
                    .contains(&"cached")
            );
            let mut next = app.current;
            next.run = 1;
            app.select(next);
            assert!(app.charts.insights.is_none());
            let _ = app.analysis_page(cx);
            assert_eq!(app.charts.insights.as_ref().unwrap().rows, 200);
        });
    }
}
