//! The run-wide evidence stays independent of chart zoom and target FPS.
use super::{badge, colors, metric_row, number, panel, section, small, timing_label};
use crate::insights::Report;
use egui::Ui;

pub(super) enum Open {
    Spike(f64),
    Sensor(usize),
}

pub(super) fn show(
    ui: &mut Ui,
    report: &Report,
    lang: crate::desktop::language::Language,
) -> Option<Open> {
    let mut open = None;
    let limit = &report.limit;
    let pacing = &report.pacing;
    let pal = colors(ui);
    panel(ui).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            section(ui, match limit.indication {
                "possible_gpu_limit" => lang.text("Possible GPU limit"),
                "possible_cpu_limit" => lang.text("Possible CPU limit"),
                "insufficient" => lang.text("Too few matched CPU and GPU readings"),
                "withheld" => lang.text("Hardware limit unknown"),
                _ => lang.text("No clear CPU or GPU limit"),
            });
            badge(ui, if report.rows == report.total_rows { lang.text("Full run") } else { lang.text("Opening segment") }, pal.trace);
            small(ui, lang.message("{} rows  ·  {} s",[report.rows.to_string(), number(report.span_s, 2)]));
        });
        if limit.windows > 0 {
            small(ui, lang.message(
                "{} of {} present intervals have both busy times. {} of {} seconds have enough coverage.",
                [limit.paired_frames.to_string(), limit.present_intervals.to_string(), limit.covered_windows.to_string(), limit.windows.to_string()]
            ));
            if limit.covered_windows > 0 && limit.indication != "withheld" {
                small(ui, lang.message("Seconds meeting the limit criteria  ·  CPU {}  ·  GPU {}", [limit.cpu_windows.to_string(),limit.gpu_windows.to_string()]));
            }
        }
        for &note in &report.caveats {
            small(ui, lang.text(note));
        }
        if !report.recommendations.is_empty() {
            ui.add_space(6.);
            section(ui, lang.text("What to test next"));
            for &suggestion in &report.recommendations {
                ui.label(lang.text(suggestion));
            }
        }
        ui.collapsing(lang.text("How these checks work"), |ui| {
            for &method in report.methods {
                small(ui, lang.text(method));
            }
        });
    });
    metric_row(
        ui,
        &[
            (
                lang.text("CPU busy"),
                number(limit.cpu_busy_pct, 1),
                "%",
                lang.text("CPU time divided by present time on matched rows"),
            ),
            (
                lang.text("GPU busy"),
                number(limit.gpu_busy_pct, 1),
                "%",
                lang.text("GPU time divided by present time on matched rows"),
            ),
            (
                lang.text("Stutters"),
                pacing
                    .stutters
                    .map_or_else(|| "—".into(), |n| n.to_string()),
                "",
                lang.text("Intervals over 2.5 times the moving baseline"),
            ),
            (
                lang.text("Stutter time"),
                number(pacing.stutter_time_pct, 2),
                "%",
                lang.text("Share of measured time in stuttering intervals"),
            ),
        ],
    );
    panel(ui).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            section(ui, lang.text("Frame pacing"));
            badge(ui, lang.text(timing_label(pacing.timing)),pal.trace);
            small(ui, lang.message("{} intervals  ·  {} ms median",[pacing.valid.to_string(),number(pacing.median_ms, 2)]));
        });
        if let Some(threshold) = pacing.step_threshold_ms {
            small(ui, lang.message("{} of {} adjacent pairs changed by at least {} ms. Stutters exceed 2.5 times the moving baseline.",[pacing.large_steps.to_string(),pacing.adjacent_pairs.to_string(),format!("{threshold:.2}")]));
        } else {
            small(ui, lang.text("Insufficient reliable intervals to assess pacing."));
        }
        if let Some(spike) = &pacing.worst {
            ui.horizontal_wrapped(|ui| {
                ui.label(lang.message("Longest stutter  ·  {} ms at {} s",[format!("{:.2}",spike.interval_ms),format!("{:.3}",spike.time_s)]));
                if ui.button(lang.text("Inspect ±1 s")).clicked() {
                    open = Some(Open::Spike(spike.time_s));
                }
            });
        }
    });
    if !report.correlations.is_empty() {
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section(ui, lang.text("Correlations with present time"));
            small(ui, lang.text("Positive values mean higher readings coincided with slower frames. Negative values mean they coincided with faster frames."));
            small(ui, lang.text("Spearman rho requires at least 20 paired seconds covering half the timeline."));
            for c in &report.correlations {
                ui.horizontal_wrapped(|ui| {
                    if let Some(index) = c.track_index {
                        let button = ui.small_button(lang.message("Track {}  ·  {}",[(index + 1).to_string(),lang.text(c.channel).to_string()]));
                        if button.on_hover_text(lang.text("Open the recorded track in Sensors")).clicked() {
                            open = Some(Open::Sensor(index));
                        }
                    } else {
                        ui.label(lang.text(c.channel));
                    }
                    if let Some(rho) = c.spearman_rho {
                        ui.monospace(format!("ρ {rho:+.2}"));
                    } else {
                        let reason = if c.status == "little_variation" {
                            lang.text("Too little variation")
                        } else {
                            lang.text("Insufficient overlap")
                        };
                        small(ui, reason);
                    }
                    small(ui, lang.message("{} paired seconds",[c.paired_seconds.to_string()]));
                });
            }
        });
    }
    open
}

#[cfg(test)]
mod tests {
    use crate::desktop::Desktop;
    use crate::model::{Frame, Run, Session};
    use egui::{CentralPanel, Context};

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

    #[test]
    fn report_is_lazy_reused_and_invalidated_by_run_changes() {
        let mut app = Desktop::default();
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
        let ctx = Context::default();
        let paint = |app: &mut Desktop| {
            let _ = ctx.run(Default::default(), |ctx| {
                CentralPanel::default().show(ctx, |ui| app.analysis_page(ui));
            });
        };
        paint(&mut app);
        let cached = app.charts.insights.as_mut().unwrap();
        assert_eq!(cached.rows, 300);
        cached.caveats.push("cached");
        paint(&mut app);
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
        paint(&mut app);
        assert_eq!(app.charts.insights.as_ref().unwrap().rows, 200);
    }
}
