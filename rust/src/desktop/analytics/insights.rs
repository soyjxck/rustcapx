//! The run-wide evidence stays independent of chart zoom and target FPS.
use super::{badge, colors, metric_row, number, panel, section, small, timing_label};
use crate::insights::Report;
use egui::Ui;

pub(super) enum Open {
    Spike(f64),
    Sensor(usize),
}

pub(super) fn show(ui: &mut Ui, report: &Report) -> Option<Open> {
    let mut open = None;
    let limit = &report.limit;
    let pacing = &report.pacing;
    let pal = colors(ui);
    panel(ui).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            section(ui, match limit.indication {
                "possible_gpu_limit" => "Possible GPU limit",
                "possible_cpu_limit" => "Possible CPU limit",
                "insufficient" => "Too few matched CPU and GPU readings",
                "withheld" => "Hardware limit unknown",
                _ => "No clear CPU or GPU limit",
            });
            badge(ui, if report.rows == report.total_rows { "Full run" } else { "Opening segment" }, pal.trace);
            small(ui, format!("{} rows  ·  {} s", report.rows, number(report.span_s, 2)));
        });
        if limit.windows > 0 {
            small(ui, format!(
                "{} of {} present intervals have both busy times. {} of {} seconds have enough coverage.",
                limit.paired_frames, limit.present_intervals, limit.covered_windows, limit.windows
            ));
            if limit.covered_windows > 0 && limit.indication != "withheld" {
                small(ui, format!("Seconds meeting the limit criteria  ·  CPU {}  ·  GPU {}", limit.cpu_windows, limit.gpu_windows));
            }
        }
        for note in &report.caveats {
            small(ui, *note);
        }
        if !report.recommendations.is_empty() {
            ui.add_space(6.);
            section(ui, "What to test next");
            for suggestion in &report.recommendations {
                ui.label(*suggestion);
            }
        }
        ui.collapsing("How these checks work", |ui| {
            for method in report.methods {
                small(ui, *method);
            }
        });
    });
    metric_row(
        ui,
        &[
            (
                "CPU busy",
                number(limit.cpu_busy_pct, 1),
                "%",
                "CPU time divided by present time on matched rows",
            ),
            (
                "GPU busy",
                number(limit.gpu_busy_pct, 1),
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
                number(pacing.stutter_time_pct, 2),
                "%",
                "Share of measured time in stuttering intervals",
            ),
        ],
    );
    panel(ui).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            section(ui, "Frame pacing");
            badge(ui, timing_label(pacing.timing), pal.trace);
            small(ui, format!("{} intervals  ·  {} ms median", pacing.valid, number(pacing.median_ms, 2)));
        });
        if let Some(threshold) = pacing.step_threshold_ms {
            small(ui, format!("{} of {} adjacent pairs changed by at least {threshold:.2} ms. Stutters exceed 2.5 times the moving baseline.", pacing.large_steps, pacing.adjacent_pairs));
        } else {
            small(ui, "Insufficient reliable intervals to assess pacing.");
        }
        if let Some(spike) = &pacing.worst {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Longest stutter  ·  {:.2} ms at {:.3} s", spike.interval_ms, spike.time_s));
                if ui.button("Inspect ±1 s").clicked() {
                    open = Some(Open::Spike(spike.time_s));
                }
            });
        }
    });
    if !report.correlations.is_empty() {
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section(ui, "Correlations with present time");
            small(ui, "Positive values mean higher readings coincided with slower frames. Negative values mean they coincided with faster frames.");
            small(ui, "Spearman rho requires at least 20 paired seconds covering half the timeline.");
            for c in &report.correlations {
                ui.horizontal_wrapped(|ui| {
                    if let Some(index) = c.track_index {
                        let button = ui.small_button(format!("Track {}  ·  {}", index + 1, c.channel));
                        if button.on_hover_text("Open the recorded track in Sensors").clicked() {
                            open = Some(Open::Sensor(index));
                        }
                    } else {
                        ui.label(c.channel);
                    }
                    if let Some(rho) = c.spearman_rho {
                        ui.monospace(format!("ρ {rho:+.2}"));
                    } else {
                        let reason = if c.status == "little_variation" {
                            "Too little variation"
                        } else {
                            "Insufficient overlap"
                        };
                        small(ui, reason);
                    }
                    small(ui, format!("{} paired seconds", c.paired_seconds));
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
