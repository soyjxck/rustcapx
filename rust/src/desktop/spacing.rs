//! Inspect uneven frame delivery at the user's chosen reference rate.
use super::{
    records::{Analysis, AnalysisKey, timing_label},
    theme::*,
};
use crate::{
    analysis::{self, Consistency},
    model::Window,
    plots,
};
use egui::{Align, Layout, Ui};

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
    samples: Vec<(f64, f64)>,
}

#[derive(Default)]
pub(super) struct Spacing {
    plot: Plot,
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
    match plot {
        Plot::Changes => a
            .samples
            .windows(2)
            .enumerate()
            .filter(|(i, _)| !a.samples.gap_before(i + 1))
            .map(|(_, w)| (w[1].0, analysis::absolute_step(w[0].1, w[1].1)))
            .collect(),
        Plot::Trend => analysis::rolling_fps(&a.samples, 500.),
        Plot::Error => a
            .samples
            .iter()
            .map(|&(time, ms)| (time, (ms - 1000. / a.key.target).abs()))
            .collect(),
    }
}

fn line(ui: &mut Ui, label: &str, value: String) {
    ui.horizontal(|ui| {
        small(ui, label);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.monospace(value);
        });
    });
}

fn distribution(ui: &mut Ui, s: &Consistency) {
    let pal = colors(ui);
    section(ui, "Frame time changes");
    let pairs = s.step_counts.iter().sum::<usize>();
    if pairs == 0 {
        small(ui, "At least two adjacent valid intervals are needed.");
        return;
    }
    let labels = [
        "Under 2 ms",
        "2 to <4 ms",
        "4 to <8 ms",
        "8 to <12 ms",
        "12 ms or more",
    ];
    let colors = [pal.trace, pal.neutral, pal.alternate, pal.gold, pal.red];
    for ((name, count), color) in labels.into_iter().zip(s.step_counts).zip(colors) {
        let fraction = count as f32 / pairs as f32;
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 176.).max(32.);
            ui.add_sized(
                [94., 20.],
                egui::Label::new(egui::RichText::new(name).size(12.).color(pal.muted))
                    .halign(Align::Min),
            );
            let (bar, hover) = ui.allocate_exact_size(egui::vec2(width, 8.), egui::Sense::hover());
            ui.painter().rect_filled(bar, 3., pal.border);
            if count > 0 {
                let mut fill = bar;
                fill.set_width((width * fraction).max(1.));
                ui.painter().rect_filled(fill, 3., color);
            }
            hover.on_hover_text(format!("{count} of {pairs} changes"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.monospace(format!("{:.2}%", fraction * 100.));
            });
        });
    }
}

/// Both pacing views share this target and neither sets a frame limit.
/// Returns true during a drag so the comparison can defer expensive updates.
pub(super) fn reference(ui: &mut Ui, target: &mut f64) -> bool {
    ui.horizontal_wrapped(|ui| {
        small(ui, "Reference");
        let drag = ui
            .add(
                egui::DragValue::new(target)
                    .speed(0.5)
                    .range(1.0..=1000.)
                    .suffix(" FPS"),
            )
            .on_hover_text("Analysis only. No frame limit is applied.");
        for rate in [60, 90, 100, 120, 144, 165, 240, 360] {
            if option(ui, &rate.to_string(), *target == f64::from(rate)).clicked() {
                *target = rate as f64;
            }
        }
        small(ui, format!("{:.3} ms", 1000. / *target)).on_hover_text("Reference period per frame");
        drag.dragged()
    })
    .inner
}

impl Spacing {
    /// The plot covers the whole recording for easy reselection. All figures
    /// and ranked changes use just the selected intervals, never their neighbour
    /// from outside the selection.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        a: &Analysis,
        range: &mut Option<Window>,
        target: &mut f64,
    ) -> bool {
        let pal = colors(ui);
        if self.details.as_ref().is_none_or(|d| d.key != a.key) {
            self.details = details(a);
        }
        let Some(d) = &self.details else {
            small(ui, "No usable intervals for this selection.");
            return false;
        };
        let s = &d.summary;
        reference(ui, target);
        metric_row(
            ui,
            &[
                (
                    "Mean change",
                    number(s.mean_step_ms, 2),
                    "ms",
                    "Average absolute difference between consecutive valid frame times",
                ),
                (
                    "P99 change",
                    number(s.p99_step_ms, 2),
                    "ms",
                    "99th percentile of absolute frame time changes, including zero",
                ),
                (
                    "Over budget",
                    number(Some(s.over.frames_pct), 2),
                    "%",
                    "Percentage of valid intervals longer than the reference period",
                ),
                (
                    "Adaptive SD",
                    number(s.adaptive_stddev_fps, 2),
                    "fps",
                    "Standard deviation of FPS from the 500 ms moving average",
                ),
            ],
        );
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                for (plot, label) in [
                    (Plot::Changes, "Successive change"),
                    (Plot::Error, "Absolute target error"),
                    (Plot::Trend, "500 ms FPS"),
                ] {
                    if option(ui, label, self.plot == plot).clicked() {
                        self.plot = plot;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    badge(ui, timing_label(a.key.timing), pal.neutral);
                });
            });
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
                    samples: trace(a, self.plot),
                });
            }
            let data = &self.trace.as_ref().unwrap().samples;
            let (unit, color, help) = match self.plot {
                Plot::Changes => (
                    "ms",
                    pal.alternate,
                    "A high point means two successive intervals had different lengths.",
                ),
                Plot::Error => (
                    "ms",
                    pal.gold,
                    "Distance from the reference period. Both early and late frames count.",
                ),
                Plot::Trend => (
                    "fps",
                    pal.trace,
                    "Rate over the last 500 ms of valid frame intervals.",
                ),
            };
            plots::timeline(ui, "consistency", data, unit, color, 173., range);
            small(
                ui,
                format!("{help}  Drag to select · Double-click to reset"),
            );
        });
        ui.columns(2, |cols| {
            panel(&cols[0]).show(&mut cols[0], |ui| {
                ui.set_width(ui.available_width());
                distribution(ui, s);
            });
            panel(&cols[1]).show(&mut cols[1], |ui| {
                ui.set_width(ui.available_width());
                section(ui, "Late frames");
                small(ui, "Intervals up to 1 µs over budget count as on time.");
                line(
                    ui,
                    "Past the target",
                    format!("{} / {}", s.over.frames, s.valid),
                );
                line(
                    ui,
                    "Over by more than 10%",
                    format!("{:.2}%", s.over_by_ten_pct.frames_pct),
                );
                line(
                    ui,
                    "Time in late frames",
                    format!("{:.2}%", s.over.time_pct),
                );
                line(ui, "Total excess", format!("{:.2} ms", s.excess_ms));
                line(ui, "Most consecutive", s.longest_over_frames.to_string());
                line(ui, "Longest streak", format!("{:.2} ms", s.longest_over_ms));
            });
        });
        let mut focus = false;
        panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            section(ui, "Largest frame time changes");
            small(ui, "Only pairs within the selection count. Inspect opens one second of context on the pacing chart.");
            if d.biggest.is_empty() {
                small(ui, "No frame time changes in this range.");
            }
            egui::Grid::new("biggest changes").striped(true).spacing([28., 6.]).show(ui, |ui| {
                for sample in &d.biggest {
                    ui.monospace(format!("{:.4} s", sample.time_s));
                    ui.monospace(format!("{:.3} → {:.3} ms", sample.before_ms, sample.after_ms));
                    ui.colored_label(pal.alternate, format!("{:.3} ms", sample.step_ms));
                    if ui.button("Inspect").clicked() {
                        let t = sample.time_s;
                        let first = a.samples.first().unwrap().0;
                        let last = a.samples.last().unwrap().0;
                        *range = Some(Window {
                            start_s: (t - 0.5).max(first),
                            end_s: (t + 0.5).min(last),
                        });
                        focus = true;
                    }
                    ui.end_row();
                }
            });
            ui.separator();
            let c = s.classes;
            small(
                ui,
                format!(
                    "{} regular  ·  {} slow  ·  {} stutters. Slow means below 25 FPS. Stutters exceed 2.5 times their moving baseline.",
                    c.smooth.frames, c.slow.frames, c.stutter.frames
                ),
            );
            small(ui, "If frames are generated, use measured display intervals to judge what reached the screen.");
        });
        focus
    }
}
